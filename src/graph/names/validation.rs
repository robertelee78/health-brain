use super::*;

fn present(value: &str) -> bool {
    value.chars().any(char::is_alphanumeric)
}

fn reviewed(reviewer: &str, rationale: &str) -> Result<()> {
    ensure!(
        present(reviewer) && present(rationale),
        "reviewer and rationale required"
    );
    Ok(())
}

// Inspect the actual page, not just the submitted excerpt: a substring of a
// word is not a mention and a parenthesis in prose is not a paired heading.
fn neighbours(source: &Source, evidence: &Evidence) -> Result<(String, String)> {
    let span = evidence.span;
    Ok(source
        .db
        .prepare_cached("SELECT substr(body,?,1),substr(body,?+1,1) FROM page WHERE scan=?")?
        .query_row([span.start, span.end, span.scan], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?)
}

// All spans have already passed Source::verify. Offsets count Unicode scalars,
// not bytes; use the cited occurrence even if the same word appears twice.
fn around<'a>(outer: &'a Evidence, inner: &Evidence) -> Result<(&'a str, &'a str)> {
    ensure!(
        outer.unit == inner.unit
            && outer.span.scan == inner.span.scan
            && outer.span.start <= inner.span.start
            && inner.span.end <= outer.span.end,
        "identification must contain the cited mention"
    );
    let offset = inner.span.start - outer.span.start;
    let start = outer
        .quote
        .char_indices()
        .nth(offset)
        .context("missing mention")?
        .0;
    Ok((
        &outer.quote[..start],
        &outer.quote[start + inner.quote.len()..],
    ))
}

fn standalone(source: &Source, heading: &Evidence) -> Result<()> {
    let (before, after) = neighbours(source, heading)?;
    ensure!(
        matches!(before.as_str(), "" | "\n") && matches!(after.as_str(), "" | "\n" | "\r"),
        "paired heading must stand alone"
    );
    Ok(())
}

// A heading pair can cross a piece boundary. Never treat the intervening
// page text as evidence or accept two arbitrary headings from the same unit.
fn headings(
    source: &Source,
    first: &Evidence,
    second: &Evidence,
    printed: &Evidence,
    mention: &Evidence,
) -> Result<()> {
    source.verify(std::slice::from_ref(first))?;
    source.verify(std::slice::from_ref(second))?;
    ensure!(
        first.unit == second.unit
            && first.span.scan == second.span.scan
            && first.span.end < second.span.start
            && source
                .unit(&first.unit)?
                .pieces
                .windows(2)
                .any(|pair| { pair[0].span == first.span && pair[1].span == second.span }),
        "paired headings require consecutive whole pieces"
    );
    let gap = source.quote(crate::anchors::Slice {
        scan: first.span.scan,
        start: first.span.end,
        end: second.span.start,
    })?;
    ensure!(gap.trim().is_empty(), "text between paired headings");
    standalone(source, first)?;
    standalone(source, second)?;
    let (left, right) = if printed.span.start < mention.span.start {
        (printed, mention)
    } else {
        (mention, printed)
    };
    ensure!(
        around(first, left)? == ("", ".") && around(second, right)? == ("(", ".)"),
        "expected a title followed by its parenthesized alternative"
    );
    Ok(())
}

fn explicit(source: &Source, statement: &Evidence, a: &Evidence, b: &Evidence) -> Result<()> {
    source.verify(std::slice::from_ref(statement))?;
    let (left, right) = if a.span.start < b.span.start {
        (a, b)
    } else {
        (b, a)
    };
    ensure!(left.span.end <= right.span.start, "overlapping names");
    let (prefix, _) = around(statement, left)?;
    let (before_right, suffix) = around(statement, right)?;
    let between = &before_right[prefix.len() + left.quote.len()..];
    ensure!(
        !present(prefix) && !present(suffix),
        "cite just the two names and their equivalence"
    );
    let cue = between.trim_matches([' ', '\t', ',', '*', '_']);
    if [
        "also called",
        "is also called",
        "also called in medicine",
        "also known as",
        "is also known as",
        "is synonymous with",
        "is the same as",
    ]
    .iter()
    .any(|phrase| cue.eq_ignore_ascii_case(phrase))
    {
        if statement.span.start > 0 {
            let prior = source.quote(crate::anchors::Slice {
                scan: statement.span.scan,
                start: 0,
                end: statement.span.start,
            })?;
            let prefix = prior.trim_end();
            ensure!(
                prefix.is_empty() || prefix.ends_with(['.', '?', '!']) || prior.ends_with("\n\n"),
                "equivalence in mid-sentence requires independent identification"
            );
        }
        return Ok(());
    }

    standalone(source, statement)?;
    ensure!(
        prefix.trim_matches(['#', ' ', '*', '_']).is_empty()
            && matches!(between, ".\n(" | ".\r\n(" | " (")
            && matches!(suffix.trim_end(), ".)" | ")" | ")."),
        "expected an explicit equivalence or paired headings"
    );
    Ok(())
}

fn independent(
    source: &Source,
    printed: &str,
    mention: &Evidence,
    sol: &Evidence,
    glm: &Evidence,
) -> Result<()> {
    ensure!(
        sol == glm,
        "independent readings disagree on identification"
    );
    source.verify(std::slice::from_ref(sol))?;
    let (before, after) = around(sol, mention)?;
    // A later usage may repeat the printed name at another position. Require
    // whole words outside the alias, and more than a bare list of names.
    // The two readers and human reviewer attest the identifying meaning.
    let before = normalize(before);
    let after = normalize(after);
    let (head, tail, other) = [(&before, &after), (&after, &before)]
        .into_iter()
        .find_map(|(text, other)| {
            text.match_indices(printed).find_map(|(start, _)| {
                let head = &text[..start];
                let tail = &text[start + printed.len()..];
                ((head.is_empty() || head.ends_with(' '))
                    && (tail.is_empty() || tail.starts_with(' ')))
                .then_some((head, tail, other.as_str()))
            })
        })
        .context("identification must also cite the printed name")?;
    ensure!(
        [head, tail, other]
            .into_iter()
            .flat_map(str::split_whitespace)
            .any(|word| !matches!(word, "and" | "or" | "the" | "a" | "an" | "is" | "with")),
        "names alone are not identifying evidence"
    );
    Ok(())
}

pub(super) fn validate(source: &Source, input: &Input) -> Result<()> {
    for (id, term) in &input.sources {
        ensure!(
            present(id)
                && id.trim() == id
                && present(&term.version)
                && present(&term.citation)
                && present(&term.license)
                && present(&term.license_reviewer),
            "terminology requires an ID, version, citation and reviewed license"
        );
    }
    let mut ids = BTreeSet::new();
    let mut anchors = BTreeSet::new();
    let mut register = |mention: &Evidence, label: &str| -> Result<()> {
        ensure!(label == mention.quote, "name differs from printed mention");
        source.verify(std::slice::from_ref(mention))?;
        let span = mention.span;
        ensure!(
            anchors.insert((span.scan, span.start, span.end)),
            "name occurrence already assigned"
        );
        let (before, after) = neighbours(source, mention)?;
        ensure!(
            present(&mention.quote)
                && mention.quote.trim() == mention.quote
                && !present(&before)
                && !present(&after),
            "expected a whole printed name"
        );
        Ok(())
    };
    for concept in &input.concepts {
        ensure!(
            present(&concept.id)
                && concept.id.trim() == concept.id
                && ids.insert(&concept.id)
                && present(&concept.scope),
            "unique concept ID and scope required"
        );
        reviewed(&concept.reviewer, &concept.rationale)?;
        register(&concept.printed, &concept.printed.quote)?;
        let printed = normalize(&concept.printed.quote);
        let mut labels = BTreeSet::new();
        for name in &concept.names {
            reviewed(&name.reviewer, &name.rationale)?;
            let key = normalize(&name.label);
            ensure!(
                !key.is_empty() && key != printed && labels.insert(key),
                "empty or duplicate name for {}",
                concept.id
            );
            match &name.basis {
                Basis::Singular => {
                    ensure!(
                        name.label.chars().all(char::is_alphabetic)
                            && concept.printed.quote.strip_suffix('s') == Some(name.label.as_str()),
                        "expected reviewed singular of a printed regular plural"
                    );
                }
                Basis::ArticleHeading {
                    span,
                    quote,
                    mention,
                } => {
                    register(mention, &name.label)?;
                    let body = source.unit(&concept.printed.unit)?;
                    let usage = source.unit(&mention.unit)?;
                    let first = body.pieces.first().context("missing article body")?.span;
                    ensure!(
                        body.path.len() == 2
                            && super::super::context_path(&usage) == Some(body.path.as_slice())
                            && span.scan == first.scan
                            && span.start < span.end
                            && span.end < first.start
                            && concept.printed.span.start == first.start
                            && concept.printed.span.scan == first.scan
                            && source.quote(*span)? == *quote,
                        "expected an article title immediately before the printed name"
                    );
                    let title = format!("{}—({})", concept.printed.quote, name.label);
                    ensure!(
                        title == body.path[1]
                            && *quote == format!("## {title}.")
                            && source
                                .quote(crate::anchors::Slice {
                                    start: span.end,
                                    end: first.start,
                                    scan: span.scan
                                })?
                                .trim()
                                .is_empty(),
                        "expected explicit paired article title"
                    );
                    if span.start > 0 {
                        ensure!(
                            source.quote(crate::anchors::Slice {
                                start: span.start - 1,
                                end: span.start,
                                scan: span.scan
                            })? == "\n",
                            "expected standalone article title"
                        );
                    }
                }
                Basis::Modern {
                    source: id,
                    version,
                    entry,
                } => {
                    let term = input
                        .sources
                        .get(id)
                        .context("unknown terminology source")?;
                    ensure!(
                        version == &term.version && present(entry),
                        "terminology version mismatch or missing entry"
                    );
                }
                Basis::Explicit { statement, mention } => {
                    register(mention, &name.label)?;
                    explicit(source, statement, &concept.printed, mention)?;
                }
                Basis::Headings {
                    first,
                    second,
                    mention,
                } => {
                    register(mention, &name.label)?;
                    headings(source, first, second, &concept.printed, mention)?;
                }
                Basis::Independent { mention, sol, glm } => {
                    register(mention, &name.label)?;
                    for (reader, expected) in [(sol, "gpt"), (glm, "glm")] {
                        ensure!(
                            crate::graph::readings::family(&reader.provider, &reader.model)?
                                == expected
                                && reader.receipt_sha256.len() == 64
                                && reader
                                    .receipt_sha256
                                    .bytes()
                                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                                && reader.concept == concept.id
                                && reader.label == name.label,
                            "missing or misbound identification"
                        );
                    }
                    ensure!(
                        sol.receipt_sha256 != glm.receipt_sha256,
                        "same receipt twice"
                    );
                    independent(source, &printed, mention, &sol.evidence, &glm.evidence)?;
                }
            }
        }
    }
    Ok(())
}

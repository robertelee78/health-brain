//! A local conditional can be checked against its exact clause. A possible
//! introduction is a reason to review, never proof that a row inherits it.
use super::*;
use crate::overlay::Unit;

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
}

// Byte positions in ASCII-lowered text. Keep "only" with the condition.
fn markers(text: &str) -> impl Iterator<Item = usize> + '_ {
    let mut at = 0;
    text.split_inclusive(|c: char| !c.is_alphabetic())
        .filter_map(move |part| {
            let i = at;
            at += part.len();
            let token = part.trim_end_matches(|c: char| !c.is_alphabetic());
            let rest = &text[i..];
            match token {
                "if" | "when" | "whenever" | "provided" | "providing" | "until" | "while" => {
                    Some(text[..i].strip_suffix("only ").map_or(i, str::len))
                }
                "should" if text[..i].trim().is_empty() => Some(i),
                "in" if rest.starts_with("in case ") || rest.starts_with("in the event ") => {
                    Some(i)
                }
                _ => None,
            }
        })
}

fn local(claim: &Claim, sentence: Slice, text: &str) -> Result<()> {
    let p = &claim.predicate[0];
    let predicate = text
        .char_indices()
        .nth(p.span.start - sentence.start)
        .context("missing predicate")?
        .0;
    // A shared verb can precede several targets. Attach the clause to the
    // actual assertion endpoint, not merely to the start of that verb.
    let endpoint = claim
        .subject
        .iter()
        .chain(&claim.object)
        .filter(|e| {
            e.unit == p.unit
                && e.span.scan == sentence.scan
                && sentence.start <= e.span.start
                && e.span.end <= sentence.end
        })
        .map(|e| e.span.start)
        .max()
        .context("missing local assertion endpoint")?;
    let assertion = text
        .char_indices()
        .nth(endpoint - sentence.start)
        .context("missing assertion endpoint")?
        .0
        .max(predicate);
    let predicate_end = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .nth(p.span.end - sentence.start)
        .context("missing predicate end")?;
    // A contrasting assertion has its own condition.
    let mut left = 0;
    let mut right = text.len();
    for (cut, connector) in [(" but ", " but "), (" whereas ", " whereas ")] {
        if let Some(i) = text[..assertion].rfind(cut) {
            left = left.max(i + connector.len());
        }
        if let Some(i) = text[assertion..].find(cut) {
            right = right.min(assertion + i);
        }
    }
    // A coordinated introductory condition belongs to the new assertion.
    // Parse the connector, then reuse the marker grammar (including "only"
    // and multiword markers), rather than listing individual conjunctions.
    for (and, _) in text.match_indices("and") {
        let after_and = &text[and + "and".len()..];
        if text[..and].ends_with(char::is_alphabetic) || after_and.starts_with(char::is_alphabetic)
        {
            continue;
        }
        let before_and = text[..and].trim_end();
        let cut = before_and.strip_suffix(',').unwrap_or(before_and).len();
        let after_and = after_and.trim_start();
        let clause = after_and
            .strip_prefix(',')
            .unwrap_or(after_and)
            .trim_start();
        if markers(clause).next() != Some(0) {
            continue;
        }
        let start = text.len() - clause.len();
        let end = start
            + clause
                .find(',')
                .context("ambiguous coordinated condition needs scope review")?;
        ensure!(
            markers(&text[start..end]).nth(1).is_none() && words(&text[end + 1..]).next().is_some(),
            "ambiguous coordinated condition needs scope review"
        );
        if assertion < cut {
            right = right.min(cut);
        } else {
            ensure!(
                assertion > end,
                "ambiguous coordinated condition needs scope review"
            );
            left = left.max(start);
        }
    }
    ensure!(
        predicate_end <= right && (predicate >= left || predicate_end > left),
        "predicate omits or crosses the target's governing clause"
    );
    let mut cues = markers(&text[left..right]).map(|i| left + i);
    let mut conditions = claim
        .qualifiers
        .iter()
        .filter(|q| q.detail == Detail::Condition);
    let Some(start) = cues.next() else {
        ensure!(
            conditions.next().is_none(),
            "unsupported care condition needs scope review"
        );
        return Ok(());
    };
    ensure!(
        cues.next().is_none() && !text[left..right].contains([':', '|', '\n']),
        "ambiguous care condition needs scope review"
    );
    let end = if start < assertion {
        start
            + text[start..assertion]
                .find(',')
                .context("ambiguous introductory condition")?
    } else {
        right
    };
    ensure!(
        predicate >= left || start >= assertion || predicate_end > end,
        "shared predicate omits the target's governing condition"
    );
    let clause = text[start..end].trim_end();
    let offset = sentence.start + text[..start].chars().count();
    let span = Slice {
        scan: sentence.scan,
        start: offset,
        end: offset + clause.chars().count(),
    };
    ensure!(
        words(clause).nth(1).is_some()
            && conditions.next().is_some_and(|q| {
                matches!(q.target, Target::Relation | Target::Claim)
                    && matches!(&q.evidence[..], [e] if e.unit == p.unit && e.span == span)
            })
            && conditions.next().is_none(),
        "missing or misplaced governing condition at {}:{}",
        span.scan,
        span.start
    );
    Ok(())
}

#[cfg(test)]
mod coordinated_tests {
    use super::*;

    const JOINS: [&str; 8] = [
        ", and ",
        ", and, ",
        ",and ",
        ",and, ",
        ", and , ",
        ",\tand,\t",
        " and ",
        " and, ",
    ];

    fn fixture(text: &str) -> Result<Source> {
        let db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE page(scan,body); CREATE TABLE evidence(kind,key,record);")?;
        db.execute("INSERT INTO page VALUES(1,?)", [text])?;
        let unit = serde_json::json!({"id":"u","path":["Chapter","Condition"],"role":"text",
            "scoped":true,"unresolved":[],"pieces":[{"passage":"p","segment":1,
            "span":{"scan":1,"start":0,"end":text.chars().count()}}]});
        db.execute(
            "INSERT INTO evidence VALUES('unit','u',?)",
            [unit.to_string()],
        )?;
        Ok(Source {
            db,
            revision: "test".into(),
        })
    }

    #[test]
    fn each_marker_and_comma_form_keeps_its_own_assertion() -> Result<()> {
        for condition in [
            "if frayed",
            "when finished",
            "whenever frayed",
            "provided dry",
            "providing dry",
            "until morning",
            "while damp",
            "only if frayed",
            "only when finished",
            "only whenever frayed",
            "only provided dry",
            "only providing dry",
            "only until morning",
            "only while damp",
            "in case of fraying",
            "in the event of fraying",
            "should fraying occur",
        ] {
            for join in JOINS {
                let text = format!(
                    "The edges should be kept true{join}{condition}, the threads should be removed"
                );
                let source = fixture(&text)?;
                let unit = source.unit("u")?;
                let cite = |phrase: &str| {
                    let start = text.find(phrase).unwrap();
                    source.anchor(&unit, start..start + phrase.len())
                };
                let sentence = Slice {
                    scan: 1,
                    start: 0,
                    end: text.chars().count(),
                };
                let lower = text.to_ascii_lowercase();
                let mut claim = Claim {
                    relation: Relation::PreparationStep,
                    subject: cite("The edges")?,
                    predicate: cite("should be kept")?,
                    object: cite("true")?,
                    qualifiers: vec![Qualifier {
                        target: Target::Relation,
                        detail: Detail::Modality(Modality::Recommended),
                        evidence: cite("should be kept")?,
                    }],
                };
                assert!(local(&claim, sentence, &lower).is_ok(), "{text}");
                // This was previously accepted for ", and, if ": the
                // entire later clause was mistaken for a postposed condition.
                claim.qualifiers.push(Qualifier {
                    target: Target::Claim,
                    detail: Detail::Condition,
                    evidence: cite(&text[text.find(condition).unwrap()..])?,
                });
                assert!(local(&claim, sentence, &lower).is_err(), "{text}");
                claim.qualifiers[1].evidence = cite(condition)?;
                assert!(local(&claim, sentence, &lower).is_err(), "{text}");
                claim.subject = cite("the threads")?;
                claim.predicate = cite("should be removed")?;
                claim.object = cite("removed")?;
                claim.qualifiers[0].evidence = claim.predicate.clone();
                assert!(local(&claim, sentence, &lower).is_ok(), "{text}");
                claim.qualifiers.pop();
                assert!(local(&claim, sentence, &lower).is_err(), "{text}");
            }
        }
        Ok(())
    }

    #[test]
    fn shared_verb_conditions_follow_the_target_and_require_its_clause() -> Result<()> {
        for (text, wide, condition) in [
            (
                "The infusion is given for cough, and, if severe, for pain.",
                "is given for cough, and, if severe, for",
                "if severe",
            ),
            (
                "The infusion is given for cough but for pain only when severe.",
                "is given for cough but for",
                "only when severe",
            ),
        ] {
            let source = fixture(text)?;
            let unit = source.unit("u")?;
            let cite = |phrase: &str| {
                let start = text.find(phrase).unwrap();
                source.anchor(&unit, start..start + phrase.len())
            };
            let sentence = Slice {
                scan: 1,
                start: 0,
                end: text.chars().count() - 1,
            };
            let lower = &text.to_ascii_lowercase()[..text.len() - 1];
            for target in ["cough", "pain"] {
                for predicate in ["is given for", wide] {
                    for qualifier in [None, Some("severe"), Some(condition)] {
                        let claim = Claim {
                            relation: Relation::RelievesSymptom,
                            subject: cite("The infusion")?,
                            predicate: cite(predicate)?,
                            object: cite(target)?,
                            qualifiers: if let Some(phrase) = qualifier {
                                vec![Qualifier {
                                    target: Target::Relation,
                                    detail: Detail::Condition,
                                    evidence: cite(phrase)?,
                                }]
                            } else {
                                vec![]
                            },
                        };
                        let allowed = (target == "cough"
                            && predicate == "is given for"
                            && qualifier.is_none())
                            || (target == "pain"
                                && predicate == wide
                                && qualifier == Some(condition));
                        assert_eq!(
                            local(&claim, sentence, lower).is_ok(),
                            allowed,
                            "{text}: {target}, {predicate}, {qualifier:?}"
                        );
                        assert_eq!(
                            claim.check_source_review(&source).is_ok(),
                            allowed,
                            "{text}: {target}, {predicate}, {qualifier:?}"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn unclear_coordinated_conditions_stay_in_review() -> Result<()> {
        for tail in [
            "if frayed the threads should be removed",
            "if frayed,",
            "if wet when frayed, the threads should be removed",
        ] {
            for join in JOINS {
                let text = format!("The edges should be kept true{join}{tail}");
                let source = fixture(&text)?;
                let unit = source.unit("u")?;
                let cite = |phrase: &str| {
                    let start = text.find(phrase).unwrap();
                    source.anchor(&unit, start..start + phrase.len())
                };
                let claim = Claim {
                    relation: Relation::PreparationStep,
                    subject: cite("The edges")?,
                    predicate: cite("should be kept")?,
                    object: cite("true")?,
                    qualifiers: vec![],
                };
                let sentence = Slice {
                    scan: 1,
                    start: 0,
                    end: text.chars().count(),
                };
                assert!(
                    local(&claim, sentence, &text.to_ascii_lowercase()).is_err(),
                    "{text}"
                );
            }
        }
        Ok(())
    }
}

// Follow potential recipe material backwards through rows, enumerations and
// directions. Ordinary intervening prose ends the search, not a page turn.
fn continues(text: &str, role: &str, in_recipe: &mut bool, reviewed: bool) -> Result<bool> {
    for line in text.lines().rev() {
        if reviewed && role == "text" && intervening_prose(line.trim()) {
            return Ok(false);
        }
        if !continues_line(line.trim(), role, in_recipe)? {
            return Ok(false);
        }
    }
    Ok(true)
}

// A postposed restriction on an earlier sentence does not govern a
// subsequent recipe merely because the preceding paragraph is one line.
// Require a complete intervening sentence. Keep forward references,
// numbered steps, tables and open conditionals on the conservative path.
fn intervening_prose(line: &str) -> bool {
    let Some(body) = line.strip_suffix(['.', '!', '?']) else {
        return false;
    };
    let Some((earlier, last)) = body.rsplit_once(['.', '!', '?']) else {
        return false;
    };
    if earlier.ends_with(|c: char| c.is_ascii_digit())
        || !last.starts_with(char::is_whitespace)
        || !last.trim_start().starts_with(char::is_uppercase)
        || line.contains(['|', ':'])
    {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    let last = lower[earlier.len() + 1..].trim();
    if recipe_material(last, "text")
        || markers(last).next().is_some()
        || words(last).any(|w| matches!(w, "unless" | "except"))
    {
        return false;
    }
    let previous = &lower[..earlier.len()];
    let mut found = false;
    for pos in markers(previous) {
        let head = previous[..pos]
            .rsplit(['.', ';', '!', '?'])
            .next()
            .unwrap_or_default();
        if words(head).next().is_none() || recipe_material(head.trim(), "text") {
            return false;
        }
        found = true;
    }
    found
        && !words(&lower).any(|w| {
            forward_reference(w)
                || matches!(
                    w,
                    "unless" | "except" | "use" | "give" | "apply" | "take" | "administer"
                )
        })
}

#[test]
fn prior_prose_is_not_a_dose_restriction() -> Result<()> {
    let closed = "The result is grave if overlooked until late. Several cases occurred.";
    assert!(!continues(closed, "text", &mut true, true)?);
    assert!(continues(closed, "text", &mut true, false).is_err());
    for pending in [
        "If warm, use this. Measure carefully.",
        "Rest if ill. If warm, prepare this. Stir carefully.",
        "Prepare the following if warm. Measure carefully.",
        "Rest if ill. 1. Measure carefully.",
        "Rest if ill. | Powder | One part |",
        "Rest if ill. Use only if warm.",
    ] {
        assert!(
            continues(pending, "text", &mut true, true).is_err(),
            "{pending}"
        );
    }
    Ok(())
}

fn forward_reference(w: &str) -> bool {
    matches!(
        w,
        "following"
            | "follows"
            | "below"
            | "recipe"
            | "formula"
            | "mixture"
            | "directions"
            | "table"
            | "thus"
            | "prepare"
            | "make"
            | "mix"
            | "ingredients"
    )
}

fn recipe_material(line: &str, role: &str) -> bool {
    let first = words(line).next().unwrap_or_default();
    matches!(role, "continuation" | "table" | "list" | "list item")
        || line.contains('|')
        || line.contains(", -")
        || line.starts_with(['*', '-', '•'])
        || line.starts_with(|c: char| c.is_ascii_digit())
        || matches!(
            first,
            "first"
                | "second"
                | "third"
                | "mix"
                | "boil"
                | "add"
                | "stir"
                | "strain"
                | "dissolve"
                | "shake"
                | "ingredients"
                | "directions"
        )
}

fn continues_line(text: &str, role: &str, in_recipe: &mut bool) -> Result<bool> {
    let lower = text.to_ascii_lowercase();
    let line = lower.as_str();
    let structured = recipe_material(line, role);
    *in_recipe |= structured;
    if let Some(i) = markers(line)
        .next()
        .or_else(|| line.find("unless "))
        .or_else(|| line.find("except "))
    {
        let tail = &line[i..];
        // A complete "If ..., rest" or "Rest if ..." is independent unless
        // it points ahead. A prospective reference survives a full stop.
        let head = line[..i]
            .rsplit(['.', ';', '!', '?'])
            .next()
            .unwrap_or_default();
        let independent = words(head).next().is_some()
            || tail
                .split_once(',')
                .is_some_and(|(_, action)| words(action).next().is_some());
        ensure!(
            independent
                && !*in_recipe
                && !tail.contains(':')
                && !words(line).any(forward_reference),
            "possible inherited care condition requires scope review"
        );
        return Ok(false);
    }
    Ok(line.is_empty()
        || structured
        || line.ends_with(':')
        || !line.ends_with(['.', '!', '?', ';']))
}

// Emphasis around a typed botanical heading is not a recipe-list marker.
fn plant_prose<'a>(unit: &Unit, text: &'a str) -> Option<&'a str> {
    let [chapter, plate, plant] = unit.path.as_slice() else {
        return None;
    };
    if chapter != "Medicinal Plants"
        || !plate
            .strip_prefix("Plate ")
            .is_some_and(|n| n.parse::<usize>().is_ok())
    {
        return None;
    }
    text.trim_start()
        .strip_prefix('*')?
        .strip_prefix(plant.as_str())?
        .strip_prefix(".*—")
}

fn same_article(a: &Unit, b: &Unit) -> bool {
    a.path.iter().take(2).eq(b.path.iter().take(2))
}

// A postposed restriction can start on the next scan. Leave unclear
// attachment for review; a new "If ..., do ..." has its own action.
fn trailing(text: &str) -> Result<()> {
    let lower = text
        .trim_start_matches(|c: char| !c.is_alphabetic())
        .to_ascii_lowercase();
    let line = lower.split(['.', '!', '?', ';']).next().unwrap_or_default();
    if markers(line).next() == Some(0) || matches!(words(line).next(), Some("unless" | "except")) {
        ensure!(
            line.split_once(',')
                .is_some_and(|(_, action)| words(action).next().is_some()),
            "possible trailing care condition requires scope review"
        );
    }
    Ok(())
}

pub(super) fn check(
    claim: &Claim,
    source: &Source,
    unit: &Unit,
    view: &Prose,
    sentence: Slice,
    text: &str,
) -> Result<()> {
    local(claim, sentence, text)?;
    let index = view.first;
    let piece = unit.pieces[index].span;
    let first = unit.pieces[0].span;
    if let Some((byte, _)) = view.text.char_indices().nth(sentence.end - piece.start) {
        trailing(&view.text[byte..])?;
    } else if let Some(next) = unit.pieces.get(view.last + 1) {
        trailing(&source.quote(next.span)?)?;
    } else {
        let mut stmt = source.db.prepare_cached(
            "SELECT key FROM evidence WHERE kind='unit' AND
             (json_extract(record,'$.pieces[0].span.scan'), json_extract(record,'$.pieces[0].span.start')) > (?,?)
             ORDER BY json_extract(record,'$.pieces[0].span.scan'), json_extract(record,'$.pieces[0].span.start') LIMIT 1"
        )?;
        let mut rows = stmt.query([first.scan, first.start])?;
        if let Some(row) = rows.next()? {
            let next = source.unit(&row.get::<_, String>(0)?)?;
            if same_article(unit, &next) {
                trailing(&source.text(&next)?)?;
            }
        }
    }
    let mut in_recipe = recipe_material(text.trim(), &unit.role);
    if piece.start < sentence.start {
        let end = view
            .text
            .char_indices()
            .nth(sentence.start - piece.start)
            .context("missing sentence")?
            .0;
        let prefix = &view.text[..end];
        let prefix = if view.reviewed_text && index == 0 {
            plant_prose(unit, prefix).unwrap_or(prefix)
        } else {
            prefix
        };
        // A completed prose instruction can end its own condition. Do not
        // combine a heading or earlier sentence's list markers with it.
        // Keep enumerations and recipe introductions together.
        if view.reviewed_text
            && !in_recipe
            && let Some(body) = prefix.trim_end().strip_suffix(['.', '!', '?'])
            && let Some((prior, sentence)) = body.rsplit_once(['.', '!', '?'])
            && !prior.ends_with(|c: char| c.is_ascii_digit())
            && !prior.contains('|')
        {
            let lower = sentence.trim().to_ascii_lowercase();
            let earlier = prior.to_ascii_lowercase();
            if markers(&earlier).next().is_none()
                && !words(&earlier).any(|w| matches!(w, "except" | "unless"))
                && markers(&lower).next().is_some()
                && !continues_line(&lower, &unit.role, &mut in_recipe)?
            {
                return Ok(());
            }
        }
        if !continues(prefix, &unit.role, &mut in_recipe, view.reviewed_text)? {
            return Ok(());
        }
    }
    for previous in unit.pieces[..index].iter().rev() {
        let quoted = source.quote(previous.span)?;
        let prose = if view.reviewed_text && previous.span == first {
            plant_prose(unit, &quoted).unwrap_or(&quoted)
        } else {
            &quoted
        };
        if !continues(prose, &unit.role, &mut in_recipe, view.reviewed_text)? {
            return Ok(());
        }
    }
    // The plate is the reader's context, not the remedy. A printed plant
    // heading corroborated by the reviewed path starts a new subject. An
    // unmarked continuation under the same plate still needs its predecessor.
    if view.reviewed_text && plant_prose(unit, &source.quote(first)?).is_some() {
        return Ok(());
    }
    // Use the same contiguous two-level article boundary as the reader. Only
    // decode predecessors as far back as the potential introduction.
    let mut stmt = source.db.prepare_cached(
        "SELECT key FROM evidence WHERE kind='unit' AND
         (json_extract(record,'$.pieces[0].span.scan'), json_extract(record,'$.pieces[0].span.start')) < (?,?)
         ORDER BY json_extract(record,'$.pieces[0].span.scan') DESC, json_extract(record,'$.pieces[0].span.start') DESC"
    )?;
    for row in stmt.query_map([first.scan, first.start], |r| r.get::<_, String>(0))? {
        let previous = source.unit(&row?)?;
        if !same_article(unit, &previous) {
            break;
        }
        if !continues(
            &source.text(&previous)?,
            &previous.role,
            &mut in_recipe,
            view.reviewed_text,
        )? {
            break;
        }
    }
    Ok(())
}

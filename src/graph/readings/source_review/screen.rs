use super::*;
use crate::graph::shadow;
use std::io::Write;

// Count a character once even when a quoted event includes a separately
// cited qualifier. A gap is a location for the next reader, not a negative.
fn gaps(piece: &Evidence, spans: &[Evidence]) -> Vec<[usize; 2]> {
    let mut ranges: Vec<_> = spans
        .iter()
        .filter(|e| cites(piece, e))
        .map(|e| (e.span.start, e.span.end))
        .collect();
    ranges.sort_unstable();
    let mut next = piece.span.start;
    let mut out = vec![];
    for (start, end) in ranges {
        if start > next {
            out.push([next, start]);
        }
        next = next.max(end);
    }
    if next < piece.span.end {
        out.push([next, piece.span.end]);
    }
    out
}

pub(super) fn extract(source: &Source, ids: &[String]) -> Result<Value> {
    let units = source.units()?;
    let mut wanted: BTreeSet<_> = ids.iter().collect();
    ensure!(
        !wanted.is_empty() && wanted.len() == ids.len(),
        "empty or duplicate development IDs"
    );
    let mut articles = BTreeSet::new();
    for u in &units {
        if wanted.remove(&u.id) {
            articles.insert(crate::graph::context_path(u).context("missing article path")?);
        }
    }
    ensure!(wanted.is_empty(), "unknown development ID");
    let mut records = Entries::new();
    let mut rows = vec![];
    let mut scans = BTreeSet::new();
    let mut statuses = BTreeMap::<_, usize>::new();
    let mut relations = BTreeMap::<String, usize>::new();
    let mut total = 0usize;
    let mut untouched = 0usize;
    let mut lead_count = 0usize;
    for (i, u) in units.iter().enumerate() {
        if !crate::graph::context_path(u).is_some_and(|a| articles.contains(a)) {
            continue;
        }
        let w = Window::new(source, &units, i)?;
        let mut claims = causes::candidates(&w)?;
        for c in temporal::extract(&w)? {
            claims.insert(c.validate(source)?, c);
        }
        let whole = shadow::audit_candidate(source, u)?;
        let (status, rule) = match whole {
            Some((rule, Some(c))) => {
                claims.insert(c.validate(source)?, c);
                ("proposed_whole", Some(rule))
            }
            Some((rule, None)) if claims.is_empty() => ("no_relevant_assertion", Some(rule)),
            _ if !u.scoped || !u.unresolved.is_empty() => ("unresolved_scope", None),
            _ if claims.is_empty() => ("unmatched", None),
            _ => ("partial", None),
        };
        *statuses.entry(status).or_default() += 1;
        let mut spans = vec![];
        for (id, c) in &claims {
            if !records.contains_key(id) {
                let record = serde_json::to_value(c)?;
                *relations
                    .entry(
                        record["relation"]
                            .as_str()
                            .context("missing relation")?
                            .to_owned(),
                    )
                    .or_default() += 1;
                records.insert(id.clone(), record);
            }
            crate::graph::cards::collect(&records[id], &mut spans)?;
        }
        let mut pieces = vec![];
        for piece in source.evidence(&u.id)? {
            let rest = gaps(&piece, &spans);
            total += piece.span.end - piece.span.start;
            untouched += rest.iter().map(|r| r[1] - r[0]).sum::<usize>();
            scans.insert(piece.span.scan);
            pieces.push(json!({"span":piece.span,"uncited":rest}));
        }
        let mut row = json!({"unit":u.id,"path":u.path,"status":status,"rule":rule,"claims":claims.keys().collect::<Vec<_>>(),"pieces":pieces});
        let leads = signs::candidates(&w)?;
        if !leads.is_empty() {
            lead_count += leads.len();
            row["symptom_leads"] = json!(leads);
        }
        rows.push(row);
    }
    Ok(
        json!({"schema":"development_only:2","registry":registry::pin(),"edition":source.revision,"rules":METHOD,
        "summary":{"articles":articles.len(),"units":rows.len(),"scans":scans.len(),"source_scalars":total,"uncited_scalars":untouched,"symptom_leads":lead_count,"claims":records.len(),"relations":relations,"dispositions":statuses,"inference_calls":0},"records":records,"decisions":rows}),
    )
}

pub(crate) fn screen(db: &Path, selection: &Path, output: &Path) -> Result<()> {
    let ids: Vec<String> = serde_json::from_slice(&fs::read(selection)?)?;
    let result = extract(&Source::open(db)?, &ids)?;
    let bytes = serde_json::to_vec(&result)?;
    let mut file = tempfile::NamedTempFile::new_in(output.parent().unwrap_or(Path::new(".")))?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(output)?;
    crate::emit(&json!({"summary":result["summary"],"sha256":digest(&bytes)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_and_disjoint_anchors_do_not_inflate_coverage() -> Result<()> {
        let source = crate::graph::readings::tests::fixture()?;
        let u = source.unit("u")?;
        let mut spans = vec![];
        for r in [12..15, 3..6, 4..5, 5..9, 3..6] {
            spans.extend(source.anchor(&u, r)?);
        }
        assert_eq!(
            gaps(&source.evidence("u")?[0], &spans),
            vec![[0, 3], [9, 12], [15, 19]]
        );
        Ok(())
    }
}

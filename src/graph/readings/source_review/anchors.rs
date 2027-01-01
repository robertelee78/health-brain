//! Inspection only. A unique location does not establish a citation's role.
use super::*;

fn unique(text: &str, quote: &str) -> Option<usize> {
    let first = text.find(quote)?;
    // Count overlapping matches too: 'ana' in 'banana' is ambiguous.
    (text.rfind(quote) == Some(first)).then_some(first)
}

pub(super) fn candidates(w: &Window, plan: &Plan) -> Result<Vec<Value>> {
    let target = &w.parts["target"];
    let mut joined = None;
    let mut out = Vec::new();
    for (key, row) in plan.original.rejected_rows() {
        if !conforms(row, &w.schema()["properties"]["claims"]["items"]) {
            continue;
        }
        let mut inspect = |path: &str, citations: &Value| -> Result<()> {
            for (i, citation) in citations.as_array().into_iter().flatten().enumerate() {
                let Some(n) = citation["occurrence"].as_u64() else {
                    continue;
                };
                let Some(quote) = citation["quote"].as_str() else {
                    continue;
                };
                if citation["where"] != "target" || quote.trim().is_empty() || n == 0 {
                    continue;
                }
                let exact = target.text.contains(quote);
                if exact && n == 1 {
                    continue;
                }
                // Replace only the synthetic inter-piece separator. Its byte
                // length stays one so anchor() projects back to actual scans.
                let text = if plan.pieces.len() == 1 {
                    target.text.as_str()
                } else {
                    joined
                        .get_or_insert_with(|| {
                            plan.pieces
                                .iter()
                                .map(|e| e.quote.as_str())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .as_str()
                };
                let Some(start) = unique(text, quote) else {
                    continue;
                };
                let evidence = w.source.anchor(target.unit, start..start + quote.len())?;
                if !exact
                    && (evidence.len() < 2
                        || evidence
                            .iter()
                            .map(|e| e.quote.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                            != quote)
                {
                    continue;
                }
                out.push(json!({"obligation":key,"path":format!("{path}/{i}"),"requested":citation,"evidence":evidence}));
            }
            Ok(())
        };
        if let Some(edge) = row["edge"].as_object() {
            for (role, citations) in edge {
                if citations.is_array() {
                    inspect(&format!("/edge/{role}"), citations)?;
                }
            }
        }
        inspect("/predicate", &row["predicate"])?;
        for (i, q) in row["qualifiers"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            inspect(&format!("/qualifiers/{i}/evidence"), &q["evidence"])?;
        }
    }
    Ok(out)
}

#[test]
fn ambiguous_occurrences_have_no_preferred_anchor() {
    assert_eq!(unique("banana", "ana"), None);
    assert_eq!(unique("after, then after", "after"), None);
    assert_eq!(unique("É. after", "after"), Some(4));
}

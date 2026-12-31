//! Browsing never records a disposition. In particular, a cursor is not an
//! editorial proof, and raw deferred fields are never trusted as evidence.
use super::*;

struct Item {
    unit: usize,
    kind: &'static str,
    body: Value,
}

pub(super) fn show(
    batch: &[(Window, PathBuf, Comparison)],
    after: Option<&str>,
    context: bool,
) -> Result<Value> {
    let mut hash = Sha256::new();
    hash.update(b"source-queue:1");
    let mut buckets: [Vec<Item>; 4] = Default::default();
    for (unit, (w, _, c)) in batch.iter().enumerate() {
        serde_json::to_writer(&mut hash, &(&w.dependencies, c))?;
        let mut add = |kind: &'static str, body: Value| -> Result<()> {
            let mut spans = vec![];
            let rank = match kind {
                "coverage" => 3,
                "deferred" | "rejected_row" | "malformed" => 1,
                _ => {
                    cards::collect(&body, &mut spans)?;
                    if cards::priority(&body, &spans) { 0 } else { 2 }
                }
            };
            buckets[rank].push(Item { unit, kind, body });
            Ok(())
        };
        let mut readings = BTreeMap::new();
        for (i, audit) in c.readings.iter().enumerate() {
            let family = MODELS[i].2;
            let status = match &audit.outcome {
                Outcome::Missing => json!("missing"),
                Outcome::Malformed { error } => {
                    add("malformed", json!({"family":family,"error":error}))?;
                    json!("malformed")
                }
                Outcome::Partial(partial) => {
                    for (kind, row) in partial.review_rows() {
                        add(kind, json!({"family":family,"row":row}))?;
                    }
                    json!("partial")
                }
                Outcome::Completed { reason } => json!(reason),
            };
            readings.insert(family, status);
        }
        for (id, card) in &c.cards {
            add(
                "dispute",
                json!({"id":id,"alternatives":c.disputed.get(id),"reasons":card.reasons,
                "decision":card.decision,"proposal":card.proposal}),
            )?;
        }
        for (kind, entries) in [
            ("agreement", &c.verified),
            ("human_adjudicated", &c.human_adjudicated),
            ("corroborated_correction", &c.corroborated_corrections),
        ] {
            for (id, entry) in entries {
                add(kind, json!({"id":id,"entry":entry}))?;
            }
        }
        add(
            "coverage",
            json!({"readings":readings,"pieces":w.parts["target"].unit.pieces.len(),
            "check":"Read the full article for omitted claims, restrictions and unresolved references, even if readers agreed."}),
        )?;
    }
    let pin = format!("{:x}", hash.finalize());
    let total: usize = buckets.iter().map(Vec::len).sum();
    let offset = if let Some(cursor) = after {
        let (revision, n) = cursor.split_once(':').context("invalid review cursor")?;
        let n = n.parse::<usize>()?;
        ensure!(
            revision == pin && n > 0 && n <= total,
            "stale or invalid review cursor"
        );
        n
    } else {
        0
    };
    let mut out = json!({"status":"inspection_only","total":total,"has_more":offset+1<total});
    let Some(item) = buckets.into_iter().flatten().nth(offset) else {
        return Ok(out);
    };
    let (w, _, c) = &batch[item.unit];
    let mut spans = vec![];
    if !matches!(item.kind, "deferred" | "rejected_row" | "malformed") {
        cards::collect(&item.body, &mut spans)?;
        spans.sort_by_key(|e| (e.span.scan, e.span.start, e.span.end));
        spans.dedup();
    }
    out["cursor"] = json!(format!("{pin}:{}", offset + 1));
    out["unit"] = json!(c.unit);
    out["revision"] = json!(c.revision);
    out["article"] = json!(w.parts["target"].unit.path);
    out["unit_status"] = json!(c.status);
    out["inputs"] = json!(c.inputs);
    out["kind"] = json!(item.kind);
    out["item"] = item.body;
    out["highlights"] = json!(cards::highlights(w.source, &spans)?);
    out["instruction"] = json!(
        "Check what the authors asserted, not modern correctness. Use --context for governing text. No approval is recorded."
    );
    if context {
        out["context"] = json!(w.context());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::readings::{fixture, tests as examples};

    #[test]
    fn walk_partial_rows_and_coverage_without_promoting_them() -> Result<()> {
        let source = examples::fixture()?;
        let units = source.units()?;
        let ledger = tempfile::tempdir()?;
        let mut answer = examples::sign();
        answer["claims"].as_array_mut().unwrap().push(json!({}));
        answer["patterns"] = json!([{"indices":[0,1],"span":"not a citation"}]);
        assert!(fixture(&source, ledger.path(), 0, &answer, None).is_err());
        let deps = Dependencies::load(ledger.path(), &units)?;
        let w = Window::bound(&source, &units, 0, &deps)?;
        let dir = ledger.path().join(digest(b"u"));
        let c = Pair::new(&w, None)?.review(&w, &dir)?;
        let mut batch = [(w, dir, c)];
        let mut cursor = None;
        let mut kinds = BTreeMap::new();
        for _ in 0..7 {
            let page = show(&batch, cursor.as_deref(), false)?;
            assert_eq!(page["status"], "inspection_only");
            assert_eq!(page["unit_status"], "incomplete");
            assert!(page.get("context").is_none() && page.get("proof").is_none());
            let kind = page["kind"].as_str().unwrap();
            *kinds.entry(kind.to_owned()).or_insert(0) += 1;
            if kind == "proposal" {
                assert_eq!(page["highlights"][0]["highlight"], "X");
            } else {
                assert_eq!(page["highlights"], json!([]));
            }
            if kind == "coverage" {
                assert_eq!(page["has_more"], false);
                let expanded = show(&batch, cursor.as_deref(), true)?;
                assert!(
                    expanded["context"]
                        .to_string()
                        .contains("X is a symptom of Y")
                );
            }
            cursor = Some(page["cursor"].as_str().unwrap().to_owned());
        }
        assert_eq!(
            json!(kinds),
            json!({"proposal":2,"rejected_row":2,"deferred":2,"coverage":1})
        );
        assert!(
            show(&batch, cursor.as_deref(), false)?
                .get("item")
                .is_none()
        );
        batch[0].2.inputs[0] = None;
        assert!(show(&batch, cursor.as_deref(), false).is_err());
        assert!(batch[0].2.require(true).is_err());
        Ok(())
    }
}

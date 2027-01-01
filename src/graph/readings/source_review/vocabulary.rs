//! A missing-label flag is not itself evidence that a new relation is needed.
//! Resolve only context and existing labels here. Never adopt vocabulary.
use super::*;

pub(super) const FILE: &str = "source-vocabulary.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    binding: String,
    owner: String,
    approval: String,
    items: BTreeMap<String, Item>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    evidence: Vec<Evidence>,
    rationale: String,
    disposition: Disposition,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Disposition {
    Context,
    Existing(registry::Relation),
}

pub(super) fn load(
    w: &Window,
    dir: &Path,
    binding: &str,
    gaps: &BTreeMap<String, Vec<Evidence>>,
) -> Result<Option<Review>> {
    for evidence in gaps.values() {
        citations(w, evidence)?;
    }
    let path = dir.join(FILE);
    if !path.try_exists()? {
        return Ok(None);
    }
    let Unique(raw) = serde_json::from_slice(&fs::read(path)?)?;
    let review: Review = serde_json::from_value(raw)?;
    ensure!(
        !gaps.is_empty() && review.items.keys().eq(gaps.keys()),
        "missing or extra vocabulary decisions"
    );
    ensure!(
        review.binding == binding
            && review.owner == "robertelee78"
            && !review.approval.trim().is_empty(),
        "missing or stale owner approval"
    );
    for (key, item) in &review.items {
        ensure!(
            item.evidence == gaps[key] && !item.rationale.trim().is_empty(),
            "wrong vocabulary occurrence or missing rationale: {key}"
        );
    }
    Ok(Some(review))
}

impl Review {
    pub(super) fn check(&self, d: &Draft, records: &Entries) -> Result<()> {
        for (key, item) in &self.items {
            let decision = &d.decisions[key];
            ensure!(
                decision.evidence == item.evidence,
                "wrong evidence for resolved flag: {key}"
            );
            match (&item.disposition, &decision.disposition) {
                (Disposition::Context, Action::Rejected) => (),
                (Disposition::Existing(relation), Action::Include(ids)) => {
                    for id in ids {
                        let record = &records[id];
                        ensure!(
                            record["relation"] == json!(relation),
                            "wrong relation for resolved flag: {key}"
                        );
                        let mut spans = Vec::new();
                        crate::graph::cards::collect(record, &mut spans)?;
                        for e in &item.evidence {
                            // Roles may divide the phrase. Every source word must
                            // still be represented at this very occurrence.
                            ensure!(
                                e.quote
                                    .chars()
                                    .enumerate()
                                    .filter(|(_, ch)| ch.is_alphanumeric())
                                    .all(|(i, _)| {
                                        let at = e.span.start + i;
                                        spans.iter().any(|a| {
                                            a.unit == e.unit
                                                && a.span.scan == e.span.scan
                                                && a.span.start <= at
                                                && at < a.span.end
                                        })
                                    }),
                                "incomplete evidence for resolved flag: {key}"
                            );
                        }
                    }
                }
                _ => anyhow::bail!("unresolved vocabulary disposition: {key}"),
            }
        }
        Ok(())
    }
}

//! Only a freshly replayed revision, never an arbitrary graph file. A lookup
//! cannot silently lose a governing step in a neighboring unreviewed unit.
use super::*;
use crate::graph::{claims::Claim, identity::Ledger};

pub(super) fn mount(source: &Source, snapshot: Snapshot) -> Result<Ledger> {
    let Snapshot {
        evidence_revision,
        manifest,
    } = snapshot;
    let units = source.units()?;
    let mut articles = BTreeSet::new();
    for unit in &units {
        if manifest.reviews.contains_key(&unit.id) {
            articles.insert(unit.path.get(..2).context("missing article scope")?);
        }
    }
    for unit in &units {
        if unit
            .path
            .get(..2)
            .is_some_and(|path| articles.contains(path))
        {
            ensure!(
                manifest.reviews.contains_key(&unit.id),
                "missing governing article unit {}",
                unit.id
            );
        }
    }
    let mut notices = vec![];
    for proof in manifest.reviews.values() {
        let audit = &proof.audit;
        if audit["method"] == super::audit::METHOD || audit["method"] == readings::WITHHELD {
            continue;
        }
        ensure!(
            audit["method"] == readings::SOURCE_METHOD && audit["status"] == "complete",
            "lookup requires independent source verification, not model agreement"
        );
        for decision in audit["decisions"]
            .as_object()
            .context("missing source decisions")?
            .values()
        {
            if decision["disposition"] == "source_indeterminate" {
                notices.push(serde_json::from_value(json!({"evidence_revision":evidence_revision,"evidence":decision["evidence"],"reason":decision["rationale"],"reviewer":audit["check"]["reviewer"]}))?);
            }
        }
    }
    let mut claims = BTreeMap::new();
    let mut decisions = BTreeMap::new();
    let mut patterns = BTreeMap::new();
    for (id, record) in manifest.records {
        if id.starts_with("pattern:") {
            patterns.insert(id, record.value);
            continue;
        }
        ensure!(id.starts_with("claim:"), "unrecognized reviewed record");
        let unit = record
            .proofs
            .keys()
            .next()
            .context("missing record proof")?;
        let audit = &manifest.reviews[unit].audit;
        if audit["method"] == super::audit::METHOD {
            decisions.insert(
                id.clone(),
                (
                    audit["rule"].as_str().context("missing rule")?.to_owned(),
                    format!("Audited under {}", manifest.reviews[unit].bindings["plan"]),
                ),
            );
            claims.insert(id, serde_json::from_value::<Claim>(record.value)?);
            continue;
        }
        let check = &audit["check"];
        let reviewer = check["reviewer"]
            .as_str()
            .context("missing independent editor")?;
        let reason = check["findings"][&id]["entailment"]
            .as_str()
            .context("missing independent finding")?;
        decisions.insert(id.clone(), (reviewer.to_owned(), reason.to_owned()));
        claims.insert(id, serde_json::from_value::<Claim>(record.value)?);
    }
    Ok(Ledger {
        revision: evidence_revision,
        claims,
        decisions,
        notices,
        patterns,
    })
}

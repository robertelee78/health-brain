//! Count admitted records once, not once per reviewer or evidence span.
//! Failed attempts and abstentions are different from source dispositions.
use super::*;
use crate::graph::Evidence;

mod entries;

pub(in crate::graph) fn entry_keys(unit: &Unit, pieces: &[Evidence]) -> Result<Vec<String>> {
    Ok(entries::inventory(unit, pieces)?
        .iter()
        .map(entries::Entry::key)
        .collect())
}

// Gate the rebuild itself, not just --coverage. In particular a complete
// piece review or exclusion is not proof for every entry in a column.
pub(super) fn require_entries(source: &Source, units: &[Unit], manifest: &Manifest) -> Result<()> {
    let mut unresolved = Vec::new();
    for unit in units {
        if let Some(proof) = manifest.reviews.get(&unit.id) {
            for entry in entries::account(source, unit, &proof.audit, manifest)? {
                if entry.unresolved() {
                    unresolved.push(json!({"unit":unit.id,"key":entry.key(),"span":entry.span,
                        "passage":unit.pieces[entry.piece].passage}));
                }
            }
        }
    }
    if !unresolved.is_empty() {
        crate::emit(&json!({"source_revision":source.revision,"unresolved_entries":unresolved}))?;
        anyhow::bail!("unresolved index or glossary entries; no evidence revision issued");
    }
    Ok(())
}

#[derive(Default, Serialize)]
struct Counts {
    verified: usize,
    human_adjudicated: usize,
    model_verified: usize,
    rejected: usize,
    source_indeterminate: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    withheld_dispute: BTreeMap<String, usize>,
}
#[derive(Default, Serialize)]
struct Article<'a> {
    units: usize,
    pieces: usize,
    empty_pieces: usize,
    no_claim_units: usize,
    model_checked_units: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    entries: Option<entries::Summary<'a>>,
    relations: BTreeMap<&'a str, Counts>,
    attempts: BTreeMap<&'a str, usize>,
    residual_attempts: BTreeMap<&'a str, usize>,
    residual_pending_support: usize,
    abstentions: BTreeMap<&'a str, usize>,
}

fn candidate<'a>(audit: &'a Value, key: &str) -> Option<&'a str> {
    if key.starts_with("pattern:") {
        return Some("pattern");
    }
    if let Some(row) = key.strip_prefix("extraction:claims:") {
        return audit["extraction"]["reading"]["claims"][row.parse::<usize>().ok()?]["edge"]["relation"].as_str();
    }
    let original = &audit["original"];
    if let Some(r) = original["verified"][key]["relation"].as_str() {
        return Some(r);
    }
    if let Some(pair) = original["disputed"][key].as_array() {
        return pair.iter().find_map(|c| c["relation"].as_str());
    }
    let (family, index) = key.split_once(":proposal:")?;
    let index = index.parse::<u64>().ok()?;
    let reader = readings::MODELS.iter().position(|m| m.2 == family)?;
    original["readings"][reader]["retained"]
        .as_array()?
        .iter()
        .find(|row| row["index"] == index)?["claim"]["relation"]
        .as_str()
}

pub(super) fn report(source: &Source, snapshot: &Snapshot, edition: bool) -> Result<Value> {
    let manifest = &snapshot.manifest;
    let units = source.units()?;
    let mut articles = BTreeMap::<&[String], Article>::new();
    let mut seen = BTreeSet::new();
    let mut dependents = BTreeSet::new();
    for u in &units {
        let Some(proof) = manifest.reviews.get(&u.id) else {
            ensure!(!edition, "missing source unit {}", u.id);
            continue;
        };
        let article = articles.entry(&u.path[..u.path.len().min(2)]).or_default();
        article.units += 1;
        article.pieces += u.pieces.len();
        let audit = &proof.audit;
        for entry in entries::account(source, u, audit, manifest)? {
            article.entries.get_or_insert_default().add(u, entry);
        }
        if audit.get("withheld_dispute").is_some() {
            for (id, kind) in audit["withheld_dispute"]
                .as_object()
                .context("missing exclusion evidence")?
            {
                let label = candidate(audit, id).context("missing excluded relation")?;
                let counts = article.relations.entry(label).or_default();
                *counts
                    .withheld_dispute
                    .entry(kind.as_str().context("missing conflict reason")?.into())
                    .or_default() += 1;
            }
        }
        if audit["method"] == readings::WITHHELD {
            article.no_claim_units += 1;
            for reader in audit["original"]["readings"]
                .as_array()
                .context("missing original readings")?
            {
                *article.attempts.entry("completed").or_default() += 1;
                if let Some(reason) = reader["reason"].as_str().filter(|r| *r != "claims") {
                    *article.abstentions.entry(reason).or_default() += 1;
                }
            }
            continue;
        }
        if audit["method"] == super::audit::METHOD {
            let entries = audit["verified"]
                .as_object()
                .context("missing rule evidence")?;
            if entries
                .keys()
                .all(|id| manifest.withheld_dependents.contains(id))
            {
                article.no_claim_units += 1;
                if entries.is_empty() {
                    article.empty_pieces += u.pieces.len();
                }
            }
            for (id, claim) in entries {
                if manifest.withheld_dependents.contains(id) {
                    if dependents.insert(id) {
                        let label = claim["relation"]
                            .as_str()
                            .context("missing rule relation")?;
                        *article
                            .relations
                            .entry(label)
                            .or_default()
                            .withheld_dispute
                            .entry("dependency".into())
                            .or_default() += 1;
                    }
                } else if seen.insert(id) {
                    let label = claim["relation"]
                        .as_str()
                        .context("missing verified relation")?;
                    article.relations.entry(label).or_default().verified += 1;
                }
            }
            continue;
        }
        ensure!(
            audit["method"] == readings::SOURCE_METHOD && audit["status"] == "complete",
            "unreviewed unit {}",
            u.id
        );
        let original = &audit["original"];
        for reader in original["readings"]
            .as_array()
            .context("missing reader audit")?
        {
            let status = reader["status"].as_str().context("missing reader status")?;
            if status != "missing" {
                *article.attempts.entry(status).or_default() += 1;
            }
            if let Some(reason) = reader["reason"].as_str().filter(|r| *r != "claims") {
                *article.abstentions.entry(reason).or_default() += 1;
            }
        }
        if let Some(extraction) = audit.get("extraction") {
            let inspection = &extraction["inspection"];
            let status = inspection["status"]
                .as_str()
                .context("missing residual inspection")?;
            *article.residual_attempts.entry(status).or_default() += 1;
            article.residual_pending_support += inspection["pending_support"]
                .as_object()
                .map_or(0, |rows| rows.len());
            let reading = &extraction["reading"];
            if status == "anchored" && reading["none"] == true {
                let reason = reading["reason"]
                    .as_str()
                    .context("missing abstention reason")?;
                *article.abstentions.entry(reason).or_default() += 1;
            }
        }
        let model = audit.get("model_verification").is_some();
        article.model_checked_units += usize::from(model);
        let entries = audit[if model {
            "model_verified"
        } else {
            "human_adjudicated"
        }]
        .as_object()
        .context("missing source findings")?;
        if !entries
            .keys()
            .any(|k| k.starts_with("claim:") && !manifest.withheld_dependents.contains(k))
        {
            article.no_claim_units += 1;
        }
        for (id, claim) in entries {
            if manifest.withheld_dependents.contains(id) {
                if dependents.insert(id) {
                    let label = claim["relation"].as_str().unwrap_or("pattern");
                    *article
                        .relations
                        .entry(label)
                        .or_default()
                        .withheld_dispute
                        .entry("dependency".into())
                        .or_default() += 1;
                }
                continue;
            }
            if !seen.insert(id) {
                continue;
            }
            ensure!(
                manifest
                    .records
                    .get(id)
                    .is_some_and(|r| r.value == *claim && r.proofs.contains_key(&u.id)),
                "unbound source record"
            );
            let label = claim["relation"].as_str().unwrap_or("pattern");
            let counts = article.relations.entry(label).or_default();
            if model {
                counts.model_verified += 1
            } else {
                counts.human_adjudicated += 1
            }
        }
        for (key, item) in audit["decisions"]
            .as_object()
            .context("missing dispositions")?
        {
            if key.starts_with("entry:") {
                continue;
            }
            match item["disposition"].as_str() {
                Some("no_relevant_assertion") => article.empty_pieces += 1,
                Some(kind @ ("rejected" | "source_indeterminate")) => {
                    let label = candidate(audit, key).unwrap_or("unclassified");
                    let counts = article.relations.entry(label).or_default();
                    if kind == "rejected" {
                        counts.rejected += 1;
                    } else {
                        counts.source_indeterminate += 1;
                    }
                }
                _ => (),
            }
        }
    }
    ensure!(
        seen.len() == manifest.records.len()
            && dependents.len() == manifest.withheld_dependents.len(),
        "unreconciled graph records"
    );
    let rows: Vec<_> = articles
        .into_iter()
        .map(|(path, summary)| json!({"path":path,"summary":summary}))
        .collect();
    Ok(
        json!({"scope":if edition {"edition"}else{"selected_units"},"source_revision":source.revision,
        "evidence_revision":snapshot.evidence_revision,"source_units":units.len(),"reviewed_units":manifest.reviews.len(),
        "records":seen.len(),"articles":rows}),
    )
}

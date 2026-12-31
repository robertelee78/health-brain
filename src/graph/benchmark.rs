//! Offline scoring only. The blind reader never opens the reference or question routes.
use super::{Source, query, readings::digest, registry, score, unique::Unique};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

mod retrieval;
pub(crate) mod vocabulary;

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(long)]
    db: PathBuf,
    /// Private directory containing the frozen trial, routes and independent rulings
    #[arg(long)]
    trial: PathBuf,
    /// Indexed, source-checked reference snapshot
    #[arg(long)]
    reference: PathBuf,
}

fn pinned(path: &Path, pin: &str) -> Result<Value> {
    let bytes = std::fs::read(path)?;
    ensure!(
        digest(&bytes) == pin,
        "changed experiment input: {}",
        path.display()
    );
    Ok(serde_json::from_slice(&bytes)?)
}

fn list(value: &Value) -> Result<&[Value]> {
    value.as_array().map(Vec::as_slice).context("missing list")
}
fn string(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("missing text")
}
fn index(value: &Value) -> Result<usize> {
    usize::try_from(value.as_u64().context("missing ordinal")?)?
        .checked_sub(1)
        .context("zero ordinal")
}

// Never trim, guess an occurrence, or search a different piece on failure.
fn anchors(pieces: &[Value], request: &Value) -> Result<Vec<Value>> {
    let spans = list(request)?;
    ensure!(!spans.is_empty(), "missing citation");
    spans.iter().map(|a| {
        let piece = pieces.get(index(&a["piece"])?).context("unbound piece")?;
        let quote = string(&a["quote"])?;
        let text = string(&piece["quote"])?;
        let (byte, _) = text.match_indices(quote).nth(index(&a["occurrence"])?).context("unbound occurrence")?;
        let start = piece["span"]["start"].as_u64().context("missing offset")? as usize + text[..byte].chars().count();
        Ok(json!({"unit":piece["unit"],"piece":a["piece"],"scan":piece["span"]["scan"],"start":start,"end":start+quote.chars().count(),"quote":quote}))
    }).collect()
}

fn normalize(revision: &str, pieces: &[Value], raw: &Value) -> Result<Value> {
    let def = registry::Relation::deserialize(&raw["relation"])?.definition();
    let mut qualifiers = Vec::new();
    for q in list(&raw["qualifiers"])? {
        qualifiers.push(json!({"kind":q["kind"],"target":q["target"],"evidence":anchors(pieces,&q["evidence"])?}));
    }
    let subject = anchors(pieces, &raw["subject"])?;
    let object = anchors(pieces, &raw["object"])?;
    ensure!(subject != object, "same endpoints");
    let mut body = json!({"revision":revision,"relation":raw["relation"],"roles":{(def.from):subject,(def.to):object},"predicate":anchors(pieces,&raw["predicate"])?,"qualifiers":qualifiers});
    body["id"] = json!(digest(&serde_json::to_vec(&body)?));
    Ok(body)
}

fn first(receipt: &Value) -> Result<&Value> {
    // A successful second yield cannot replace a rejected first submission.
    let calls = list(&receipt["calls"])?;
    let call = calls.first().context("missing response")?;
    ensure!(
        calls.len() == 1
            && receipt["rc"] == 0
            && call["name"] == "yield"
            && receipt["accepted"] == json!([call["id"]])
            && receipt["models"] == json!([["zai", "glm-5.4"]]),
        "invalid initial response"
    );
    Ok(&call["arguments"]["data"])
}

#[derive(Default)]
struct Split {
    reference: Vec<Value>,
    proposals: Vec<Value>,
    units: BTreeMap<String, String>,
    failures: Vec<Value>,
    dispositions: Vec<Value>,
    gaps: usize,
}

fn extract(trial: &Value) -> Result<BTreeMap<String, Split>> {
    let rust = &trial["rust"];
    ensure!(
        rust["registry"] == registry::pin()
            && rust["inventory_sha256"] == trial["plan"]["inventory"],
        "stale registry or selection"
    );
    let revision = string(&rust["source_revision"])?;
    let mut rows = list(&rust["decisions"])?.iter();
    let mut splits = BTreeMap::<String, Split>::new();
    for (i, section) in list(&trial["inventory"]["sections"])?.iter().enumerate() {
        let split = splits
            .entry(string(&section["split"])?.to_owned())
            .or_default();
        let mut pieces = Vec::new();
        let units = list(&section["units"])?;
        for u in units {
            let row = rows.next().context("missing Rust decision")?;
            ensure!(
                row["unit"]["id"] == u["id"] && row["split"] == section["split"],
                "wrong Rust unit"
            );
            // This replay is specifically for the all-escalated frozen trial.
            ensure!(
                row["disposition"] == "escalated",
                "non-escalated decision needs separate audit"
            );
            pieces.extend_from_slice(list(&row["coverage"])?);
        }
        let receipt = &trial["readings"][i]["receipt"];
        match first(receipt) {
            Err(e) => split
                .failures
                .push(json!({"section":i,"reason":e.to_string(),"missing_units":units.len()})),
            Ok(data) => {
                let mut seen = BTreeSet::new();
                for d in list(&data["dispositions"])? {
                    let n = index(&d["unit"])?;
                    ensure!(
                        n < units.len() && seen.insert(n),
                        "invalid unit disposition"
                    );
                    split.dispositions.push(
                        json!({"unit":units[n]["id"],"status":d["status"],"reason":d["reason"]}),
                    );
                }
                ensure!(seen.len() == units.len(), "missing dispositions");
                split.gaps += list(&data["gaps"])?.len();
                for (j, c) in list(&data["claims"])?.iter().enumerate() {
                    match normalize(revision,&pieces,c) {
                        Ok(record)=>split.proposals.push(record),
                        Err(e)=>split.failures.push(json!({"section":i,"claim":j,"relation":c["relation"],"reason":e.to_string()})),
                    }
                }
            }
        }
    }
    ensure!(rows.next().is_none(), "unexpected decisions");
    Ok(splits)
}

// An empty answer to a question is not an empty source unit. Include inherited
// qualifier evidence and continuations, not just the first predicate piece.
fn audit_empty(part: &Split) -> Result<Value> {
    let mut cited = BTreeMap::<String, BTreeSet<String>>::new();
    for row in &part.reference {
        let (id, claim) = score::Assertion::parse(Unique(row.clone()))?;
        for anchor in claim.anchors() {
            cited
                .entry(anchor.unit.clone())
                .or_default()
                .insert(id.clone());
        }
    }
    let mut wrong = Vec::new();
    let mut correct = Vec::new();
    let mut spurious = Vec::new();
    for decision in &part.dispositions {
        let unit = string(&decision["unit"])?;
        let empty = match string(&decision["status"])? {
            "claims" => false,
            "no_relevant_assertion"
            | "insufficient_evidence"
            | "ambiguous_meaning"
            | "missing_label" => true,
            _ => anyhow::bail!("unknown disposition"),
        };
        match (empty, cited.get(unit)) {
            (true, Some(ids)) => wrong.push(json!({"unit":unit,"missed_ids":ids})),
            (true, None) => correct.push(unit),
            (false, None) => spurious.push(unit),
            (false, Some(_)) => {}
        }
    }
    Ok(
        json!({"wrong_empty_decisions":wrong,"correct_empty_decisions":correct,
        "claims_on_empty_units":spurious}),
    )
}

fn unique(rows: &[Value]) -> Vec<Unique> {
    rows.iter().cloned().map(Unique).collect()
}

pub(crate) fn run(args: Args) -> Result<Value> {
    let trial = pinned(
        &args.trial.join("trial.json"),
        "d600014836ae93e14737a39f1a8c4582a64bcb74faac8e1db8ebd48b77375097",
    )?;
    let mut splits = extract(&trial)?;
    let indexed = pinned(
        &args.reference,
        "9611563ea568733470046e9dfd3348accead207bd0a0852535f7632e2fae436d",
    )?;
    let routes = pinned(
        &args.trial.join("routes.json"),
        "076c27d4cd9ba0649cee62b6238e458f965cc6e82d92c52619bb9147d56ff947",
    )?;
    let rulings = pinned(
        &args.trial.join("equivalences.json"),
        "02153c79a7f2912cc071b8c4cf7b2449d9c0bb124ccac72f26519489a8d7a4ea",
    )?;
    let reference = &indexed["reference"];
    for (key, split) in reference["archive"]["plan.json"]["split"]
        .as_object()
        .context("missing split")?
    {
        let part = splits.get_mut(string(split)?).context("absent split")?;
        let unit = string(&reference["archive"]["source.json"][key][0]["unit"])?;
        part.units.insert(key.clone(), unit.into());
        part.reference
            .extend_from_slice(list(&reference["final"]["claims"][key])?);
    }
    let mut report = json!({"stage":"first_pass_only","eligible_rules":[],"reviewed_graph":null,
        "rust_seconds":trial["rust_receipt"]["elapsed"],"rust_cost_usd":0,"rust_escalations":{},"independent_boundary_decisions":list(&rulings)?.len()});
    let mut reasons = BTreeMap::new();
    for row in list(&trial["rust"]["decisions"])? {
        *reasons.entry(string(&row["detail"])?).or_insert(0usize) += 1;
    }
    report["rust_escalations"] = json!(reasons);
    let mut costs = Vec::new();
    for reading in list(&trial["readings"])? {
        let receipt = &reading["receipt"];
        let usage = list(&receipt["usage"])?;
        let usd = usage
            .iter()
            .map(|u| u["cost"]["total"].as_f64().context("missing reported cost"))
            .sum::<Result<f64>>()?;
        costs.push(json!({"seconds":receipt["seconds"],"provider_turns":usage.len(),"excluded_turns":usage.len().saturating_sub(1),"reported_usd":usd}));
    }
    report["readings"] = json!(costs);
    for (name, part) in splits {
        let reviews = list(&rulings)?
            .iter()
            .filter(|r| part.reference.iter().any(|c| c["id"] == r["reference_id"]))
            .map(score::Approval::deserialize)
            .collect::<Result<Vec<_>, _>>()?;
        let rust = score::score(unique(&part.reference), vec![], &[])?;
        let reader = score::score(unique(&part.reference), unique(&part.proposals), &reviews)?;
        let mut outcome = json!({"shared_omissions":reader["missing_ids"],"invalid":part.failures,"dispositions":part.dispositions,"reader_gaps":part.gaps});
        outcome["empty_audit"] = audit_empty(&part)?;
        for (method, records, metrics) in [
            ("rust", Vec::new(), rust),
            ("escalated", unique(&part.proposals), reader),
        ] {
            let snapshot = query::Snapshot::bind(Source::open(&args.db)?, records)?;
            let questions =
                retrieval::exercise(&snapshot, &part.units, &routes, reference, &metrics)?;
            outcome[method] = json!({"metrics":metrics,"questions":questions});
        }
        report[&name] = outcome;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_first_response_cannot_be_repaired_in_place() {
        let r = json!({"rc":0,"calls":[{"name":"yield","id":"bad"},{"name":"yield","id":"ok"}],"accepted":["ok"],"models":[["zai","glm-5.4"]]});
        assert!(first(&r).is_err());
        assert!(first(&json!({"calls":[]})).is_err());
    }
    #[test]
    fn missing_disposition_is_not_an_empty_decision() {
        let trial = json!({
            "plan":{"inventory":"i"},
            "inventory":{"sections":[{"split":"held_out","units":[{"id":"u"}]}]},
            "rust":{"registry":registry::pin(),"inventory_sha256":"i","source_revision":"r",
                "decisions":[{"unit":{"id":"u"},"split":"held_out","coverage":[],"disposition":"escalated"}]},
            "readings":[{"receipt":{"rc":0,"models":[["zai","glm-5.4"]],"accepted":["a"],
                "calls":[{"name":"yield","id":"a","arguments":{"data":{"dispositions":[],"claims":[],"gaps":[]}}}]}}]
        });
        let error = extract(&trial).err().expect("missing decision");
        assert_eq!(error.to_string(), "missing dispositions");
    }

    #[test]
    fn audit_separates_empty_units_from_missed_governing_evidence() -> Result<()> {
        let span = |unit: &str, start: usize| json!([{"unit":unit,"piece":1,"scan":1,"start":start,"end":start+1,"quote":"X"}]);
        let mut record = json!({"revision":"r","relation":"sign",
            "roles":{"from_condition":span("u",0),"to_sign":span("u",2)},
            "predicate":span("u",1),
            "qualifiers":[{"kind":"condition","target":"relation","evidence":span("prior",3)}]});
        let id = digest(&serde_json::to_vec(&record)?);
        record["id"] = json!(id);
        let part = Split {
            reference: vec![record],
            dispositions: vec![
                json!({"unit":"prior","status":"no_relevant_assertion"}),
                json!({"unit":"heading","status":"no_relevant_assertion"}),
                json!({"unit":"empty","status":"claims"}),
                json!({"unit":"u","status":"claims"}),
            ],
            ..Split::default()
        };
        let report = audit_empty(&part)?;
        assert_eq!(
            report["wrong_empty_decisions"],
            json!([{"unit":"prior","missed_ids":[id]}])
        );
        assert_eq!(report["correct_empty_decisions"], json!(["heading"]));
        assert_eq!(report["claims_on_empty_units"], json!(["empty"]));
        Ok(())
    }

    #[test]
    fn ordinal_is_piece_local_and_offsets_count_scalars() -> Result<()> {
        let p = [json!({"unit":"u","span":{"start":30,"scan":4},"quote":"æ pain, pain"})];
        let mut a = json!([{"piece":1,"quote":"pain","occurrence":2}]);
        assert_eq!(anchors(&p, &a)?[0]["start"], 38);
        a[0]["occurrence"] = json!(3);
        assert!(anchors(&p, &a).is_err());
        Ok(())
    }
}

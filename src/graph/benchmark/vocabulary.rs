//! No input here installs a relation. A changed label requires a separately
//! compiled contract, an owner decision, a fresh trial and rebuilt dependents.
use super::*;
use crate::{anchors::Slice, graph::Evidence};

const REVIEW: &str = "2d16a1c68349cc8a6b73566ebb861bf79c71638bf92fba975a4c27b2ab2f9e99";
const BASELINE: &str = "486f90d432a00e165bd0764081fe6e7b1fb54ce4f9343ac5195d8e5f067275d8";

fn hash(value: &Value) -> Result<String> {
    Ok(digest(&serde_json::to_vec(value)?))
}

// Only called on a pinned, independently reviewed packet, never a reader's
// proposed definition. A rejection closes the proposal, not the source unit.
fn disposition(
    item: &Value,
    contexts: &BTreeSet<String>,
    previous: &Value,
    compiled: &Value,
) -> Result<()> {
    match string(&item["disposition"])? {
        "existing" => {
            string(&item["existing_id"])?;
        }
        "structure" | "context" | "rejected" => {
            ensure!(item["existing_id"].is_null(), "invented edge")
        }
        "adopt" => {
            let revision = &item["revision"];
            let decision = &revision["decision"];
            let evaluation = &revision["evaluation"];
            let definition = &item["definition"];
            ensure!(
                contexts.len() >= 2
                    || list(&item["blocked_questions"])?.iter().any(|q| q["reason"]
                        == "missing_label"
                        && string(&q["question_id"]).is_ok()),
                "insufficient independent need"
            );
            ensure!(
                decision["owner"] == "robertelee78"
                    && decision["approved"] == true
                    && decision["definition"] == hash(definition)?
                    && decision["baseline"] == BASELINE,
                "missing owner approval"
            );
            ensure!(
                compiled["version"]
                    .as_u64()
                    .context("unversioned registry")?
                    > previous["version"]
                        .as_u64()
                        .context("unversioned baseline")?
                    && list(&compiled["definitions"])?.contains(definition)
                    && !list(&previous["definitions"])?
                        .iter()
                        .any(|old| old["relation"] == definition["relation"]),
                "definition not independently compiled as new revision"
            );
            let pin = hash(compiled)?;
            let fresh = list(&evaluation["contexts"])?;
            let exposed = list(&previous["exposed"])?;
            ensure!(
                evaluation["registry"] == pin
                    && evaluation["passed"] == true
                    && evaluation["approved_run"] == true
                    && !fresh.is_empty()
                    && fresh.iter().all(|c| string(c).is_ok()
                        && !exposed.contains(c)
                        && !contexts.contains(c.as_str().unwrap_or_default())),
                "fresh authorized evaluation required"
            );
            let affected = list(&revision["affected"])?;
            let rebuilt = revision["rebuilt"]
                .as_object()
                .context("missing dependent ledger")?;
            ensure!(
                !affected.is_empty()
                    && affected.len() == rebuilt.len()
                    && affected.iter().all(|k| k
                        .as_str()
                        .and_then(|s| rebuilt.get(s))
                        .is_some_and(|v| v == &pin)),
                "stale dependent evidence"
            );
        }
        _ => anyhow::bail!("unresolved vocabulary gap"),
    }
    Ok(())
}

fn reconcile(
    db: &Source,
    ledger: &Value,
    trial: &Value,
    reference: &Value,
    mut previous: Value,
) -> Result<Value> {
    let mut expected = BTreeMap::new();
    for (key, items) in reference["final"]["gaps"]
        .as_object()
        .context("missing gaps")?
    {
        for (n, gap) in list(items)?.iter().enumerate() {
            expected.insert(("reference", key.as_str(), n), gap);
        }
    }
    let source = &reference["archive"]["source.json"];
    let mut invalid = 0;
    for (i, reading) in list(&trial["readings"])?.iter().enumerate() {
        let Ok(data) = first(&reading["receipt"]) else {
            invalid += 1;
            continue;
        };
        let unit = &trial["inventory"]["sections"][i]["units"][0]["id"];
        let key = source
            .as_object()
            .context("no source sections")?
            .iter()
            .find(|(_, pieces)| pieces[0]["unit"] == *unit)
            .context("wrong context")?
            .0;
        for (n, gap) in list(&data["gaps"])?.iter().enumerate() {
            expected.insert(("reader", key.as_str(), n), gap);
        }
    }
    let items = list(&ledger["items"])?;
    let mut topics = BTreeMap::<&str, BTreeSet<String>>::new();
    let mut counts = BTreeMap::<&str, usize>::new();
    for item in items {
        for key in ["meaning", "placement", "counterexample", "reason"] {
            string(&item[key])?;
        }
        registry::Relation::deserialize(&item["nearest"])?;
        let section = string(&item["section"])?;
        let key = (
            string(&item["source"])?,
            section,
            item["ordinal"].as_u64().context("missing gap ordinal")? as usize,
        );
        let gap = expected.remove(&key).context("unknown or repeated gap")?;
        ensure!(hash(gap)? == item["gap_digest"], "gap changed");
        let citations = list(&item["anchors"])?;
        ensure!(!citations.is_empty(), "uncited need");
        for a in citations {
            let p = &source[section][index(&a["piece"])?];
            let span = Slice {
                scan: a["scan"].as_u64().context("no scan")? as usize,
                start: a["start"].as_u64().context("no start")? as usize,
                end: a["end"].as_u64().context("no end")? as usize,
            };
            ensure!(
                p["unit"] == a["unit"]
                    && p["scan"] == a["scan"]
                    && p["start"].as_u64() <= a["start"].as_u64()
                    && p["end"].as_u64() >= a["end"].as_u64(),
                "wrong article"
            );
            db.verify(&[Evidence {
                revision: db.revision.clone(),
                unit: string(&a["unit"])?.into(),
                span,
                quote: string(&a["quote"])?.into(),
            }])?;
        }
        if key.0 == "reference" {
            ensure!(
                gap["citations"] == item["anchors"],
                "changed source citations"
            );
        } else {
            let pieces=list(&source[section])?.iter().map(|p|json!({"unit":p["unit"],"quote":p["quote"],"span":{"scan":p["scan"],"start":p["start"]}})).collect::<Vec<_>>();
            ensure!(
                anchors(&pieces, &gap["evidence"])? == citations,
                "changed reader citations"
            );
        }
        if item["disposition"] == "existing" {
            ensure!(
                list(&reference["final"]["claims"][section])?
                    .iter()
                    .any(|c| c["id"] == item["existing_id"]),
                "wrong alternative"
            );
        }
        topics
            .entry(string(&item["topic"])?)
            .or_default()
            .insert(section.to_owned());
        *counts.entry(string(&item["disposition"])?).or_default() += 1;
    }
    ensure!(expected.is_empty(), "unresolved vocabulary gaps");
    let contract = registry::contract();
    previous["exposed"] = json!(
        source
            .as_object()
            .context("missing sections")?
            .keys()
            .collect::<Vec<_>>()
    );
    for item in items {
        disposition(item, &topics[string(&item["topic"])?], &previous, &contract)?;
    }
    if !counts.contains_key("adopt") {
        ensure!(
            hash(&contract)? == ledger["registry"],
            "registry changed without adoption"
        );
    }
    Ok(
        json!({"baseline":BASELINE,"registry":registry::pin(),"review":REVIEW,"decisions":counts,
        "independent_recurring_topics":topics.values().filter(|v|v.len()>1).count(),"invalid_readings_excluded":invalid,
        "unit_review_required":true,"publication_authorized":false}),
    )
}

pub(crate) fn run(args: Args) -> Result<Value> {
    let ledger = pinned(&args.trial.join("vocabulary/review.json"), REVIEW)?;
    ensure!(ledger["baseline"] == BASELINE, "wrong closed baseline");
    let previous = pinned(
        &args.trial.join("vocabulary/closed-registry.json"),
        string(&ledger["registry"])?,
    )?;
    pinned(&args.trial.join("first-pass-report.json"), BASELINE)?;
    pinned(
        &args.trial.join("first-pass-audit.json"),
        string(&ledger["audit"])?,
    )?;
    let trial = pinned(&args.trial.join("trial.json"), string(&ledger["trial"])?)?;
    let reference = pinned(&args.reference, string(&ledger["reference"])?)?;
    ensure!(
        trial["plan"]["registry"] == ledger["registry"],
        "stale registry"
    );
    reconcile(
        &Source::open(&args.db)?,
        &ledger,
        &trial,
        &reference["reference"],
        previous,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_label_waits_for_a_fresh_version_and_every_dependent() -> Result<()> {
        let old = json!({"version":1,"definitions":[],"exposed":["old"]});
        let before = hash(&old)?;
        let definition = json!({"relation":"synthetic_test"});
        let next = json!({"version":2,"definitions":[definition]});
        let pin = hash(&next)?;
        let contexts = BTreeSet::from(["first".into(), "second".into()]);
        let mut item = json!({"disposition":"pending"});
        assert!(disposition(&item, &contexts, &old, &next).is_err());
        item["disposition"] = json!("rejected");
        disposition(&item, &contexts, &old, &old)?;
        item = json!({"disposition":"adopt","definition":definition,"blocked_questions":[],"revision":{
            "decision":{"owner":"robertelee78","approved":true,"definition":hash(&definition)?,"baseline":BASELINE},
            "evaluation":{"registry":pin,"approved_run":true,"contexts":["new"],"passed":true},
            "affected":["reader","index"],"rebuilt":{"reader":pin,"index":pin}}});
        assert!(disposition(&item, &contexts, &old, &old).is_err());
        assert!(disposition(&item, &BTreeSet::from(["first".into()]), &old, &next).is_err());
        for (path, bad) in [
            ("/revision/decision/approved", json!(false)),
            ("/revision/evaluation/contexts", json!(["old"])),
            ("/revision/evaluation/passed", json!(false)),
            ("/revision/rebuilt/index", json!(before)),
        ] {
            let mut stale = item.clone();
            *stale.pointer_mut(path).unwrap() = bad;
            assert!(disposition(&stale, &contexts, &old, &next).is_err());
        }
        disposition(&item, &contexts, &old, &next)?;
        assert_eq!(hash(&old)?, before);
        Ok(())
    }
}

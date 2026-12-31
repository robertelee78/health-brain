use super::*;

// Route by the question family, never by a gold assertion, role span or ID.
fn filters(route: &str) -> Result<Vec<(Option<String>, Option<String>)>> {
    let relations = match route {
        "explanation" | "distinguish" => {
            "sign finding examines interpretation attributed_cause resembles favors weighs_against risk_factor stage progression caution"
        }
        "preparation" => {
            "ingredient formulation formulation_variant preparation_step administration procedure change_when stop_when prevents_complication caution"
        }
        "restriction" => {
            "contraindication caution stop_when change_when avoid_combination after_failure procedure outcome adverse_effect"
        }
        "care" => {
            "general_care procedure administration treats_condition relieves_symptom caution contraindication adverse_effect rest diet nursing hygiene supports_recovery environmental_change"
        }
        "outcome" => {
            "reported_result expected_benefit outcome adverse_effect treats_condition relieves_symptom warning_sign caution contraindication"
        }
        "percentage" => {
            return Ok(["per cent", "percent", "%"]
                .into_iter()
                .map(|term| (None, Some(term.into())))
                .collect());
        }
        _ => anyhow::bail!("unknown question route"),
    };
    Ok(relations
        .split_whitespace()
        .map(|r| (Some(r.to_owned()), None))
        .collect())
}

fn search(
    snapshot: &query::Snapshot,
    unit: &str,
    route: &str,
    pieces: &[Value],
) -> Result<(BTreeSet<String>, BTreeSet<String>, BTreeSet<usize>)> {
    let mut args = query::Args {
        db: PathBuf::new(),
        graph: PathBuf::new(),
        unit: unit.into(),
        term: None,
        relation: None,
        expand: None,
        offset: 0,
        limit: 10,
    };
    let mut found = BTreeSet::new();
    let mut restrictions = BTreeSet::new();
    let mut context = BTreeSet::new();
    for (relation, term) in filters(route)? {
        args.relation = relation;
        args.term = term;
        args.offset = 0;
        loop {
            let page = snapshot.query(&args)?;
            for preview in list(&page["claims"])? {
                found.insert(string(&preview["id"])?.to_owned());
            }
            if page["total"] != 0 {
                for warning in list(&page["section_restrictions"])? {
                    restrictions.insert(string(&warning["id"])?.to_owned());
                }
            }
            let Some(next) = page["next_offset"].as_u64() else {
                break;
            };
            args.offset = next.try_into()?;
        }
    }
    args.offset = 0;
    args.term = None;
    args.relation = None;
    for id in found.union(&restrictions) {
        args.expand = Some(id.clone());
        let full = snapshot.query(&args)?;
        ensure!(full["claims"][0]["id"] == *id, "wrong expansion");
        for piece in list(&full["context"])? {
            let position = pieces
                .iter()
                .position(|p| {
                    p["unit"] == piece["unit"]
                        && p["quote"] == piece["quote"]
                        && ["scan", "start", "end"]
                            .iter()
                            .all(|&k| p[k] == piece["span"][k])
                })
                .context("wrong continuation or expanded occurrence")?;
            context.insert(position + 1);
        }
    }
    Ok((found, restrictions, context))
}

pub(super) fn exercise(
    snapshot: &query::Snapshot,
    units: &BTreeMap<String, String>,
    routes: &Value,
    reference: &Value,
    metrics: &Value,
) -> Result<Vec<Value>> {
    let mut results = Vec::new();
    let mut matches = BTreeMap::new();
    for pair in list(&metrics["matched_pairs"])? {
        matches.insert(
            string(&pair["prediction_id"])?,
            string(&pair["reference_id"])?,
        );
    }
    for (key, unit) in units {
        let pieces = list(&reference["archive"]["source.json"][key])?;
        for (ordinal, case) in list(&reference["final"]["cases"][key])?.iter().enumerate() {
            let route = list(routes)?
                .iter()
                .find(|r| r["section"] == *key && r["question"] == case["question"])
                .context("unrouted question")?;
            let family = string(&route["route"])?;
            let (found, restrictions, expanded) = search(snapshot, unit, family, pieces)?;
            let mut missing_context = Vec::new();
            for item in list(&case["context"])? {
                let number = index(item)? + 1;
                if !expanded.contains(&number) {
                    missing_context.push(number);
                }
            }
            let required = list(&case["required"])?;
            let mut covered = BTreeSet::new();
            let mut unsupported = 0;
            // The prose prohibition is not a list of IDs. Only independently
            // approved paths for this question can answer it. A valid path for a
            // neighboring question is not permission to transfer its warning.
            let mut forbidden = Vec::new();
            for id in found.union(&restrictions) {
                if let Some(r) = matches.get(id.as_str()) {
                    if required.iter().any(|v| v == r) {
                        covered.insert(*r);
                    } else if found.contains(id) {
                        forbidden.push(id);
                    }
                } else {
                    unsupported += 1;
                }
            }
            let missing = required
                .iter()
                .filter(|r| !covered.contains(r.as_str().unwrap_or_default()))
                .count();
            // An unverified extra is a failure, never an automatic finding that the book is wrong.
            let pass = forbidden.is_empty()
                && unsupported == 0
                && if required.is_empty() {
                    found.is_empty()
                } else {
                    missing == 0 && !found.is_empty() && missing_context.is_empty()
                };
            results.push(json!({"route":family,"ordinal":ordinal+1,"question_id":digest(string(&case["question"])?.as_bytes()),
                "unsupported_question":required.is_empty(),"missing_required":missing,"unconfirmed_returns":unsupported,
                "required_ids":required,"forbidden":case["forbidden"],
                "preview_ids":found,"restriction_ids":restrictions,"expanded_pieces":expanded,
                "missing_context":missing_context,"off_path_answers":forbidden,
                "forbidden_check":if !forbidden.is_empty() {"off_path"} else if unsupported>0 {"unresolved"} else {"no_unmatched_returns"},"pass":pass}));
        }
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::query::tests::{remedy, snapshot, warning};

    #[test]
    fn neighboring_warning_is_not_authorized_as_an_answer() -> Result<()> {
        let a = remedy();
        let b = warning();
        let graph = snapshot(vec![a.clone(), b.clone()])?;
        let units = BTreeMap::from([("s".into(), "a".into())]);
        let routes = json!([{"section":"s","question":"Relief?","route":"care"},
            {"section":"s","question":"Percentage?","route":"percentage"}]);
        let reference = json!({"archive":{"source.json":{"s":[
            {"unit":"a","scan":1,"start":0,"end":18,"quote":"É Tea calms cough."},
            {"unit":"a","scan":2,"start":0,"end":12,"quote":"After meals."},
            {"unit":"b","scan":3,"start":0,"end":20,"quote":"Avoid Milk in youth."}
        ]}},"final":{"cases":{"s":[
            {"question":"Relief?","context":[1,2],"required":["relief"],"forbidden":"Do not assign the milk warning to tea."},
            {"question":"Percentage?","context":[1,2,3],"required":[],"forbidden":"No rate stated."}
        ]}}});
        let metrics = json!({"matched_pairs":[
            {"prediction_id":a["id"],"reference_id":"relief"},
            {"prediction_id":b["id"],"reference_id":"other"}]});
        let result = exercise(&graph, &units, &routes, &reference, &metrics)?;
        assert_eq!(result[0]["missing_required"], 0);
        assert_eq!(result[0]["off_path_answers"], json!([b["id"]]));
        assert_eq!(result[0]["pass"], false);
        assert_eq!(result[1]["pass"], true);
        assert_eq!(result[1]["preview_ids"], json!([]));
        Ok(())
    }
}

use super::*;

fn span(start: usize, quote: &str) -> Value {
    json!([{"unit":"test", "piece":0, "scan":1, "start":start,
        "end":start + quote.chars().count(), "quote":quote}])
}

#[test]
fn outcomes_keep_their_own_result_degree_population_and_time() -> Result<()> {
    let text = "The illness caused enormous loss of life among soldiers during the campaign. Other cases caused enormous distress.";
    let cite = |word: &str| span(text.find(word).unwrap(), word);
    let example = json!({"revision":"edition-a","relation":"outcome",
        "roles":{"from_condition":cite("illness"),"to_result":cite("loss of life")},
        "predicate":cite("caused"),"qualifiers":[
            {"kind":"degree","target":"object","evidence":cite("enormous")},
            {"kind":"population","target":"relation","evidence":cite("among soldiers")},
            {"kind":"timing","target":"relation","evidence":cite("during the campaign")}]});
    let mut wrong_target = example.clone();
    wrong_target["qualifiers"][0]["target"] = json!("relation");
    let mut neighbor = example.clone();
    neighbor["qualifiers"][0]["evidence"] = span(text.rfind("enormous").unwrap(), "enormous");
    let mut omitted = example.clone();
    omitted["qualifiers"].as_array_mut().unwrap().remove(1);
    for wrong in [wrong_target, neighbor, omitted] {
        let report = score(vec![row(example.clone())], vec![row(wrong)], &[])?;
        assert_eq!(report["totals"]["tp"], 0);
        assert_eq!(report["wrong_qualifier"][0]["expected"], "outcome");
    }
    let frozen = score(vec![row(example.clone())], vec![], &[])?;
    let reviewed = score(vec![row(example.clone())], vec![row(example)], &[])?;
    assert_eq!(reviewed["totals"]["tp"], 1);
    assert_eq!(frozen["totals"]["fn"], 1);
    assert!(frozen["totals"]["precision"].is_null());
    Ok(())
}

fn sign() -> Value {
    // Synthetic text: “A usually lacks B.”
    json!({"revision":"edition-a", "relation":"sign",
    "roles":{"from_condition":span(0,"A"),"to_sign":span(16,"B")},
    "predicate":span(10,"lacks"), "qualifiers":[
        {"target":"relation", "kind":"frequency", "evidence":span(2,"usually")},
        {"target":"relation", "kind":"polarity", "evidence":span(10,"lacks")}
    ]})
}

fn row(mut claim: Value) -> Unique {
    claim["id"] = json!(digest(&serde_json::to_vec(&claim).unwrap()));
    Unique(claim)
}

fn approve(reference: &Unique, prediction: &Unique) -> Approval {
    Approval {
        reference_id: reference.0["id"].as_str().unwrap().into(),
        prediction_id: prediction.0["id"].as_str().unwrap().into(),
        reference_author: "one".into(),
        prediction_author: "two".into(),
        reviewer: "three".into(),
        approved: true,
        rationale: "Same predicate; context starts earlier.".into(),
    }
}

#[test]
fn missing_usually_even_with_negative_is_a_failed_claim() -> Result<()> {
    let mut incomplete = sign();
    incomplete["qualifiers"].as_array_mut().unwrap().remove(0);
    let report = score(vec![row(sign())], vec![row(incomplete.clone())], &[])?;
    assert_eq!(
        report["totals"],
        json!({"tp":0,"fp":1,"fn":1,"precision":0.0,"recall":0.0})
    );
    assert_eq!(
        report["wrong_qualifier"][0]["reference_id"],
        row(sign()).0["id"]
    );
    let omission = score(vec![row(sign())], vec![], &[])?;
    assert_eq!(omission["missing_ids"], report["missing_ids"]);
    assert!(omission["totals"]["precision"].is_null());
    let review = approve(&row(sign()), &row(incomplete.clone()));
    assert!(score(vec![row(sign())], vec![row(incomplete)], &[review]).is_err());
    Ok(())
}

#[test]
fn only_independent_review_can_allow_a_wider_boundary() -> Result<()> {
    let mut wider = sign();
    wider["predicate"] = span(2, "usually lacks");
    let compare =
        |reviews: &[Approval]| score(vec![row(sign())], vec![row(wider.clone())], reviews);
    assert_eq!(compare(&[])?["totals"]["tp"], 0);
    let mut review = approve(&row(sign()), &row(wider.clone()));
    let accepted = compare(std::slice::from_ref(&review))?;
    assert_eq!(accepted["totals"]["tp"], 1);
    assert_eq!(accepted["matched_pairs"][0]["basis"], "reviewed");
    review.reviewer = "two".into();
    assert!(compare(&[review]).is_err());
    Ok(())
}

#[test]
fn approval_cannot_move_a_mention_change_scope_or_reverse_direction() -> Result<()> {
    let mut misplaced = sign();
    misplaced["roles"]["to_sign"] = span(39, "B");
    let mut scope = sign();
    scope["qualifiers"][0]["target"] = json!("object");
    let mut reversed = sign();
    reversed["roles"] = json!({"from_condition":span(16,"B"),"to_sign":span(0,"A")});
    let report = score(vec![row(sign())], vec![row(reversed.clone())], &[])?;
    assert_eq!(
        report["wrong_direction"][0]["prediction_id"],
        row(reversed.clone()).0["id"]
    );
    for claim in [misplaced, scope, reversed] {
        let review = approve(&row(sign()), &row(claim.clone()));
        assert_eq!(
            score(vec![row(sign())], vec![row(claim.clone())], &[])?["totals"]["tp"],
            0
        );
        assert!(score(vec![row(sign())], vec![row(claim)], &[review]).is_err());
    }
    Ok(())
}

#[test]
fn valid_label_confusion_counts_in_both_relations() -> Result<()> {
    let mut other = sign();
    other["relation"] = json!("finding");
    other["roles"] = json!({"from_condition":span(0,"A"),"to_finding":span(16,"B")});
    let report = score(vec![row(sign())], vec![row(other)], &[])?;
    assert_eq!(report["per_relation"]["sign"]["fn"], 1);
    assert_eq!(report["per_relation"]["finding"]["fp"], 1);
    assert!(report["per_relation"]["finding"]["recall"].is_null());
    assert_eq!(report["confusion_pairs"][0]["expected"], "sign");
    assert_eq!(report["confusion_pairs"][0]["predicted"], "finding");
    Ok(())
}

#[test]
fn diagnostic_pairing_cannot_use_the_expected_label_to_break_a_tie() -> Result<()> {
    let mut wider = sign();
    wider["predicate"] = span(2, "usually lacks");
    let mut other = sign();
    other["relation"] = json!("finding");
    other["roles"] = json!({"from_condition":span(0,"A"),"to_finding":span(16,"B")});
    for (refs, preds) in [
        (
            vec![row(sign())],
            vec![row(other.clone()), row(wider.clone())],
        ),
        (vec![row(other), row(wider)], vec![row(sign())]),
    ] {
        let n = refs.len();
        let m = preds.len();
        let report = score(refs, preds, &[])?;
        assert_eq!(report["alignment"]["unique_pairs"], 0);
        assert_eq!(
            report["alignment"]["ambiguous_references"]
                .as_array()
                .unwrap()
                .len(),
            n
        );
        assert_eq!(
            report["alignment"]["ambiguous_predictions"]
                .as_array()
                .unwrap()
                .len(),
            m
        );
        assert_eq!(report["confusion_pairs"], json!([]));
        assert_eq!(report["totals"]["fn"], n);
        assert_eq!(report["totals"]["fp"], m);
    }
    Ok(())
}

#[test]
fn unaligned_occurrence_and_boundary_variation_do_not_become_label_errors() -> Result<()> {
    let mut neighbor = sign();
    neighbor["roles"]["to_sign"] = span(33, "B");
    let mut wider = sign();
    wider["qualifiers"][0]["evidence"] = span(2, "usually ");
    let report = score(
        vec![row(sign())],
        vec![
            row(neighbor.clone()),
            row(wider.clone()),
            row(wider.clone()),
        ],
        &[],
    )?;
    assert_eq!(report["totals"]["tp"], 0);
    assert_eq!(report["totals"]["fp"], 3);
    assert_eq!(report["duplicate_predictions"], 1);
    assert_eq!(
        report["alignment"]["unaligned_predictions"],
        json!([row(neighbor).0["id"]])
    );
    assert_eq!(
        report["alignment"]["boundary_candidates"][0]["prediction_id"],
        row(wider).0["id"]
    );
    assert_eq!(report["wrong_qualifier"], json!([]));
    Ok(())
}

#[test]
fn duplicates_do_not_inflate_credit_or_reference_coverage() -> Result<()> {
    let result = score(vec![row(sign())], vec![row(sign()), row(sign())], &[])?;
    assert_eq!(
        result["totals"],
        json!({"tp":1,"fp":1,"fn":0,"precision":0.5,"recall":1.0})
    );
    assert_eq!(result["extra_ids"], json!([row(sign()).0["id"]]));
    assert!(score(vec![row(sign()), row(sign())], vec![], &[]).is_err());
    let empty = score(vec![], vec![], &[])?;
    assert_eq!(
        empty["totals"],
        json!({"tp":0,"fp":0,"fn":0,"precision":null,"recall":null})
    );
    Ok(())
}

#[test]
fn overlapping_approvals_are_matched_one_to_one_regardless_of_input_order() -> Result<()> {
    let variant = |start, text| {
        let mut claim = sign();
        claim["predicate"] = span(start, text);
        row(claim)
    };
    let mut refs = vec![row(sign()), variant(2, "usually lacks")];
    let mut preds = vec![variant(9, " lacks"), variant(10, "lacks ")];
    refs.sort_by(|a, b| a.0["id"].as_str().cmp(&b.0["id"].as_str()));
    preds.sort_by(|a, b| a.0["id"].as_str().cmp(&b.0["id"].as_str()));
    let mut reviews = vec![
        approve(&refs[0], &preds[0]),
        approve(&refs[0], &preds[1]),
        approve(&refs[1], &preds[0]),
    ];
    let first = score(refs, preds, &reviews)?;
    assert_eq!(first["totals"]["tp"], 2);
    reviews.reverse();
    let second = score(
        vec![variant(2, "usually lacks"), row(sign())],
        vec![variant(10, "lacks "), variant(9, " lacks")],
        &reviews,
    )?;
    assert_eq!(first, second);
    Ok(())
}

#[test]
fn rejects_mutated_ids_and_mixed_revisions() {
    let mut stale = row(sign());
    stale.0["predicate"] = span(2, "usually lacks");
    assert!(score(vec![row(sign())], vec![stale], &[]).is_err());
    let mut other = sign();
    other["revision"] = json!("edition-b");
    assert!(score(vec![row(sign())], vec![row(other)], &[]).is_err());
}

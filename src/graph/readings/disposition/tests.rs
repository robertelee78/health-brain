use super::super::tests::{fixture, sign};
use super::*;
mod cli;
mod controls;

fn none(reason: &str) -> Value {
    json!({"none":true,"reason":reason,"changes":[],"claims":[],"patterns":[],"flags":[]})
}

// Exercise the same frozen receipt decoder and decision gate as offline replay.
fn replay(source: &Source, dir: &Path, answers: [&Value; 2]) -> Result<Comparison> {
    let units = source.units()?;
    let w = Window::new(source, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let load = |i: usize| -> Result<Input> {
        let (provider, model, family) = MODELS[i];
        let path = dir.join(format!("{family}.json"));
        let binding = &pair.bindings[family];
        if !path.exists() && !answers[i].is_null() {
            store(&path.with_extension("started"), binding)?;
            let message = transport::synthetic(provider, model, &answers[i].to_string())?;
            store(&path, &json!({"binding":binding,"message":message}))?;
        }
        Audit::load(&path, &w, binding)
    };
    let mut c = compare("u".into(), source.revision.clone(), [load(0)?, load(1)?]);
    c.review(&w, dir)?;
    Ok(c)
}

#[test]
fn exclusions_require_completed_distinct_readings_not_a_boundary_or_a_gap() -> Result<()> {
    let s = fixture()?;
    let a = sign();
    let mut boundary = a.clone();
    boundary["claims"][0]["predicate"][0]["quote"] = json!("a symptom of");
    for b in [
        boundary,
        none("missing_label"),
        Value::Null,
        none("ambiguous_meaning"),
    ] {
        let dir = tempfile::tempdir()?;
        let c = replay(&s, dir.path(), [&a, &b])?;
        assert!(c.exclusions().is_empty());
    }
    let mut inverse = a.clone();
    inverse["claims"][0]["edge"]["from_condition"][0]["quote"] = json!("X");
    inverse["claims"][0]["edge"]["to_sign"][0]["quote"] = json!("Y");
    let dir = tempfile::tempdir()?;
    let c = replay(&s, dir.path(), [&a, &inverse])?;
    assert_eq!(c.exclusions().len(), 2);
    assert!(
        c.exclusions()
            .values()
            .all(|m| *m == withheld::Mismatch::Role)
    );
    Ok(())
}

#[test]
fn missing_invalid_and_one_sided_are_not_empty() -> Result<()> {
    let source = fixture()?;
    let clean = none("no_relevant_assertion");
    let dir = tempfile::tempdir()?;
    let missing = replay(&source, dir.path(), [&clean, &Value::Null])?;
    assert!(matches!(missing.readings[1].outcome, Outcome::Missing));
    assert!(missing.require(false).is_err());
    let empty = replay(&source, dir.path(), [&clean, &clean])?;
    empty.require(true)?;
    assert!(empty.status == Status::AutoEmpty);
    for label in ["unknown", "other"] {
        let mut bad = sign();
        bad["claims"][0]["edge"]["relation"] = json!(label);
        let dir = tempfile::tempdir()?;
        let invalid = replay(&source, dir.path(), [&bad, &clean])?;
        assert!(matches!(
            invalid.readings[0].outcome,
            Outcome::Malformed { .. }
        ));
        assert!(invalid.require(true).is_err() && invalid.verified.is_empty());
        assert_eq!(
            invalid.inputs[0],
            Some(digest(&fs::read(dir.path().join("gpt.json"))?))
        );
    }
    let dir = tempfile::tempdir()?;
    let one = replay(&source, dir.path(), [&sign(), &clean])?;
    assert!(one.require(true).is_err());
    assert_eq!(one.disputed.values().next().unwrap()[0]["relation"], "sign");
    Ok(())
}

#[test]
fn uncertainty_is_cited_not_an_edge_and_cannot_close_a_gap() -> Result<()> {
    let source = fixture()?;
    for reason in [
        "insufficient_evidence",
        "ambiguous_meaning",
        "missing_label",
    ] {
        let dir = tempfile::tempdir()?;
        let answer = none(reason);
        let run = || replay(&source, dir.path(), [&answer, &answer]);
        let pending = run()?;
        assert!(pending.require(true).is_err());
        let decision = json!({"none":{
            "proof":pending.cards["none"].proof,"disposition":"source_indeterminate",
            "reviewer":"editor","rationale":"Referent unclear","evidence":source.evidence("u")?
        }});
        store(&dir.path().join("decisions.json"), &decision)?;
        if reason == "missing_label" {
            assert!(pending.status == Status::VocabularyBlocked);
            assert_eq!(pending.missing_labels, 2);
            assert!(run().is_err());
        } else {
            let reviewed = run()?;
            reviewed.require(true)?;
            assert_eq!(reviewed.uncertainty, ["none"]);
            assert!(reviewed.verified.is_empty());
            assert_eq!(
                reviewed.cards["none"].decision.as_ref().unwrap().evidence[0].quote,
                "X is a symptom of Y"
            );
            // Even equivalent receipt text with changed bytes invalidates the decision.
            use std::io::Write;
            File::options()
                .append(true)
                .open(dir.path().join("gpt.json"))?
                .write_all(b"\n")?;
            assert!(run().is_err());
        }
    }
    Ok(())
}

#[test]
fn checks_hold_agreements_and_empty_units_for_review() -> Result<()> {
    let source = fixture()?;
    for kind in ["wrong_label", "failed_check", "suspected_omission"] {
        let dir = tempfile::tempdir()?;
        let answer = if kind == "suspected_omission" {
            none("no_relevant_assertion")
        } else {
            sign()
        };
        let run = || replay(&source, dir.path(), [&answer, &answer]);
        let before = run()?;
        let mut check = json!({"kind":kind});
        if let Some(id) = before.verified.keys().next() {
            check["candidate"] = json!(id);
        }
        store(
            &dir.path().join("flags.json"),
            &json!({"inputs":before.inputs,"flags":[{
                "check":check,"detail":"Predicate needs review","evidence":source.evidence("u")?
            }]}),
        )?;
        let after = run()?;
        assert!(after.verified.is_empty() && after.require(true).is_err());
        assert_eq!(after.wrong_labels, usize::from(kind == "wrong_label"));
        assert_eq!(after.missing_labels, 0);
        if let Some(id) = before.verified.keys().next() {
            assert_eq!(after.disputed[id][0], before.verified[id]);
            assert_eq!(after.disputed[id][1], before.verified[id]);
        }
    }
    Ok(())
}

#[test]
fn a_gap_alongside_valid_claims_still_blocks_release() -> Result<()> {
    let source = fixture()?;
    let dir = tempfile::tempdir()?;
    let mut answer = sign();
    answer["flags"] = json!([{"kind":"missing_label","detail":"No suitable relation",
        "evidence":[{"where":"target","quote":"X","occurrence":1}]}]);
    let c = replay(&source, dir.path(), [&answer, &sign()])?;
    assert!(c.require(true).is_err() && c.status == Status::VocabularyBlocked);
    assert_eq!(
        c.cards["reader:0:0"].reasons[0]["evidence"][0]["quote"],
        "X"
    );
    Ok(())
}

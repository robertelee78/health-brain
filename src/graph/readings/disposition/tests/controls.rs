use super::*;

#[test]
fn partial_claims_keep_original_indices_and_never_match_a_completed_subset() -> Result<()> {
    let source = fixture()?;
    let clean = sign();
    let good = &clean["claims"][0];
    let mut grammar = good.clone();
    grammar["qualifiers"] =
        json!([{"kind":"degree","target":"object","evidence":good["predicate"]}]);
    let mut ordinal = good.clone();
    ordinal["predicate"][0]["occurrence"] = json!(2);
    let mut mixed = sign();
    mixed["claims"] = json!([grammar, good, ordinal]);
    mixed["patterns"] = json!([{"kind":"sequence","indices":[1,2],"membership":[],"order":[]}]);
    mixed["flags"] =
        json!([{"kind":"missing_label","detail":"unclear","evidence":good["predicate"]}]);

    let dir = tempfile::tempdir()?;
    let c = replay(&source, dir.path(), [&mixed, &clean])?;
    let audit = serde_json::to_value(&c.readings[0])?;
    assert_eq!(audit["status"], "partial");
    assert_eq!(audit["error"], "answer violates reader grammar");
    assert_eq!(
        audit["rejected"],
        json!([{"index":0,"error":"claim violates reader grammar"},
               {"index":2,"error":"quote not found verbatim"}])
    );
    assert_eq!(audit["deferred"]["patterns"], mixed["patterns"]);
    assert_eq!(audit["deferred"]["flags"], mixed["flags"]);
    let row = c.readings[0].inspect(1)?;
    assert_eq!(audit["retained"], json!([row]));
    assert_eq!(row["index"], 1);
    assert_eq!(row["claim"]["subject"][0]["quote"], "Y");
    assert_eq!(row["claim"]["subject"][0]["span"]["scan"], 1);
    assert!(row["support_error"].is_null());
    for index in [0, 2, 3] {
        assert!(c.readings[0].inspect(index).is_err());
    }
    assert!(c.readings[1].inspect(0).is_err());
    assert!(c.verified.is_empty());
    assert_eq!(
        c.disputed[row["id"].as_str().unwrap()],
        json!([null, row["claim"]])
    );
    assert!(c.status == Status::Incomplete && c.require(false).is_err());
    assert!(c.human_adjudicated.is_empty() && c.corroborated_corrections.is_empty());
    assert!(c.addition_proof.is_empty() && c.missing_labels == 0);

    let ledger = tempfile::tempdir()?;
    let result = crate::graph::readings::fixture(&source, ledger.path(), 0, &mixed, None);
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("incomplete reading")
    );
    Ok(())
}

#[test]
fn duplicates_reject_only_later_rows_and_bad_changes_defer_even_with_valid_claims() -> Result<()> {
    let source = fixture()?;
    let mut duplicate = sign();
    let good = &duplicate["claims"][0];
    duplicate["claims"] = json!([good, good]);
    let mut change = sign();
    change["changes"] = json!([[{"where":"target","quote":"invented","occurrence":1}]]);
    let dir = tempfile::tempdir()?;
    let c = replay(&source, dir.path(), [&duplicate, &change])?;
    let audits = serde_json::to_value(&c.readings)?;
    assert_eq!(audits[0]["error"], "duplicate claim");
    assert_eq!(
        audits[0]["rejected"],
        json!([{"index":1,"error":"duplicate claim"}])
    );
    assert!(c.readings[0].inspect(1).is_err());
    assert_eq!(audits[1]["error"], "quote not found verbatim");
    assert_eq!(audits[1]["deferred"]["changes"], change["changes"]);
    assert_eq!(audits[1]["rejected"], json!([]));
    assert_eq!(c.readings[0].inspect(0)?, c.readings[1].inspect(0)?);
    assert!(c.verified.is_empty() && c.disputed.is_empty() && c.cards.is_empty());
    assert!(c.require(true).is_err());
    Ok(())
}

#[test]
fn partial_inspection_reports_support_failure_without_exposing_siblings() -> Result<()> {
    let source = fixture()?;
    source.db.execute_batch(
        "UPDATE page SET body='X is a frequent sign of Y';
         UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',25);",
    )?;
    let mut answer = sign();
    let cite = |quote: &str| json!([{"where":"target","quote":quote,"occurrence":1}]);
    let mut unsupported = answer["claims"][0].take();
    unsupported["predicate"] = cite("is a frequent sign of");
    let mut supported = unsupported.clone();
    supported["qualifiers"] = json!([{"kind":"frequency","target":"claim","value":"frequent",
        "evidence":cite("frequent")}]);
    answer["claims"] = json!([unsupported, null, supported]);
    let dir = tempfile::tempdir()?;
    let c = replay(&source, dir.path(), [&answer, &Value::Null])?;
    let row = c.readings[0].inspect(0)?;
    assert!(row["support_error"].is_string());
    assert_eq!(row.as_object().unwrap().len(), 4);
    assert_eq!(row["claim"]["qualifiers"], json!([]));
    assert!(c.readings[0].inspect(2)?["support_error"].is_null());
    assert!(c.readings[1].inspect(0).is_err());
    Ok(())
}

#[test]
fn isolation_never_repairs_untrusted_or_frozen_receipts() -> Result<()> {
    let source = fixture()?;
    let units = source.units()?;
    let mut w = Window::new(&source, &units, 0)?;
    let (provider, model, family) = MODELS[0];
    let mut mixed = sign();
    mixed["claims"] = json!([mixed["claims"][0], null]);
    let mut extra = mixed.clone();
    extra["extra"] = json!(true);
    let mut contradictory = mixed.clone();
    contradictory["none"] = json!(true);
    let mut missing = mixed.clone();
    missing.as_object_mut().unwrap().remove("flags");
    let mut wrong_type = mixed.clone();
    wrong_type["patterns"] = json!({});
    for bad in [extra, contradictory, missing, wrong_type] {
        let dir = tempfile::tempdir()?;
        let c = replay(&source, dir.path(), [&bad, &Value::Null])?;
        assert!(matches!(c.readings[0].outcome, Outcome::Malformed { .. }));
    }
    for case in ["stale", "duplicate", "incomplete", "failed", "frozen"] {
        w.frozen_yield = case == "frozen";
        let pair = Pair::new(&w, None)?;
        let binding = &pair.bindings[family];
        let mut receipt_binding = serde_json::to_value(binding)?;
        let mut message = transport::synthetic(provider, model, &mixed.to_string())?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(format!("{family}.json"));
        store(&path.with_extension("started"), binding)?;
        match case {
            "stale" => receipt_binding["revision"] = json!("stale"),
            "duplicate" => {
                message["content"][0]["text"] =
                    json!(format!(r#"{{"none":false,{}"#, &mixed.to_string()[1..]));
            }
            "incomplete" => message["stopReason"] = json!("length"),
            "failed" => store(&path.with_extension("failed"), &json!({}))?,
            "frozen" => {
                message["stopReason"] = json!("toolUse");
                message["content"] =
                    json!([{"type":"toolCall","name":"yield","arguments":{"data":mixed}}]);
            }
            _ => unreachable!(),
        }
        store(&path, &json!({"binding":receipt_binding,"message":message}))?;
        let (_, audit, _, entries) = Audit::load(&path, &w, binding)?;
        assert!(matches!(audit.outcome, Outcome::Malformed { .. }), "{case}");
        assert!(entries.is_empty() && audit.inspect(0).is_err());
    }
    Ok(())
}

#[test]
fn one_authorized_family_gets_one_attempt_even_for_invalid_answers() -> Result<()> {
    let source = fixture()?;
    let units = source.units()?;
    let w = Window::new(&source, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let mut bad = sign();
    bad["claims"][0]["edge"]["relation"] = json!("unapproved_label");
    let invalid = format!(" {bad}\n");
    for (text, file) in [(invalid.as_str(), "glm.json"), ("{", "glm.failed")] {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let mut calls = 0;
        let attempt = pair.capture_with(dir, Some("glm"), |provider, model, _, schema| {
            calls += 1;
            assert_eq!(family(provider, model)?, "glm");
            assert_eq!(serde_json::from_str::<Value>(schema)?, *w.schema());
            transport::synthetic(provider, model, text)
        });
        assert_eq!(attempt.is_err(), file == "glm.failed");
        assert_eq!(calls, 1);
        assert!(!dir.join("gpt.started").exists());
        let receipt: Value = serde_json::from_slice(&fs::read(dir.join(file))?)?;
        assert_eq!(receipt["message"]["content"][0]["text"], text);
        assert_eq!(
            receipt["binding"],
            serde_json::to_value(&pair.bindings["glm"])?
        );
        let repeat = pair.capture_with(dir, Some("glm"), |_, _, _, _| panic!("retry"));
        assert_eq!(repeat.is_err(), file == "glm.failed");
        let comparison = pair.compare(&w, dir)?;
        assert!(comparison.require(false).is_err());
        assert!(matches!(comparison.readings[0].outcome, Outcome::Missing));
        if file == "glm.json" {
            assert!(matches!(
                comparison.readings[1].outcome,
                Outcome::Malformed { .. }
            ));
        }
    }
    Ok(())
}

#[test]
fn plain_object_must_use_exact_reader_keys_and_qualifier_variants() -> Result<()> {
    let source = fixture()?;
    let mut data = sign();
    let evidence = data["claims"][0]["predicate"].clone();
    for q in [
        json!({"kind":"degree","target":"object","evidence":evidence}),
        json!({"kind":"applies_to","target":"claim","value":"external","evidence":evidence}),
        json!({"kind":"degree","target":"object","value":null,"evidence":evidence,"extra":true}),
        json!(["object", "degree", null, evidence]),
    ] {
        data["claims"][0]["qualifiers"] = json!([q]);
        let tmp = tempfile::tempdir()?;
        let c = replay(&source, tmp.path(), [&data, &data])?;
        assert!(
            c.readings
                .iter()
                .all(|r| matches!(r.outcome, Outcome::Malformed { .. }))
        );
        assert!(c.require(false).is_err());
    }
    Ok(())
}

#[test]
fn distant_governing_introduction_is_citable_but_neighboring_article_is_not() -> Result<()> {
    let source = fixture()?;
    source.db.execute_batch(
        r#"
        UPDATE evidence SET record=json_set(record,'$.path',json('["Chapter","List","Intro"]'));
        INSERT INTO page VALUES(2,'First.'),(3,'Second.'),(4,'Third.'),(5,'Next article.');
        INSERT INTO evidence SELECT 'unit','u'||scan,json_set(record,'$.id','u'||scan,
          '$.path[1]',CASE WHEN scan=5 THEN 'New' ELSE 'List' END,'$.path[2]',body,
          '$.pieces[0].span.scan',scan,'$.pieces[0].span.end',length(body))
        FROM evidence CROSS JOIN page WHERE scan>1;
    "#,
    )?;
    let units = source.units()?;
    let w = Window::new(&source, &units, 3)?;
    let pair = Pair::new(&w, None)?;
    assert!(pair.schema.contains("unit:0"));
    assert!(!pair.prompt.contains("Next article."));
    let cite = |key: &str, q: &str| json!([{"where":key,"quote":q,"occurrence":1}]);
    assert_eq!(w.spans(&cite("unit:0", "symptom"))?[0].unit, "u");
    assert!(w.spans(&cite("next", "Next article.")).is_err());
    assert!(w.spans(&cite("unit:3", "Third.")).is_err());
    assert_ne!(
        pair.bindings["gpt"].rules,
        Pair::new(&Window::new(&source, &units, 4)?, None)?.bindings["gpt"].rules
    );
    Ok(())
}

#[test]
fn every_risk_class_precedes_ordinary_disputes() -> Result<()> {
    let mut evidence = fixture()?.evidence("u")?;
    let ordinary = json!({"relation":"sign"});
    assert!(!cards::priority(&ordinary, &evidence));
    for kind in [
        "minimum_age",
        "maximum_age",
        "quantity",
        "exception",
        "negative",
        "warning",
        "contraindication",
    ] {
        assert!(cards::priority(&json!({"detail":{"kind":kind}}), &evidence));
    }
    evidence.push(evidence[0].clone());
    evidence[1].span.scan += 1;
    assert!(cards::priority(&ordinary, &evidence));
    Ok(())
}

fn support() -> Value {
    json!({"entailment":"The author names X as a symptom of Y.","qualifications":"No qualifier is printed."})
}

fn verdict(source: &Source, proof: &str, disposition: Value) -> Result<Value> {
    Ok(
        json!({"reviewer":"editor","rationale":"Compare the original wording","proof":proof,"evidence":source.evidence("u")?,"disposition":disposition}),
    )
}

#[test]
fn positive_decisions_cannot_bypass_checks_or_claim_agreement() -> Result<()> {
    let source = fixture()?;
    let dir = tempfile::tempdir()?;
    let dir = dir.path();
    let clean = none("no_relevant_assertion");
    let run = || replay(&source, dir, [&sign(), &clean]);
    let original = run()?;
    let (id, card) = original.cards.first_key_value().unwrap();
    let select = |proof: &str| {
        verdict(
            &source,
            proof,
            json!({"select":{"candidate":id,"support":support()}}),
        )
    };
    store(
        &dir.join("decisions.json"),
        &json!({id:select(&card.proof)?}),
    )?;
    assert!(run().is_err());
    fs::remove_file(dir.join("decisions.json"))?;
    let folder = dir.join("reviews");
    fs::create_dir(&folder)?;
    let file = folder.join(digest(id.as_bytes()));
    let write = |d: Value| {
        fs::write(
            &file,
            serde_json::to_vec(&json!({"card":id,"decision":d})).unwrap(),
        )
    };
    let mut partial = select(&card.proof)?;
    partial["evidence"] = original.disputed[id][0]["object"].clone();
    write(partial)?;
    assert!(run().is_err());
    let mut unsupported = select(&card.proof)?;
    unsupported["disposition"]["select"]["support"]["qualifications"] = json!("  ");
    write(unsupported)?;
    assert!(run().is_err());
    write(select(&card.proof)?)?;
    let selected = run()?;
    selected.require(true)?;
    assert_eq!(selected.human_adjudicated[id], original.disputed[id][0]);
    assert!(selected.verified.is_empty());
    store(
        &dir.join("flags.json"),
        &json!({"inputs":original.inputs,"flags":[{"check":{"kind":"wrong_label","candidate":id},"detail":"Review direction","evidence":source.evidence("u")?}]}),
    )?;
    assert!(run().is_err());
    fs::remove_file(&file)?;
    let flagged = run()?;
    write(select(&flagged.cards[id].proof)?)?;
    assert!(run().is_err());
    Ok(())
}

#[test]
fn blind_receipt_is_not_an_initial_receipt_and_mismatch_is_terminal() -> Result<()> {
    let source = fixture()?;
    let units = source.units()?;
    let w = Window::new(&source, &units, 0)?;
    let dir = tempfile::tempdir()?;
    let dir = dir.path();
    let clean = none("no_relevant_assertion");
    let run = || replay(&source, dir, [&clean, &clean]);
    let initial = run()?;
    let claims = Reading::deserialize(&sign())?.normalize(&w)?.entries;
    let (key, claim) = claims.first_key_value().unwrap();
    let id = format!("addition:{key}");
    let proposal = verdict(
        &source,
        &initial.addition_proof,
        json!({"correct":{"claim":claim,"support":support()}}),
    )?;
    let folder = dir.join("reviews");
    fs::create_dir(&folder)?;
    let path = folder.join(digest(id.as_bytes()));
    store(&path, &json!({"card":id,"decision":proposal}))?;
    let pending = run()?;
    assert!(pending.require(true).is_err());
    let blind = dir.join("blind");
    fs::create_dir(&blind)?;
    assert!(run().is_err());
    let key = pending.batch()?.unwrap();
    let pair = Pair::new(&w, Some(&key))?;
    assert_eq!(pair.prompt, Pair::new(&w, None)?.prompt);
    let mut hashes = vec![];
    let mut shifted = sign();
    shifted["claims"][0]["predicate"][0]["quote"] = json!("a symptom of");
    for ((provider, model, base), answer) in MODELS.into_iter().zip([sign(), shifted]) {
        let binding = &pair.bindings[base];
        store(&blind.join(format!("{base}.started")), binding)?;
        let file = blind.join(format!("{base}.json"));
        store(
            &file,
            &json!({"binding":binding,"message":transport::synthetic(provider, model, &answer.to_string())?}),
        )?;
        hashes.push(digest(&fs::read(file)?));
    }
    store(&blind.join("sealed.json"), &hashes)?;
    let mismatch = run()?;
    assert!(mismatch.require(true).is_err() && mismatch.corroborated_corrections.is_empty());
    assert_eq!(mismatch.cards[&id].reproduced, Some(false));
    let proof = &mismatch.cards[&id].proof;
    let resolution = dir.join("resolutions");
    fs::create_dir(&resolution)?;
    let final_file = resolution.join(digest(id.as_bytes()));
    let write = |d: Value| {
        fs::write(
            &final_file,
            serde_json::to_vec(&json!({"card":id,"decision":d})).unwrap(),
        )
    };
    write(verdict(&source, proof, proposal["disposition"].clone())?)?;
    assert!(run().is_err());
    write(verdict(
        &source,
        &initial.addition_proof,
        json!("rejected"),
    )?)?;
    assert!(run().is_err());
    write(verdict(&source, proof, json!("rejected"))?)?;
    run()?.require(true)?;
    fs::copy(dir.join("gpt.json"), blind.join("gpt.json"))?;
    assert!(run().is_err());
    fs::remove_file(path)?;
    assert!(run().is_err());
    Ok(())
}

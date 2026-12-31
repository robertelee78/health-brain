use super::*;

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
            &json!({"binding":binding,"message":{"provider":provider,"model":model,"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","name":"yield","arguments":{"data":answer}}]}}),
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

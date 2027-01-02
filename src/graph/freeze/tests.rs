use super::*;
use std::{fs, process::Command};

fn source() -> Result<Source> {
    let db = rusqlite::Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE page(scan,body); CREATE TABLE evidence(kind,key,record);")?;
    for (scan, id, text) in [
        (1, "a", "X is a symptom of Y. Then Z is a symptom of Y."),
        (2, "b", "A results in B."),
    ] {
        db.execute("INSERT INTO page VALUES(?,?)", (scan, text))?;
        let unit = json!({"id":id,"path":[id],"role":"text","unresolved":[],"scoped":true,
            "pieces":[{"passage":id,"segment":1,"span":{"scan":scan,"start":0,"end":text.len()}}]});
        db.execute(
            "INSERT INTO evidence VALUES('unit',?,?)",
            (id, unit.to_string()),
        )?;
    }
    Ok(Source {
        db,
        revision: "source".into(),
    })
}

#[test]
fn held_out_and_disjoint_sample_gate_every_unreviewed_rule_use() -> Result<()> {
    let s = source()?;
    let names = ["Alpha", "Beta", "Gamma", "Delta"];
    s.db.execute_batch("DELETE FROM evidence; DELETE FROM page;")?;
    for (i, name) in names.iter().enumerate() {
        let text = format!("Fever is a symptom of {name}.");
        s.db.execute("INSERT INTO page VALUES(?,?)", (i + 1, &text))?;
        let unit = json!({"id":name,"path":["Chapter",name],"role":"text","unresolved":[],"scoped":true,
            "pieces":[{"passage":name,"segment":1,"span":{"scan":i+1,"start":0,"end":text.len()}}]});
        s.db.execute(
            "INSERT INTO evidence VALUES('unit',?,?)",
            (name, unit.to_string()),
        )?;
    }
    let dir = tempfile::tempdir()?;
    let held = dir.path().join("held.json");
    fs::write(&held, r#"[["Chapter","Alpha"]]"#)?;
    let mut units = s.units()?;
    let plan = audit::plan(&s, &units, &held)?;
    assert_eq!(plan.sample.len(), 1);
    assert!(!plan.sample.contains("Alpha"));
    units.reverse();
    assert_eq!(plan.digest()?, audit::plan(&s, &units, &held)?.digest()?);
    for fail in [false, true] {
        let ledger = tempfile::tempdir()?;
        let mut request = args(ledger.path());
        request.unit.clear();
        request.edition = true;
        request.audit.held_out = Some(held.clone());
        request.audit.audit_sha256 = Some(plan.digest()?);
        assert!(rebuild(&s, &request).is_err());
        for (i, name) in names.iter().enumerate() {
            if i != 0 && !plan.sample.contains(*name) {
                continue;
            }
            let predicate = if fail && i != 0 {
                "symptom of"
            } else {
                "is a symptom of"
            };
            let a = answer(
                json!({"relation":"sign","from_condition":cite(name,1),"to_sign":cite("Fever",1)}),
                predicate,
            );
            readings::source_fixture(&s, ledger.path(), i, &a)?;
        }
        if fail {
            let allowed = audit::approved(&s, &s.units()?, &Dependencies::default(), &request)?;
            assert_eq!(allowed.len(), 2);
            assert!(
                allowed
                    .values()
                    .all(|(proof, _)| proof.audit["method"] == readings::SOURCE_METHOD)
            );
            assert!(rebuild(&s, &request).is_err());
        } else {
            let snap = rebuild(&s, &request)?;
            let report = coverage::report(&s, &snap, true)?;
            assert_eq!(
                report["articles"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|a| a["summary"]["relations"]["sign"]["verified"] == 1)
                    .count(),
                2
            );
            projection::mount(&s, snap)?;
            let (i, name) = names
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, n)| !plan.sample.contains(**n))
                .unwrap();
            let claim = answer(
                json!({"relation":"sign","from_condition":cite(name,1),"to_sign":cite("Fever",1)}),
                "is a symptom of",
            );
            let empty = json!({"reason":"no_relevant_assertion","none":true,"claims":[],"flags":[],"changes":[],"patterns":[]});
            readings::first_readings(&s, ledger.path(), i, [&claim, &empty])?;
            let snap = rebuild(&s, &request)?;
            assert_eq!(
                snap.manifest.reviews[*name].audit["method"],
                readings::WITHHELD
            );
            assert!(!snap.manifest.index["from_condition"].contains_key(*name));
            request.audit.audit_sha256 = Some("changed".into());
            assert!(rebuild(&s, &request).is_err());
        }
    }
    Ok(())
}
fn cite(quote: &str, occurrence: u8) -> Value {
    json!([{"where":"target","quote":quote,"occurrence":occurrence}])
}
fn answer(edge: Value, predicate: &str) -> Value {
    json!({"reason":"claims","none":false,"flags":[],"changes":[],"patterns":[],
        "claims":[{"edge":edge,"predicate":cite(predicate,1),"qualifiers":[]}]})
}
fn sequence() -> Value {
    let mut a = answer(
        json!({"relation":"sign","from_condition":cite("Y",1),"to_sign":cite("X",1)}),
        "is a symptom of",
    );
    a["claims"].as_array_mut().unwrap().push(json!({"edge":{"relation":"sign","from_condition":cite("Y",2),"to_sign":cite("Z",1)},"predicate":cite("is a symptom of",2),"qualifiers":[]}));
    a["patterns"] = json!([{"kind":"sequence","indices":[0,1],"membership":cite("Then",1),"order":cite("Then",1)}]);
    a
}
fn outcome() -> Value {
    answer(
        json!({"relation":"outcome","from_condition":cite("A",1),"to_result":cite("B",1)}),
        "results in",
    )
}
fn args(ledger: &Path) -> Args {
    Args {
        file: PathBuf::new(),
        ledger: ledger.into(),
        unit: vec!["a".into(), "b".into()],
        edition: false,
        coverage: false,
        audit: Default::default(),
        previous: None,
        revision: None,
        expect: None,
        actions: Default::default(),
        discovery: Default::default(),
    }
}

#[test]
fn coverage_separates_residual_proposals_from_reviewed_claims_and_abstentions() -> Result<()> {
    let source = source()?;
    source.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter','Article',key))",
        [],
    )?;
    let dir = tempfile::tempdir()?;
    let ledger = dir.path();
    readings::source_fixture(&source, ledger, 0, &sequence())?;
    readings::source_fixture(&source, ledger, 1, &outcome())?;
    let mut request = args(ledger);
    request.unit.clear();
    request.edition = true;
    let mut snapshot = rebuild(&source, &request)?;
    let mut audits = snapshot.manifest.reviews.values_mut().map(|p| &mut p.audit);
    let first = audits.next().unwrap();
    first["extraction"] = json!({"inspection":{"status":"anchored","pending_support":{"one":"ambiguous"}},"reading":{"none":false,"reason":"claims","claims":[{"edge":{"relation":"ingredient"}}]}});
    first["decisions"]["extraction:claims:0"] = json!({"disposition":"rejected"});
    audits.next().unwrap()["extraction"] = json!({"inspection":{"status":"anchored"},"reading":{"none":true,"reason":"insufficient_evidence","claims":[]}});
    let report = coverage::report(&source, &snapshot, true)?;
    let row = &report["articles"][0]["summary"];
    assert_eq!(row["residual_attempts"]["anchored"], 2);
    assert_eq!(row["residual_pending_support"], 1);
    assert_eq!(row["abstentions"], json!({"insufficient_evidence":1}));
    assert_eq!(row["relations"]["ingredient"]["rejected"], 1);
    assert_eq!(row["relations"]["ingredient"]["model_verified"], 0);
    assert_eq!(row["relations"]["sign"]["human_adjudicated"], 2);
    Ok(())
}

#[test]
fn conflict_is_searchable_without_a_claim_and_never_replaces_a_missing_reading() -> Result<()> {
    let s = source()?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter',key))",
        [],
    )?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let empty = json!({"reason":"no_relevant_assertion","none":true,"claims":[],"flags":[],"changes":[],"patterns":[]});
    let mut req = args(root);
    req.unit.clear();
    req.edition = true;
    readings::source_fixture(&s, root, 0, &sequence())?;
    readings::first_readings(&s, root, 1, [&outcome(), &empty])?;
    let snap = rebuild(&s, &req)?;
    let summary = coverage::report(&s, &snap, true)?;
    assert_eq!(
        summary["articles"][1]["summary"]["relations"]["outcome"]["withheld_dispute"]["assertion_vs_none"],
        1
    );
    assert_eq!(summary["articles"][1]["summary"]["empty_pieces"], 0);
    assert_eq!(snap.manifest.records.len(), 3);
    assert!(!snap.manifest.index.contains_key("to_result"));
    assert!(!snap.manifest.index["from_condition"].contains_key("b"));
    let query = discovery::Options {
        source_search: Some("results in".into()),
        ..Default::default()
    };
    let found = query.run(&s, &snap)?;
    let hit = &found["matches"][0];
    assert_eq!(hit["disposition"], "withheld_dispute");
    assert!(hit.get("quote").is_none());
    let open = discovery::Options {
        source_piece: Some(hit["source_piece"].as_str().unwrap().into()),
        ..Default::default()
    };
    let expanded = open.run(&s, &snap)?;
    assert_eq!(expanded["quote"], "A results in B.");
    assert_eq!(expanded["reasons"], json!(["assertion_vs_none"]));
    let hints = br#"{"id":"b","modern":["unprinted alias"],"ask":[],"gist":"do not reveal"}"#;
    fs::write(root.join("hints.jsonl"), hints)?;
    let inventory = json!({"revision":"source","inputs":{"hints":{"path":"hints.jsonl","bytes":hints.len(),"sha256":digest(hints)}},"hint_lines":{"b":1}});
    s.db.execute(
        "INSERT INTO evidence VALUES('edition','inventory',?)",
        [inventory.to_string()],
    )?;
    s.db.execute_batch("CREATE TABLE node(id,unit); INSERT INTO node VALUES(1,'a'),(2,'b'); CREATE TABLE alias(passage,id); INSERT INTO alias VALUES('a',1),('b',2);")?;
    let by_alias = discovery::Options {
        hint_root: Some(root.into()),
        source_search: Some("UNPRINTED ALIAS".into()),
        ..Default::default()
    };
    assert_eq!(by_alias.run(&s, &snap)?, found);
    fs::write(root.join("hints.jsonl"), b"corrupt")?;
    assert!(by_alias.run(&s, &snap).is_err());
    assert!(
        projection::mount(&s, snap)?
            .claims
            .values()
            .all(|c| c.relation == registry::Relation::Sign)
    );
    let unit = root.join(digest(b"b"));
    fs::rename(unit.join("glm.json"), unit.join("glm.saved"))?;
    assert!(rebuild(&s, &req).is_err());
    fs::write(unit.join("glm.json"), b"{}")?;
    assert!(rebuild(&s, &req).is_err());
    Ok(())
}

#[test]
fn qualifier_dispute_spans_pages_but_not_an_unrelated_article() -> Result<()> {
    let s = source()?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter',key))",
        [],
    )?;
    s.db.execute("UPDATE page SET body='A usually' WHERE scan=2", [])?;
    s.db.execute("INSERT INTO page VALUES(3,'results in B.')", [])?;
    let pieces = json!([{"passage":"b","segment":1,"span":{"scan":2,"start":0,"end":9}},{"passage":"b","segment":2,"span":{"scan":3,"start":0,"end":13}}]);
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces',json(?)) WHERE key='b'",
        [pieces.to_string()],
    )?;
    let mut qualified = outcome();
    qualified["claims"][0]["qualifiers"] = json!([{"kind":"frequency","value":"usual","target":"relation","evidence":cite("usually",1)}]);
    let root = tempfile::tempdir()?;
    readings::source_fixture(&s, root.path(), 0, &sequence())?;
    readings::first_readings(&s, root.path(), 1, [&qualified, &outcome()])?;
    let mut req = args(root.path());
    req.unit.clear();
    req.edition = true;
    let snap = rebuild(&s, &req)?;
    assert_eq!(snap.manifest.records.len(), 3);
    assert_eq!(
        coverage::report(&s, &snap, true)?["articles"][1]["summary"]["relations"]["outcome"]["withheld_dispute"]
            ["qualifier"],
        2
    );
    assert_eq!(snap.evidence_revision, rebuild(&s, &req)?.evidence_revision);
    let unit = root.path().join(digest(b"b"));
    fs::write(unit.join("glm.failed"), b"error")?;
    assert!(rebuild(&s, &req).is_err());
    Ok(())
}

#[test]
fn a_reviewed_neighbor_survives_a_disputed_qualification_in_the_same_piece() -> Result<()> {
    let s = source()?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter','Article'))",
        [],
    )?;
    let temp = tempfile::tempdir()?;
    let ledger = temp.path();
    let mut left = sequence();
    left["patterns"] = json!([]);
    let mut right = left.clone();
    right["claims"][1]["qualifiers"] = json!([{"kind":"modality","value":"asserted","target":"relation","evidence":cite("is a symptom of",2)}]);
    readings::first_readings(&s, ledger, 0, [&left, &right])?;
    readings::source_fixture(&s, ledger, 1, &outcome())?;
    let dir = ledger.join(digest(b"a"));
    let mut req = args(ledger);
    req.edition = true;
    req.unit.clear();
    // Two agreeing readers don't make the neighboring claim publishable.
    assert!(rebuild(&s, &req).is_err());
    let plan = readings::mixed_plan(&s, ledger, 0)?;
    let original = &plan["original"];
    let (id, claim) = original["verified"]
        .as_object()
        .unwrap()
        .iter()
        .next()
        .unwrap();
    let disputes = plan["exclusion_candidates"].as_object().unwrap();
    assert_eq!(disputes.len(), 2);
    let mut decisions = json!({});
    let mut findings = json!({});
    let evidence = &plan["pieces"];
    let finding = json!({"supported":true,"entailment":"X is explicitly described; no decision on Z","qualifications":"Only the second predication is disputed","evidence":evidence});
    findings[id] = finding.clone();
    for key in plan["obligations"].as_array().unwrap() {
        let key = key.as_str().unwrap();
        let action = if disputes.contains_key(key) {
            json!("withheld_dispute")
        } else {
            json!({"include":[id]})
        };
        decisions[key] =
            json!({"disposition":action,"evidence":evidence,"rationale":"Retain X only."});
        findings[format!("decision:{key}")] = finding.clone();
    }
    let mut draft = json!({"binding":plan["binding"],"author":"A","claims":[claim],"patterns":[],"decisions":decisions});
    let save = |draft: &Value| fs::write(dir.join("source-draft.json"), draft.to_string());
    draft["decisions"][id]["disposition"] = json!("withheld_dispute");
    save(&draft)?;
    assert!(readings::mixed_plan(&s, ledger, 0).is_err());
    draft["decisions"][id] = decisions[id].clone();
    save(&draft)?;
    let ready = readings::mixed_plan(&s, ledger, 0)?;
    fs::write(
        dir.join("source-check.json"),
        json!({"draft_sha256":ready["draft_sha256"],"reviewer":"B","findings":findings})
            .to_string(),
    )?;
    let mut snap = rebuild(&s, &req)?;
    assert!(snap.manifest.records.contains_key(id));
    assert_eq!(snap.manifest.records.len(), 2);
    assert_eq!(
        snap.manifest.index["to_sign"]["a"],
        BTreeSet::from([id.clone()])
    );
    let row = &coverage::report(&s, &snap, true)?["articles"][0]["summary"]["relations"]["sign"];
    assert_eq!(row["human_adjudicated"], 1);
    assert_eq!(row["withheld_dispute"]["qualifier"], 2);
    assert_eq!(
        discovery::Options {
            source_search: Some("Then Z".into()),
            ..Default::default()
        }
        .run(&s, &snap)?["matches"][0]["disposition"],
        "withheld_dispute"
    );
    // A common heading and its inherited-scope citation locate both claims.
    // Neither transfers the disagreement about Z to B's outcome.
    let heading = snap
        .manifest
        .records
        .values()
        .find(|r| r.value["relation"] == "outcome")
        .unwrap()
        .value["subject"]
        .clone();
    for pair in snap.manifest.reviews.get_mut("a").unwrap().audit["original"]["disputed"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        for c in pair
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|v| !v.is_null())
        {
            c["subject"] = heading.clone();
            c["qualifiers"].as_array_mut().unwrap().push(
                json!({"detail":{"kind":"inherited_scope"},"target":"subject","evidence":heading}),
            );
        }
    }
    withholding::apply(&mut snap.manifest, &s.units()?)?;
    assert!(snap.manifest.index.contains_key("to_result"));
    assert!(snap.manifest.withheld_dependents.is_empty());
    // Exercise projection separately from reader validation: a continuation
    // overlaps B's predicate, but must not erase the reviewed neighbor in A.
    let m = &mut snap.manifest;
    let key = disputes.keys().next().unwrap();
    let pair = m.reviews.get_mut("a").unwrap().audit["original"]["disputed"][key]
        .as_array_mut()
        .unwrap();
    let reading = pair.iter_mut().find(|c| !c.is_null()).unwrap();
    reading["qualifiers"].as_array_mut().unwrap().push(json!({"detail":{"kind":"timing"},"target":"claim","evidence":[{"unit":"b","revision":"source","quote":"results","span":{"scan":2,"start":2,"end":9}}]}));
    withholding::apply(m, &s.units()?)?;
    assert!(m.records.contains_key(id));
    assert!(!m.index.contains_key("to_result"));
    assert_eq!(m.withheld_dependents.len(), 1);
    m.reviews.get_mut("b").unwrap().audit["decisions"]["piece:0"]["disposition"] =
        json!("no_relevant_assertion");
    snap.evidence_revision = revision(m)?;
    for term in ["Then Z", "results"] {
        let matches = discovery::Options {
            source_search: Some(term.into()),
            ..Default::default()
        }
        .run(&s, &snap)?;
        let hit = &matches["matches"][0];
        assert_eq!(hit["disposition"], "withheld_dispute");
        let detail = discovery::Options {
            source_piece: Some(hit["source_piece"].as_str().unwrap().into()),
            ..Default::default()
        }
        .run(&s, &snap)?;
        assert_eq!(detail["reasons"], json!(["qualifier"]));
        assert!(detail["quote"].as_str().unwrap().contains(term));
    }
    Ok(())
}

#[test]
fn article_replay_limits_disputed_restrictions_to_identifiable_interventions() -> Result<()> {
    for (remedy, restriction, prior, bridge_name, expected) in [
        ("The ointment", "This ointment", "", "", 1),
        ("Sulphur ointment", "The ointment", "", "", 1),
        ("This ointment", "The sulphur ointment", "", "", 1),
        ("The ointment", "This remedy", "", "", 0),
        ("The ointment", "Both", "", "", 0),
        (
            "Sulphur ointment",
            "These remedies",
            "",
            "Sulphur ointment",
            0,
        ),
        ("Sulphur ointment", "These remedies", "", "", 0),
        ("These remedies", "Sulphur ointment", "", "", 1),
        ("Sulphur ointment", "Medicines", "", "", 0),
        ("Sulphur ointment", "This remedy", "", "Sulphur ointment", 0),
        (
            "The sulphur ointment",
            "This remedy",
            "",
            "The sulphur ointment",
            0,
        ),
        ("Sulphur ointment", "This remedy", "The ointment", "", 1),
        ("Sulphur ointment", "This remedy", "Eczema", "", 0),
        ("Sulphur ointment", "This remedy", "", "The ointment", 0),
        (
            "Sulphur ointment",
            "This remedy",
            "Sulphur ointment",
            "The ointment",
            1,
        ),
        ("This remedy", "Sulphur ointment", "", "", 1),
        (
            "Sulphur ointment",
            "This remedy",
            "Zinc paste",
            "Sulphur ointment",
            3,
        ),
    ] {
        let s = source()?;
        let plural = restriction == "These remedies";
        let bridge = !bridge_name.is_empty();
        let verb = if remedy == "These remedies" {
            "relieve"
        } else {
            "relieves"
        };
        let warning_verb = if plural || restriction == "Medicines" || restriction == "Both" {
            "are forbidden in"
        } else {
            "is forbidden in"
        };
        let continuation = if plural {
            " These remedies relieve pain.".into()
        } else if !bridge {
            String::new()
        } else if bridge_name == remedy {
            " This remedy relieves pain.".into()
        } else {
            format!(" {bridge_name} is applied nightly. This remedy relieves pain.")
        };
        let intro = if prior.is_empty() {
            String::new()
        } else {
            format!("{prior}. ")
        };
        for (scan, text) in [
            (
                1,
                format!("{remedy} {verb} itching.{continuation} Powder relieves soreness."),
            ),
            (2, format!("{intro}{restriction} {warning_verb} infants.")),
        ] {
            s.db.execute("UPDATE page SET body=? WHERE scan=?", (&text, scan))?;
            s.db.execute("UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter','Article'),'$.pieces[0].span.end',?) WHERE json_extract(record,'$.pieces[0].span.scan')=?",(text.chars().count(),scan))?;
        }
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut care = answer(
            json!({"relation":"relieves_symptom","from_remedy":cite(remedy,1),"to_symptom":cite("itching",1)}),
            verb,
        );
        if bridge || plural {
            let phrase = if plural {
                "These remedies"
            } else {
                "This remedy"
            };
            let mut subject = cite(phrase, 1);
            let mut qualifiers = json!([]);
            if bridge {
                subject = json!([cite(bridge_name, 1)[0], subject[0]]);
                qualifiers = json!([{"kind":"inherited_scope","target":"subject","value":null,"evidence":cite(bridge_name,1)}]);
            }
            care["claims"].as_array_mut().unwrap().push(json!({
                "edge":{"relation":"relieves_symptom","from_remedy":subject,"to_symptom":cite("pain",1)},
                "predicate":cite(if plural {"relieve"} else {"relieves"},2),"qualifiers":qualifiers}));
        }
        let occurrence = 1 + u8::from(verb == "relieves") + u8::from(bridge && !plural);
        care["claims"].as_array_mut().unwrap().push(json!({"edge":{"relation":"relieves_symptom","from_remedy":cite("Powder",1),"to_symptom":cite("soreness",1)},"predicate":cite("relieves",occurrence),"qualifiers":[]}));
        readings::source_fixture(&s, root, 0, &care)?;
        let warning = |relation: &str| {
            let mut result = answer(
                json!({"relation":relation,"from_intervention":cite(restriction,1),"to_restriction":cite("infants",1)}),
                warning_verb,
            );
            if !prior.is_empty() {
                if prior != "Eczema" {
                    result["claims"][0]["edge"]["from_intervention"] =
                        json!([cite(prior, 1)[0], cite(restriction, 1)[0]]);
                }
                result["claims"][0]["qualifiers"] = json!([{"kind":"inherited_scope","target":"subject","value":null,"evidence":cite(prior,1)}]);
            }
            result
        };
        readings::first_readings(
            &s,
            root,
            1,
            [&warning("caution"), &warning("contraindication")],
        )?;
        let plan = readings::mixed_plan(&s, root, 1)?;
        let mut decisions = json!({});
        let mut findings = json!({});
        for key in plan["obligations"].as_array().unwrap() {
            let key = key.as_str().unwrap();
            let disposition = if key.starts_with("reading:") {
                "rejected"
            } else {
                "withheld_dispute"
            };
            decisions[key] = json!({"disposition":disposition,"evidence":plan["pieces"],"rationale":"Conflicting restriction."});
            findings[format!("decision:{key}")] = json!({"supported":true,"entailment":"Restriction disputed","qualifications":"Infants","evidence":plan["pieces"]});
        }
        let folder = root.join(digest(b"b"));
        fs::write(folder.join("source-draft.json"),json!({"binding":plan["binding"],"author":"A","claims":[],"patterns":[],"decisions":decisions}).to_string())?;
        let ready = readings::mixed_plan(&s, root, 1)?;
        fs::write(
            folder.join("source-check.json"),
            json!({"draft_sha256":ready["draft_sha256"],"reviewer":"B","findings":findings})
                .to_string(),
        )?;
        let mut request = args(root);
        request.coverage = true;
        let snapshot = rebuild(&s, &request)?;
        let ledger = projection::mount(&s, snapshot)?;
        let retained: Vec<_> = ledger
            .claims
            .values()
            .map(|c| c.subject[0].quote.as_str())
            .collect();
        assert_eq!(
            retained.len(),
            expected,
            "{remedy} / {prior} / {restriction} / {bridge_name}: {retained:?}"
        );
        if expected > 0 {
            assert!(retained.contains(&"Powder"));
        }
    }
    Ok(())
}

#[test]
fn a_withheld_attachment_invalidates_its_parent_but_not_other_pattern_members() -> Result<()> {
    let s = source()?;
    let dir = tempfile::tempdir()?;
    let empty = json!({"reason":"no_relevant_assertion","none":true,"claims":[],"flags":[],"changes":[],"patterns":[]});
    readings::source_fixture(&s, dir.path(), 0, &sequence())?;
    readings::first_readings(&s, dir.path(), 1, [&outcome(), &empty])?;
    let mut request = args(dir.path());
    request.coverage = true;
    let mut m = rebuild(&s, &request)?.manifest;
    let members = m
        .records
        .iter()
        .filter(|(k, _)| k.starts_with("claim:"))
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    let trigger = m.reviews["b"].audit["original"]["disputed"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|v| !v.is_null())
        .unwrap()["object"]
        .clone();
    m.records.insert(
        "claim:stop".into(),
        Record {
            value: json!({"relation":"stop_when","object":trigger}),
            requires: BTreeSet::from([members[0].clone()]),
            proofs: BTreeMap::from([("a".into(), String::new())]),
        },
    );
    withholding::apply(&mut m, &s.units()?)?;
    assert_eq!(m.records.keys().collect::<Vec<_>>(), [&members[1]]);
    assert!(m.withheld_dependents.contains("claim:stop"));
    assert!(m.withheld_dependents.contains(&members[0]));
    assert!(!m.index["to_sign"]["a"].contains(&members[0]));
    Ok(())
}
#[test]
fn reviewed_empty_text_is_discoverable_but_never_an_assertion() -> Result<()> {
    let s = source()?;
    for (scan, word) in [(1, "Édition I."), (2, "Édition II.")] {
        s.db.execute("UPDATE page SET body=? WHERE scan=?", (word, scan))?;
        s.db.execute("UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?) WHERE json_extract(record,'$.pieces[0].span.scan')=?",(word.chars().count(),scan))?;
    }
    let dir = tempfile::tempdir()?;
    let ledger = dir.path();
    let empty = json!({"none":true,"reason":"no_relevant_assertion","flags":[],"changes":[],"claims":[],"patterns":[]});
    for i in 0..2 {
        readings::source_fixture(&s, ledger, i, &empty)?;
    }
    let mut req = args(ledger);
    let snap = rebuild(&s, &req)?;
    assert!(snap.manifest.records.is_empty());
    let mut query = discovery::Options {
        source_search: Some("édition".into()),
        limit: Some(1),
        ..Default::default()
    };
    let first = query.run(&s, &snap)?;
    assert_eq!(first["next_offset"], 1);
    assert_eq!(first["matches"][0]["disposition"], "no_relevant_assertion");
    assert!(first["matches"][0].get("quote").is_none());
    query.offset = Some(1);
    let second = query.run(&s, &snap)?;
    assert!(second["next_offset"].is_null());
    let open = discovery::Options {
        source_piece: Some(
            second["matches"][0]["source_piece"]
                .as_str()
                .unwrap()
                .into(),
        ),
        ..Default::default()
    };
    assert_eq!(open.run(&s, &snap)?["quote"], "Édition II.");
    req.unit.remove(0);
    assert!(open.run(&s, &rebuild(&s, &req)?).is_err());
    Ok(())
}

#[test]
fn whole_source_ledger_replays_to_the_same_reviewed_question_paths() -> Result<()> {
    use clap::Parser;
    #[derive(Parser)]
    struct Options {
        #[command(flatten)]
        request: Args,
    }
    let source = source()?;
    source.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter','Article',key))",
        [],
    )?;
    source.db.execute("INSERT INTO evidence VALUES('edition','inventory','{\"work\":\"example\",\"edition\":\"test\"}')",[])?;
    let dir = tempfile::tempdir()?;
    let ledger = dir.path();
    let entries = readings::source_fixture(&source, ledger, 0, &sequence())?;
    let mut request = args(ledger);
    request.unit.clear();
    request.edition = true;
    assert!(rebuild(&source, &request).is_err());
    readings::source_fixture(&source, ledger, 1, &outcome())?;
    let snapshot = rebuild(&source, &request)?;
    let summary = coverage::report(&source, &snapshot, true)?;
    assert_eq!(summary["reviewed_units"], 2);
    assert_eq!(
        summary["articles"][0]["summary"]["relations"]["sign"]["human_adjudicated"],
        2
    );
    let hit = |id: &str| json!({"edition":snapshot.evidence_revision,"group":"named_conditions","role":"from_condition","claim":id,"via_signs":[],"attachments":[]});
    let hits = entries
        .keys()
        .filter(|k| k.starts_with("claim:"))
        .map(|k| hit(k))
        .collect::<Vec<_>>();
    let sequence_id = entries.keys().find(|k| k.starts_with("pattern:")).unwrap();
    let cases = json!({"registry":registry::pin(),"snapshot":[snapshot.evidence_revision],
        "link_revision":format!("links:1:{}",digest(b"{}")),"questions":{
        "signs":{"query":"Y","unsupported":false,"hits":hits,"patterns":[sequence_id],"uncertainties":[]},
        "no-result":{"query":"unmentioned","unsupported":true,"hits":[],"uncertainties":[]}}});
    let bytes = serde_json::to_vec(&cases)?;
    let path = ledger.join("cases.json");
    fs::write(&path, &bytes)?;
    let opts = Options::try_parse_from([
        "freeze",
        "fixture",
        "--ledger",
        ledger.to_str().unwrap(),
        "--edition",
        "--expect",
        &snapshot.evidence_revision,
        "--check-paths",
        path.to_str().unwrap(),
        "--case-sha256",
        &digest(&bytes),
    ])?;
    let fresh = rebuild(&source, &opts.request)?;
    projection::mount(&source, fresh)?.run(source, opts.request.actions)?;
    Ok(())
}

#[test]
fn chapter_only_material_is_a_separate_review_context() -> Result<()> {
    let s = source()?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter'))",
        [],
    )?;
    let tmp = tempfile::tempdir()?;
    let mut request = args(tmp.path());
    request.coverage = true;
    let empty = json!({"none":true,"reason":"no_relevant_assertion","flags":[],"changes":[],"claims":[],"patterns":[]});
    readings::source_fixture(&s, tmp.path(), 0, &empty)?;
    request.unit.truncate(1);
    assert!(projection::mount(&s, rebuild(&s, &request)?).is_err());
    readings::source_fixture(&s, tmp.path(), 1, &empty)?;
    request.unit.clear();
    request.edition = true;
    let full = rebuild(&s, &request)?;
    assert_eq!(
        coverage::report(&s, &full, true)?["articles"][0]["summary"]["units"],
        2
    );
    assert!(projection::mount(&s, full)?.claims.is_empty());
    Ok(())
}

#[test]
fn lookup_projection_requires_all_article_units_and_independent_reviews() -> Result<()> {
    let source = source()?;
    source.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter','Article',key))",
        [],
    )?;
    let dir = tempfile::tempdir()?;
    let ledger = dir.path();
    readings::fixture(&source, ledger, 0, &sequence(), None)?;
    readings::fixture(&source, ledger, 1, &outcome(), None)?;
    let mut request = args(ledger);
    let full = rebuild(&source, &request)?;
    assert!(
        projection::mount(&source, full)
            .err()
            .unwrap()
            .to_string()
            .contains("independent source")
    );
    request.unit.truncate(1);
    let scoped = rebuild(&source, &request)?;
    assert!(
        projection::mount(&source, scoped)
            .err()
            .unwrap()
            .to_string()
            .contains("missing governing")
    );
    Ok(())
}

#[test]
fn dependencies_bind_before_review_and_invalidate_only_their_closure() -> Result<()> {
    let source = source()?;
    let tmp = tempfile::tempdir()?;
    let ledger = tmp.path();
    let mut deps = json!({
        "heading":{"kind":"header","revision":"p1","units":[],"requires":[]},
        "page":{"kind":"reference","revision":"p2","units":[],"requires":["heading"]},
        "alias":{"kind":"identity","revision":"p3","units":[],"requires":["page"]},
        "rule":{"kind":"rule","revision":"p4","units":[],"requires":["alias"]},
        "article":{"kind":"context","revision":"p5","units":["a"],"requires":["rule"]}
    });
    let set = |d: &Value| fs::write(ledger.join("dependencies.json"), d.to_string());
    set(&deps)?;
    readings::fixture(&source, ledger, 0, &sequence(), None)?;
    readings::fixture(&source, ledger, 1, &outcome(), None)?;
    let mut request = args(ledger);
    let old = rebuild(&source, &request)?;
    request.unit.reverse();
    assert_eq!(
        serde_json::to_vec(&old)?,
        serde_json::to_vec(&rebuild(&source, &request)?)?
    );
    let units = source.units()?;
    let mut outside = deps.clone();
    outside["other"] = json!({"kind":"header","revision":"unrelated","units":["b"],"requires":[]});
    let mut only_a = args(ledger);
    only_a.unit.truncate(1);
    let scoped = rebuild(&source, &only_a)?;
    set(&outside)?;
    assert_eq!(
        rebuild(&source, &only_a)?.evidence_revision,
        scoped.evidence_revision
    );
    for key in ["heading", "page", "alias", "rule", "article"] {
        let mut changed = deps.clone();
        changed[key]["revision"] = json!("new");
        set(&changed)?;
        let inputs = Dependencies::load(ledger, &units)?;
        assert!(readings::replay(&source, &units, 0, ledger, &inputs, None).is_err());
        let (stable, _) = readings::replay(&source, &units, 1, ledger, &inputs, None)?;
        assert!(stable == old.manifest.reviews["b"]);
    }
    deps["alias"]["requires"] = json!(["missing"]);
    set(&deps)?;
    assert!(Dependencies::load(ledger, &units).is_err());
    fs::remove_file(ledger.join("dependencies.json"))?;
    assert!(rebuild(&source, &request).is_err());
    Ok(())
}

#[test]
fn historical_registry_reuses_only_unchanged_meanings_without_repinning() -> Result<()> {
    let source = source()?;
    let tmp = tempfile::tempdir()?;
    let ledger = tmp.path();
    let mut origin = Contract::current()?;
    let def = &mut origin.contract["definitions"][0];
    origin.instructions =
        origin
            .instructions
            .replacen(def["meaning"].as_str().unwrap(), "Old sign meaning", 1);
    def["meaning"] = json!("Old sign meaning");
    origin.digest = digest(&serde_json::to_vec(&origin.contract)?);
    let empty_dir = tempfile::tempdir()?;
    let empty = json!({"claims":[],"patterns":[],"changes":[],"flags":[],"none":true,"reason":"no_relevant_assertion"});
    let (proof, _) = readings::fixture(&source, empty_dir.path(), 0, &empty, Some(&origin))?;
    let result = readings::replay(
        &source,
        &source.units()?,
        0,
        empty_dir.path(),
        &Dependencies::default(),
        Some((&origin, &proof)),
    );
    assert!(result.err().unwrap().to_string().contains("empty review"));
    let mut old = Manifest {
        source_revision: source.revision.clone(),
        registry: origin.digest.clone(),
        policy: readings::policy(),
        contracts: BTreeMap::new(),
        dependencies: Dependencies::default(),
        reviews: BTreeMap::new(),
        records: BTreeMap::new(),
        withheld_dependents: BTreeSet::new(),
        disputed_pieces: BTreeMap::new(),
        index: BTreeMap::new(),
    };
    for (i, id, answer) in [(0, "a", sequence()), (1, "b", outcome())] {
        let (proof, entries) = readings::fixture(&source, ledger, i, &answer, Some(&origin))?;
        old.insert(id, proof, entries)?;
    }
    let units = source.units()?;
    let replay = |i, id: &str| {
        readings::replay(
            &source,
            &units,
            i,
            ledger,
            &old.dependencies,
            Some((&origin, &old.reviews[id])),
        )
    };
    assert!(
        replay(0, "a")
            .err()
            .unwrap()
            .to_string()
            .contains("changed definition: sign")
    );
    let (stable, entries) = replay(1, "b")?;
    assert!(stable == old.reviews["b"]);
    assert_ne!(stable.contract, registry::pin());
    let mut current = Manifest {
        source_revision: source.revision.clone(),
        registry: registry::pin().into(),
        policy: readings::policy(),
        contracts: BTreeMap::new(),
        dependencies: Dependencies::default(),
        reviews: BTreeMap::new(),
        records: BTreeMap::new(),
        withheld_dependents: BTreeSet::new(),
        disputed_pieces: BTreeMap::new(),
        index: BTreeMap::new(),
    };
    current.insert("b", stable, entries)?;
    let invalid = impact(&old, &current);
    assert_eq!(invalid.reviews, BTreeSet::from(["a"]));
    assert_eq!(invalid.proofs.len(), 1);
    assert_eq!(invalid.records.len(), 3);
    assert_eq!(invalid.index["to_sign"]["a"].len(), 2);
    assert!(!invalid.index.contains_key("to_result"));
    old.contracts.insert(origin.digest.clone(), origin);
    let mut request = args(ledger);
    let path = ledger.join("old.json");
    let previous = Snapshot {
        evidence_revision: revision(&old)?,
        manifest: old,
    };
    fs::write(&path, serde_json::to_vec(&previous)?)?;
    request.previous = Some(path);
    request.revision = Some(previous.evidence_revision.clone());
    assert!(rebuild(&source, &request).is_err());
    fs::rename(ledger.join(digest(b"a")), ledger.join("retained"))?;
    readings::fixture(&source, ledger, 0, &sequence(), None)?;
    let rebuilt = rebuild(&source, &request)?;
    assert_ne!(rebuilt.evidence_revision, previous.evidence_revision);
    assert_eq!(rebuilt.manifest.registry, registry::pin());
    assert!(rebuilt.manifest.reviews["b"] == previous.manifest.reviews["b"]);
    assert_eq!(rebuilt.manifest.index, previous.manifest.index);
    request.expect = request.revision.clone();
    assert!(rebuild(&source, &request).is_err());
    request.expect = None;
    request.revision = Some("not-the-pin".into());
    assert!(rebuild(&source, &request).is_err());
    Ok(())
}

#[test]
fn frozen_yield_requires_the_original_proof_even_with_unchanged_registry() -> Result<()> {
    let source = source()?;
    let units = source.units()?;
    let tmp = tempfile::tempdir()?;
    let ledger = tmp.path();
    let origin = Contract::current()?;
    let (mut proof, _) = readings::fixture(&source, ledger, 0, &sequence(), Some(&origin))?;
    let deps = Dependencies::default();
    assert!(readings::replay(&source, &units, 0, ledger, &deps, None).is_err());
    let (restored, _) =
        readings::replay(&source, &units, 0, ledger, &deps, Some((&origin, &proof)))?;
    assert!(proof == restored);
    proof.audit = Value::Null;
    assert!(readings::replay(&source, &units, 0, ledger, &deps, Some((&origin, &proof))).is_err());
    Ok(())
}

#[test]
fn ordered_anchors_survive_editorial_and_processing_changes() -> Result<()> {
    let source = source()?;
    let collect = |answer: &Value| -> Result<_> {
        let tmp = tempfile::tempdir()?;
        let ledger = tmp.path();
        let (_, entries) = readings::fixture(&source, ledger, 0, answer, None)?;
        let file = ledger.join(digest(b"a")).join("gpt.json");
        let mut receipt: Value = load(&file)?;
        receipt["message"]["timestamp"] = json!(99);
        fs::write(file, receipt.to_string())?;
        let (proof, after) = readings::replay(
            &source,
            &source.units()?,
            0,
            ledger,
            &Dependencies::default(),
            None,
        )?;
        assert_eq!(entries, after);
        Ok((proof, after))
    };
    let mut a = sequence();
    let (first, entries) = collect(&a)?;
    a["claims"].as_array_mut().unwrap().reverse();
    a["patterns"][0]["indices"] = json!([1, 0]);
    let (second, shuffled) = collect(&a)?;
    assert!(first != second);
    assert_eq!(entries, shuffled);
    a["patterns"][0]["indices"] = json!([0, 1]);
    let (_, reversed) = collect(&a)?;
    assert_ne!(entries, reversed);
    assert_eq!(
        entries.keys().filter(|k| reversed.contains_key(*k)).count(),
        2
    );
    Ok(())
}

#[test]
#[ignore = "requires HB_BOOK and HB_CLI; controlled receipts only"]
fn book_cli() -> Result<()> {
    let cli = std::env::var_os("HB_CLI").context("HB_CLI")?;
    let book = std::env::var_os("HB_BOOK").context("HB_BOOK")?;
    let tmp = tempfile::tempdir()?;
    let ledger = tmp.path();
    let a =
        "home-physician:1892:u:06b42c3c61e9d5c6a2986a913df79deb1f21c809ef9dac1c3ab3f4ebbb0290cf";
    let b =
        "home-physician:1892:u:1a6c04c0446e50f3150aa8d5a737866ea73c4e5616c7f063d02f321b5fc855ec";
    let invoke = |cmd: &str, args: &[&str], success: bool| -> Result<Value> {
        let out = Command::new(&cli)
            .arg(cmd)
            .arg(&book)
            .arg("--ledger")
            .arg(ledger)
            .args(args)
            .output()?;
        assert_eq!(
            out.status.success(),
            success,
            "{} {}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        if out.stdout.is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let mut sign = answer(
        json!({"relation":"sign","from_condition":cite("a fracture of the thigh",2),"to_sign":cite("the position of the foot",1)}),
        "A characteristic sign of",
    );
    sign["claims"][0]["qualifiers"] = json!([{"target":"claim","kind":"characteristic","value":null,"evidence":cite("characteristic",1)}]);
    let result = answer(
        json!({"relation":"outcome","from_condition":cite("The dislocation",1),"to_result":cite("the displacement of the head of the bone upward and forward, so that it rests in the groin",1)}),
        "results in",
    );
    for (id, data) in [(a, sign), (b, result)] {
        let binding = invoke("readings", &["--unit", id, "--bindings"], true)?;
        let dir = Path::new(binding["directory"].as_str().unwrap());
        fs::create_dir(dir)?;
        for (family, binding) in binding["bindings"].as_object().unwrap() {
            let answer = if id == a && family == "glm" {
                json!({"reason":"no_relevant_assertion","none":true,"flags":[],"changes":[],"claims":[],"patterns":[]})
            } else {
                data.clone()
            };
            fs::write(dir.join(format!("{family}.started")), binding.to_string())?;
            let message = crate::graph::transport::synthetic(
                binding["provider"].as_str().unwrap(),
                binding["model"].as_str().unwrap(),
                &answer.to_string(),
            )?;
            fs::write(
                dir.join(format!("{family}.json")),
                json!({"binding":binding,"message":message}).to_string(),
            )?;
        }
    }
    let args = ["--unit", a, "--unit", b];
    let pending = invoke("freeze", &args, false)?;
    assert_eq!(pending["reusable"], json!([b]));
    let card = invoke("adjudicate", &["--unit", a], true)?;
    assert_eq!(card["context"].as_array().unwrap().len(), 15);
    let evidence: Vec<_> = card["highlights"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| &v["citation"])
        .collect();
    let decision = ledger.join("decision");
    fs::write(&decision,json!({"reviewer":"offline control","proof":card["proof"],"rationale":"Scan 883 names the sign, not its frequency.","evidence":evidence,"disposition":{"select":{"candidate":card["card"],"support":{"entailment":"Foot position is named a sign of thigh fracture.","qualifications":"Characteristic only."}}}}).to_string())?;
    invoke(
        "adjudicate",
        &["--unit", a, "--decision", decision.to_str().unwrap()],
        true,
    )?;
    let first = invoke("freeze", &args, true)?;
    let rev = first["evidence_revision"].as_str().unwrap();
    let second = invoke("freeze", &["--unit", b, "--unit", a, "--expect", rev], true)?;
    assert_eq!(first, second);
    let records = first["manifest"]["records"].as_object().unwrap();
    assert_eq!(records.len(), 2);
    for record in records.values() {
        let v = &record["value"];
        println!(
            "{}: {}",
            v["object"][0]["span"]["scan"], v["object"][0]["quote"]
        );
        assert_eq!(
            v["object"][0]["span"]["scan"],
            if v["relation"] == "sign" { 883 } else { 933 }
        );
    }
    // A change to an actual adjudication changes its proof, not the claim.
    let record = fs::read_dir(ledger.join(digest(a.as_bytes())).join("reviews"))?
        .next()
        .context("missing decision")??
        .path();
    let original = fs::read(&record)?;
    let mut changed: Value = serde_json::from_slice(&original)?;
    changed["decision"]["reviewer"] = json!("second offline reviewer");
    fs::write(&record, changed.to_string())?;
    let edited = invoke("freeze", &args, true)?;
    assert_ne!(edited["evidence_revision"], first["evidence_revision"]);
    assert_eq!(edited["manifest"]["index"], first["manifest"]["index"]);
    for (id, original) in records {
        assert_eq!(
            edited["manifest"]["records"][id]["value"],
            original["value"]
        );
    }
    changed["decision"]["proof"] = json!("stale");
    fs::write(&record, changed.to_string())?;
    let stale_decision = invoke("freeze", &args, false)?;
    assert_eq!(stale_decision["errors"][a], "stale review decision");
    fs::write(&record, original)?;
    let snapshot = ledger.join("previous");
    fs::write(&snapshot, first.to_string())?;
    fs::remove_file(ledger.join(digest(a.as_bytes())).join("gpt.started"))?;
    let failed = invoke(
        "freeze",
        &[
            "--unit",
            a,
            "--unit",
            b,
            "--previous",
            snapshot.to_str().unwrap(),
            "--revision",
            rev,
        ],
        false,
    )?;
    assert_eq!(failed["invalidated"]["reviews"], json!([a]));
    assert_eq!(failed["reusable"], json!([b]));
    println!("{rev}: two identical rebuilds; stale start invalidates one review");
    Ok(())
}

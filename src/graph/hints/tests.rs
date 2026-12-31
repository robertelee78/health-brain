use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};

// A split followed by a join. A real quote from the same unit can still
// belong to the wrong original passage.
fn source() -> Result<Source> {
    let db = rusqlite::Connection::open_in_memory()?;
    db.execute_batch(
        r#"CREATE TABLE page(scan,body); INSERT INTO page VALUES(1,'FalseTrueNext');
        CREATE TABLE node(id,unit); INSERT INTO node VALUES (1,'a'),(2,'b');
        CREATE TABLE alias(passage,id); INSERT INTO alias VALUES ('p',1),('p',2),('q',2);
        CREATE TABLE evidence(kind,key,record);
        INSERT INTO evidence VALUES ('unit','a',
        '{"id":"a","path":[],"role":"text","scoped":true,"unresolved":[],"pieces":[
        {"passage":"p","segment":1,"span":{"scan":1,"start":0,"end":5}}]}'),
        ('unit','b',
        '{"id":"b","path":[],"role":"text","scoped":true,"unresolved":[],"pieces":[
        {"passage":"p","segment":2,"span":{"scan":1,"start":5,"end":9}},
        {"passage":"q","segment":1,"span":{"scan":1,"start":9,"end":13}}]}');"#,
    )?;
    Ok(Source {
        db,
        revision: "r".into(),
    })
}

const DATA: &[u8] = br#"{"id":"q","modern":["croup"],"ask":[],"gist":"Next"}
{"id":"p","modern":["croup","croup"],"ask":["Which?"],"gist":"Comparison"}"#;

fn inventory() -> Inventory {
    Inventory {
        revision: "r".into(),
        inputs: Inputs {
            hints: inventory::Source {
                path: "hints.jsonl".into(),
                bytes: DATA.len(),
                sha256: format!("{:x}", Sha256::digest(DATA)),
            },
        },
        hint_lines: [("p".into(), 2), ("q".into(), 1)].into(),
    }
}

fn review(source: &Source) -> Result<Review> {
    Ok(Review {
        passage: "p".into(),
        kind: Kind::Modern,
        ordinal: 2,
        text: "croup".into(),
        reviewer: "editor".into(),
        rationale: "Index only the true variant here".into(),
        evidence: vec![source.evidence("b")?.remove(0)],
    })
}

#[test]
fn shared_alias_cannot_merge_or_rank_variants_or_leak_review_to_another_ordinal() -> Result<()> {
    let source = source()?;
    let ledger = reconcile(&source, inventory(), DATA, &[], Some("CROUP"))?;
    let lookup = serde_json::to_value(ledger)?;
    assert!(lookup.get("passage_aliases").is_none());
    assert_eq!(lookup["sets"][0]["passage"], "q");
    assert_eq!(lookup["sets"][1]["passage"], "p");
    assert_eq!(lookup["coverage"]["passage_only"], 6);
    for set in lookup["sets"].as_array().unwrap() {
        for hint in set["hints"].as_array().unwrap() {
            assert_eq!(hint["scope"], "passage_only");
            assert!(hint.get("unit").is_none());
        }
    }
    let reviews = [review(&source)?];
    let ledger = reconcile(&source, inventory(), DATA, &reviews, None)?;
    assert_eq!(ledger.coverage.reviewed_unit, 1);
    let hints = serde_json::to_value(&ledger.sets[1].hints)?;
    assert_eq!(hints[0]["scope"], "passage_only");
    assert_eq!(hints[1]["unit"], "b");
    assert_eq!(hints[1]["review"]["evidence"][0]["quote"], "True");
    assert_eq!(hints[2]["kind"], "ask");
    assert_eq!(hints[3]["kind"], "gist");
    assert_eq!(hints[3]["scope"], "passage_only");
    Ok(())
}

#[test]
fn reject_wrong_passage_or_variant_stale_and_unbound_reviews_even_outside_lookup() -> Result<()> {
    let source = source()?;
    let reject = |reviews: &[Review]| {
        assert!(reconcile(&source, inventory(), DATA, reviews, Some("absent")).is_err());
    };
    reject(&[review(&source)?, review(&source)?]);
    let mut r = review(&source)?;
    r.evidence = vec![source.evidence("b")?.remove(1)];
    reject(&[r]);
    let mut r = review(&source)?;
    r.evidence.extend(source.evidence("a")?);
    reject(&[r]);
    let original = serde_json::to_value(review(&source)?)?;
    for (key, value) in [
        ("ordinal", json!(0)),
        ("text", json!("replacement")),
        ("reviewer", json!(" ")),
        ("rationale", json!("")),
        ("evidence", json!([])),
    ] {
        let mut input = original.clone();
        input[key] = value;
        reject(&[serde_json::from_value(input)?]);
    }
    for key in ["quote", "revision"] {
        let mut input = original.clone();
        input["evidence"][0][key] = json!("croup");
        reject(&[serde_json::from_value(input)?]);
    }
    for key in ["claim", "identity", "ingredient", "code", "unit"] {
        let mut input = original.clone();
        input[key] = json!("unreviewed");
        assert!(serde_json::from_value::<Review>(input).is_err());
    }
    Ok(())
}

#[test]
fn reject_missing_set_and_inconsistent_navigation() -> Result<()> {
    let source = source()?;
    let first = DATA.split(|&b| b == b'\n').next().unwrap();
    assert!(reconcile(&source, inventory(), first, &[], None).is_err());
    source.db.execute("DELETE FROM alias WHERE id=1", [])?;
    assert!(reconcile(&source, inventory(), DATA, &[], None).is_err());
    Ok(())
}

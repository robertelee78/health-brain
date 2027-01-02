use super::*;

#[test]
fn conditional_signs_keep_the_governing_clause_and_occurrence() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE page(scan,body); CREATE TABLE evidence(kind,key,record);")?;
    let text = "Café. If the chill returns, the pulse is weak and the skin becomes cold. If thirst returns, the pulse is slow and irregular.";
    db.execute("INSERT INTO page VALUES(1,?)", [text])?;
    let unit = serde_json::json!({"id":"u","path":["Chapter","Condition"],"role":"text",
        "scoped":true,"unresolved":[],"pieces":[{"passage":"p","segment":1,
        "span":{"scan":1,"start":0,"end":text.chars().count()}}]});
    db.execute(
        "INSERT INTO evidence VALUES('unit','u',?)",
        [unit.to_string()],
    )?;
    let s = Source {
        db,
        revision: "test".into(),
    };
    let u = s.unit("u")?;
    let cite = |word: &str| {
        let start = text.find(word).unwrap();
        s.anchor(&u, start..start + word.len())
    };
    let mut c = Claim {
        relation: Relation::Sign,
        subject: cite("the chill returns")?,
        predicate: cite("is weak")?,
        object: cite("the pulse is weak")?,
        qualifiers: vec![Qualifier {
            target: Target::Claim,
            detail: Detail::Condition,
            evidence: cite("If the chill returns")?,
        }],
    };
    c.validate(&s)?;
    c.check_source_review(&s)?;
    assert!(c.check_support(&s).is_err());
    let extended = text.replace("cold.", "cold; except in infants.");
    s.db.execute("UPDATE page SET body=?", [&extended])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [extended.chars().count()],
    )?;
    assert!(c.check_source_review(&s).is_err());
    s.db.execute("UPDATE page SET body=?", [text])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.chars().count()],
    )?;
    c.predicate = cite("becomes")?;
    assert!(c.check_source_review(&s).is_err());
    c.object = cite("the skin becomes cold")?;
    c.check_source_review(&s)?;
    for bad in ["If thirst returns", "the chill returns", "If the chill"] {
        c.qualifiers[0].evidence = cite(bad)?;
        assert!(c.check_source_review(&s).is_err());
    }
    c.qualifiers.clear();
    assert!(c.check_source_review(&s).is_err());
    c.qualifiers.push(Qualifier {
        target: Target::Claim,
        detail: Detail::Condition,
        evidence: cite("If thirst returns")?,
    });
    c.subject = cite("thirst returns")?;
    c.predicate = cite("is slow")?;
    c.object = cite("the pulse is slow")?;
    assert!(c.check_source_review(&s).is_err());
    Ok(())
}

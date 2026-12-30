use super::*;
use crate::graph::claims;

fn cite(s: &str) -> Value {
    json!([{"where":"target","quote":s,"occurrence":1}])
}
fn q(kind: &str, value: Value, text: &str) -> Value {
    json!({"kind":kind,"target":"claim","value":value,"evidence":cite(text)})
}
fn pair(text: &str, predicate: &str, qualifiers: Value, reverse: bool) -> Result<Value> {
    let source = fixture()?;
    source.db.execute("UPDATE page SET body=?", [text])?;
    source.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.chars().count()],
    )?;
    let units = source.units()?;
    let w = Window::new(&source, &units, 0)?;
    let mut data = sign();
    let entry = &mut data["claims"][0];
    entry["predicate"] = cite(predicate);
    entry["qualifiers"] = qualifiers;
    if reverse {
        entry["edge"]["from_condition"] = cite("X");
        entry["edge"]["to_sign"] = cite("Y");
    }
    let answers = [&data, &data].map(|input| {
        Reading::deserialize(input)
            .unwrap()
            .normalize(&w)
            .unwrap()
            .entries
    });
    let mut cmp = compare("u".into(), "r".into(), answers.map(Audit::claims));
    cmp.check_support(&source)?;
    let dir = tempfile::tempdir()?;
    cmp.review(&source, dir.path())?;
    let output = serde_json::to_value(&cmp)?;
    let proposal = cmp
        .verified
        .values()
        .next()
        .unwrap_or_else(|| &cmp.disputed.values().next().unwrap()[0]);
    let batch = json!({"schema":2,"contract":registry::pin(),"claims":[proposal],"patterns":[]});
    let file = dir.path().join("proposals.json");
    std::fs::write(&file, serde_json::to_vec(&batch)?)?;
    let export = claims::inspect(&source, &file);
    if cmp.verified.is_empty() {
        let reason = export.err().expect("unsupported export").to_string();
        assert_eq!(
            output["cards"]
                .as_object()
                .unwrap()
                .values()
                .next()
                .unwrap()["reasons"][0]["detail"],
            reason
        );
        assert_eq!(output["status"], "pending_review");
    } else {
        assert_eq!(export?.claims.len(), 1);
    }
    Ok(output)
}
fn passed(output: Value) -> bool {
    output["status"] == "complete"
}

#[test]
fn mirrored_syntax_has_one_direction_even_on_agreement() -> Result<()> {
    for (text, p) in [
        ("X is a symptom of Y", "is a symptom of"),
        ("Y presents with X", "presents with"),
    ] {
        assert!(passed(pair(text, p, json!([]), false)?));
        assert!(!passed(pair(text, p, json!([]), true)?));
    }
    assert!(!passed(pair(
        "Y. Z presents with X",
        "presents with",
        json!([]),
        false
    )?));
    Ok(())
}
#[test]
fn ambiguous_negation_cannot_be_silently_dropped() -> Result<()> {
    for phrase in ["isn't", "isn’t", "cannot be"] {
        assert!(!passed(pair(
            &format!("X {phrase} a symptom of Y"),
            "a symptom of",
            json!([]),
            false
        )?));
    }
    assert!(!passed(pair(
        "Y presents with X with the exception of infants",
        "presents with",
        json!([]),
        false
    )?));
    Ok(())
}

#[test]
fn characteristic_and_class_are_not_frequency() -> Result<()> {
    let t = "X is a characteristic sign of Y";
    let p = "is a characteristic sign of";
    let c = q("characteristic", Value::Null, "characteristic");
    assert!(passed(pair(t, p, json!([c]), false)?));
    assert!(!passed(pair(
        t,
        p,
        json!([c, q("frequency", json!("usual"), "characteristic")]),
        false
    )?));
    for class in ["Each variety", "All the symptoms"] {
        assert!(!passed(pair(
            &format!("{class} of Y presents with X"),
            "presents with",
            json!([q("frequency", json!("always"), class)]),
            false
        )?));
    }
    Ok(())
}
#[test]
fn omission_wrong_occurrence_and_inherited_exception() -> Result<()> {
    let t = "X is usually absent in Y except on Sundays";
    let p = "absent in";
    let usual = q("frequency", json!("usual"), "usually");
    let neg = q("polarity", json!("negative"), "absent");
    let exception = q("exception", Value::Null, "except on Sundays");
    assert!(passed(pair(t, p, json!([usual, neg, exception]), false)?));
    for qs in [
        json!([neg, exception]),
        json!([usual, exception]),
        json!([usual, neg]),
    ] {
        assert!(!passed(pair(t, p, qs, false)?));
    }
    assert!(!passed(pair(
        &format!("Usually so. usually gone. {t}"),
        p,
        json!([usual, neg, exception]),
        false
    )?));
    let scope = q("inherited_scope", Value::Null, "Y");
    assert!(passed(pair(
        "Y. It presents with X",
        "presents with",
        json!([scope]),
        false
    )?));
    assert!(!passed(pair(
        "Y. It presents with X",
        "presents with",
        json!([q("inherited_scope", Value::Null, "It")]),
        false
    )?));
    Ok(())
}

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
    let mut data = sign();
    let entry = &mut data["claims"][0];
    entry["predicate"] = cite(predicate);
    entry["qualifiers"] = qualifiers;
    if reverse {
        entry["edge"]["from_condition"] = cite("X");
        entry["edge"]["to_sign"] = cite("Y");
    }
    review(&source, 0, data)
}

fn review(source: &Source, index: usize, data: Value) -> Result<Value> {
    let units = source.units()?;
    let w = Window::new(source, &units, index)?;
    let answers = [&data, &data].map(|input| {
        Reading::deserialize(input)
            .unwrap()
            .normalize(&w)
            .unwrap()
            .entries
    });
    let mut cmp = compare(
        units[index].id.clone(),
        "r".into(),
        answers.map(Audit::claims),
    );
    cmp.check_support(source, false)?;
    let dir = tempfile::tempdir()?;
    cmp.review(&w, dir.path())?;
    let output = serde_json::to_value(&cmp)?;
    let proposal = cmp
        .verified
        .values()
        .next()
        .unwrap_or_else(|| &cmp.disputed.values().next().unwrap()[0]);
    let batch = json!({"schema":2,"contract":registry::pin(),"claims":[proposal],"patterns":[]});
    let file = dir.path().join("proposals.json");
    std::fs::write(&file, serde_json::to_vec(&batch)?)?;
    let export = claims::inspect(source, &file);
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
fn frequency_is_not_degree_modality_or_polarity() -> Result<()> {
    let text = "X is a frequent sign of Y";
    let p = "is a frequent sign of";
    let f = q("frequency", json!("frequent"), "frequent");
    assert!(passed(pair(text, p, json!([f]), false)?));
    assert!(!passed(pair(text, p, json!([]), false)?));
    let degree = q("degree", Value::Null, "frequent");
    for qs in [
        json!([degree]),
        json!([f, degree]),
        json!([f, q("degree", Value::Null, "frequent sign")]),
    ] {
        assert!(!passed(pair(text, p, qs, false)?));
    }

    let text = "X is usually absent in Y";
    let neg = q("polarity", json!("negative"), "absent");
    let usual = q("frequency", json!("usual"), "usually");
    let modal = q("modality", json!("asserted"), "usually");
    for qs in [
        json!([modal, neg]),
        json!([usual, modal, neg]),
        json!([usual, q("polarity", json!("negative"), "usually absent")]),
        json!([q("frequency", json!("usual"), "usually absent"), neg]),
    ] {
        assert!(!passed(pair(text, "absent in", qs, false)?));
    }
    assert!(passed(pair(
        "Z usually shows A, but Y may present with X",
        "may present with",
        json!([q("modality", json!("possible"), "may")]),
        false,
    )?));
    Ok(())
}

fn recipe(rows: &[(&str, &str)], relation: &str, qs: Value) -> Result<Value> {
    let source = fixture()?;
    let target = rows.len() - 1;
    for (n, (article, body)) in rows.iter().enumerate() {
        let scan = n + 1;
        let id = format!("u{scan}");
        let record = json!({"id":id, "path":["chapter",article], "role":"text",
            "unresolved":[], "scoped":true, "pieces":[{"passage":id, "segment":1,
                "span":{"scan":scan,"start":0,"end":body.chars().count()}}]});
        if n == 0 {
            source.db.execute("UPDATE page SET body=?", [body])?;
            source.db.execute(
                "UPDATE evidence SET key=?,record=?",
                [id, record.to_string()],
            )?;
        } else {
            source.db.execute(
                "INSERT INTO page VALUES(?,?)",
                rusqlite::params![scan, body],
            )?;
            source.db.execute(
                "INSERT INTO evidence VALUES('unit',?,?)",
                [id, record.to_string()],
            )?;
        }
    }
    let mut data = sign();
    let (to, predicate) = if relation == "ingredient" {
        ("to_ingredient", "contains")
    } else {
        ("to_step", "requires")
    };
    data["claims"][0] = json!({"edge":{"relation":relation,"from_formulation":cite("Y"),(to):cite("X")},
        "predicate":cite(predicate),"qualifiers":qs});
    review(&source, target, data)
}

#[test]
fn conditions_need_the_governing_clause_and_occurrence() -> Result<()> {
    let condition = q("condition", Value::Null, "If warm");
    let rows = [("a", "If warm, Y contains X.")];
    assert!(passed(recipe(&rows, "ingredient", json!([condition]))?));
    for qs in [
        json!([]),
        json!([q("condition", Value::Null, "If")]),
        json!([q("modality", json!("conditional"), "If warm")]),
    ] {
        assert!(!passed(recipe(&rows, "ingredient", qs)?));
    }
    let rows = [("a", "If warm, rest. If warm, Y contains X.")];
    assert!(!passed(recipe(&rows, "ingredient", json!([condition]))?));
    let rows = [("a", "Y requires X only when warm.")];
    assert!(!passed(recipe(&rows, "administration", json!([]))?));
    assert!(passed(recipe(
        &rows,
        "administration",
        json!([q("condition", Value::Null, "only when warm")])
    )?));
    Ok(())
}

#[test]
fn an_uncited_condition_across_pieces_is_not_an_unqualified_direction() -> Result<()> {
    for (before, after) in [
        (
            "If warm, prepare the following.",
            "| Salt | One part |\nMix Y with X.",
        ),
        ("Mix Y with X", "only if warm."),
        ("Mix Y with X", "If warm, rest."),
    ] {
        let source = fixture()?;
        source.db.execute("UPDATE page SET body=?", [before])?;
        source.db.execute("INSERT INTO page VALUES(2,?)", [after])?;
        let pieces = json!([
            {"passage":"p","segment":1,"span":{"scan":1,"start":0,"end":before.chars().count()}},
            {"passage":"p","segment":2,"span":{"scan":2,"start":0,"end":after.chars().count()}}
        ]);
        source.db.execute(
            "UPDATE evidence SET record=json_set(record,'$.pieces',json(?))",
            [pieces.to_string()],
        )?;
        let mut data = sign();
        data["claims"][0] = json!({"edge":{"relation":"preparation_step","from_formulation":cite("Y"),"to_step":cite("X")},
            "predicate":cite("Mix"),"qualifiers":[]});
        assert_eq!(passed(review(&source, 0, data)?), after == "If warm, rest.");
    }
    Ok(())
}

#[test]
fn possible_inherited_conditions_block_but_do_not_spread_to_neighbors() -> Result<()> {
    for (relation, text) in [
        ("ingredient", "Y contains X."),
        ("administration", "Y requires X."),
        ("preparation_step", "Y requires X."),
    ] {
        for intro in [
            "If warm, use the following.",
            "If warm, use this.",
            "When cool, prepare as follows:",
            "If warm;",
        ] {
            let rows = [
                ("a", intro),
                ("a", "1. Measure water."),
                ("a", "| Salt | One part |"),
                ("a", text),
            ];
            assert!(!passed(recipe(&rows, relation, json!([]))?));
        }
        let rows = [
            ("a", "If warm, use the following."),
            ("b", "| Water | Two parts |"),
            ("b", text),
        ];
        assert!(passed(recipe(&rows, relation, json!([]))?));
        let rows = [
            ("a", "If warm, use the following."),
            ("a", "A different topic begins."),
            ("a", text),
        ];
        assert!(passed(recipe(&rows, relation, json!([]))?));
    }
    for text in [
        "If wet, rest. Y contains X.",
        "Y contains X, but if cold, rest.",
    ] {
        assert!(passed(recipe(&[("a", text)], "ingredient", json!([]))?));
    }
    Ok(())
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

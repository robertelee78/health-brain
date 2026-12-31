use super::super::readings::digest;
use super::*;
use rusqlite::{Connection, params};

pub(in crate::graph) fn snapshot(claims: Vec<Value>) -> Result<Snapshot> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE evidence(kind,key,record); CREATE TABLE page(scan,body);
        INSERT INTO page VALUES(1,'É Tea calms cough.'),(2,'After meals.'),(3,'Avoid Milk in youth.'),(4,'Tea calms cough.');")?;
    for (id, path, spans) in [
        ("a", vec!["Health", "Care"], vec![(1, 18), (2, 12)]),
        ("b", vec!["Health", "Care", "Exceptions"], vec![(3, 20)]),
        ("c", vec!["Other", "Care"], vec![(4, 16)]),
    ] {
        let pieces = spans.into_iter().map(|(scan,end)| json!({"passage":"p","segment":1,"span":{"scan":scan,"start":0,"end":end}})).collect::<Vec<_>>();
        let unit = json!({"id":id,"path":path,"role":"text","unresolved":[],"scoped":true,"pieces":pieces});
        db.execute(
            "INSERT INTO evidence VALUES('unit',?,?)",
            params![id, unit.to_string()],
        )?;
    }
    Snapshot::bind(
        Source {
            db,
            revision: "r".into(),
        },
        claims.into_iter().map(Unique).collect(),
    )
}

fn span(unit: &str, scan: usize, start: usize, quote: &str) -> Value {
    json!({"piece":if unit == "c" {1} else {scan},"unit":unit,"scan":scan,"start":start,"end":start+quote.chars().count(),"quote":quote})
}

fn signed(mut body: Value) -> Value {
    body.as_object_mut().unwrap().remove("id");
    body["id"] = digest(&serde_json::to_vec(&body).unwrap()).into();
    body
}

pub(in crate::graph) fn remedy() -> Value {
    signed(json!({"revision":"r","relation":"relieves_symptom",
        "roles":{"from_remedy":[span("a",1,2,"Tea")], "to_symptom":[span("a",1,12,"cough")]},
        "predicate":[span("a",1,6,"calms")],
        "qualifiers":[{"kind":"timing","target":"relation","evidence":[span("a",2,0,"After meals")]}]}))
}

pub(in crate::graph) fn warning() -> Value {
    signed(json!({"revision":"r","relation":"contraindication",
        "roles":{"from_intervention":[span("b",3,6,"Milk")],"to_restriction":[span("b",3,11,"in youth")]},
        "predicate":[span("b",3,0,"Avoid")],"qualifiers":[]}))
}

fn args() -> Args {
    Args {
        db: PathBuf::new(),
        graph: PathBuf::new(),
        unit: "b".into(),
        term: None,
        relation: None,
        expand: None,
        offset: 0,
        limit: 1,
    }
}

#[test]
fn searches_qualifiers_without_transferring_a_neighbor_warning() -> Result<()> {
    let remedy = remedy();
    let snapshot = snapshot(vec![warning(), remedy.clone()])?;
    let mut request = args();
    request.term = Some("MEALS".into());
    request.relation = Some("relieves_symptom".into());
    let page = snapshot.query(&request)?;
    assert_eq!(page["total"], 1);
    assert_eq!(page["claims"][0]["id"], remedy["id"]);
    assert_eq!(page["claims"][0]["qualifiers"], remedy["qualifiers"]);
    assert_eq!(page["section_restrictions"][0]["id"], warning()["id"]);
    request.term = Some("%".into());
    assert_eq!(snapshot.query(&request)?["claims"], json!([]));
    assert_eq!(snapshot.query(&request)?["section_restrictions"], json!([]));
    let mut request = args();
    request.expand = Some(remedy["id"].as_str().unwrap().into());
    let expanded = snapshot.query(&request)?;
    assert_eq!(expanded["claims"][0], remedy);
    assert_eq!(expanded["context"][0]["quote"], "É Tea calms cough.");
    assert_eq!(expanded["context"][1]["quote"], "After meals.");
    assert_eq!(expanded["context"].as_array().unwrap().len(), 2);
    request.unit = "c".into();
    assert!(snapshot.query(&request).is_err());
    Ok(())
}

#[test]
fn pagination_is_in_source_order_with_per_article_piece_numbers() -> Result<()> {
    let other = signed(json!({"revision":"r","relation":"relieves_symptom",
        "roles":{"from_remedy":[span("c",4,0,"Tea")],"to_symptom":[span("c",4,10,"cough")]},
        "predicate":[span("c",4,4,"calms")],"qualifiers":[]}));
    let snapshot = snapshot(vec![warning(), other.clone(), remedy()])?;
    let mut request = args();
    let first = snapshot.query(&request)?;
    assert_eq!(first["claims"][0]["id"], remedy()["id"]);
    assert_eq!(first["next_offset"], 1);
    request.offset = 1;
    let second = snapshot.query(&request)?;
    assert_eq!(second["claims"][0]["id"], warning()["id"]);
    assert!(second["next_offset"].is_null());
    request.unit = "c".into();
    request.offset = 0;
    assert_eq!(snapshot.query(&request)?["claims"][0]["id"], other["id"]);
    Ok(())
}

#[test]
fn rejects_stale_ids_and_rehashed_invalid_anchors_even_outside_filter() -> Result<()> {
    assert_eq!(snapshot(vec![])?.query(&args())?["total"], 0);
    let mut stale = remedy();
    stale["qualifiers"] = json!([]);
    assert!(snapshot(vec![stale]).is_err());
    for (key, value) in [
        ("piece", json!(1)),
        ("start", json!(1)),
        ("quote", json!("Before meals")),
    ] {
        let mut claim = remedy();
        claim["qualifiers"][0]["evidence"][0][key] = value;
        assert!(snapshot(vec![warning(), signed(claim)]).is_err());
    }
    Ok(())
}

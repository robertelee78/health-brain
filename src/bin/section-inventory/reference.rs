//! Offline audit of the private question reference. Never hand this file to a reader.
use super::*;
use serde_json::{Value, json};

// Commit the commitment, not the questions, passages, answers or reviewer submissions.
const SEAL: &str = "034c26333394065b4b12ad88c979f6b73805b027874fd5b2770399d5f8c3a7ec";
const INDEXED: &str = "9611563ea568733470046e9dfd3348accead207bd0a0852535f7632e2fae436d";
const REQUIRED: &[&str] = &[
    "explanations",
    "distinguishing_signs",
    "relief_vs_care",
    "preparation",
    "stopping",
    "cross_page_warning",
    "table_scope",
    "unsupported",
];

fn hash(value: &Value) -> Result<String> {
    Ok(digest(&serde_json::to_vec(value)?))
}

fn list(v: &Value) -> Result<&[Value]> {
    v.as_array().map(Vec::as_slice).context("expected array")
}

fn text(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .context("missing text")
}

fn number(v: &Value) -> Result<usize> {
    Ok(v.as_u64().context("missing coordinate")?.try_into()?)
}

fn check_anchor(pieces: &[Value], a: &Value) -> Result<()> {
    let index = number(&a["piece"])?.checked_sub(1).context("zero piece")?;
    let p = pieces.get(index).context("missing source piece")?;
    let (start, end) = (number(&a["start"])?, number(&a["end"])?);
    let base = number(&p["start"])?;
    ensure!(
        a["unit"] == p["unit"]
            && a["scan"] == p["scan"]
            && base <= start
            && start < end
            && end <= number(&p["end"])?
            && text(&p["quote"])?
                .chars()
                .skip(start - base)
                .take(end - start)
                .eq(text(&a["quote"])?.chars()),
        "unbound quotation"
    );
    Ok(())
}

// Resolve the *entire* article, including subheadings and pieces on later scans.
fn article(db: &Connection, path: &[Value]) -> Result<Vec<Unit>> {
    let mut stmt = db.prepare("SELECT record FROM evidence WHERE kind='unit' AND json_extract(record,'$.path[0]')=?1 AND json_extract(record,'$.path[1]')=?2")?;
    let mut rows = stmt.query([text(&path[0])?, text(&path[1])?])?;
    let mut units: Vec<Unit> = Vec::new();
    while let Some(row) = rows.next()? {
        units.push(serde_json::from_str(row.get_ref(0)?.as_str()?)?);
    }
    units.sort_by_key(|u| (u.pieces[0].span.scan, u.pieces[0].span.start));
    Ok(units)
}

fn check_claims(pieces: &[Value], claims: &[Value], revision: &str) -> Result<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    for claim in claims {
        let mut body = claim.clone();
        let id = body
            .as_object_mut()
            .context("invalid claim")?
            .remove("id")
            .context("missing claim ID")?;
        ensure!(
            claim["revision"] == revision
                && hash(&body)? == id
                && ids.insert(text(&id)?.to_owned()),
            "stale or duplicate claim"
        );
        let roles = claim["roles"].as_object().context("missing roles")?;
        ensure!(
            roles.len() == 2
                && ["from_", "to_"]
                    .iter()
                    .all(|prefix| roles.keys().any(|k| k.starts_with(prefix))),
            "missing direction"
        );
        for spans in roles
            .values()
            .chain([&claim["predicate"]])
            .chain(list(&claim["qualifiers"])?.iter().map(|q| &q["evidence"]))
        {
            ensure!(!list(spans)?.is_empty(), "empty citation");
            for a in list(spans)? {
                check_anchor(pieces, a)?;
            }
        }
    }
    Ok(ids)
}

pub(super) fn verify(db: &Connection, previous: &Inventory, bytes: &[u8]) -> Result<()> {
    ensure!(
        digest(bytes) == INDEXED,
        "not the approved reference snapshot"
    );
    let indexed: Value = serde_json::from_slice(bytes)?;
    let packet = &indexed["reference"];
    ensure!(hash(packet)? == SEAL, "changed reference");
    let mut behaviors = BTreeSet::new();
    let archive = &packet["archive"];
    let plan = &archive["plan.json"];
    let plan_id = hash(plan)?;
    let source = &archive["source.json"];
    let final_review = &packet["final"];
    ensure!(
        plan["book_sha256"] == BOOK_1892
            && plan["revision"] == previous.revision
            && hash(source)? == plan["source_digest"],
        "wrong edition or source"
    );
    for (input, review, key) in [
        ("source-draft.json", "owner-review.json", "draft"),
        ("owner-review.json", "owner-revisions.json", "parent"),
        ("plain-answers.json", "owner-revisions.json", "answers"),
    ] {
        ensure!(
            hash(&archive[input])? == archive[review][key],
            "unbound review"
        );
    }
    let mut excluded = previous.excluded_articles.clone();
    let mut scans = BTreeSet::new();
    for section in &previous.sections {
        excluded.insert(section.article.clone());
        scans.extend(
            section
                .units
                .iter()
                .flat_map(|u| u.pieces.iter().map(|p| p.span.scan)),
        );
    }
    let mut count = 0;
    let mut pages = 0;
    let mut units = 0;
    let mut claims = 0;
    let mut gaps = 0;
    let mut empty = 0;
    for (key, split) in plan["split"].as_object().context("missing split")? {
        ensure!(
            matches!(text(split)?, "development" | "held_out"),
            "invalid split"
        );
        let pieces = list(&source[key])?;
        let path = list(&pieces.first().context("empty article")?["path"])?;
        ensure!(
            path.len() >= 2 && excluded.insert([text(&path[0])?.into(), text(&path[1])?.into()]),
            "previously used context"
        );
        let section = article(db, path)?;
        let mut local = BTreeSet::new();
        let mut i = 0;
        for (unit, ctx) in section
            .iter()
            .zip(context(db, &previous.revision, &section)?)
        {
            text(&final_review["disposition"][&unit.id])?;
            units += 1;
            for (piece, e) in unit.pieces.iter().zip(ctx.evidence) {
                let s = &piece.span;
                local.insert(s.scan);
                ensure!(
                    pieces.get(i)
                        == Some(
                            &json!({"piece":i+1,"unit":unit.id,"path":unit.path,"passage":piece.passage,"segment":piece.segment,"scan":s.scan,"start":s.start,"end":s.end,"quote":e.quote})
                        ),
                    "wrong piece or reading order"
                );
                i += 1;
            }
        }
        ensure!(
            i == pieces.len() && scans.is_disjoint(&local),
            "incomplete or overlapping section"
        );
        pages += local.len();
        scans.extend(local);
        let start = &archive[format!("{key}.started")];
        let receipt = &archive[format!("{key}.receipt")];
        ensure!(
            start["plan"] == plan_id
                && receipt["started"] == hash(start)?
                && hash(receipt)? == final_review["review"]["verification"][key]
                && receipt["models"] == json!([["zai", "glm-5.4"]])
                && receipt["rc"] == 0
                && list(&receipt["calls"])?.len() == 1
                && receipt["accepted"] == json!([receipt["calls"][0]["id"]]),
            "unbound independent review"
        );
        let ids = check_claims(
            pieces,
            list(&final_review["claims"][key])?,
            &previous.revision,
        )?;
        claims += ids.len();
        let mut used = BTreeSet::new();
        let cases = list(&final_review["cases"][key])?;
        let questions = list(&plan["questions"][key])?;
        let answers = list(&archive["plain-answers.json"][key])?;
        let labels = list(&indexed["coverage"][key])?;
        ensure!(
            cases.len() == questions.len()
                && cases.len() == answers.len()
                && cases.len() == labels.len(),
            "missing answer"
        );
        for (j, case) in cases.iter().enumerate() {
            ensure!(case["question"] == questions[j], "changed question");
            text(&answers[j])?;
            text(&case["forbidden"])?;
            for id in list(&case["required"])? {
                used.insert(text(id)?.to_owned());
            }
            for context in list(&case["context"])? {
                ensure!((1..=i).contains(&number(context)?), "unknown context");
            }
            let label = text(&labels[j])?;
            let required = list(&case["required"])?;
            ensure!(
                required.is_empty() == (label == "unsupported"),
                "misclassified support"
            );
            if label == "cross_page_warning" {
                let mut pages = BTreeSet::new();
                let mut warning = false;
                for claim in list(&final_review["claims"][key])? {
                    if required.contains(&claim["id"]) {
                        warning |=
                            matches!(text(&claim["relation"])?, "contraindication" | "caution");
                        for anchor in list(&claim["predicate"])? {
                            pages.insert(number(&anchor["scan"])?);
                        }
                    }
                }
                ensure!(warning && pages.len() > 1, "missing cross-page warning");
            }
            behaviors.insert(label);
            empty += usize::from(required.is_empty());
            count += 1;
        }
        ensure!(used == ids, "unbound question or claim");
        for gap in list(&final_review["gaps"][key])? {
            text(&gap["reason"])?;
            for a in list(&gap["citations"])? {
                check_anchor(pieces, a)?;
            }
            gaps += 1;
        }
    }
    ensure!(
        (5..=15).contains(&pages) && REQUIRED.iter().all(|label| behaviors.contains(label)),
        "incomplete coverage"
    );
    println!(
        "reference={SEAL} index={INDEXED} behaviors={} pages={pages} units={units} questions={count} unsupported={empty} claims={claims} gaps={gaps}",
        behaviors.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequency_negation_and_possibility_have_independent_evidence() {
        let pieces = [json!({"unit":"a","scan":1,"start":0,"end":53,
            "quote":"Ague usually does not cause rash but may cause fever."})];
        let anchor = |start, end, quote: &str| json!({"piece":1,"unit":"a","scan":1,"start":start,"end":end,"quote":quote});
        let negative = json!({
            "revision":"edition","relation":"attributed_cause",
            "roles":{"from_cause":[anchor(0,4,"Ague")],"to_effect":[anchor(28,32,"rash")]},
            "predicate":[anchor(22,27,"cause")],
            "qualifiers":[
                {"kind":"frequency","target":"relation","evidence":[anchor(5,12,"usually")]},
                {"kind":"polarity","target":"relation","evidence":[anchor(18,21,"not")]}
            ]
        });
        let mut possible = json!({
            "revision":"edition","relation":"attributed_cause",
            "roles":{"from_cause":[anchor(0,4,"Ague")],"to_effect":[anchor(47,52,"fever")]},
            "predicate":[anchor(41,46,"cause")],
            "qualifiers":[{"kind":"modality","target":"relation","evidence":[anchor(37,40,"may")]}]
        });
        let validate = |mut body: Value| {
            body["id"] = json!(hash(&body).unwrap());
            check_claims(&pieces, &[body], "edition")
        };
        validate(negative.clone()).unwrap();
        validate(possible.clone()).unwrap();
        for (claim, i, replacement) in [
            (&negative, 0, "always"),
            (&negative, 1, "now"),
            (&possible, 0, "must"),
        ] {
            let mut altered = claim.clone();
            altered["qualifiers"][i]["evidence"][0]["quote"] = json!(replacement);
            assert!(validate(altered).is_err());
        }
        possible["qualifiers"][0]["evidence"] = json!([]);
        assert!(validate(possible).is_err());
    }

    #[test]
    fn modernized_diagnosis_cannot_replace_historical_wording() {
        let pieces = [json!({"unit":"a","scan":2,"start":0,"end":12,"quote":"It was ague."})];
        let mut a =
            json!({"piece":1,"unit":"a","scan":2,"start":0,"end":12,"quote":"It was ague."});
        check_anchor(&pieces, &a).unwrap();
        a["quote"] = json!("It was malaria.");
        assert!(check_anchor(&pieces, &a).is_err());
    }

    #[test]
    fn citation_width_is_not_meaning_or_permission_to_substitute() {
        let pieces = [json!({"unit":"a","scan":2,"start":10,"end":24,"quote":"Æ usually not."})];
        let mut a =
            json!({"piece":1,"unit":"a","scan":2,"start":12,"end":23,"quote":"usually not"});
        check_anchor(&pieces, &a).unwrap();
        a["end"] = json!(24);
        a["quote"] = json!("usually not.");
        check_anchor(&pieces, &a).unwrap();
        for bad in ["usually yes.", "never.", "modern diagnosis"] {
            a["quote"] = json!(bad);
            assert!(check_anchor(&pieces, &a).is_err());
        }
        a["quote"] = json!("usually not.");
        a["scan"] = json!(3);
        assert!(check_anchor(&pieces, &a).is_err());
    }
}

use super::*;
use serde_json::json;

const EQUIVALENCE: &str = "Star-rash, also called Bloom";

#[test]
#[ignore = "requires HB_BOOK pointing to the released book"]
fn edition_name_boundaries() -> Result<()> {
    let source = Source::open(Path::new(&std::env::var("HB_BOOK")?))?;
    let mut input: Input = read(Path::new("editions/1892/names.json"))?;
    let index = build(&source, input.clone())?;
    let ids = |query: &str| -> Result<Vec<Value>> {
        Ok(lookup(&index, query, None)?["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["id"].clone())
            .collect())
    };
    let rash = ids("nettle-rash")?;
    assert_eq!(rash.len(), 1);
    assert_eq!(rash, ids("hives")?);
    assert_eq!(rash, ids("urticaria")?);
    assert_eq!(ids("psoriasis")?, ids("dry tetter")?);
    assert_eq!(ids("psoriasis")?.len(), 1);
    assert_ne!(rash, ids("psoriasis")?);
    assert_eq!(ids("wheal")?.len(), 1);
    assert_eq!(ids("wheal")?, ids("wheals")?);
    assert_ne!(rash, ids("wheal")?);
    let fever = lookup(&index, "fever", None)?;
    let choices = fever["matches"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    let sign = choices
        .iter()
        .find(|c| c["scope"].as_str().unwrap().starts_with("Sign:"))
        .unwrap();
    assert_eq!(ids("pyrexia")?, [sign["id"].clone()]);
    assert_eq!(sign["alternatives"], json!(["Pyrexia"]));
    assert_eq!(sign["terminology"]["Pyrexia"]["entry"], "D005334");
    let illness = choices.iter().find(|c| c["id"] != sign["id"]).unwrap();
    assert_ne!(sign["printed"]["span"], illness["printed"]["span"]);
    assert_eq!(illness["alternatives"], json!([]));
    input.concepts.reverse();
    for c in &mut input.concepts {
        c.names.reverse();
    }
    assert_eq!(pin(&index)?, pin(&build(&source, input.clone())?)?);
    let mut wrong = input.clone();
    for n in wrong.concepts.iter_mut().flat_map(|c| &mut c.names) {
        if let Basis::ArticleHeading { span, .. } = &mut n.basis {
            span.start += 1;
        }
    }
    assert!(build(&source, wrong).is_err());
    Ok(())
}

fn fixture(statement: &str) -> Result<(Source, Input)> {
    let text = format!("{statement}\nStar-rash is a sign of dusk fever.");
    let db = rusqlite::Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE page(scan,body); CREATE TABLE evidence(kind,key,record);")?;
    db.execute("INSERT INTO page VALUES(1,?)", [&text])?;
    let unit = json!({
        "id":"u", "path":[], "role":"text", "unresolved":[], "scoped":true,
        "pieces":[{"passage":"p", "segment":1,
            "span":{"scan":1, "start":0, "end":text.chars().count()}}]
    });
    db.execute(
        "INSERT INTO evidence VALUES('unit','u',?)",
        [unit.to_string()],
    )?;
    let source = Source {
        db,
        revision: "edition-a".into(),
    };
    let unit = source.unit("u")?;
    let cite = |start, len| -> Result<Evidence> {
        Ok(source.anchor(&unit, start..start + len)?.remove(0))
    };
    let alias = statement
        .find("Bloom")
        .or_else(|| statement.find("BLOOM"))
        .unwrap();
    let mention = cite(alias, "Bloom".len())?;
    let illness = Concept {
        id: "c1".into(),
        scope: "illness".into(),
        printed: cite(0, "Star-rash".len())?,
        reviewer: "Ada".into(),
        rationale: "Names the illness in the heading".into(),
        names: vec![
            Name {
                label: mention.quote.clone(),
                reviewer: "Ada".into(),
                rationale: "Alternate name for this illness".into(),
                basis: Basis::Explicit {
                    statement: cite(0, statement.len())?,
                    mention,
                },
            },
            Name {
                label: "Nova".into(),
                reviewer: "Ben".into(),
                rationale: "Entry N7 describes the same illness, not the sign".into(),
                basis: Basis::Modern {
                    source: "atlas".into(),
                    version: "1".into(),
                    entry: "N7".into(),
                },
            },
        ],
    };
    let sign = Concept {
        id: "c2".into(),
        scope: "sign".into(),
        printed: cite(statement.len() + 1, "Star-rash".len())?,
        reviewer: "Ada".into(),
        rationale: "Described as a sign of a different illness".into(),
        names: vec![],
    };
    let atlas = Terminology {
        version: "1".into(),
        citation: "Synthetic Atlas, edition 1".into(),
        license: "CC0-1.0".into(),
        license_reviewer: "Cy".into(),
    };
    let input = Input {
        concepts: vec![illness, sign],
        sources: BTreeMap::from([("atlas".into(), atlas)]),
    };
    Ok((source, input))
}

#[test]
fn same_spelling_keeps_distinct_citations_and_scoped_alternatives() -> Result<()> {
    let (source, input) = fixture(EQUIVALENCE)?;
    let index = build(&source, input.clone())?;
    let compact = lookup(&index, "STAR rash", None)?;
    let hits = compact["matches"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    for concept in &input.concepts {
        let hit = hits.iter().find(|h| h["id"] == concept.id).unwrap();
        assert_eq!(hit["scope"], concept.scope);
        assert_eq!(hit["printed"], json!(concept.printed));
        assert!(hit.get("names").is_none());
        let alternatives = hit["alternatives"].as_array().unwrap();
        assert_eq!(alternatives.len(), concept.names.len());
        for name in &concept.names {
            assert!(alternatives.contains(&json!(name.label)));
            let reverse = lookup(&index, &name.label, None)?;
            let [only] = reverse["matches"].as_array().unwrap().as_slice() else {
                panic!("alias leaked across meanings: {reverse}");
            };
            assert_eq!(only["id"], concept.id);
            assert_eq!(only["matched"], name.label);
            assert_eq!(only["printed"], hit["printed"]);
            let details = lookup(&index, &name.label, Some(&concept.id))?;
            assert!(details["names"].as_array().unwrap().contains(&json!(name)));
        }
    }
    assert!(lookup(&index, "Nova", Some("c2")).is_err());
    assert_eq!(lookup(&index, "dusk fever", None)?["matches"], json!([]));
    Ok(())
}

#[test]
fn reordering_is_stable_but_withdrawal_removes_both_directions() -> Result<()> {
    let (source, mut input) = fixture(EQUIVALENCE)?;
    let original = build(&source, input.clone())?;
    input.concepts[0].names.reverse();
    input.concepts.reverse();
    assert_eq!(pin(&original)?, pin(&build(&source, input.clone())?)?);
    input.concepts[1].names.retain(|n| n.label != "Bloom");
    let revised = build(&source, input)?;
    assert_ne!(pin(&original)?, pin(&revised)?);
    assert_eq!(lookup(&revised, "Bloom", None)?["matches"], json!([]));
    let printed = lookup(&revised, "Star-rash", None)?;
    let illness = printed["matches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["id"] == "c1")
        .unwrap();
    assert_eq!(illness["alternatives"], json!(["Nova"]));
    assert_eq!(lookup(&revised, "Nova", None)?["matches"][0]["id"], "c1");
    Ok(())
}

#[test]
fn load_checks_pin_and_rebuilds_even_when_tampering_is_repinned() -> Result<()> {
    let (source, input) = fixture(EQUIVALENCE)?;
    let mut index = build(&source, input)?;
    let file = tempfile::NamedTempFile::new()?;
    let save = |index: &Index| std::fs::write(file.path(), serde_json::to_vec(index).unwrap());
    save(&index)?;
    let expected = pin(&index)?;
    let loaded = load(&source, file.path(), &expected)?;
    assert_eq!(lookup(&loaded, "Bloom", None)?["matches"][0]["id"], "c1");
    index.input.concepts[0].rationale.push_str(" Revised.");
    save(&index)?;
    assert!(load(&source, file.path(), &expected).is_err());
    index.postings.remove("bloom");
    save(&index)?;
    assert!(load(&source, file.path(), &pin(&index)?).is_err());
    index.postings = loaded.postings;
    index.input.concepts[0].printed.revision = "edition-b".into();
    save(&index)?;
    assert!(load(&source, file.path(), &pin(&index)?).is_err());
    Ok(())
}

#[test]
fn a_paired_heading_is_not_a_definition_or_related_condition() -> Result<()> {
    let (source, input) = fixture("STAR-RASH.\n(BLOOM.)")?;
    let index = build(&source, input)?;
    assert_eq!(lookup(&index, "Bloom", None)?["matches"][0]["id"], "c1");
    for statement in [
        "Star-rash is a kind of Bloom",
        "Star-rash is a sign of Bloom",
        "Star-rash is not also called Bloom",
    ] {
        let (source, input) = fixture(statement)?;
        assert!(build(&source, input).is_err(), "{statement}");
    }
    Ok(())
}

#[test]
fn grammatical_lookup_is_reviewed_not_automatic() -> Result<()> {
    let (source, mut input) = fixture("Spots, also called Bloom")?;
    let unit = source.unit("u")?;
    input.concepts.truncate(1);
    let c = &mut input.concepts[0];
    c.printed = source.anchor(&unit, 0..5)?.remove(0);
    c.names.clear();
    assert_eq!(
        lookup(&build(&source, input.clone())?, "Spot", None)?["matches"],
        json!([])
    );
    input.concepts[0].names.push(Name {
        label: "Spot".into(),
        reviewer: "Ada".into(),
        rationale: "One of the printed spots".into(),
        basis: Basis::Singular,
    });
    let index = build(&source, input.clone())?;
    assert_eq!(
        lookup(&index, "Spot", None)?["matches"][0]["printed"]["quote"],
        "Spots"
    );
    input.concepts[0].names[0].label = "Sp".into();
    assert!(build(&source, input).is_err());
    Ok(())
}

#[test]
fn split_headings_preserve_both_pieces_without_citing_the_gap() -> Result<()> {
    let (source, mut input) = fixture("STAR-RASH.\n(BLOOM.)")?;
    let unit = source.unit("u")?;
    let first = source.anchor(&unit, 0..10)?.remove(0);
    let second = source.anchor(&unit, 11..19)?.remove(0);
    let mention = source.anchor(&unit, 12..17)?.remove(0);
    let pieces = json!([
        {"passage":"p", "segment":1, "span":first.span},
        {"passage":"p", "segment":2, "span":second.span}
    ]);
    source.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces',json(?)) WHERE key='u'",
        [pieces.to_string()],
    )?;
    input.concepts.truncate(1);
    input.concepts[0].names[0].basis = Basis::Headings {
        first,
        second,
        mention,
    };
    let index = build(&source, input.clone())?;
    let expanded = lookup(&index, "Bloom", Some("c1"))?;
    assert!(
        expanded["names"]
            .as_array()
            .unwrap()
            .contains(&json!(input.concepts[0].names[0]))
    );
    source
        .db
        .execute("UPDATE page SET body=replace(body,char(10),'?')", [])?;
    assert!(build(&source, input).is_err());
    Ok(())
}

#[test]
fn independent_readers_must_agree_on_verified_identifying_context() -> Result<()> {
    let (source, mut input) = fixture("Star-rash and Bloom share violet rings")?;
    let name = &mut input.concepts[0].names[0];
    let Basis::Explicit { statement, mention } = name.basis.clone() else {
        unreachable!()
    };
    let reading = |provider: &str, model: &str| {
        Box::new(Identification {
            provider: provider.into(),
            model: model.into(),
            receipt_sha256: format!("{:x}", Sha256::digest(model.as_bytes())),
            concept: "c1".into(),
            label: "Bloom".into(),
            evidence: statement.clone(),
        })
    };
    name.basis = Basis::Independent {
        mention,
        sol: reading("openai-codex", "gpt-5.6-sol"),
        glm: reading("zai", "glm-5.4"),
    };
    let index = build(&source, input.clone())?;
    let expanded = lookup(&index, "Bloom", Some("c1"))?;
    assert!(
        expanded["names"]
            .as_array()
            .unwrap()
            .contains(&json!(input.concepts[0].names[0]))
    );
    for edit in [
        (|sol: &Identification, glm: &mut Identification| {
            glm.provider.clone_from(&sol.provider);
            glm.model.clone_from(&sol.model);
        }) as fn(&Identification, &mut Identification),
        |sol, glm| glm.receipt_sha256.clone_from(&sol.receipt_sha256),
        |_, glm| glm.concept = "c2".into(),
    ] {
        let mut substituted = input.clone();
        let Basis::Independent { sol, glm, .. } = &mut substituted.concepts[0].names[0].basis
        else {
            unreachable!()
        };
        edit(sol, glm);
        assert!(build(&source, substituted).is_err());
    }
    let mut disagreement = input.clone();
    let Basis::Independent { glm, .. } = &mut disagreement.concepts[0].names[0].basis else {
        unreachable!()
    };
    glm.evidence.span.end -= " rings".len();
    glm.evidence
        .quote
        .truncate(glm.evidence.quote.len() - " rings".len());
    assert!(build(&source, disagreement).is_err());
    let Basis::Independent { sol, glm, .. } = &mut input.concepts[0].names[0].basis else {
        unreachable!()
    };
    sol.evidence.quote = sol.evidence.quote.replace("violet", "yellow");
    glm.evidence.quote.clone_from(&sol.evidence.quote);
    assert!(build(&source, input).is_err());
    Ok(())
}

#[test]
fn a_clipped_denial_is_not_a_verified_synonym() -> Result<()> {
    let text = "It is a mistake that Star-rash is the same as Bloom";
    let (source, mut input) = fixture(text)?;
    let start = text.find("Star-rash").unwrap();
    let unit = source.unit("u")?;
    input.concepts.truncate(1);
    let c = &mut input.concepts[0];
    c.printed = source.anchor(&unit, start..start + 9)?.remove(0);
    let Basis::Explicit { statement, .. } = &mut c.names[0].basis else {
        unreachable!()
    };
    *statement = source.anchor(&unit, start..text.len())?.remove(0);
    assert!(build(&source, input).is_err());
    Ok(())
}

#[test]
fn reviews_and_licensed_terminology_are_required_before_indexing() -> Result<()> {
    let (source, input) = fixture(EQUIVALENCE)?;
    let reject = |edit: fn(&mut Input)| {
        let mut invalid = input.clone();
        edit(&mut invalid);
        assert!(build(&source, invalid).is_err());
    };
    reject(|i| i.concepts[0].reviewer.clear());
    reject(|i| i.concepts[0].names[0].rationale.clear());
    reject(|i| i.concepts[0].names[1].reviewer.clear());
    reject(|i| i.sources.get_mut("atlas").unwrap().version = "2".into());
    reject(|i| i.sources.get_mut("atlas").unwrap().license.clear());
    reject(|i| i.sources.get_mut("atlas").unwrap().license_reviewer.clear());
    reject(|i| i.sources.get_mut("atlas").unwrap().citation.clear());
    reject(|i| i.sources.clear());
    Ok(())
}

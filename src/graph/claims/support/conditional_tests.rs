use super::*;

fn fixture(text: &str) -> Result<Source> {
    let db = rusqlite::Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE page(scan,body); CREATE TABLE evidence(kind,key,record);")?;
    db.execute("INSERT INTO page VALUES(1,?)", [text])?;
    let unit = serde_json::json!({"id":"u","path":["Chapter","Condition"],"role":"text",
        "scoped":true,"unresolved":[],"pieces":[{"passage":"p","segment":1,
        "span":{"scan":1,"start":0,"end":text.chars().count()}}]});
    db.execute(
        "INSERT INTO evidence VALUES('unit','u',?)",
        [unit.to_string()],
    )?;
    Ok(Source {
        db,
        revision: "test".into(),
    })
}

fn paged_fixture(text: &str, boundary: Option<&str>) -> Result<Source> {
    let Some(boundary) = boundary else {
        return fixture(text);
    };
    let cut = text.find(boundary).unwrap() - 1;
    assert_eq!(&text[cut..cut + 1], " ");
    let s = fixture(&text[..cut])?;
    let rest = &text[cut + 1..];
    s.db.execute("INSERT INTO page VALUES(2,?)", [rest])?;
    s.db.execute("UPDATE evidence SET record=json_insert(record,'$.pieces[#]',json_object('passage','p2','segment',2,'span',json_object('scan',2,'start',0,'end',?)))",[rest.chars().count()])?;
    Ok(s)
}

#[test]
fn a_new_printed_plant_starts_its_own_scope_not_a_page_boundary() -> Result<()> {
    let text = "*Balm.*—The leaves are employed in the treatment of cough.";
    let s = fixture(text)?;
    let prior = "*Other.*—The bark is used except in winter.";
    s.db.execute("INSERT INTO page VALUES(0,?)", [prior])?;
    s.db.execute("UPDATE evidence SET record=json_set(record,'$.path',json_array('Medicinal Plants','Plate 2','Balm'))",[])?;
    s.db.execute("INSERT INTO evidence SELECT kind,'v',json_set(record,'$.id','v','$.pieces[0].span.scan',0,'$.pieces[0].span.end',?,'$.path[2]','Other') FROM evidence WHERE key='u'",[prior.chars().count()])?;
    let u = s.unit("u")?;
    let cite = |word: &str| {
        let start = text.find(word).unwrap();
        s.anchor(&u, start..start + word.len())
    };
    let c = Claim {
        relation: Relation::TreatsCondition,
        subject: cite("The leaves")?,
        predicate: cite("are employed in the treatment of")?,
        object: cite("cough")?,
        qualifiers: vec![],
    };
    c.check_source_review(&s)?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.path[2]','Other') WHERE key='u'",
        [],
    )?;
    assert!(c.check_source_review(&s).is_err());
    Ok(())
}

#[test]
fn frequency_of_use_does_not_govern_ingredients() -> Result<()> {
    let text = "A paste made of clay is sometimes used to quiet pain.";
    for boundary in [None, Some("is sometimes")] {
        let s = paged_fixture(text, boundary)?;
        let u = s.unit("u")?;
        let cite = |word: &str| {
            let start = text.find(word).unwrap();
            s.anchor(&u, start..start + word.len())
        };
        let rate = Qualifier {
            target: Target::Relation,
            detail: Detail::Frequency(Frequency::Sometimes),
            evidence: cite("sometimes")?,
        };
        let mut composition = Claim {
            relation: Relation::Ingredient,
            subject: cite("A paste")?,
            predicate: cite("made of")?,
            object: cite("clay")?,
            qualifiers: vec![],
        };
        let usage = Claim {
            relation: Relation::RelievesSymptom,
            subject: cite("A paste made of clay")?,
            predicate: cite("is sometimes used to quiet")?,
            object: cite("pain")?,
            qualifiers: vec![rate.clone()],
        };
        let group = BTreeMap::from([(usage.validate(&s)?, usage)]);
        group
            .values()
            .next()
            .unwrap()
            .check_source_group(&s, &group)?;
        assert!(composition.check_source_review(&s).is_err());
        composition.check_source_group(&s, &group)?;
        composition.qualifiers.push(rate);
        assert!(composition.check_source_group(&s, &group).is_err());
        assert!(composition.check_source_review(&s).is_err());
    }
    Ok(())
}

#[test]
fn optional_step_does_not_make_its_stated_benefit_merely_possible() -> Result<()> {
    for (word, modality) in [
        ("may", Modality::Possible),
        ("must", Modality::Required),
        ("probably", Modality::Probable),
    ] {
        let verb = if word == "probably" {
            format!("will {word} be made")
        } else {
            format!("{word} be made")
        };
        let text = format!(
            "For the bandage, reverse turns {verb}, which will allow the spindle to be removed."
        );
        for boundary in [None, Some(word), Some("which")] {
            let s = paged_fixture(&text, boundary)?;
            let u = s.unit("u")?;
            let cite = |word: &str| {
                let start = text.find(word).unwrap();
                s.anchor(&u, start..start + word.len())
            };
            let rate = Qualifier {
                target: Target::Relation,
                detail: Detail::Modality(modality),
                evidence: cite(word)?,
            };
            let step = Claim {
                relation: Relation::PreparationStep,
                subject: cite("the bandage")?,
                predicate: cite(&verb)?,
                object: cite("reverse turns")?,
                qualifiers: vec![rate.clone()],
            };
            let group = BTreeMap::from([(step.validate(&s)?, step)]);
            group
                .values()
                .next()
                .unwrap()
                .check_source_group(&s, &group)?;
            let mut benefit = Claim {
                relation: Relation::ExpectedBenefit,
                subject: cite(&format!("reverse turns {verb}"))?,
                predicate: cite("will allow")?,
                object: cite("the spindle to be removed")?,
                qualifiers: vec![],
            };
            assert!(benefit.check_source_review(&s).is_err());
            benefit.check_source_group(&s, &group)?;
            benefit.qualifiers.push(rate.clone());
            assert!(benefit.check_source_group(&s, &group).is_err());
            assert!(benefit.check_source_review(&s).is_err());
            benefit.qualifiers.clear();
            benefit.subject = cite("reverse turns")?;
            assert!(benefit.check_source_group(&s, &group).is_err());
            benefit.qualifiers.push(rate);
            assert!(benefit.check_source_group(&s, &group).is_err());
            assert!(benefit.check_source_review(&s).is_err());
        }
    }
    Ok(())
}

#[test]
fn botanical_emphasis_does_not_make_descriptive_prose_a_recipe() -> Result<()> {
    for (prefix, allowed) in [
        ("The leaves turn black when ripe.", true),
        ("When ripe, use the following formula.", false),
    ] {
        let text = format!("*Balm.*—{prefix}\nThe root is used for fever.");
        for separate_pieces in [false, true] {
            let s = fixture(&text)?;
            s.db.execute("UPDATE evidence SET record=json_set(record,'$.path',json_array('Medicinal Plants','Plate 2','Balm'))",[])?;
            if separate_pieces {
                let split = text.find('\n').unwrap();
                s.db.execute("UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?, '$.pieces[1]', json_object('passage','p2','segment',2,'span',json_object('scan',1,'start',?,'end',?)))",
                rusqlite::params![text[..split].chars().count(),text[..split+1].chars().count(),text.chars().count()])?;
            }
            let u = s.unit("u")?;
            let cite = |word: &str| {
                let start = text.find(word).unwrap();
                s.anchor(&u, start..start + word.len())
            };
            let c = Claim {
                relation: Relation::TreatsCondition,
                subject: cite("The root")?,
                predicate: cite("is used for")?,
                object: cite("fever")?,
                qualifiers: vec![],
            };
            assert_eq!(c.check_source_review(&s).is_ok(), allowed);
        }
    }
    Ok(())
}

#[test]
fn shared_verb_does_not_transfer_frequency_to_the_first_target() -> Result<()> {
    for (text, wide, word, detail) in [
        (
            "The infusion is given for cough, and sometimes for pain.",
            "is given for cough, and sometimes for",
            "sometimes",
            Detail::Frequency(Frequency::Sometimes),
        ),
        (
            "The infusion is given for cough, and never for pain.",
            "is given for cough, and never for",
            "never",
            Detail::Frequency(Frequency::Never),
        ),
        (
            "The infusion is given for cough, but not for pain.",
            "is given for cough, but not for",
            "not",
            Detail::Polarity(Polarity::Negative),
        ),
    ] {
        let s = fixture(text)?;
        let u = s.unit("u")?;
        let cite = |word: &str| {
            let start = text.find(word).unwrap();
            s.anchor(&u, start..start + word.len())
        };
        let mut c = Claim {
            relation: Relation::RelievesSymptom,
            subject: cite("The infusion")?,
            predicate: cite(wide)?,
            object: cite("pain")?,
            qualifiers: vec![Qualifier {
                target: Target::Relation,
                detail,
                evidence: cite(word)?,
            }],
        };
        c.check_source_review(&s)?;
        let full = c.predicate.clone();
        c.predicate = cite("is given for")?;
        assert!(c.check_source_review(&s).is_err());
        let qualifier = c.qualifiers.pop().unwrap();
        assert!(c.check_source_review(&s).is_err());
        c.predicate = full;
        assert!(c.check_source_review(&s).is_err());
        c.qualifiers.push(qualifier);
        c.object = cite("cough")?;
        assert!(c.check_source_review(&s).is_err());
        c.qualifiers.clear();
        c.predicate = cite("is given for")?;
        c.check_source_review(&s)?;
    }
    Ok(())
}

#[test]
fn formulation_use_frequency_follows_the_preparation_endpoint() -> Result<()> {
    let text = "*Balm.*—An infusion is sometimes used for fever.";
    let s = fixture(text)?;
    let u = s.unit("u")?;
    let cite = |word: &str| {
        let start = text.find(word).unwrap();
        s.anchor(&u, start..start + word.len())
    };
    let mut subject = cite("Balm")?;
    subject.extend(cite("An infusion")?);
    let usage = Claim {
        relation: Relation::TreatsCondition,
        subject,
        predicate: cite("is sometimes used for")?,
        object: cite("fever")?,
        qualifiers: vec![
            Qualifier {
                target: Target::Subject,
                detail: Detail::InheritedScope,
                evidence: cite("Balm")?,
            },
            Qualifier {
                target: Target::Relation,
                detail: Detail::Frequency(Frequency::Sometimes),
                evidence: cite("sometimes")?,
            },
        ],
    };
    let group = BTreeMap::from([(usage.validate(&s)?, usage)]);
    group
        .values()
        .next()
        .unwrap()
        .check_source_group(&s, &group)?;
    let mut c = Claim {
        relation: Relation::Formulation,
        subject: cite("Balm")?,
        predicate: cite("An infusion")?,
        object: cite("An infusion")?,
        qualifiers: vec![],
    };
    c.check_source_group(&s, &group)?;
    assert!(c.check_source_review(&s).is_err());
    c.qualifiers.push(Qualifier {
        target: Target::Relation,
        detail: Detail::Frequency(Frequency::Sometimes),
        evidence: cite("sometimes")?,
    });
    assert!(c.check_source_group(&s, &group).is_err());
    Ok(())
}

#[test]
fn explicit_therapeutic_value_and_introductory_relief_keep_direction() -> Result<()> {
    for (text, relation, remedy, predicate, target) in [
        (
            "An infusion is sometimes valuable in cases of fever.",
            Relation::TreatsCondition,
            "An infusion",
            "is sometimes valuable in cases of",
            "fever",
        ),
        (
            "An infusion is sometimes employed after cooling, in fever.",
            Relation::TreatsCondition,
            "An infusion",
            "is sometimes employed after cooling, in",
            "fever",
        ),
        (
            "In relieving pain, the balm is a useful agent.",
            Relation::RelievesSymptom,
            "the balm",
            "relieving",
            "pain",
        ),
    ] {
        let s = fixture(text)?;
        let u = s.unit("u")?;
        let cite = |word: &str| {
            let start = text.find(word).unwrap();
            s.anchor(&u, start..start + word.len())
        };
        let mut c = Claim {
            relation,
            subject: cite(remedy)?,
            predicate: cite(predicate)?,
            object: cite(target)?,
            qualifiers: vec![],
        };
        if text.contains("sometimes") {
            c.qualifiers.push(Qualifier {
                target: Target::Relation,
                detail: Detail::Frequency(Frequency::Sometimes),
                evidence: cite("sometimes")?,
            });
        }
        if text.starts_with("In relieving") {
            assert!(c.check_source_review(&s).is_err());
            c.qualifiers.push(Qualifier {
                target: Target::Relation,
                detail: Detail::Degree,
                evidence: cite("a useful agent")?,
            });
        }
        c.check_source_review(&s)?;
        std::mem::swap(&mut c.subject, &mut c.object);
        assert!(c.check_source_review(&s).is_err());
    }
    Ok(())
}

#[test]
fn introductory_purpose_is_not_itself_an_assertion_of_relief() -> Result<()> {
    for main in ["is useless", "is of little value", "fails"] {
        let text = format!("In relieving pain, the balm {main}.");
        let s = fixture(&text)?;
        let u = s.unit("u")?;
        let cite = |word: &str| {
            let start = text.find(word).unwrap();
            s.anchor(&u, start..start + word.len())
        };
        let mut c = Claim {
            relation: Relation::RelievesSymptom,
            subject: cite("the balm")?,
            predicate: cite("relieving")?,
            object: cite("pain")?,
            qualifiers: vec![],
        };
        assert!(c.check_source_review(&s).is_err());
        c.qualifiers.push(Qualifier {
            target: Target::Relation,
            detail: Detail::Degree,
            evidence: cite(main)?,
        });
        assert!(c.check_source_review(&s).is_err());
    }
    Ok(())
}

#[test]
fn a_use_qualifier_does_not_move_to_composition_in_either_order() -> Result<()> {
    for (text, composition, usage, word, detail, cut) in [
        (
            "A paste sometimes used to quiet pain is made of clay.",
            "is made of",
            "sometimes used to quiet",
            "sometimes",
            Detail::Frequency(Frequency::Sometimes),
            "is made",
        ),
        (
            "A paste made of clay may be used to quiet pain.",
            "made of",
            "may be used to quiet",
            "may",
            Detail::Modality(Modality::Possible),
            "may",
        ),
    ] {
        for boundary in [None, Some(cut)] {
            let s = paged_fixture(text, boundary)?;
            let u = s.unit("u")?;
            let cite = |word: &str| {
                let start = text.find(word).unwrap();
                s.anchor(&u, start..start + word.len())
            };
            let qualifier = Qualifier {
                target: Target::Relation,
                detail: detail.clone(),
                evidence: cite(word)?,
            };
            let usage = Claim {
                relation: Relation::RelievesSymptom,
                subject: cite("A paste")?,
                predicate: cite(usage)?,
                object: cite("pain")?,
                qualifiers: vec![qualifier.clone()],
            };
            let group = BTreeMap::from([(usage.validate(&s)?, usage)]);
            group
                .values()
                .next()
                .unwrap()
                .check_source_group(&s, &group)?;
            let mut composition = Claim {
                relation: Relation::Ingredient,
                subject: cite("A paste")?,
                predicate: cite(composition)?,
                object: cite("clay")?,
                qualifiers: vec![],
            };
            composition.check_source_group(&s, &group)?;
            assert!(composition.check_source_review(&s).is_err());
            composition.qualifiers.push(qualifier);
            assert!(composition.check_source_group(&s, &group).is_err());
            assert!(composition.check_source_review(&s).is_err());
        }
    }
    let text = "A paste is sometimes made of clay.";
    let s = fixture(text)?;
    let u = s.unit("u")?;
    let cite = |word: &str| {
        let start = text.find(word).unwrap();
        s.anchor(&u, start..start + word.len())
    };
    Claim {
        relation: Relation::Ingredient,
        subject: cite("A paste")?,
        predicate: cite("is sometimes made of")?,
        object: cite("clay")?,
        qualifiers: vec![Qualifier {
            target: Target::Relation,
            detail: Detail::Frequency(Frequency::Sometimes),
            evidence: cite("sometimes")?,
        }],
    }
    .check_source_review(&s)?;
    Ok(())
}

#[test]
fn projected_companion_keeps_scope_evidence_before_the_joined_pages() -> Result<()> {
    let s = fixture("The remedy is this paste.")?;
    let a = "A paste made of clay";
    let b = "is sometimes used to quiet pain.";
    for (scan, text) in [(2, a), (3, b)] {
        s.db.execute(
            "INSERT INTO page VALUES(?,?)",
            rusqlite::params![scan, text],
        )?;
        s.db.execute("UPDATE evidence SET record=json_insert(record,'$.pieces[#]',json_object('passage','p'||?,'segment',?,'span',json_object('scan',?,'start',0,'end',?)))",rusqlite::params![scan,scan,scan,text.len()])?;
    }
    let u = s.unit("u")?;
    let text = s.text(&u)?;
    let cite = |word: &str| {
        let start = text.find(word).unwrap();
        s.anchor(&u, start..start + word.len())
    };
    let mut subject = cite("this paste")?;
    subject.extend(cite("A paste made of clay")?);
    let usage = Claim {
        relation: Relation::RelievesSymptom,
        subject,
        predicate: cite("is sometimes used to quiet")?,
        object: cite("pain")?,
        qualifiers: vec![
            Qualifier {
                target: Target::Subject,
                detail: Detail::InheritedScope,
                evidence: cite("this paste")?,
            },
            Qualifier {
                target: Target::Relation,
                detail: Detail::Frequency(Frequency::Sometimes),
                evidence: cite("sometimes")?,
            },
        ],
    };
    let group = BTreeMap::from([(usage.validate(&s)?, usage)]);
    group
        .values()
        .next()
        .unwrap()
        .check_source_group(&s, &group)?;
    Claim {
        relation: Relation::Ingredient,
        subject: cite("A paste")?,
        predicate: cite("made of")?,
        object: cite("clay")?,
        qualifiers: vec![],
    }
    .check_source_group(&s, &group)?;
    Ok(())
}

#[test]
fn coordinated_finishing_condition_does_not_restrict_the_previous_step() -> Result<()> {
    let text = "The edges should be kept true, and, when finished, the threads should be removed.";
    let s = fixture(text)?;
    let u = s.unit("u")?;
    let cite = |word: &str| {
        let start = text.find(word).unwrap();
        s.anchor(&u, start..start + word.len())
    };
    let mut c = Claim {
        relation: Relation::PreparationStep,
        subject: cite("The edges")?,
        predicate: cite("should be kept")?,
        object: cite("true")?,
        qualifiers: vec![Qualifier {
            target: Target::Relation,
            detail: Detail::Modality(Modality::Recommended),
            evidence: cite("should be kept")?,
        }],
    };
    c.check_source_review(&s)?;
    c.qualifiers.push(Qualifier {
        target: Target::Claim,
        detail: Detail::Condition,
        evidence: cite("when finished")?,
    });
    assert!(c.check_source_review(&s).is_err());
    c.subject = cite("the threads")?;
    c.predicate = cite("should be removed")?;
    c.object = cite("removed")?;
    c.qualifiers[0].evidence = c.predicate.clone();
    c.check_source_review(&s)?;
    c.qualifiers.pop();
    assert!(c.check_source_review(&s).is_err());
    Ok(())
}

#[test]
fn possibility_in_a_recipe_requires_the_exact_auxiliary() -> Result<()> {
    let text = "The infusion can be made by steeping.";
    let s = fixture(text)?;
    let u = s.unit("u")?;
    let cite = |word: &str| {
        let start = text.find(word).unwrap();
        s.anchor(&u, start..start + word.len())
    };
    let mut c = Claim {
        relation: Relation::PreparationStep,
        subject: cite("The infusion")?,
        predicate: cite("can be made by")?,
        object: cite("steeping")?,
        qualifiers: vec![],
    };
    assert!(c.check_source_review(&s).is_err());
    c.qualifiers.push(Qualifier {
        target: Target::Relation,
        detail: Detail::Modality(Modality::Possible),
        evidence: cite("can be")?,
    });
    c.check_source_review(&s)?;
    Ok(())
}

#[test]
fn examination_possibility_belongs_to_the_finding_predicate() -> Result<()> {
    let text = "The beat can be felt and by counting it the rate can be ascertained.";
    let s = fixture(text)?;
    let u = s.unit("u")?;
    let cite = |word: &str| {
        let start = text.find(word).unwrap();
        s.anchor(&u, start..start + word.len())
    };
    let mut c = Claim {
        relation: Relation::Examines,
        subject: cite("counting it")?,
        predicate: cite("can be ascertained")?,
        object: cite("the rate")?,
        qualifiers: vec![],
    };
    assert!(c.check_source_review(&s).is_err());
    c.qualifiers.push(Qualifier {
        target: Target::Relation,
        detail: Detail::Modality(Modality::Possible),
        evidence: cite("can be felt")?,
    });
    assert!(c.check_source_review(&s).is_err());
    c.qualifiers[0].evidence = c.predicate.clone();
    c.check_source_review(&s)?;
    Ok(())
}
#[test]
fn a_condition_can_continue_but_not_skip_words_at_a_page_break() -> Result<()> {
    let s = fixture("If the chill")?;
    s.db.execute(
        "INSERT INTO page VALUES(2,'returns, the pulse is weak.')",
        [],
    )?;
    s.db.execute("UPDATE evidence SET record=json_insert(record,'$.pieces[#]',json_object('passage','p2','segment',2,'span',json_object('scan',2,'start',0,'end',27)))", [])?;
    let u = s.unit("u")?;
    let mut c = Claim {
        relation: Relation::Sign,
        subject: s.anchor(&u, 3..20)?,
        predicate: s.anchor(&u, 32..39)?,
        object: s.anchor(&u, 22..39)?,
        qualifiers: vec![Qualifier {
            target: Target::Claim,
            detail: Detail::Condition,
            evidence: s.anchor(&u, 0..20)?,
        }],
    };
    c.check_source_review(&s)?;
    assert_eq!(c.qualifiers[0].evidence.len(), 2);
    c.qualifiers[0].evidence[0] = s.anchor(&u, 0..6)?.remove(0);
    assert!(c.check_source_review(&s).is_err());
    Ok(())
}
#[test]
fn conditional_signs_keep_the_governing_clause_and_occurrence() -> Result<()> {
    let text = "Café. If the chill returns, the pulse is weak and the skin becomes cold. If thirst returns, the pulse is slow and irregular.";
    let s = fixture(text)?;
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

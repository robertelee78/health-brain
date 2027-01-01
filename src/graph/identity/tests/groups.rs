use super::*;

struct Fixture<'a> {
    root: &'a Path,
    text: &'a str,
    source: String,
    input: Value,
}

impl<'a> Fixture<'a> {
    fn new(root: &'a Path, text: &'a str) -> Result<Self> {
        let (sha, source) = database(root, "book", text)?;
        let input = json!({"schema":1,"snapshot":[],"links":[],"editions":[{
            "database":"book","sha256":sha,"reviews":[]}]});
        Ok(Self {
            root,
            text,
            source,
            input,
        })
    }

    fn cite(&self, quote: &str) -> Value {
        self.at(quote, self.text.find(quote).unwrap())
    }

    fn at(&self, quote: &str, start: usize) -> Value {
        json!({"unit":"book","revision":self.source,"quote":quote,
            "span":{"scan":1,"start":start,"end":start+quote.len()}})
    }

    fn review(
        &mut self,
        subject: &str,
        relation: &str,
        predicate: &str,
        object: &str,
        qualifiers: Value,
    ) -> Result<String> {
        let claim = json!({"relation":relation,"subject":[self.cite(subject)],
            "predicate":[self.cite(predicate)],"object":[self.cite(object)],"qualifiers":qualifiers});
        self.add(claim)
    }

    fn add(&mut self, claim: Value) -> Result<String> {
        let id = revision("claim", &Claim::deserialize(&claim)?)?;
        self.input["editions"][0]["reviews"]
            .as_array_mut()
            .unwrap()
            .push(json!({
            "claim":claim,"reviewer":"editor","rationale":"fixture"}));
        Ok(id)
    }

    fn mount(&mut self) -> Result<()> {
        let report = run(self.root, &self.input)?;
        self.input["snapshot"] = json!([report.editions.keys().next().unwrap()]);
        Ok(())
    }

    fn link(&mut self, position: &str, a: &str, b: &str, basis: Value) {
        let endpoint = |id: &str| json!({"claim":id,"position":position,"evidence_revision":self.input["snapshot"][0]});
        let link = json!({"left":endpoint(a),"right":endpoint(b),"basis":basis,
            "comparison":{"kind":"none"},"reviewer":"editor","rationale":"fixture"});
        self.input["links"].as_array_mut().unwrap().push(link);
    }

    fn lookup(&self, text: &str) -> Result<Value> {
        Ok(serde_json::to_value(lookup::search(
            &run(self.root, &self.input)?,
            text,
        )?)?)
    }
}

#[test]
fn reviewed_care_has_a_direction_and_must_preserve_modality() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(
        dir.path(),
        "Steam may relieve cough. Croup is treated by Rest.",
    )?;
    f.review("Steam", "relieves_symptom", "relieve", "cough", json!([]))?;
    assert!(f.mount().unwrap_err().to_string().contains("Possible"));
    f.input["editions"][0]["reviews"][0]["claim"]["qualifiers"] = json!([{
        "target":"relation","detail":{"kind":"modality","value":"possible"},"evidence":[f.cite("may")]}]);
    f.review(
        "Rest",
        "treats_condition",
        "is treated by",
        "Croup",
        json!([]),
    )?;
    f.mount()?;
    f.review("cough", "relieves_symptom", "relieve", "Steam", json!([]))?;
    assert!(f.mount().unwrap_err().to_string().contains("care roles"));
    f.input["editions"][0]["reviews"][0]["claim"]["object"][0]["quote"] =
        json!("modern replacement");
    assert!(
        f.mount()
            .unwrap_err()
            .to_string()
            .contains("quotation differs")
    );
    Ok(())
}

#[test]
fn reviewed_import_rechecks_wording_and_direction() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "X is a symptom of Y. Treatment: Syrup.")?;
    f.review("Y", "sign", "is a symptom of", "X", json!([]))?;
    f.mount()?;
    let claim = &mut f.input["editions"][0]["reviews"][0]["claim"];
    let subject = claim["subject"].take();
    claim["subject"] = claim["object"].take();
    claim["object"] = subject;
    assert!(f.mount().unwrap_err().to_string().contains("reversed"));
    f.input["editions"][0]["reviews"] = json!([]);
    f.review("Syrup", "treats_condition", "Treatment", "Y", json!([]))?;
    assert!(f.mount().unwrap_err().to_string().contains("heading"));
    Ok(())
}

#[test]
fn multi_parent_search_never_moves_a_sign_or_walks_upward() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(
        dir.path(),
        "Femoral break is a fracture and an injury and shows shortening. Fracture is a femoral break and presents with Pain. Injury causes swelling.",
    )?;
    let thigh = f.review("Femoral break", "sign", "shows", "shortening", json!([]))?;
    let fracture = f.review("Fracture", "sign", "presents with", "Pain", json!([]))?;
    let injury = f.review("Injury", "sign", "causes", "swelling", json!([]))?;
    f.mount()?;
    for parent in [&fracture, &injury] {
        f.link(
            "subject",
            &thigh,
            parent,
            json!({"kind":"subtype","narrower":"left",
            "statement":f.cite("Femoral break is a fracture and an injury")}),
        );
    }
    for (query, parent) in [("fracture", &fracture), ("injury", &injury)] {
        let result = f.lookup(query)?;
        let hits = result["groups"]["named_conditions"].as_array().unwrap();
        assert_eq!(hits.len(), 2);
        let specific = hits.iter().find(|h| h["id"] == thigh).unwrap();
        assert_eq!(specific["matched_by"], "subtype");
        assert_eq!(specific["claim"]["subject"][0]["quote"], "Femoral break");
        let broad = hits.iter().find(|h| h["id"] == parent.as_str()).unwrap();
        assert_ne!(broad["claim"]["object"][0]["quote"], "shortening");
    }
    assert!(!f.lookup("femoral break")?.to_string().contains(&fracture));
    assert!(!f.lookup("shortening")?.to_string().contains(&injury));
    f.link(
        "subject",
        &fracture,
        &thigh,
        json!({"kind":"subtype","narrower":"left",
        "statement":f.cite("Fracture is a femoral break")}),
    );
    assert!(
        f.lookup("injury")
            .unwrap_err()
            .to_string()
            .contains("subtype cycle")
    );
    Ok(())
}

#[test]
fn no_care_join_for_a_negated_sign_or_identically_spelled_condition() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(
        dir.path(),
        "Cold shows cough. Ague lacks cough. Steam treats Cold. Rest treats Ague.",
    )?;
    f.review("Cold", "sign", "shows", "cough", json!([]))?;
    f.add(json!({"subject":[f.cite("Ague")],"relation":"sign","predicate":[f.cite("lacks")],
        "object":[f.at("cough", f.text.rfind("cough").unwrap())],
        "qualifiers":[{"target":"claim","detail":{"kind":"polarity","value":"negative"},"evidence":[f.cite("lacks")]}]}))?;
    f.add(json!({"subject":[f.cite("Steam")],"relation":"treats_condition","predicate":[f.cite("treats")],
        "object":[f.at("Cold", f.text.rfind("Cold").unwrap())],"qualifiers":[]}))?;
    f.add(
        json!({"subject":[f.cite("Rest")],"relation":"treats_condition",
        "predicate":[f.at("treats",f.text.rfind("treats").unwrap())],
        "object":[f.at("Ague",f.text.rfind("Ague").unwrap())],"qualifiers":[]}),
    )?;
    f.mount()?;
    let groups = &f.lookup("cough")?["groups"];
    assert_eq!(groups["signs"].as_array().unwrap().len(), 2);
    assert!(groups.get("associated_illness_care").is_none());
    assert!(
        f.lookup("coughing")?["groups"]
            .as_object()
            .unwrap()
            .is_empty()
    );
    Ok(())
}

#[test]
fn reviewed_modifiers_return_one_whole_claim_without_seeding_care() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(
        dir.path(),
        "Steam treats Croup which shows severe cough in young children in winter.",
    )?;
    let sign = f.review(
        "Croup",
        "sign",
        "shows",
        "cough",
        json!([
            {"target":"object","detail":{"kind":"degree"},"evidence":[f.cite("severe")]},
            {"target":"claim","detail":{"kind":"population"},"evidence":[f.cite("in young children")]},
            {"target":"claim","detail":{"kind":"timing"},"evidence":[f.cite("in winter")]}
        ]),
    )?;
    f.review("Steam", "treats_condition", "treats", "Croup", json!([]))?;
    f.mount()?;
    let report = run(f.root, &f.input)?;
    let rev = &f.input["snapshot"][0];
    // "in" matches two separate modifiers, but still returns the claim once.
    for query in ["SEVERE", "young children", "in winter", "in"] {
        let result = serde_json::to_value(lookup::search(&report, query)?)?;
        assert_eq!(result["navigation"], json!({}));
        assert_eq!(
            result["groups"],
            json!({"modifiers":[{
                "evidence_revision":rev,"id":sign,"role":"modifier","matched_by":"word",
                "claim":f.input["editions"][0]["reviews"][0]["claim"],"restrictions":{}
            }]})
        );
    }
    let cases = json!({
        "registry":crate::graph::registry::pin(),"snapshot":[rev],"link_revision":report.link_revision,
        "questions":{
            "Which assertion mentions this population?":{"query":"young children","unsupported":false,
                "hits":[{"edition":rev,"group":"modifiers","role":"modifier","claim":sign,
                    "via_signs":[],"attachments":[]}],"uncertainties":[]},
            "Do separate modifiers supply a phrase?":{"query":"children in winter",
                "unsupported":true,"hits":[],"uncertainties":[]}
        }
    });
    let input = f.root.join("identity.json");
    let paths = f.root.join("paths.json");
    let bytes = serde_json::to_vec(&cases)?;
    std::fs::write(&input, serde_json::to_vec(&f.input)?)?;
    std::fs::write(&paths, &bytes)?;
    crate::graph::identity::run(Args {
        input,
        actions: Actions {
            check_paths: Some(paths),
            case_sha256: Some(crate::graph::readings::digest(&bytes)),
            ..Actions::default()
        },
    })
}

#[test]
fn partial_lookup_does_not_assert_a_sequence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "Croup shows cough. Croup presents with fever.")?;
    let a = f.review("Croup", "sign", "shows", "cough", json!([]))?;
    let b=f.add(json!({"subject":[f.at("Croup",f.text.rfind("Croup").unwrap())],
        "predicate":[f.cite("presents with")],"relation":"sign","object":[f.cite("fever")],"qualifiers":[]}))?;
    f.mount()?;
    let mut report = run(f.root, &f.input)?;
    report
        .patterns
        .insert("ordered".into(), json!({"kind":"sequence","members":[a,b]}));
    let single = serde_json::to_value(lookup::search(&report, "cough")?)?;
    assert!(single.get("patterns").is_none());
    let both = serde_json::to_value(lookup::search(&report, "Croup")?)?;
    assert_eq!(both["patterns"]["ordered"]["members"], json!([a, b]));
    Ok(())
}

#[test]
fn care_lookup_retains_the_exact_step_for_a_linked_stop_condition() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(
        dir.path(),
        "A dressing treats swelling. Apply the dressing on cloth. Stop the application when redness appears. Another dressing treats bruising.",
    )?;
    let course = f.review(
        "A dressing",
        "treats_condition",
        "treats",
        "swelling",
        json!([]),
    )?;
    let step = f.review(
        "the dressing",
        "administration",
        "Apply",
        "on cloth",
        json!([{"target":"claim","detail":{"kind":"applies_to","value":course},
            "evidence":[f.cite("A dressing")]}]),
    )?;
    let stop = f.review(
        "the application",
        "stop_when",
        "Stop",
        "redness appears",
        json!([{"target":"claim","detail":{"kind":"applies_to","value":step},
            "evidence":[f.cite("Apply")]}]),
    )?;
    f.add(
        json!({"subject":[f.cite("Another dressing")],"relation":"treats_condition",
        "predicate":[f.at("treats",f.text.rfind("treats").unwrap())],
        "object":[f.cite("bruising")],"qualifiers":[]}),
    )?;
    f.mount()?;
    let result = f.lookup("swelling")?;
    let hit = &result["groups"]["illness_care"][0];
    assert_eq!(hit["restrictions"][&step]["object"][0], f.cite("on cloth"));
    assert!(hit["restrictions"].get(&stop).is_none());
    assert_eq!(
        hit["step_restrictions"][&step][&stop]["object"][0],
        f.cite("redness appears")
    );
    assert!(!f.lookup("bruising")?.to_string().contains(&stop));
    let report = run(f.root, &f.input)?;
    let rev = &f.input["snapshot"][0];
    let mut cases = json!({
        "registry":crate::graph::registry::pin(), "link_revision":report.link_revision,
        "snapshot":[rev], "questions":{
            "Which dressing and when to stop?":{"query":"swelling","unsupported":false,
                "hits":[{"edition":rev,"group":"illness_care","role":"to_condition","claim":course,
                    "via_signs":[],"attachments":[[course,step],[step,stop]]}],"uncertainties":[]},
            "Is a headache addressed?":{"query":"headache","unsupported":true,"hits":[],"uncertainties":[]}
        }
    });
    let check = |data: &Value| lookup::check_paths(&report, data.clone());
    assert_eq!(check(&cases)?["failed"], 0);
    cases["questions"]["Which dressing and when to stop?"]["hits"][0]["attachments"][1] =
        json!([course, stop]);
    assert_eq!(check(&cases)?["failed"], 1);
    cases["questions"]["Is a headache addressed?"]["query"] = json!("swelling");
    assert_eq!(check(&cases)?["failed"], 2);
    cases["snapshot"] = json!(["different"]);
    assert!(check(&cases).is_err());
    Ok(())
}

#[test]
fn grouped_roles_preserve_direction_citations_restrictions_and_hidden_uncertainty() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(
        dir.path(),
        "Steam treats Croup which shows tussis also called cough and fever. Syrup quiets cough for adults; avoid in children. Scarlet fever shows rash. In fever prescribe water. Cough remedy illegible.",
    )?;
    let sign = f.review("Croup", "sign", "shows", "tussis", json!([]))?;
    let fever = f.review("Croup", "sign", "shows", "fever", json!([]))?;
    let named = f.add(
        json!({"subject":[f.cite("Scarlet fever")],"relation":"sign",
        "predicate":[f.at("shows", f.text.rfind("shows").unwrap())],
        "object":[f.cite("rash")],"qualifiers":[]}),
    )?;
    let diet = f.add(json!({"subject":[f.at("fever", f.text.rfind("fever").unwrap())],
        "relation":"diet","predicate":[f.cite("prescribe")],"object":[f.cite("water")],"qualifiers":[]}))?;
    let treats = f.review("Steam", "treats_condition", "treats", "Croup", json!([]))?;
    let relief = f.add(json!({"subject":[f.cite("Syrup")],"relation":"relieves_symptom",
        "predicate":[f.cite("quiets")],"object":[f.at("cough", f.text.rfind("cough").unwrap())],
        "qualifiers":[{"target":"claim","detail":{"kind":"population"},"evidence":[f.cite("adults")]}]}))?;
    let warning = f.review("Syrup", "contraindication", "avoid", "children", json!([{
        "target":"claim","detail":{"kind":"applies_to","value":relief},"evidence":[f.cite("Syrup")]}]))?;
    f.mount()?;
    f.link(
        "object",
        &sign,
        &relief,
        json!({"kind":"explicit","side":"left","statement":f.cite("tussis also called cough")}),
    );
    f.input["uncertainties"] = json!([{"evidence_revision":f.input["snapshot"][0],"reviewer":"editor",
        "reason":"torn page","evidence":[f.cite("Cough remedy illegible")]}]);
    let groups = &f.lookup("fever")?["groups"];
    assert_eq!(groups["signs"][0]["id"], fever);
    assert_eq!(groups["care_subjects"][0]["id"], diet);
    assert_eq!(groups["named_conditions"][0]["id"], named);
    let result = f.lookup("COUGH")?;
    let groups = &result["groups"];
    assert_eq!(groups["signs"][0]["matched_by"], "identity");
    assert_eq!(groups["associated_illness_care"][0]["id"], treats);
    assert_eq!(
        groups["associated_illness_care"][0]["claim"]["object"][0]["quote"],
        "Croup"
    );
    assert_eq!(
        groups["associated_illness_care"][0]["restrictions"],
        json!({})
    );
    let direct = &groups["direct_relief"][0];
    assert_eq!(direct["position"], "object");
    assert_eq!(
        direct["claim"]["qualifiers"][0]["evidence"][0],
        f.cite("adults")
    );
    assert_eq!(
        direct["restrictions"][&warning]["object"][0],
        f.cite("children")
    );
    let adults = f.lookup("adults")?;
    let modifier = &adults["groups"]["modifiers"][0];
    assert_eq!(modifier["id"], relief);
    assert_eq!(modifier["restrictions"], direct["restrictions"]);
    assert_eq!(adults["navigation"], json!({}));
    assert!(!adults.to_string().contains(&treats));
    let syrup = f.lookup("Syrup")?;
    assert!(syrup["groups"].get("modifiers").is_none());
    assert!(!syrup.to_string().contains(&treats));
    assert!(!f.lookup("Croup")?.to_string().contains(&relief));
    assert!(!f.lookup("Steam")?.to_string().contains(&relief));
    assert!(!result.to_string().contains("illegible"));
    assert!(!result.to_string().contains("torn page"));
    let action = &result["uncertainties"][0];
    assert_eq!(action.as_object().unwrap().len(), 1);
    let id = action["expand"].as_str().unwrap();
    let report = run(f.root, &f.input)?;
    assert_eq!(
        serde_json::to_value(lookup::expand(&report, id)?)?,
        f.input["uncertainties"][0]
    );
    f.input["links"][0]["basis"] = json!({"kind":"unresolved"});
    let unlinked = f.lookup("cough")?;
    assert_eq!(unlinked["navigation"], json!({}));
    assert!(!unlinked.to_string().contains(&treats));
    f.input["snapshot"] = json!([]);
    assert!(lookup::expand(&run(f.root, &f.input)?, id).is_err());
    f.input["uncertainties"][0]["evidence"][0]["quote"] = json!("altered");
    assert!(f.lookup("cough").is_err());
    Ok(())
}

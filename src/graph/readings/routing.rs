//! Routing narrows a decoding task, not the meaning or coverage of a unit.
//! An unrecognized or mixed section retains the entire closed vocabulary.
use super::*;
use clap::ValueEnum;
use registry::Relation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub(in crate::graph) enum Branch {
    All,
    Observation,
    Course,
    Care,
    Preparation,
}

impl Branch {
    pub(in crate::graph) fn includes(self, r: Relation) -> bool {
        use Relation::*;
        if self == Self::All {
            return true;
        }
        match r {
            Sign | Examines | Finding | Interpretation | Resembles | Favors | WeighsAgainst
            | WarningSign => self == Self::Observation,
            Stage | Duration | Progression | Recovery | Recurrence | AttributedCause | Exposure
            | RiskFactor | Complication | Outcome => self == Self::Course,
            Before | After | ConcurrentWith => true,
            TreatsCondition | RelievesSymptom | PreventsComplication | SupportsRecovery
            | GeneralCare | Rest | Diet | Nursing | Hygiene | Procedure | EnvironmentalChange => {
                self == Self::Care
            }
            Formulation | FormulationVariant | Ingredient | PreparationStep | Administration
            | StopWhen | ChangeWhen | AdverseEffect | Caution | Contraindication | Combine
            | AvoidCombination | Prefer | Substitute | AfterFailure | ExpectedBenefit
            | ReportedResult => matches!(self, Self::Care | Self::Preparation),
        }
    }
}

fn route(path: &[String], text: &str) -> Branch {
    route_version(path, text, false)
}

pub(super) fn sign_pair(noun: &str, verb: &str) -> bool {
    [
        ("symptom", "is"),
        ("symptoms", "are"),
        ("sign", "is"),
        ("signs", "are"),
        ("patient", "complains"),
    ]
    .iter()
    .any(|(n, v)| noun.eq_ignore_ascii_case(n) && verb.eq_ignore_ascii_case(v))
}

fn route_version(path: &[String], text: &str, historical: bool) -> Branch {
    let mut branch = None;
    // Only an actual subheading or a marked lead-in is a routing cue. A
    // condition title or an incidental word in prose cannot prune the labels.
    let headings = text.lines().filter_map(|line| {
        let line = line.trim_start();
        let body = line.trim_start_matches('*');
        let width = line.len() - body.len();
        if !(1..=3).contains(&width) {
            return None;
        }
        let (label, rest) = body.split_once(&line[..width])?;
        (rest.trim_start().starts_with('—') || rest.trim().is_empty()).then_some(label)
    });
    for label in path.iter().skip(2).map(String::as_str).chain(headings) {
        let candidate = match label
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_ascii_lowercase()
            .as_str()
        {
            "signs" | "symptoms" | "diagnosis" | "examination" => Branch::Observation,
            "cause" | "causes" | "course" | "prognosis" => Branch::Course,
            "treatment" | "remedies" | "care" => Branch::Care,
            "preparation" | "directions" | "ingredients" => Branch::Preparation,
            _ => continue,
        };
        branch = Some(match branch {
            None => candidate,
            Some(previous) if previous == candidate => previous,
            Some(Branch::Care) if candidate == Branch::Preparation => Branch::Care,
            Some(Branch::Preparation) if candidate == Branch::Care => Branch::Care,
            _ => return Branch::All,
        });
    }
    let Some(branch) = branch else {
        return Branch::All;
    };
    // A section on treatment can also explain what caused the illness.
    // Contrary cues may widen the grammar, never assert a relation or
    // narrow an otherwise unclassified passage.
    let mut previous = "";
    for word in text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
    {
        let cue = if (word.eq_ignore_ascii_case("from")
            && ["results", "result", "arises", "arise"]
                .iter()
                .any(|w| previous.eq_ignore_ascii_case(w)))
            || (previous.eq_ignore_ascii_case("caused") && word.eq_ignore_ascii_case("by"))
        {
            Some(Relation::AttributedCause)
        } else if sign_pair(previous, word)
            && (!historical || previous.eq_ignore_ascii_case("symptoms"))
        {
            Some(Relation::Sign)
        } else if previous.eq_ignore_ascii_case("treatment") && word.eq_ignore_ascii_case("of") {
            Some(Relation::TreatsCondition)
        } else {
            None
        };
        if cue.is_some_and(|r| !branch.includes(r)) {
            return Branch::All;
        }
        previous = word;
    }
    branch
}

fn compile(branch: Branch, selectors: Value) -> Value {
    let mut positive = schema_for(selectors, branch);
    // Make contradictory none/claims states impossible during sampling. A
    // separate strict variant preserves the old receipt grammar byte-for-byte.
    let negative = object(json!({
        "none":{"const":true},"reason":choices("no_relevant_assertion insufficient_evidence ambiguous_meaning missing_label"),
        "claims":{"const":[]},"patterns":{"const":[]},"flags":positive["properties"]["flags"],"changes":positive["properties"]["changes"]
    }));
    positive["properties"]["claims"]["minItems"] = json!(1);
    positive["properties"]["none"] = json!({"const":false});
    positive["properties"]["reason"] = json!({"const":"claims"});
    let definitions: Vec<_> = registry::DEFINITIONS
        .iter()
        .filter(|d| branch.includes(d.relation))
        .collect();
    let schema = json!({"anyOf":[positive,negative]});
    json!({"registry":registry::pin(),"branch":branch,"definitions":definitions,"ranking":registry::RANK_RULE,"schema":schema,
        "scope":if branch==Branch::All {"all_registered_labels"}else{"branch_only"},
        "next":if branch==Branch::All {None}else{Some(Branch::All)}})
}

pub(in crate::graph) fn grammar(branch: Branch) -> Value {
    compile(branch, choices("previous target next"))
}

pub(super) fn request(w: &Window, requested: &str) -> Result<Value> {
    let target = &w.parts["target"];
    let branch = if requested == "auto" {
        route(&target.unit.path, &target.text)
    } else if requested == "replay-v2" {
        route_version(&target.unit.path, &target.text, true)
    } else {
        Branch::from_str(requested, false).map_err(anyhow::Error::msg)?
    };
    let mut result = compile(
        branch,
        json!({"type":"string","enum":w.parts.keys().collect::<Vec<_>>()}),
    );
    result["context"] = json!(w.context());
    result["revision"] = json!(w.source.revision);
    result["dependencies"] = json!(w.dependencies);
    result["instructions"] = json!(format!(
        "{}\nRead all of the supplied article. Use only this branch's labels. A claim outside this branch is not evidence that the ontology lacks a label. Flag uncovered text as suspected_omission and cite it. A branch-only abstention cannot close a unit.",
        w.rules()
    ));
    result["binding"] = json!(digest(&serde_json::to_vec(&result)?));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_heading_or_mixed_cues_never_force_a_label() {
        let mut path = vec!["Chapter".to_owned(), "Treatment".to_owned()];
        assert_eq!(route(&path, "He speaks of treatment."), Branch::All);
        assert_eq!(route(&path, "***Treatment.***—At first ..."), Branch::Care);
        path.push("Symptoms".into());
        assert_eq!(route(&path, "***Treatment.***—At first ..."), Branch::All);
        assert_eq!(route(&path, "Fever"), Branch::Observation);
        path[2] = "Cause".to_owned();
        assert_eq!(route(&path, "Fever"), Branch::Course);
        assert_eq!(route(&path, "***Symptoms.***—Fever"), Branch::All);
    }
    #[test]
    fn contrary_evidence_widens_but_never_creates_a_route() {
        let care = vec!["Chapter".into(), "Illness".into(), "Treatment".into()];
        for lead in [
            "The patient complains of cold.",
            "The first symptom is pain.",
            "Signs are chills.",
            "The sign is pallor.",
        ] {
            assert_eq!(route(&care, lead), Branch::All);
            assert_eq!(route_version(&care, lead, true), Branch::Care);
        }
        let path = vec!["Chapter".into(), "Condition".into()];
        let mixed = "The disease results\nfrom exposure.";
        assert_eq!(route(&path, mixed), Branch::All);
        assert_eq!(
            route(&path, &format!("***Treatment.***—{mixed}")),
            Branch::All
        );
        assert_eq!(route(&path, &format!("*Cause.*—{mixed}")), Branch::Course);
        assert_eq!(
            route(&path, "*Symptoms.*—Pain.\n**Treatment.**—Rest."),
            Branch::All
        );
        assert_eq!(route(&path, "*Symptoms.*—Pain."), Branch::Observation);
        assert_eq!(route(&path, "*Symptoms* were absent."), Branch::All);
    }
    #[test]
    fn branch_excludes_wrong_role_but_never_forces_a_positive() -> Result<()> {
        let answer = super::super::tests::sign();
        let none = json!({"reason":"ambiguous_meaning","none":true,"patterns":[],"claims":[],"flags":[],"changes":[]});
        for branch in Branch::value_variants() {
            let g = grammar(*branch);
            let schema = &g["schema"];
            assert!(conforms(&none, schema));
            assert_eq!(
                conforms(&answer, schema),
                matches!(branch, Branch::All | Branch::Observation)
            );
            let mut wrong = answer.clone();
            wrong["none"] = json!(true);
            assert!(!conforms(&wrong, schema));
            let mut empty = none.clone();
            empty["reason"] = json!("claims");
            assert!(!conforms(&empty, schema));
        }
        let s = super::super::tests::fixture()?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let g = request(&w, "observation")?;
        assert!(conforms(&answer, &g["schema"]));
        let mut ranked = answer.clone();
        ranked["claims"][0]["qualifiers"] = json!([{
            "kind":"modality","value":"uncertain","target":"degree",
            "evidence":ranked["claims"][0]["predicate"]
        }]);
        assert!(conforms(&ranked, &g["schema"]));
        ranked["claims"][0]["qualifiers"][0]["kind"] = json!("frequency");
        ranked["claims"][0]["qualifiers"][0]["value"] = json!("usual");
        assert!(!conforms(&ranked, &g["schema"]));
        let mut other = answer;
        other["claims"][0]["predicate"][0]["where"] = json!("previous");
        assert!(!conforms(&other, &g["schema"]));
        assert_eq!(g["next"], "all");
        Ok(())
    }
}

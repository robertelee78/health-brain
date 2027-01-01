//! Closed, compiled contract. An imported manifest is a compatibility check,
//! never a way for an edition or a reader to install new labels or queries.
use super::{
    Source,
    claims::{self, Claim, Detail, Target},
    readings,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs::File, io::BufReader, path::PathBuf, sync::LazyLock};

#[derive(Serialize)]
pub(super) struct Definition {
    pub relation: Relation,
    pub from: &'static str,
    pub to: &'static str,
    meaning: &'static str,
    support: &'static str,
    example: &'static str,
    near_miss: &'static str,
}

macro_rules! define_relations {
    ($($name:ident => ($from:ident, $to:ident, $meaning:literal, $proof:literal, $yes:literal, $no:literal)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all="snake_case")]
        pub(super) enum Relation { $($name),+ }
        pub(super) const DEFINITIONS: &[Definition] = &[$(Definition {
            relation: Relation::$name, from:stringify!($from), to:stringify!($to),
            meaning:$meaning, support:$proof, example:$yes, near_miss:$no,
        }),+];
        impl Relation {
            pub(super) fn definition(self) -> &'static Definition { &DEFINITIONS[self as usize] }
        }
    }
}
include!("definitions.rs");

impl Relation {
    pub(super) fn care_target(self) -> bool {
        use Relation::*;
        matches!(
            self,
            Formulation
                | FormulationVariant
                | PreparationStep
                | Administration
                | TreatsCondition
                | RelievesSymptom
                | PreventsComplication
                | SupportsRecovery
                | GeneralCare
                | Rest
                | Diet
                | Nursing
                | Hygiene
                | Procedure
                | EnvironmentalChange
        )
    }
}

pub(super) const TARGETS: &[Target] = &[
    Target::Subject,
    Target::Relation,
    Target::Object,
    Target::Claim,
];
const LINK_TARGETS: &[Target] = &[Target::Relation, Target::Claim];
pub(super) const RANK_MODALITIES: &[claims::Modality] = &[
    claims::Modality::Uncertain,
    claims::Modality::Probable,
    claims::Modality::Possible,
];
pub(super) const RANK_RULE: &str = "A ranking among comparable links is a literal degree on the relation, not absolute frequency. Cite the rank separately from its hedge. For 'perhaps the most frequent', rank = 'most frequent', modality uncertain targets degree, not causation. Cite the comparison set and any antecedent as additional ordered evidence of that degree. Do not infer a set. Flag unresolved scope or a hedged endpoint degree.";

pub(super) fn validate(claim: &Claim) -> Result<()> {
    let def = claim.relation.definition();
    ensure!(
        !claim.subject.is_empty() && !claim.object.is_empty() && !claim.predicate.is_empty(),
        "{} and {} require evidence and a predicate",
        def.from,
        def.to
    );
    ensure!(
        claim.subject != claim.object,
        "the two roles cannot cite the identical occurrence"
    );
    for q in &claim.qualifiers {
        if q.target == Target::Degree {
            ensure!(
                matches!(q.detail, Detail::Modality(m) if RANK_MODALITIES.contains(&m))
                    && claim
                        .qualifiers
                        .iter()
                        .filter(|v| v.target == Target::Relation && v.detail == Detail::Degree)
                        .count()
                        == 1,
                "rank modality requires one relation degree"
            );
            continue;
        }
        let targets = match q.detail {
            Detail::AppliesTo(_) => LINK_TARGETS,
            _ => TARGETS,
        };
        ensure!(targets.contains(&q.target), "invalid qualifier target");
    }
    Ok(())
}

// Group labels with the same endpoint types so the grammar has one unambiguous
// branch per role pair, rather than a copy of the span grammar per label.
pub(super) fn edges(spans: &Value, branch: readings::Branch) -> Value {
    let mut groups = BTreeMap::new();
    for d in DEFINITIONS.iter().filter(|d| branch.includes(d.relation)) {
        groups
            .entry((d.from, d.to))
            .or_insert_with(Vec::new)
            .push(d.relation);
    }
    let branches: Vec<_> = groups
        .into_iter()
        .map(|((from, to), labels)| {
            readings::object(
                json!({"relation":{"type":"string","enum":labels},(from):spans,(to):spans}),
            )
        })
        .collect();
    json!({"anyOf":branches})
}

#[derive(Deserialize)]
pub(super) struct Edge {
    pub relation: Relation,
    #[serde(flatten)]
    endpoints: BTreeMap<String, Value>,
}
impl Edge {
    pub(super) fn endpoints(&self) -> Result<(&Value, &Value)> {
        let d = self.relation.definition();
        ensure!(
            self.endpoints.len() == 2,
            "expected only {} and {}",
            d.from,
            d.to
        );
        Ok((
            self.endpoints
                .get(d.from)
                .with_context(|| format!("missing {}", d.from))?,
            self.endpoints
                .get(d.to)
                .with_context(|| format!("missing {}", d.to))?,
        ))
    }
}

pub(super) fn contract() -> Value {
    let templates: Vec<_>=DEFINITIONS.iter().map(|d|json!({"relation":d.relation,
        "parameters":{"role":[d.from,d.to],"unit":"edition unit ID"},"returns":"anchored claim in asserted direction"})).collect();
    let care: Vec<_> = DEFINITIONS
        .iter()
        .filter(|d| d.relation.care_target())
        .map(|d| d.relation)
        .collect();
    json!({"version":2,"support_rules":2,"definitions":DEFINITIONS,"reader":readings::schema(),
        "ranking":{"rule":RANK_RULE,"modality_target":Target::Degree,"modalities":RANK_MODALITIES},
        "constraints":{"evidence":["subject","predicate","object","each qualifier"],"distinct_endpoint_occurrences":true,
         "targets":TARGETS,"editorial_links":{"applies_to":{"targets":LINK_TARGETS,"parent_relations":care}}},"queries":templates})
}
static PIN: LazyLock<String> = LazyLock::new(|| {
    readings::digest(&serde_json::to_vec(&contract()).expect("serializable registry"))
});
pub(super) fn pin() -> &'static str {
    PIN.as_str()
}

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Compile the branch schema without reading an edition or invoking a provider.
    #[arg(long, conflicts_with_all = ["source","verify"])]
    grammar: Option<readings::Branch>,
    /// Check a previously exported registry for exact compatibility.
    #[arg(long)]
    verify: Option<PathBuf>,
    /// Bind a relationship query to a reviewed source and proposed claim batch.
    #[arg(long,requires_all=["claims","relation","role","unit"])]
    source: Option<PathBuf>,
    #[arg(long, requires = "source")]
    claims: Option<PathBuf>,
    #[arg(long, requires = "source")]
    relation: Option<String>,
    #[arg(long, requires = "source")]
    role: Option<String>,
    #[arg(long, requires = "source")]
    unit: Option<String>,
    /// Only signs explicitly described as characteristic.
    #[arg(long, requires = "source")]
    characteristic: bool,
    /// Match only an explicit frequency, never a class or list quantifier.
    #[arg(long, requires = "source")]
    frequency: Option<String>,
    /// Filter for uncertainty of the assertion itself, not of its ranking.
    #[arg(long, requires = "source")]
    uncertain_link: bool,
}

fn check_manifest(value: &Value) -> Result<()> {
    ensure!(
        value == &json!({"digest":pin(),"contract":contract()}),
        "missing, duplicate or incompatible relationship contract"
    );
    Ok(())
}

pub(crate) fn run(args: Args) -> Result<Value> {
    if let Some(branch) = args.grammar {
        return Ok(readings::grammar(branch));
    }
    if let Some(file) = args.verify {
        check_manifest(&serde_json::from_reader(BufReader::new(File::open(file)?))?)?;
    }
    let Some(path) = args.source else {
        return Ok(json!({"digest":pin(),"contract":contract()}));
    };
    let source = Source::open(&path)?;
    let relation: Relation = serde_json::from_value(json!(args.relation))?;
    let d = relation.definition();
    let role = args.role.context("missing role")?;
    ensure!(
        role == d.from || role == d.to,
        "incompatible role for relation"
    );
    let unit = args.unit.context("missing unit")?;
    source.unit(&unit)?;
    let mut batch = claims::inspect(&source, &args.claims.context("missing batch")?)?;
    let frequency = args
        .frequency
        .map(|f| serde_json::from_value(json!(f)))
        .transpose()?;
    batch.claims.retain(|_, claim| {
        let spans = if role == d.from {
            &claim.subject
        } else {
            &claim.object
        };
        claim.relation == relation
            && spans.iter().any(|e| e.unit == unit)
            && (!args.uncertain_link || claim.uncertain_link())
            && (!args.characteristic
                || claim
                    .qualifiers
                    .iter()
                    .any(|q| q.detail == Detail::Characteristic))
            && frequency.is_none_or(|f| {
                claim
                    .qualifiers
                    .iter()
                    .any(|q| q.detail == Detail::Frequency(f))
            })
    });
    Ok(json!({"digest":pin(),"proposals":batch.claims}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_drift_even_with_the_original_digest() {
        let manifest = json!({"digest":pin(),"contract":contract()});
        check_manifest(&manifest).unwrap();
        for change in ["duplicate", "missing", "version"] {
            let mut other = manifest.clone();
            let defs = other["contract"]["definitions"].as_array_mut().unwrap();
            match change {
                "duplicate" => defs.push(defs[0].clone()),
                "missing" => {
                    defs.pop();
                }
                _ => other["contract"]["version"] = json!(0),
            }
            assert!(check_manifest(&other).is_err());
        }
    }
    #[test]
    fn incompatible_roles_do_not_become_edges() {
        let wrong: Edge =
            serde_json::from_value(json!({"relation":"sign","from_condition":[1],"to_cause":[2]}))
                .unwrap();
        assert!(wrong.endpoints().is_err());
        for def in DEFINITIONS {
            assert_ne!(def.from, def.to);
            assert!(
                [def.meaning, def.support, def.example, def.near_miss]
                    .iter()
                    .all(|s| !s.trim().is_empty())
            );
            assert_ne!(def.example, def.near_miss);
        }
    }
}

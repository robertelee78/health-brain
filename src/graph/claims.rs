use super::{Evidence, Source};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, io::BufReader, path::Path};

// The wire vocabulary is versioned together with semantic IDs. There is no
// free-text fallback relation; unfamiliar vocabulary is held for review.
macro_rules! vocabulary {
    ($name:ident: $($value:ident),+) => {
        #[derive(Debug,Clone,Copy,PartialEq,Eq,Deserialize,Serialize)]
        #[serde(rename_all="snake_case")]
        pub(super) enum $name { $($value),+ }
    };
}
vocabulary!(Relation: Sign, Examines, Finding, Interpretation, Resembles, Favors, WeighsAgainst,
    Stage, Duration, Progression, Recovery, Recurrence, AttributedCause, Exposure, RiskFactor,
    Complication, Outcome, WarningSign, Before, After, ConcurrentWith,
    TreatsCondition, RelievesSymptom, PreventsComplication, SupportsRecovery, GeneralCare,
    Rest, Diet, Nursing, Hygiene, Procedure, EnvironmentalChange,
    Formulation, FormulationVariant, Ingredient, PreparationStep, Administration,
    StopWhen, ChangeWhen, AdverseEffect, Caution, Contraindication, Combine, AvoidCombination,
    Prefer, Substitute, AfterFailure, ExpectedBenefit, ReportedResult);
vocabulary!(Target: Subject, Relation, Object, Claim);
vocabulary!(Polarity: Positive, Negative);
vocabulary!(Frequency: Always, Usual, Frequent, Sometimes, Rare, Never);
vocabulary!(Degree: Slight, Moderate, Marked, Severe, Extreme, Greater, Lesser);
vocabulary!(Modality: Asserted, Possible, Probable, Conditional, Recommended, Required, Forbidden, Uncertain);
vocabulary!(AgeUnit: Day, Week, Month, Year);
vocabulary!(PatternKind: Combination, Sequence);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bound {
    pub(super) number: u32,
    pub(super) unit: AgeUnit,
    pub(super) inclusive: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    rename_all = "snake_case",
    tag = "kind",
    content = "value",
    deny_unknown_fields
)]
pub(super) enum Detail {
    Polarity(Polarity),
    Frequency(Frequency),
    Degree(Degree),
    Modality(Modality),
    MinimumAge(Bound),
    MaximumAge(Bound),
    Population,
    Attribution,
    Timing,
    Variant,
    Exception,
    Condition,
    Stage,
    Duration,
    Alternative,
    InheritedScope,
    // These values consist solely of the recorded wording, never a converted dose.
    Quantity,
    Measure,
    Route,
    Schedule,
    AppliesTo(String),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Qualifier {
    pub(super) target: Target,
    pub(super) detail: Detail,
    pub(super) evidence: Vec<Evidence>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Claim {
    pub(super) subject: Vec<Evidence>,
    pub(super) relation: Relation,
    pub(super) predicate: Vec<Evidence>,
    pub(super) object: Vec<Evidence>,
    pub(super) qualifiers: Vec<Qualifier>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pattern {
    kind: PatternKind,
    members: Vec<String>,
    membership: Vec<Evidence>,
    order: Vec<Evidence>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    schema: u8,
    claims: Vec<serde_json::Value>,
    patterns: Vec<Pattern>,
}

#[derive(Serialize)]
pub(crate) struct Proposals {
    schema: u8,
    claims: BTreeMap<String, Claim>,
    patterns: BTreeMap<String, Pattern>,
    vocabulary_review: Vec<serde_json::Value>,
}

fn id(kind: &str, value: &impl Serialize) -> Result<String> {
    let mut digest = Sha256::new();
    serde_json::to_writer(&mut digest, value)?;
    Ok(format!("{kind}:1:{:x}", digest.finalize()))
}

impl Bound {
    fn check(&self, spans: &[Evidence], minimum: bool) -> Result<()> {
        let text = spans
            .iter()
            .map(|s| s.quote.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        let words: Vec<_> = text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let units = match self.unit {
            AgeUnit::Day => ["day", "days"],
            AgeUnit::Week => ["week", "weeks"],
            AgeUnit::Month => ["month", "months"],
            AgeUnit::Year => ["year", "years"],
        };
        let names = [
            "zero",
            "one",
            "two",
            "three",
            "four",
            "five",
            "six",
            "seven",
            "eight",
            "nine",
            "ten",
            "eleven",
            "twelve",
            "thirteen",
            "fourteen",
            "fifteen",
            "sixteen",
            "seventeen",
            "eighteen",
            "nineteen",
            "twenty",
        ];
        let mut bounds = words.windows(2).enumerate().filter(|(_, w)| {
            units.contains(&w[1])
                && (w[0].parse::<u32>().ok() == Some(self.number)
                    || names.get(self.number as usize) == Some(&w[0]))
        });
        let (index, _) = bounds
            .next()
            .ok_or_else(|| anyhow::anyhow!("age number and unit need explicit wording"))?;
        ensure!(bounds.next().is_none(), "ambiguous age endpoint");
        let cue = match (minimum, self.inclusive) {
            (true, false) => &["over", "above", "older than", "more than"][..],
            (false, false) => &["under", "below", "younger than", "less than"][..],
            (true, true) => &["at least", "or older", "and upwards", "not less than"][..],
            (false, true) => &["at most", "or younger", "not more than"][..],
        };
        let prefix = &words[..index];
        let suffix = &words[index + 2..];
        ensure!(
            cue.iter().any(|c| {
                let terms: Vec<_> = c.split_whitespace().collect();
                if c.starts_with("or ") || c.starts_with("and ") {
                    suffix
                        .strip_prefix(&["of", "age"])
                        .unwrap_or(suffix)
                        .starts_with(&terms)
                } else {
                    prefix
                        .strip_suffix(terms.as_slice())
                        .is_some_and(|prior| prior.last() != Some(&"not"))
                }
            }),
            "age endpoint needs explicit wording"
        );
        Ok(())
    }
}

impl Claim {
    // A typed link to a particular assertion, not to every use of a shared ingredient.
    pub(super) fn check_targets(&self, claims: &BTreeMap<String, Claim>) -> Result<()> {
        for q in &self.qualifiers {
            if let Detail::AppliesTo(key) = &q.detail {
                let Some(parent) = claims.get(key) else {
                    anyhow::bail!("missing scope target: {key}")
                };
                ensure!(
                    q.evidence.iter().any(|e| parent
                        .subject
                        .iter()
                        .chain(&parent.object)
                        .chain(&parent.predicate)
                        .any(|p| e.unit == p.unit
                            && e.span.scan == p.span.scan
                            && e.span.start < p.span.end
                            && p.span.start < e.span.end)),
                    "scope link must cite its target"
                );
                ensure!(
                    matches!(
                        parent.relation,
                        Relation::Formulation
                            | Relation::FormulationVariant
                            | Relation::PreparationStep
                            | Relation::Administration
                            | Relation::TreatsCondition
                            | Relation::RelievesSymptom
                            | Relation::PreventsComplication
                            | Relation::SupportsRecovery
                            | Relation::GeneralCare
                            | Relation::Rest
                            | Relation::Diet
                            | Relation::Nursing
                            | Relation::Hygiene
                            | Relation::Procedure
                            | Relation::EnvironmentalChange
                    ),
                    "scope must name a specific care claim, step or formulation"
                );
            }
        }
        Ok(())
    }

    pub(super) fn validate(&self, source: &Source) -> Result<String> {
        source.verify(&self.subject)?;
        source.verify(&self.predicate)?;
        source.verify(&self.object)?;
        for (i, q) in self.qualifiers.iter().enumerate() {
            source.verify(&q.evidence)?;
            match &q.detail {
                Detail::MinimumAge(b) => b.check(&q.evidence, true)?,
                Detail::MaximumAge(b) => b.check(&q.evidence, false)?,
                _ => (),
            }
            if matches!(
                q.detail,
                Detail::Polarity(_)
                    | Detail::Frequency(_)
                    | Detail::Degree(_)
                    | Detail::Modality(_)
                    | Detail::MinimumAge(_)
                    | Detail::MaximumAge(_)
            ) {
                ensure!(
                    !self.qualifiers[..i]
                        .iter()
                        .any(|prior| prior.target == q.target
                            && std::mem::discriminant(&prior.detail)
                                == std::mem::discriminant(&q.detail)),
                    "opposing or duplicate qualifiers need separate claims"
                );
            }
        }
        id("claim", self)
    }
}

impl Pattern {
    pub(super) fn validate(
        &self,
        source: &Source,
        claims: &BTreeMap<String, Claim>,
    ) -> Result<String> {
        ensure!(self.members.len() >= 2, "pattern needs multiple claims");
        for (i, key) in self.members.iter().enumerate() {
            ensure!(
                claims.contains_key(key) && !self.members[..i].contains(key),
                "missing or repeated pattern member"
            );
        }
        source.verify(&self.membership)?;
        match self.kind {
            PatternKind::Sequence => source.verify(&self.order)?,
            PatternKind::Combination => ensure!(self.order.is_empty(), "combination has no order"),
        }
        id("pattern", self)
    }
}

pub(crate) fn inspect(source: &Source, path: &Path) -> Result<Proposals> {
    let batch: Batch = serde_json::from_reader(BufReader::new(File::open(path)?))?;
    ensure!(batch.schema == 1, "unsupported vocabulary version");
    let mut out = Proposals {
        schema: 1,
        claims: BTreeMap::new(),
        patterns: BTreeMap::new(),
        vocabulary_review: Vec::new(),
    };
    for raw in batch.claims {
        let claim: Claim = match Claim::deserialize(&raw) {
            Ok(c) => c,
            Err(e) if e.to_string().starts_with("unknown variant ") => {
                out.vocabulary_review.push(raw);
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        out.claims.insert(claim.validate(source)?, claim);
    }
    for c in out.claims.values() {
        c.check_targets(&out.claims)?;
    }
    for p in batch.patterns {
        out.patterns.insert(p.validate(source, &out.claims)?, p);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anchors::Slice;

    #[test]
    fn age_bound_needs_number_unit_and_direction() {
        let mut e = Evidence {
            revision: "r".into(),
            unit: "u".into(),
            span: Slice {
                scan: 1,
                start: 0,
                end: 7,
            },
            quote: "infants".into(),
        };
        let mut b = Bound {
            number: 3,
            unit: AgeUnit::Month,
            inclusive: false,
        };
        assert!(b.check(std::slice::from_ref(&e), false).is_err());
        e.quote = "under three\nmonths of age".into();
        b.check(std::slice::from_ref(&e), false).unwrap();
        assert!(b.check(std::slice::from_ref(&e), true).is_err());
        b.inclusive = true;
        assert!(b.check(&[e], false).is_err());
    }
}

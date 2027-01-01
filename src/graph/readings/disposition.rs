use super::*;
use crate::graph::{cards, unique::Unique};
mod editorial;
mod withheld;
pub(crate) use editorial::adjudicate;
pub(in crate::graph) use withheld::disputed_spans;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Reason {
    Claims,
    NoRelevantAssertion,
    InsufficientEvidence,
    AmbiguousMeaning,
    MissingLabel,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Concern {
    InsufficientEvidence,
    AmbiguousMeaning,
    MissingLabel,
    SuspectedOmission,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReaderFlag {
    kind: Concern,
    detail: String,
    evidence: Value,
}

pub(super) struct Report {
    reason: Reason,
    flags: Vec<Value>,
    pub(super) entries: Entries,
}

impl Report {
    pub(super) fn new(
        w: &Window,
        reason: Reason,
        flags: Vec<ReaderFlag>,
        entries: Entries,
    ) -> Result<Self> {
        let mut normalized = Vec::with_capacity(flags.len());
        for flag in flags {
            let evidence = w.spans(&flag.evidence)?;
            verify(
                w.source,
                &w.parts["target"].unit.id,
                &flag.detail,
                &evidence,
            )?;
            normalized.push(json!({"kind":flag.kind,"detail":flag.detail,"evidence":evidence}));
        }
        Ok(Self {
            reason,
            flags: normalized,
            entries,
        })
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Missing,
    Malformed { error: String },
    Partial(partial::Partial),
    Completed { reason: Reason },
}

#[derive(Serialize)]
pub(super) struct Audit {
    model: String,
    #[serde(flatten)]
    outcome: Outcome,
}

type Input = (Option<String>, Audit, Vec<Value>, Entries);

impl Audit {
    fn inspect(&self, index: usize) -> Result<Value> {
        let Outcome::Partial(partial) = &self.outcome else {
            anyhow::bail!("inspection requires a partial reading")
        };
        partial.inspect(index)
    }

    pub(super) fn load(path: &Path, w: &Window, binding: &Binding) -> Result<Input> {
        let audit = |outcome| Audit {
            model: binding.model.clone(),
            outcome,
        };
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((None, audit(Outcome::Missing), vec![], Entries::new()));
            }
            Err(e) => return Err(e.into()),
        };
        let hash = Some(digest(&bytes));
        let decode = || {
            let start: Binding = serde_json::from_slice(
                &fs::read(path.with_extension("started")).context("missing attempt marker")?,
            )?;
            ensure!(
                start == *binding && !path.with_extension("failed").try_exists()?,
                "stale or failed attempt"
            );
            serde_json::from_slice::<Receipt>(&bytes)?.decode(w, binding)
        };
        Ok(match decode() {
            Ok(Decoded::Completed(Report {
                reason,
                flags,
                entries,
            })) => (hash, audit(Outcome::Completed { reason }), flags, entries),
            Ok(Decoded::Partial(partial)) => (
                hash,
                audit(Outcome::Partial(partial)),
                vec![],
                Entries::new(),
            ),
            Err(e) => (
                hash,
                audit(Outcome::Malformed {
                    error: format!("{e:#}"),
                }),
                vec![],
                Entries::new(),
            ),
        })
    }

    #[cfg(test)]
    pub(super) fn claims(entries: Entries) -> Input {
        (
            None,
            Self {
                model: String::new(),
                outcome: Outcome::Completed {
                    reason: Reason::Claims,
                },
            },
            vec![],
            entries,
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Checks {
    inputs: [String; 2],
    flags: Vec<Flag>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
enum Check {
    WrongLabel { candidate: String },
    FailedCheck { candidate: Option<String> },
    SuspectedOmission,
    MissingLabel,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Flag {
    check: Check,
    detail: String,
    evidence: Vec<Evidence>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Disposition {
    Rejected,
    SourceIndeterminate,
    Select {
        candidate: String,
        support: Findings,
    },
    Correct {
        claim: Claim,
        support: Findings,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Findings {
    entailment: String,
    qualifications: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    proof: String,
    disposition: Disposition,
    reviewer: String,
    rationale: String,
    evidence: Vec<Evidence>,
}

#[derive(Default, Serialize)]
struct Card {
    reasons: Vec<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    proof: String,
    decision: Option<Decision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<Decision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    correction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reproduced: Option<bool>,
}

#[derive(PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Incomplete,
    VocabularyBlocked,
    PendingReview,
    AutoEmpty,
    Complete,
}

#[derive(Serialize)]
pub(super) struct Comparison {
    unit: String,
    revision: String,
    inputs: [Option<String>; 2],
    readings: [Audit; 2],
    pub(super) verified: Entries,
    pub(super) disputed: Entries,
    cards: BTreeMap<String, Card>,
    addition_proof: String,
    pub(super) human_adjudicated: Entries,
    pub(super) corroborated_corrections: Entries,
    #[serde(skip)]
    pub(super) relations: BTreeSet<String>,
    blind: Option<Value>,
    wrong_labels: usize,
    missing_labels: usize,
    // Card IDs, not graph IDs. Expanding the decision reveals reason and source spans.
    uncertainty: Vec<String>,
    status: Status,
}

pub(super) fn compare(unit: String, revision: String, reports: [Input; 2]) -> Comparison {
    let [
        (a, first, left_flags, left),
        (b, second, right_flags, mut right),
    ] = reports;
    let mut c = Comparison {
        unit,
        revision,
        inputs: [a, b],
        readings: [first, second],
        verified: Entries::new(),
        disputed: Entries::new(),
        cards: BTreeMap::new(),
        addition_proof: String::new(),
        relations: left
            .values()
            .chain(right.values())
            .filter_map(|entry| entry["relation"].as_str().map(str::to_owned))
            .collect(),
        human_adjudicated: Entries::new(),
        corroborated_corrections: Entries::new(),
        blind: None,
        wrong_labels: 0,
        missing_labels: 0,
        uncertainty: vec![],
        status: Status::Incomplete,
    };
    for (id, value) in left {
        match right.remove(&id) {
            Some(other) if other == value => {
                c.verified.insert(id, value);
            }
            other => c.disagree(id, value, other.unwrap_or(Value::Null)),
        }
    }
    for (id, value) in right {
        c.disagree(id, Value::Null, value);
    }
    for (reader, flags) in [left_flags, right_flags].into_iter().enumerate() {
        if let Outcome::Completed { reason } = c.readings[reader].outcome
            && !matches!(reason, Reason::Claims | Reason::NoRelevantAssertion)
        {
            c.raise("none", json!({"reader":reader,"kind":reason}));
        }
        for (i, mut flag) in flags.into_iter().enumerate() {
            flag["reader"] = json!(reader);
            c.raise(&format!("reader:{reader}:{i}"), flag);
        }
    }
    c
}

fn verify(source: &Source, unit: &str, detail: &str, evidence: &[Evidence]) -> Result<()> {
    ensure!(!detail.trim().is_empty(), "review needs an explanation");
    source.verify(evidence)?;
    ensure!(
        evidence.iter().any(|e| e.unit == unit),
        "review must cite target unit"
    );
    Ok(())
}

impl Comparison {
    pub(super) fn obligations(
        &self,
        w: &Window,
        gaps: &mut BTreeMap<String, Vec<Evidence>>,
    ) -> Result<BTreeSet<String>> {
        for (id, card) in &self.cards {
            for reason in &card.reasons {
                if reason["kind"] == "missing_label" {
                    ensure!(
                        gaps.insert(
                            id.clone(),
                            serde_json::from_value(reason["evidence"].clone())
                                .context("unanchored vocabulary gap")?
                        )
                        .is_none(),
                        "ambiguous vocabulary gap"
                    );
                }
            }
        }
        ensure!(
            gaps.len() == self.missing_labels,
            "unresolved vocabulary gap"
        );
        let mut ids: BTreeSet<_> = self
            .verified
            .keys()
            .chain(self.cards.keys())
            .cloned()
            .collect();
        for (i, audit) in self.readings.iter().enumerate() {
            let family = MODELS[i].2;
            match &audit.outcome {
                Outcome::Missing => (),
                Outcome::Malformed { .. } => {
                    anyhow::bail!("untrusted {family} receipt; preserve it for investigation")
                }
                Outcome::Completed { .. } => {
                    ids.insert(format!("reading:{family}"));
                }
                Outcome::Partial(partial) => {
                    for (kind, row) in partial.review_rows() {
                        let field = row["field"].as_str().unwrap_or(kind);
                        let id = format!("{family}:{field}:{}", row["index"]);
                        if row["unverified"]["kind"] == "missing_label" {
                            gaps.insert(id.clone(), w.spans(&row["unverified"]["evidence"])?);
                        }
                        ids.insert(id);
                    }
                }
            }
        }
        Ok(ids)
    }

    pub(super) fn rejected_rows(&self) -> impl Iterator<Item = (String, &Value)> {
        self.readings
            .iter()
            .zip(MODELS)
            .filter_map(|(audit, (_, _, family))| {
                let Outcome::Partial(partial) = &audit.outcome else {
                    return None;
                };
                Some(
                    partial
                        .rejected_rows()
                        .map(move |(i, raw)| (format!("{family}:rejected_row:{i}"), raw)),
                )
            })
            .flatten()
    }

    fn disagree(&mut self, id: String, left: Value, right: Value) {
        self.raise(&id, json!({"kind":"disagreement"}));
        self.disputed.insert(id, Value::Array(vec![left, right]));
    }

    fn raise(&mut self, id: &str, reason: Value) {
        self.missing_labels += usize::from(reason["kind"] == "missing_label");
        self.wrong_labels += usize::from(reason["kind"] == "wrong_label");
        self.cards
            .entry(id.to_owned())
            .or_default()
            .reasons
            .push(reason);
    }

    pub(super) fn check_support(&mut self, source: &Source, blind_correction: bool) -> Result<()> {
        let mut failures = vec![];
        for (id, value) in self.verified.iter().chain(
            self.disputed
                .iter()
                .map(|(k, pair)| (k, &pair[usize::from(pair[0].is_null())])),
        ) {
            if id.starts_with("claim:") {
                let claim = Claim::deserialize(value)?;
                // A disputed proposal still needs an editor, and a blind correction
                // already has one. Neither is an automatic whole-unit extraction.
                let support = if blind_correction || self.disputed.contains_key(id) {
                    claim.check_source_review(source)
                } else {
                    claim.check_support(source)
                };
                if let Err(error) = support {
                    failures.push((id.clone(), error.to_string()));
                }
            }
        }
        for (id, detail) in failures {
            self.fail_check(
                &id,
                json!({"kind":"failed_check", "rules":2, "detail":detail}),
            )?;
        }
        Ok(())
    }
    // Call before review for deterministic checks on otherwise matching claims.
    pub(super) fn fail_check(&mut self, id: &str, reason: Value) -> Result<()> {
        if let Some(value) = self.verified.remove(id) {
            self.disputed
                .insert(id.to_owned(), Value::Array(vec![value.clone(), value]));
        }
        ensure!(
            self.disputed.contains_key(id),
            "unknown flagged candidate {id}"
        );
        self.raise(id, reason);
        Ok(())
    }

    fn checks(&mut self, source: &Source, checks: Checks) -> Result<()> {
        ensure!(
            self.inputs.each_ref().map(Option::as_deref)
                == checks.inputs.each_ref().map(|s| Some(s.as_str())),
            "stale check inputs"
        );
        for (i, flag) in checks.flags.into_iter().enumerate() {
            verify(source, &self.unit, &flag.detail, &flag.evidence)?;
            let mut reason = serde_json::to_value(&flag.check)?;
            reason["detail"] = Value::String(flag.detail);
            reason["evidence"] = serde_json::to_value(flag.evidence)?;
            match flag.check {
                Check::WrongLabel { candidate } => {
                    ensure!(
                        candidate.starts_with("claim:"),
                        "wrong label must name an existing claim"
                    );
                    self.fail_check(&candidate, reason)?;
                }
                Check::FailedCheck {
                    candidate: Some(candidate),
                } => self.fail_check(&candidate, reason)?,
                Check::FailedCheck { candidate: None }
                | Check::SuspectedOmission
                | Check::MissingLabel => self.raise(&format!("check:{i}"), reason),
            }
        }
        Ok(())
    }

    pub(super) fn review(&mut self, w: &Window, dir: &Path) -> Result<()> {
        let source = w.source;
        if !self
            .readings
            .iter()
            .all(|a| matches!(a.outcome, Outcome::Completed { .. }))
        {
            return Ok(());
        }
        let flags = dir.join("flags.json");
        if flags.try_exists()? {
            self.checks(source, serde_json::from_slice(&fs::read(flags)?)?)?;
        }
        // A disputed member cannot support an independently verified pattern.
        let affected: Vec<_> = self
            .verified
            .iter()
            .filter_map(|(id, value)| {
                let members = value["members"].as_array()?;
                members
                    .iter()
                    .any(|m| m.as_str().is_some_and(|k| self.disputed.contains_key(k)))
                    .then(|| id.clone())
            })
            .collect();
        for id in affected {
            self.fail_check(&id, json!({"kind":"disputed_member"}))?;
        }
        self.addition_proof = digest(&serde_json::to_vec(&(
            "editorial-v1",
            &self.unit,
            &self.revision,
            &self.inputs,
            &self.cards,
        ))?);
        for (id, card) in &mut self.cards {
            card.proof = digest(&serde_json::to_vec(&(&self.addition_proof, id))?);
        }
        self.editorial(w, dir)?;
        self.status = if self.missing_labels > 0 {
            Status::VocabularyBlocked
        } else if self.cards.values().any(Card::pending) {
            Status::PendingReview
        } else if self.cards.is_empty()
            && self.readings.iter().all(|a| {
                matches!(
                    a.outcome,
                    Outcome::Completed {
                        reason: Reason::NoRelevantAssertion
                    }
                )
            })
        {
            Status::AutoEmpty
        } else {
            Status::Complete
        };
        Ok(())
    }

    pub(super) fn require(&self, complete: bool) -> Result<()> {
        ensure!(
            self.status != Status::Incomplete,
            "incomplete reading; see receipt audit"
        );
        if complete {
            ensure!(
                self.status != Status::VocabularyBlocked,
                "missing label requires vocabulary revision and fresh readings"
            );
            ensure!(
                self.status != Status::PendingReview,
                "unresolved review cards"
            );
        }
        Ok(())
    }
}

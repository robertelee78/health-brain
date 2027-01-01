//! Both CLI entry points replay this ledger. A unit has at most one blind
//! round: stage all corrections before either family sees the source again.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    card: String,
    decision: Decision,
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let Unique(v) = serde_json::from_slice(&fs::read(path)?)?;
    Ok(serde_json::from_value(v)?)
}

fn records(dir: &Path) -> Result<BTreeMap<String, Decision>> {
    let mut out = BTreeMap::new();
    if dir.try_exists()? {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let Record { card, decision } = load(&path)?;
            ensure!(
                path == dir.join(digest(card.as_bytes())),
                "misfiled editorial record"
            );
            ensure!(out.insert(card, decision).is_none(), "duplicate decision");
        }
    }
    Ok(out)
}

impl Card {
    pub(super) fn pending(&self) -> bool {
        self.decision.is_none() && self.reproduced != Some(true)
    }
    fn blocked(&self) -> bool {
        self.reasons.iter().any(|r| r["kind"] == "missing_label")
    }
    fn selectable(&self) -> bool {
        self.proposal.is_none()
            && self
                .reasons
                .iter()
                .all(|r| matches!(r["kind"].as_str(), Some("disagreement" | "disputed_member")))
    }
}

impl Decision {
    fn validate(&self, w: &Window, proof: &str) -> Result<()> {
        ensure!(self.proof == proof, "stale review decision");
        ensure!(!self.reviewer.trim().is_empty(), "missing reviewer");
        verify(
            w.source,
            &w.parts["target"].unit.id,
            &self.rationale,
            &self.evidence,
        )?;
        ensure!(
            self.evidence.iter().all(
                |e| !e.quote.trim().is_empty() && w.parts.values().any(|p| p.unit.id == e.unit)
            ),
            "decision needs article evidence"
        );
        Ok(())
    }
    fn support(&self, value: &Value, findings: &Findings) -> Result<()> {
        ensure!(
            !findings.entailment.trim().is_empty() && !findings.qualifications.trim().is_empty(),
            "explain historical entailment and qualifications separately"
        );
        let mut roles = vec![];
        cards::collect(value, &mut roles)?;
        ensure!(
            !roles.is_empty()
                && roles
                    .iter()
                    .all(|r| self.evidence.iter().any(|e| e.unit == r.unit
                        && e.span.scan == r.span.scan
                        && e.span.start <= r.span.start
                        && e.span.end >= r.span.end)),
            "review evidence must cover every role"
        );
        Ok(())
    }
}

impl Comparison {
    fn candidate(&self, id: &str) -> Option<&Value> {
        let pair = self.disputed.get(id)?;
        Some(&pair[usize::from(pair[0].is_null())])
    }

    // Validate before persistence and again on every offline rebuild. No
    // editorial file may directly populate either set of accepted claims.
    fn apply(&mut self, w: &Window, id: &str, d: Decision, final_only: bool) -> Result<()> {
        let addition = id.starts_with("addition:") && !final_only;
        if addition {
            ensure!(
                matches!(d.disposition, Disposition::Correct { .. }),
                "addition requires a proposed claim"
            );
            ensure!(!self.cards.contains_key(id), "duplicate addition");
            self.cards.insert(
                id.into(),
                Card {
                    proof: self.addition_proof.clone(),
                    reasons: vec![json!({"kind":"addition"})],
                    ..Card::default()
                },
            );
        }
        let card = self.cards.get(id).context("unknown review card")?;
        ensure!(
            card.pending() && !card.blocked(),
            "closed card or missing vocabulary"
        );
        ensure!(
            if final_only {
                card.reproduced == Some(false)
                    && matches!(
                        d.disposition,
                        Disposition::Rejected | Disposition::SourceIndeterminate
                    )
            } else {
                card.proposal.is_none()
            },
            "after mismatch only rejection or source uncertainty is permitted"
        );
        d.validate(w, &card.proof)?;
        match &d.disposition {
            Disposition::Correct { claim, support } => {
                ensure!(self.blind.is_none(), "blind round already frozen");
                let key = claim.validate(w.source)?;
                ensure!(
                    !addition || id == format!("addition:{key}"),
                    "misbound addition"
                );
                ensure!(
                    !self.verified.contains_key(&key)
                        && !self.disputed.contains_key(&key)
                        && !self
                            .cards
                            .values()
                            .any(|c| c.correction.as_ref() == Some(&key)),
                    "not a new claim"
                );
                ensure!(
                    claim
                        .subject
                        .iter()
                        .chain(&claim.predicate)
                        .chain(&claim.object)
                        .any(|e| e.unit == self.unit),
                    "claim outside target"
                );
                claim.check_targets(&BTreeMap::new())?;
                claim.check_source_review(w.source)?;
                d.support(&serde_json::to_value(claim)?, support)?;
                let card = self.cards.get_mut(id).unwrap();
                card.correction = Some(key);
                self.relations.insert(
                    serde_json::to_value(claim.relation)?
                        .as_str()
                        .unwrap()
                        .into(),
                );
                card.proposal = Some(d);
                return Ok(());
            }
            Disposition::Select { candidate, support } => {
                ensure!(
                    candidate == id && card.selectable(),
                    "cannot select a different or failed candidate"
                );
                let value = self.candidate(id).context("no selectable reading")?;
                if id.starts_with("claim:") {
                    Claim::deserialize(value)?.check_source_review(w.source)?;
                }
                d.support(value, support)?;
                self.human_adjudicated.insert(id.into(), value.clone());
            }
            Disposition::Rejected => (),
            Disposition::SourceIndeterminate => self.uncertainty.push(id.into()),
        }
        self.cards.get_mut(id).unwrap().decision = Some(d);
        Ok(())
    }

    fn check_members(&self) -> Result<()> {
        for value in self.human_adjudicated.values() {
            if let Some(members) = value["members"].as_array() {
                for member in members {
                    let key = member.as_str().context("invalid pattern member")?;
                    ensure!(
                        self.verified.contains_key(key) || self.human_adjudicated.contains_key(key),
                        "pattern requires accepted members"
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn batch(&self) -> Result<Option<String>> {
        let staged: BTreeMap<_, _> = self
            .cards
            .iter()
            .filter_map(|(id, c)| Some((id, c.proposal.as_ref()?)))
            .collect();
        if staged.is_empty() {
            return Ok(None);
        }
        Ok(Some(digest(&serde_json::to_vec(&staged)?)))
    }

    fn blind_round(&mut self, w: &Window, dir: &Path) -> Result<()> {
        let batch = self.batch()?.context("orphan blind attempt")?;
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            ensure!(
                name == "sealed.json"
                    || MODELS
                        .iter()
                        .any(|(_, _, family)| name == format!("{family}.json").as_str()
                            || name == format!("{family}.started").as_str()),
                "unexpected blind ledger entry; no repeated attempts or editorial overrides"
            );
        }
        let pair = Pair::new(w, Some(&batch))?;
        let result = pair.compare(w, dir)?;
        let sealed: [String; 2] =
            load(&dir.join("sealed.json")).context("unsealed blind attempt; never retry")?;
        ensure!(result.inputs == sealed.map(Some), "blind receipts changed");
        ensure!(
            result
                .readings
                .iter()
                .all(|a| matches!(a.outcome, Outcome::Completed { .. })),
            "incomplete blind reading; never retry"
        );
        self.missing_labels += result.missing_labels;
        self.relations.extend(result.relations);
        // Additional assertions are not a second route into the graph. Only
        // the frozen proposal can be admitted, never a near match or subset.
        for card in self.cards.values_mut() {
            let Some(key) = &card.correction else {
                continue;
            };
            let reproduced = result.verified.get(key).filter(|_| {
                result
                    .cards
                    .values()
                    .all(|c| c.reasons.iter().all(|r| r["kind"] == "disagreement"))
            });
            card.reproduced = Some(reproduced.is_some());
            if let Some(value) = reproduced {
                self.corroborated_corrections
                    .insert(key.clone(), value.clone());
            } else {
                card.proof = digest(&serde_json::to_vec(&(&card.proof, &batch, &result.inputs))?);
            }
        }
        self.blind = Some(
            json!({"batch":batch,"inputs":result.inputs,"readings":result.readings,"checks":result.cards}),
        );
        Ok(())
    }

    pub(super) fn editorial(&mut self, w: &Window, dir: &Path) -> Result<()> {
        let legacy = dir.join("decisions.json");
        if legacy.try_exists()? {
            for (id, d) in load::<BTreeMap<String, Decision>>(&legacy)? {
                ensure!(
                    matches!(
                        d.disposition,
                        Disposition::Rejected | Disposition::SourceIndeterminate
                    ),
                    "use adjudicate for positive decisions"
                );
                self.apply(w, &id, d, false)?;
            }
        }
        for (id, d) in records(&dir.join("reviews"))? {
            self.apply(w, &id, d, false)?;
        }
        self.check_members()?;
        let blind = dir.join("blind");
        if blind.try_exists()? {
            self.blind_round(w, &blind)?;
        }
        for (id, d) in records(&dir.join("resolutions"))? {
            self.apply(w, &id, d, true)?;
        }
        Ok(())
    }
}

mod queue;
pub(crate) use queue::adjudicate;

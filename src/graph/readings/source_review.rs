//! Prospective source readings. Never overwrite a reader attempt or derive
//! acceptance from agreement. Bind independent findings to the exact draft,
//! original attempts and article.
use super::super::{freeze::Proof, unique::Unique};
use super::*;

mod anchors;
mod causes;
mod screen;
mod signs;
pub(crate) use screen::screen;
mod residual;
pub(super) use residual::extract;
mod independent;
pub(super) use independent::capture;
mod temporal;
mod vocabulary;
const DRAFT: &str = "source-draft.json";
const CHECK: &str = "source-check.json";
const HANDOFF: &str = "source-human-after-failure.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Handoff {
    failed_sha256: String,
    check: Check,
}
pub(in crate::graph) const METHOD: &str = "independent_source:5";

pub(super) fn present(dir: &Path) -> Result<bool> {
    Ok(dir.join("correction").try_exists()?
        || dir.join(vocabulary::FILE).try_exists()?
        || dir.join(DRAFT).try_exists()?
        || dir.join(CHECK).try_exists()?
        || dir.join(HANDOFF).try_exists()?
        || dir.join("alternate").try_exists()?
        || independent::attempted(dir)?
        || residual::attempted(dir)?)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    binding: String,
    author: String,
    #[serde(default)]
    contributors: Vec<String>,
    claims: Vec<Claim>,
    patterns: Vec<Pattern>,
    decisions: BTreeMap<String, Decision>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    disposition: Action,
    evidence: Vec<Evidence>,
    rationale: String,
}

impl Decision {
    // Compare meaning without rewriting the draft or its bound request bytes.
    fn same_decision(&self, other: &Self) -> bool {
        let disposition = match (&self.disposition, &other.disposition) {
            (Action::Include(left), Action::Include(right)) => {
                left.iter().collect::<BTreeSet<_>>() == right.iter().collect::<BTreeSet<_>>()
            }
            (left, right) => left == right,
        };
        disposition
            && self
                .evidence
                .iter()
                .map(|e| (&e.unit, e.span.scan, e.span.start, e.span.end))
                .collect::<BTreeSet<_>>()
                == other
                    .evidence
                    .iter()
                    .map(|e| (&e.unit, e.span.scan, e.span.start, e.span.end))
                    .collect::<BTreeSet<_>>()
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Include(Vec<String>),
    WithheldDispute,
    Rejected,
    NoRelevantAssertion,
    SourceIndeterminate,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Check {
    draft_sha256: String,
    reviewer: String,
    findings: BTreeMap<String, Finding>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    supported: bool,
    entailment: String,
    qualifications: String,
    evidence: Vec<Evidence>,
}

struct Plan {
    binding: String,
    obligations: BTreeSet<String>,
    pieces: Vec<Evidence>,
    original: disposition::Comparison,
    residual: Option<Value>,
    vocabulary: Option<vocabulary::Review>,
    gaps: BTreeMap<String, Vec<Evidence>>,
}

fn inventory(pair: &Pair, w: &Window, dir: &Path) -> Result<Plan> {
    let target = &w.parts["target"];
    let unit = target.unit;
    // A standalone label can be accounted for without assigning it to a
    // medical subject. Never infer that a plate belongs to nearby prose.
    let label = target.text.trim().trim_end_matches('.');
    let standalone = matches!(unit.role.as_str(), "plate label" | "heading")
        && !label.is_empty()
        && unit
            .path
            .last()
            .is_some_and(|name| name.eq_ignore_ascii_case(label));
    ensure!(
        w.original.is_none()
            && !w.frozen_yield
            && (unit.scoped || standalone)
            && unit.unresolved.is_empty(),
        "source review requires resolved current scope"
    );
    for name in [
        "flags.json",
        "decisions.json",
        "reviews",
        "resolutions",
        "blind",
    ] {
        ensure!(
            !dir.join(name).try_exists()?,
            "cannot bypass existing editorial work: {name}"
        );
    }
    let mut attempts = BTreeMap::new();
    for (_, _, family) in MODELS {
        for ext in ["started", "failed"] {
            let name = format!("{family}.{ext}");
            let path = dir.join(&name);
            if path.try_exists()? {
                attempts.insert(name, digest(&fs::read(path)?));
            }
        }
    }
    let original = pair.compare(w, dir)?;
    let pieces = w.source.evidence(&unit.id)?;
    w.source.verify(&pieces)?;
    let mut gaps = BTreeMap::new();
    let mut obligations = original.obligations(w, &mut gaps)?;
    let residual = residual::load(w, dir)?;
    if let Some(result) = &residual {
        attempts.insert(
            "source-extraction".into(),
            digest(&serde_json::to_vec(result)?),
        );
        let answer = &result["reading"];
        if let Some(flags) = answer["flags"].as_array() {
            for (i, flag) in flags.iter().enumerate() {
                if flag["kind"] == "missing_label" {
                    gaps.insert(format!("extraction:flags:{i}"), w.spans(&flag["evidence"])?);
                }
            }
        }
        obligations.insert("extraction:reading".into());
        for field in ["claims", "flags", "changes", "patterns"] {
            for i in 0..answer[field]
                .as_array()
                .context("missing extraction rows")?
                .len()
            {
                obligations.insert(format!("extraction:{field}:{i}"));
            }
        }
    }
    obligations.extend((0..pieces.len()).map(|i| format!("piece:{i}")));
    let mut hash = Sha256::new();
    serde_json::to_writer(
        &mut hash,
        &(
            METHOD,
            &pair.bindings,
            &original,
            &attempts,
            &pieces,
            &obligations,
        ),
    )?;
    let mut binding = format!("{:x}", hash.finalize());
    let vocabulary = vocabulary::load(w, dir, &binding, &gaps)?;
    if let Some(review) = &vocabulary {
        binding = digest(&serde_json::to_vec(&(&binding, review))?);
    }
    Ok(Plan {
        binding,
        vocabulary,
        gaps,
        obligations,
        pieces,
        original,
        residual,
    })
}

fn cites(cover: &Evidence, span: &Evidence) -> bool {
    cover.unit == span.unit
        && cover.span.scan == span.span.scan
        && cover.span.start <= span.span.start
        && cover.span.end >= span.span.end
}

fn citations(w: &Window, evidence: &[Evidence]) -> Result<()> {
    w.source.verify(evidence)?;
    ensure!(
        evidence.iter().any(|e| e.unit == w.parts["target"].unit.id)
            && evidence.iter().all(
                |e| !e.quote.trim().is_empty() && w.parts.values().any(|p| p.unit.id == e.unit)
            ),
        "review requires cited target and governing article"
    );
    Ok(())
}

fn entries(w: &Window, d: &mut Draft, plan: &Plan) -> Result<Entries> {
    ensure!(
        plan.gaps.is_empty() || plan.vocabulary.is_some(),
        "unresolved vocabulary gap"
    );
    ensure!(
        d.binding == plan.binding && !d.author.trim().is_empty(),
        "stale or anonymous source draft"
    );
    ensure!(
        plan.obligations
            .iter()
            .eq(d.decisions.keys().filter(|k| !k.starts_with("entry:"))),
        "missing or extra source dispositions"
    );
    if d.decisions.keys().any(|k| k.starts_with("entry:")) {
        let keys = crate::graph::freeze::entry_keys(w.parts["target"].unit, &plan.pieces)?
            .into_iter()
            .collect::<BTreeSet<_>>();
        for (key, decision) in d.decisions.iter().filter(|(k, _)| k.starts_with("entry:")) {
            ensure!(
                keys.contains(key)
                    && matches!(
                        decision.disposition,
                        Action::NoRelevantAssertion | Action::SourceIndeterminate
                    ),
                "invalid reference disposition: {key}"
            );
            let [e] = decision.evidence.as_slice() else {
                anyhow::bail!("one exact reference citation required: {key}");
            };
            ensure!(
                plan.pieces.iter().enumerate().any(|(i, p)| cites(p, e)
                    && *key == format!("entry:{i}:{}:{}", e.span.start, e.span.end)),
                "wrong reference citation: {key}"
            );
        }
    }
    if !w.parts["target"].unit.scoped {
        ensure!(
            d.claims.is_empty()
                && d.patterns.is_empty()
                && d.decisions.iter().all(|(k, v)| if k.starts_with("piece:") {
                    matches!(v.disposition, Action::NoRelevantAssertion)
                } else {
                    matches!(v.disposition, Action::Rejected)
                }),
            "unscoped label may only be reviewed as non-assertive"
        );
    }
    if let Some(extraction) = &plan.residual {
        let raw = &extraction["reading"];
        ensure!(
            raw["reason"] != "missing_label",
            "unresolved vocabulary gap"
        );
        ensure!(
            d.contributors.iter().any(|s| s == residual::AUTHOR),
            "missing extraction contributor"
        );
    }
    let records = validate_records(w, std::mem::take(&mut d.claims), &d.patterns)?;
    let by_piece = piece_map(w, &records, plan)?;
    check_decisions(w, d, plan, &records, &by_piece)?;
    if let Some(vocabulary) = &plan.vocabulary {
        vocabulary.check(d, &records)?;
    }
    Ok(records)
}

fn validate_records(w: &Window, proposed: Vec<Claim>, patterns: &[Pattern]) -> Result<Entries> {
    let mut claims = BTreeMap::new();
    let mut orders = None;
    let listed = causes::candidates(w)?;
    for c in proposed {
        let id = c.validate(w.source)?;
        ensure!(claims.insert(id, c).is_none(), "duplicate source claim");
    }
    for (id, c) in &claims {
        if c.relation == registry::Relation::After && orders.is_none() {
            orders = Some(temporal::extract(w)?);
        }
        // Replay every role and qualifier across page boundaries. The local
        // checker sees only the predicate's piece and cannot attest a split
        // sentence. Independent editorial findings are still mandatory.
        if listed.get(id) != Some(c)
            && !orders
                .as_ref()
                .is_some_and(|candidates| candidates.contains(c))
        {
            c.check_source_group(w.source, &claims)?;
        }
        ensure!(
            c.predicate
                .iter()
                .any(|p| p.unit == w.parts["target"].unit.id),
            "claim predicate outside target"
        );
    }
    if listed.keys().any(|id| claims.contains_key(id)) {
        ensure!(
            listed.keys().all(|id| claims.contains_key(id)),
            "incomplete numbered list: check every cause"
        );
    }
    let mut records = Entries::new();
    for (id, c) in &claims {
        c.check_targets(&claims)?;
        if c.relation == registry::Relation::ExpectedBenefit {
            for q in c
                .qualifiers
                .iter()
                .filter(|q| q.detail == crate::graph::claims::Detail::Alternative)
            {
                ensure!(
                    claims
                        .values()
                        .any(|other| other.relation == registry::Relation::Prefer
                            && other.subject == c.subject
                            && other.object == q.evidence),
                    "comparative benefit requires its cited preference"
                );
            }
        }
        records.insert(id.clone(), serde_json::to_value(c)?);
    }
    for pattern in patterns {
        let id = pattern.validate(w.source, &claims)?;
        ensure!(
            records.insert(id, serde_json::to_value(pattern)?).is_none(),
            "duplicate source pattern"
        );
    }
    Ok(records)
}

type PieceMap<'a> = BTreeMap<String, BTreeSet<&'a str>>;

fn piece_map<'a>(w: &Window, records: &'a Entries, plan: &Plan) -> Result<PieceMap<'a>> {
    let mut by_piece = BTreeMap::<String, BTreeSet<&str>>::new();
    for (id, value) in records {
        let mut spans = Vec::new();
        crate::graph::cards::collect(value, &mut spans)?;
        citations(w, &spans)?;
        for (i, piece) in plan.pieces.iter().enumerate() {
            if spans.iter().any(|e| cites(piece, e)) {
                by_piece.entry(format!("piece:{i}")).or_default().insert(id);
            }
        }
    }
    Ok(by_piece)
}

fn check_decisions(
    w: &Window,
    d: &Draft,
    plan: &Plan,
    records: &Entries,
    by_piece: &PieceMap<'_>,
) -> Result<()> {
    let withheld = d
        .decisions
        .iter()
        .filter(|(k, v)| {
            !k.starts_with("piece:") && matches!(v.disposition, Action::WithheldDispute)
        })
        .map(|(k, _)| k.as_str())
        .collect::<BTreeSet<_>>();
    let mut affected = Vec::new();
    if !withheld.is_empty() {
        let conflicts = plan.original.exclusions();
        ensure!(
            withheld.iter().copied().eq(conflicts.keys().copied()),
            "unbound or partial reader conflict"
        );
        let mut admitted = Vec::new();
        for record in records.values() {
            crate::graph::cards::collect(&record["predicate"], &mut admitted)?;
        }
        for &id in &withheld {
            ensure!(
                !records.contains_key(id),
                "withheld candidate cannot be admitted"
            );
            let pair = &plan.original.disputed[id];
            let start = affected.len();
            crate::graph::cards::collect(pair, &mut affected)?;
            ensure!(
                affected[start..]
                    .iter()
                    .all(|e| d.decisions[id].evidence.iter().any(|span| cites(span, e))),
                "missing conflict citation"
            );
            // An independently reviewed neighboring assertion can survive. A
            // shorter predicate or a stripped qualification cannot re-enter.
            for candidate in pair
                .as_array()
                .context("missing reader pair")?
                .iter()
                .filter(|v| !v.is_null())
            {
                if let Some(predicate) = candidate.get("predicate") {
                    let mut excluded = Vec::new();
                    crate::graph::cards::collect(predicate, &mut excluded)?;
                    ensure!(
                        !excluded
                            .iter()
                            .any(|p| admitted.iter().any(|q| p.unit == q.unit
                                && p.span.scan == q.span.scan
                                && p.span.start < q.span.end
                                && q.span.start < p.span.end)),
                        "cannot detach disputed qualification"
                    );
                } else if let Some(members) = candidate["members"].as_array() {
                    ensure!(
                        !records
                            .values()
                            .filter_map(|v| v["members"].as_array())
                            .any(|ids| ids.len() == members.len()
                                && ids.iter().all(|id| members.contains(id))),
                        "cannot admit disputed order"
                    );
                }
            }
        }
    }
    for (key, decision) in &d.decisions {
        ensure!(
            !decision.rationale.trim().is_empty(),
            "missing rationale for {key}"
        );
        citations(w, &decision.evidence)?;
        let piece = key
            .strip_prefix("piece:")
            .map(str::parse::<usize>)
            .transpose()?
            .map(|i| &plan.pieces[i]);
        if let Some(p) = piece {
            ensure!(
                decision.evidence.contains(p),
                "review the whole piece: {key}"
            );
        }
        let expected = by_piece.get(key);
        match &decision.disposition {
            Action::Include(ids) => {
                let ids_set: BTreeSet<_> = ids.iter().map(String::as_str).collect();
                ensure!(
                    !ids.is_empty()
                        && ids.len() == ids_set.len()
                        && ids.iter().all(|id| records.contains_key(id)),
                    "invalid source disposition target"
                );
                ensure!(
                    piece.is_none() || expected == Some(&ids_set),
                    "incomplete or misplaced piece mapping: {key}"
                );
            }
            Action::WithheldDispute => {
                ensure!(
                    withheld.contains(key.as_str())
                        || piece.is_some_and(
                            |p| expected.is_none() && affected.iter().any(|e| cites(p, e))
                        ),
                    "no matching conflict for {key}"
                )
            }
            Action::Rejected => ensure!(piece.is_none(), "cannot reject a source piece"),
            Action::NoRelevantAssertion => ensure!(
                key.starts_with("entry:")
                    || (piece.is_some_and(|p| !affected.iter().any(|e| cites(p, e)))
                        && expected.is_none()),
                "false empty disposition"
            ),
            Action::SourceIndeterminate => ensure!(
                expected.is_none() && piece.is_none_or(|p| !affected.iter().any(|e| cites(p, e))),
                "uncertainty cannot authorize an assertion"
            ),
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposed {
    binding: String,
    claims: Vec<Claim>,
    patterns: Vec<Pattern>,
}

pub(super) fn map_records(pair: &Pair, w: &Window, dir: &Path, path: &Path) -> Result<Value> {
    let review = review_path(pair, w, dir)?;
    let plan = &review.plan;
    let Unique(value) = serde_json::from_reader(std::io::BufReader::new(File::open(path)?))?;
    let proposed: Proposed = serde_json::from_value(value)?;
    ensure!(
        plan.gaps.is_empty() || plan.vocabulary.is_some(),
        "unresolved vocabulary gap"
    );
    ensure!(proposed.binding == plan.binding, "stale source mapping");
    ensure!(
        w.parts["target"].unit.scoped
            || (proposed.claims.is_empty() && proposed.patterns.is_empty()),
        "unscoped label cannot supply a medical claim"
    );
    let records = validate_records(w, proposed.claims, &proposed.patterns)?;
    let by_piece = piece_map(w, &records, plan)?;
    let unmapped: Vec<_> = plan
        .obligations
        .iter()
        .filter(|key| !by_piece.contains_key(*key))
        .collect();
    Ok(
        json!({"status":"inspection_only","binding":plan.binding,"records":records,"piece_records":by_piece,"unmapped":unmapped}),
    )
}

fn draft(w: &Window, dir: &Path, p: &Plan) -> Result<(String, Draft, Entries)> {
    let bytes = fs::read(dir.join(DRAFT))?;
    let Unique(value) = serde_json::from_slice(&bytes)?;
    let mut d: Draft = serde_json::from_value(value)?;
    let records = entries(w, &mut d, p)?;
    Ok((digest(&bytes), d, records))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Resolution {
    draft_sha256: String,
    receipt_sha256: String,
    owner: String,
    decision: String,
    rationale: String,
    evidence: Vec<Evidence>,
}

struct ReviewPath {
    path: std::path::PathBuf,
    plan: Plan,
    prior: Option<Prior>,
}

struct Prior {
    records: Entries,
    contributors: BTreeSet<String>,
    audit: Value,
    negative_ids: BTreeSet<String>,
    rejected_decisions: BTreeMap<String, Vec<Decision>>,
    decision_correction: bool,
    pure_omission: bool,
}

impl ReviewPath {
    fn read(&self, w: &Window) -> Result<(String, Draft, Entries)> {
        let current = draft(w, &self.path, &self.plan)?;
        if let Some(prior) = &self.prior {
            let records = &prior.records;
            ensure!(
                prior
                    .negative_ids
                    .iter()
                    .all(|id| !current.2.contains_key(id)),
                "correction must remove or replace rejected source records"
            );
            for (key, rejected) in &prior.rejected_decisions {
                let decision = current
                    .1
                    .decisions
                    .get(key)
                    .context("missing rejected decision")?;
                ensure!(
                    rejected.iter().all(|old| !old.same_decision(decision)),
                    "correction must change rejected decision disposition or evidence"
                );
            }
            ensure!(
                prior.pure_omission
                    || prior.decision_correction
                    || records.is_empty()
                    || records.keys().any(|id| !current.2.contains_key(id)),
                "only approved records with a typed omission or decision correction may be preserved"
            );
            if prior.audit.get("correction_of").is_some() && prior.pure_omission {
                ensure!(
                    current.2.len() > records.len()
                        && records.keys().all(|key| current.2.contains_key(key)),
                    "supplement must preserve corrected records and add an omission"
                );
            }
            ensure!(
                records.keys().ne(current.2.keys()) || prior.decision_correction,
                "correction requires changed source records or an explicitly rejected decision"
            );
            ensure!(
                prior
                    .contributors
                    .iter()
                    .all(|id| current.1.contributors.contains(id)),
                "missing prior contributor or disputed reviewer"
            );
        }
        Ok(current)
    }
}

// A rejected draft can predate today's support rules. Reconstruct its
// citation IDs only to authenticate a *negative* verdict. Neither current
// mapping nor approval may consume these records as verified entries.
struct Dispute {
    sha: String,
    old: Draft,
    records: Entries,
    receipt: Value,
    reviewer: String,
    negative_ids: BTreeSet<String>,
    decision_correction: bool,
    pure_omission: bool,
}

fn dispute(w: &Window, root: &Path, dir: &Path, plan: &Plan) -> Result<Option<Dispute>> {
    let bytes = fs::read(dir.join(DRAFT))?;
    let sha = digest(&bytes);
    let Unique(value) = serde_json::from_slice(&bytes)?;
    let mut old: Draft = serde_json::from_value(value)?;
    ensure!(old.binding == plan.binding, "stale disputed draft");
    let mut claims = BTreeMap::new();
    for c in std::mem::take(&mut old.claims) {
        let id = c.validate(w.source)?;
        ensure!(claims.insert(id, c).is_none(), "duplicate disputed claim");
    }
    let mut records = Entries::new();
    for pattern in &old.patterns {
        let id = pattern.validate(w.source, &claims)?;
        ensure!(
            records.insert(id, serde_json::to_value(pattern)?).is_none(),
            "duplicate disputed pattern"
        );
    }
    for (id, c) in claims {
        records.insert(id, serde_json::to_value(c)?);
    }
    let Some(disputed) = independent::disputed(w, root, dir, &sha, &old, &records)? else {
        return Ok(None);
    };
    Ok(Some(Dispute {
        sha,
        old,
        records,
        receipt: disputed.receipt,
        reviewer: disputed.reviewer,
        negative_ids: disputed.negative_ids,
        decision_correction: disputed.decision_correction,
        pure_omission: disputed.pure_omission,
    }))
}

fn review_path(pair: &Pair, w: &Window, root: &Path) -> Result<ReviewPath> {
    let mut review = ReviewPath {
        path: root.to_owned(),
        plan: inventory(pair, w, root)?,
        prior: None,
    };
    // An independent check of a correction can uncover another omission or
    // reject a record. Bind the complete history; preserve approved records in
    // a pure-omission supplement, but never resubmit a rejected record.
    while review.path.join("correction").try_exists()? {
        ensure!(
            !review.path.join(CHECK).try_exists()?,
            "conflicting correction"
        );
        if let Some(previous) = &review.prior {
            ensure!(
                previous.audit.get("correction_of").is_none(),
                "repeated supplement"
            );
            review.read(w)?;
        }
        review = resolve(w, root, review)?;
    }
    Ok(review)
}

fn resolve(w: &Window, root: &Path, review: ReviewPath) -> Result<ReviewPath> {
    let ReviewPath {
        path: dir,
        mut plan,
        prior: history,
    } = review;
    let path = dir.join("correction");
    let Dispute {
        sha,
        old,
        records,
        receipt,
        reviewer,
        mut negative_ids,
        decision_correction,
        pure_omission,
    } = dispute(w, root, &dir, &plan)?.context("correction requires an explicit source dispute")?;
    let Unique(value) = serde_json::from_slice(&fs::read(path.join("resolution.json"))?)?;
    let resolution: Resolution = serde_json::from_value(value)?;
    ensure!(
        resolution.draft_sha256 == sha
            && resolution.receipt_sha256 == digest(&serde_json::to_vec(&receipt)?),
        "stale owner resolution"
    );
    ensure!(
        !resolution.owner.trim().is_empty()
            && !independent::model_identity(&resolution.owner)
            && !old.contributors.contains(&resolution.owner)
            && !resolution.decision.trim().is_empty()
            && !resolution.rationale.trim().is_empty(),
        "owner decision and rationale required"
    );
    citations(w, &resolution.evidence)?;
    let mut contributors: BTreeSet<_> = old.contributors.into_iter().collect();
    contributors.insert(reviewer);
    let mut rejected_decisions: BTreeMap<String, Vec<Decision>> = BTreeMap::new();
    for (key, decision) in old.decisions {
        if negative_ids.contains(&format!("decision:{key}")) {
            rejected_decisions.entry(key).or_default().push(decision);
        }
    }
    let mut prior = json!({"resolution":resolution,"verification":receipt,"draft":serde_json::from_slice::<Value>(&fs::read(dir.join(DRAFT))?)?});
    if let Some(previous) = history {
        negative_ids.extend(previous.negative_ids);
        for (key, rejected) in previous.rejected_decisions {
            rejected_decisions.entry(key).or_default().extend(rejected);
        }
        contributors.extend(previous.contributors);
        prior["correction_of"] = previous.audit;
    }
    plan.binding = digest(&serde_json::to_vec(&(&plan.binding, &prior))?);
    Ok(ReviewPath {
        path,
        plan,
        prior: Some(Prior {
            records,
            contributors,
            audit: prior,
            negative_ids,
            rejected_decisions,
            decision_correction,
            pure_omission,
        }),
    })
}

pub(in crate::graph) const WITHHELD: &str = "withheld_dispute:1";

// No draft or independent verdict is replaced. Mixed units still require
// independent support for every admitted claim and disposition of other text.
pub(in crate::graph) fn exclusion(
    source: &Source,
    units: &[Unit],
    i: usize,
    ledger: &Path,
    deps: &Dependencies,
) -> Result<Proof> {
    let unit = &units[i];
    let dir = ledger.join(digest(unit.id.as_bytes()));
    ensure!(
        unit.scoped
            && !present(&dir)?
            && MODELS
                .iter()
                .all(|m| dir.join(format!("{}.json", m.2)).is_file()),
        "missing independent source review"
    );
    let w = Window::bound(source, units, i, deps)?;
    let pair = Pair::new(&w, None)?;
    let p = inventory(&pair, &w, &dir)?;
    let excluded = p.original.exclusions();
    ensure!(
        !excluded.is_empty()
            && p.gaps.is_empty()
            && p.original.verified.is_empty()
            && excluded.len() == p.original.disputed.len(),
        "missing independent source review for remaining work"
    );
    let mut evidence = vec![];
    for values in p.original.disputed.values() {
        crate::graph::cards::collect(values, &mut evidence)?;
    }
    citations(&w, &evidence)?;
    ensure!(
        p.pieces
            .iter()
            .all(|piece| evidence.iter().any(|e| cites(piece, e))),
        "missing independent source review for uncovered piece"
    );
    let scope: BTreeSet<_> = evidence.iter().map(|e| &e.unit).collect();
    let audit = json!({"method":WITHHELD,"status":"complete","binding":p.binding,
        "original":p.original,"withheld_dispute":excluded,"scope":scope,"coverage":p.pieces});
    Ok(Proof {
        contract: registry::pin().into(),
        bindings: serde_json::to_value(pair.bindings)?,
        audit,
        dependencies: w.dependencies,
        relations: p.original.relations,
    })
}

pub(super) fn plan(pair: &Pair, w: &Window, dir: &Path) -> Result<Value> {
    let root = dir;
    let review = review_path(pair, w, root)?;
    let p = &review.plan;
    let dir = &review.path;
    let mut output = json!({"method":METHOD,"status":"inspection_only","binding":p.binding,"directory":dir,"obligations":p.obligations,"pieces":p.pieces,"original":p.original});
    let entries = crate::graph::freeze::entry_keys(w.parts["target"].unit, &p.pieces)?;
    if !entries.is_empty() {
        output["entry_keys"] = json!(entries);
    }
    if !present(dir)? {
        let excluded = p.original.exclusions();
        if !excluded.is_empty() {
            output["exclusion_candidates"] = json!(excluded);
        }
    }
    let anchors = anchors::candidates(w, p)?;
    if !anchors.is_empty() {
        output["anchor_candidates"] = json!(anchors);
    }
    if let Some(vocabulary) = &p.vocabulary {
        output["vocabulary_review"] = json!(vocabulary);
    } else if !p.gaps.is_empty() {
        output["status"] = json!("vocabulary_blocked");
        output["vocabulary_gaps"] = json!(p.gaps);
        return Ok(output);
    }
    let leads = signs::candidates(w)?;
    if !leads.is_empty() {
        output["symptom_leads"] = json!(leads);
    }
    output["temporal_candidates"] = json!(temporal::extract(w)?);
    output["cause_candidates"] = json!(causes::candidates(w)?);
    if let Some(result) = &p.residual {
        output["extraction"] = result.clone();
    }
    if dir.join(DRAFT).try_exists()? {
        if independent::attempted(dir)?
            && (!dir.join("source-model.failed").try_exists()?
                || dir.join("alternate/source-model.json").try_exists()?)
            && let Some(previous) = dispute(w, root, dir, p)?
        {
            output["disputed_receipt_sha256"] =
                json!(digest(&serde_json::to_vec(&previous.receipt)?));
            output["draft_sha256"] = json!(previous.sha);
            output["records"] = json!(previous.records);
            output["negative_ids"] = json!(previous.negative_ids);
            output["pure_omission"] = json!(previous.pure_omission);
            if let Some(alternate) = previous.receipt.get("alternate") {
                output["failed_sha256"] = alternate["failed_sha256"].clone();
                output["alternate"] = alternate.clone();
            }
            return Ok(output);
        }
        let (sha, d, records) = review.read(w)?;
        if let Some(receipt) =
            independent::retained_failure(w, root, dir, &sha, &d, &records, true)?
        {
            output["failed_sha256"] = json!(digest(&serde_json::to_vec(&receipt)?));
            output["failure_classification"] = json!("transport_or_model_unavailable");
        }
        if let Some(audit) = independent::alternate_audit(w, root, dir, &sha, &d, &records)? {
            output["alternate"] = audit;
        }
        output["draft_sha256"] = json!(sha);
        output["records"] = json!(records);
    }
    Ok(output)
}

pub(super) fn project(pair: &Pair, w: &Window, dir: &Path) -> Result<(Proof, Entries)> {
    let root = dir;
    let review = review_path(pair, w, root)?;
    let (sha, d, records) = review.read(w)?;
    let p = review.plan;
    let dir = &review.path;
    let mut failure = None;
    let (check, receipt) = if dir.join(HANDOFF).try_exists()? {
        ensure!(
            !dir.join(CHECK).try_exists()? && !dir.join("alternate").try_exists()?,
            "conflicting human checks or alternate authorization"
        );
        let failed = independent::failure(w, root, dir, &sha, &d, &records)?
            .context("handoff requires a failed attempt")?;
        let Unique(value) = serde_json::from_slice(&fs::read(dir.join(HANDOFF))?)?;
        let handoff: Handoff = serde_json::from_value(value)?;
        ensure!(
            handoff.failed_sha256 == digest(&serde_json::to_vec(&failed)?)
                && !independent::model_identity(&handoff.check.reviewer),
            "human review must bind the failed attempt"
        );
        failure = Some(failed);
        (handoff.check, None)
    } else if independent::attempted(dir)? {
        ensure!(
            !dir.join(CHECK).try_exists()?,
            "conflicting review routes; send dispute to owner"
        );
        let (check, receipt) = independent::replay(w, root, dir, &sha, &d, &records)?;
        (check, Some(receipt))
    } else {
        ensure!(
            !dir.join("alternate").try_exists()?,
            "unbound alternate route"
        );
        let Unique(value) = serde_json::from_slice(
            &fs::read(dir.join(CHECK)).context("independent source check required")?,
        )?;
        let check: Check = serde_json::from_value(value)?;
        ensure!(
            !independent::model_identity(&check.reviewer),
            "model verification needs a bound receipt"
        );
        (check, None)
    };
    ensure!(check.draft_sha256 == sha, "changed source draft");
    let identity = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let reviewer = identity(&check.reviewer);
    ensure!(
        !reviewer.is_empty()
            && reviewer != identity(&d.author)
            && !d.contributors.iter().any(|id| identity(id) == reviewer)
            && !review.prior.as_ref().is_some_and(|prior| [
                &prior.audit,
                &prior.audit["correction_of"]
            ]
            .iter()
            .any(|item| {
                [
                    &item["resolution"]["owner"],
                    &item["verification"]["alternate"]["authorization"]["owner"],
                ]
                .iter()
                .any(|owner| {
                    owner
                        .as_str()
                        .is_some_and(|owner| identity(owner) == reviewer)
                })
            })),
        "independent reviewer required"
    );
    for (id, record) in &records {
        let mut spans = vec![];
        crate::graph::cards::collect(record, &mut spans)?;
        verify(&check, w, id, &spans)?;
    }
    for (key, decision) in &d.decisions {
        verify(&check, w, &format!("decision:{key}"), &decision.evidence)?;
    }
    ensure!(
        check.findings.len() == records.len() + d.decisions.len(),
        "unbound independent finding"
    );
    let relations = records
        .values()
        .filter_map(|v| v["relation"].as_str().map(str::to_owned))
        .collect();
    let mut audit = json!({"method":METHOD,"status":"complete","original":p.original,"binding":d.binding,"author":d.author,"contributors":d.contributors,"decisions":d.decisions,"check":check});
    if d.decisions
        .values()
        .any(|d| matches!(d.disposition, Action::WithheldDispute))
    {
        audit["withheld_dispute"] = json!(p.original.exclusions());
    }
    if let Some(vocabulary) = p.vocabulary {
        audit["vocabulary_review"] = json!(vocabulary);
    }
    if let Some(prior) = review.prior {
        audit["correction_of"] = prior.audit;
    }
    if let Some(result) = p.residual {
        audit["extraction"] = result;
    }
    if let Some(failed) = failure {
        audit["failed_model_attempt"] = failed;
    }
    if let Some(receipt) = receipt {
        if let Some(alternate) = receipt.get("alternate") {
            audit["alternate"] = alternate.clone();
            audit["failed_model_attempt"] = alternate["failed_model_attempt"].clone();
        }
        audit["model_verification"] = receipt;
        audit["model_verified"] = json!(records);
    } else {
        audit["human_adjudicated"] = json!(records);
    }
    Ok((
        Proof {
            contract: registry::pin().into(),
            bindings: serde_json::to_value(&pair.bindings)?,
            audit,
            dependencies: w.dependencies.clone(),
            relations,
        },
        records,
    ))
}

fn verify(check: &Check, w: &Window, id: &str, spans: &[Evidence]) -> Result<()> {
    let f = check
        .findings
        .get(id)
        .with_context(|| format!("missing independent review: {id}"))?;
    ensure!(
        f.supported && !f.entailment.trim().is_empty() && !f.qualifications.trim().is_empty(),
        "unresolved independent review: {id}"
    );
    citations(w, &f.evidence)?;
    ensure!(
        spans.iter().all(|s| f.evidence.iter().any(|e| cites(e, s))),
        "incomplete independent citations: {id}"
    );
    Ok(())
}

#[cfg(test)]
pub(super) mod tests;

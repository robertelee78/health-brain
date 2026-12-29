use super::{
    Evidence, Source,
    claims::Claim,
    readings::{Comparison, digest, read_pair, store},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(clap::Args)]
pub(crate) struct Args {
    file: PathBuf,
    #[arg(long)]
    ledger: PathBuf,
    /// Repeat for a prioritized batch. All input readings must be complete.
    #[arg(long, required = true)]
    unit: Vec<String>,
    #[arg(long, conflicts_with = "capture")]
    decision: Option<PathBuf>,
    /// Log a new claim for blind review, outside the original union.
    #[arg(long,conflicts_with_all=["decision","capture"])]
    addition: Option<PathBuf>,
    /// Authorize the single blind reread pair for this correction card ID.
    #[arg(long)]
    capture: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "action", deny_unknown_fields)]
enum Action {
    Select { candidate: String },
    Reject,
    SourceIndeterminate,
    Correct { claim: Claim },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    card: String,
    reviewer: String,
    rationale: String,
    evidence: Vec<Evidence>,
    decision: Action,
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
fn fingerprint(v: &impl Serialize) -> Result<String> {
    Ok(digest(&serde_json::to_vec(v)?))
}

// Each disputed entry is independently disposable. Pair two alternatives only
// when there is exactly one per side for the same subject, relation and object.
fn groups(c: &Comparison) -> Result<Vec<Vec<String>>> {
    let mut matching = BTreeMap::<String, Vec<String>>::new();
    for (id, pair) in &c.disputed {
        let v = if pair[0].is_null() {
            &pair[1]
        } else {
            &pair[0]
        };
        let key = if v.get("subject").is_some() {
            fingerprint(&(&v["subject"], &v["relation"], &v["object"]))?
        } else {
            id.clone()
        };
        matching.entry(key).or_default().push(id.clone());
    }
    let mut result = vec![];
    for ids in matching.into_values() {
        if ids.len() == 2 && c.disputed[&ids[0]][0].is_null() != c.disputed[&ids[1]][0].is_null() {
            result.push(ids)
        } else {
            result.extend(ids.into_iter().map(|id| vec![id]))
        }
    }
    Ok(result)
}
fn collect(v: &Value, spans: &mut Vec<Evidence>) -> Result<()> {
    match v {
        Value::Object(o) if o.contains_key("span") => spans.push(Evidence::deserialize(v)?),
        Value::Object(o) => {
            for child in o.values() {
                collect(child, spans)?
            }
        }
        Value::Array(a) => {
            for child in a {
                collect(child, spans)?
            }
        }
        _ => (),
    }
    Ok(())
}
fn priority(values: &Value, spans: &[Evidence]) -> bool {
    let text = values.to_string().to_ascii_lowercase();
    [
        "age",
        "population",
        "quantity",
        "measure",
        "exception",
        "negative",
        "warning",
        "contraindication",
        "caution",
        "adverse_effect",
        "stop_when",
        "disputed",
    ]
    .iter()
    .any(|k| text.contains(k))
        || spans
            .windows(2)
            .any(|pair| pair[0].span.scan != pair[1].span.scan)
}
fn highlight(source: &Source, e: &Evidence) -> Result<Value> {
    let s = e.span;
    let (before, after): (String, String) = source.db.query_row(
        "SELECT substr(body,?1+1,?2-?1),substr(body,?3+1,96) FROM page WHERE scan=?4",
        [s.start.saturating_sub(96), s.start, s.end, s.scan],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(json!({"scan":s.scan,"before":before,"highlight":e.quote,"after":after}))
}

struct Card<'a> {
    id: String,
    unit: &'a str,
    ids: Vec<String>,
    candidates: Value,
    spans: Vec<Evidence>,
    dir: PathBuf,
}
impl<'a> Card<'a> {
    fn new(c: &'a Comparison, ids: Vec<String>, ledger: &Path) -> Result<Self> {
        let id = fingerprint(&(&c.unit, &c.inputs, &ids))?;
        let candidates = json!(
            ids.iter()
                .map(|k| (k, &c.disputed[k]))
                .collect::<BTreeMap<_, _>>()
        );
        let mut spans = vec![];
        collect(&candidates, &mut spans)?;
        spans.sort_by_key(|e| (e.span.scan, e.span.start, e.span.end));
        spans.dedup();
        let dir = ledger.join("decisions").join(&id);
        Ok(Self {
            id,
            unit: &c.unit,
            ids,
            candidates,
            spans,
            dir,
        })
    }
    fn validate(&self, source: &Source, d: &Decision, restricted: bool) -> Result<()> {
        ensure!(
            d.card == self.id && !d.reviewer.trim().is_empty() && !d.rationale.trim().is_empty(),
            "stale card or missing reviewer and rationale"
        );
        source.verify(&d.evidence)?;
        ensure!(
            d.evidence.iter().any(|e| e.unit == self.unit),
            "decision evidence outside target"
        );
        if restricted {
            ensure!(
                matches!(d.decision, Action::Reject | Action::SourceIndeterminate),
                "failed reread: reject or document source uncertainty only"
            );
        }
        match &d.decision {
            Action::Select { candidate } => ensure!(
                self.ids.contains(candidate),
                "not an existing reading on this card"
            ),
            Action::Correct { claim } => {
                let id = claim.validate(source)?;
                ensure!(
                    !self.ids.contains(&id),
                    "select the existing reading instead"
                );
                ensure!(
                    claim
                        .predicate
                        .iter()
                        .chain(&claim.object)
                        .any(|e| e.unit == self.unit),
                    "correction outside unit"
                );
            }
            _ => (),
        }
        Ok(())
    }
}

pub(crate) fn run(args: Args) -> Result<Value> {
    let source = Source::open(&args.file)?;
    let units = source.units()?;
    let wanted: BTreeSet<_> = args.unit.iter().collect();
    let mut batch = vec![];
    for (i, u) in units
        .iter()
        .enumerate()
        .filter(|(_, u)| wanted.contains(&u.id))
    {
        batch.push((i, read_pair(&source, &units, i, &args.ledger, false)?));
    }
    ensure!(batch.len() == wanted.len(), "unknown unit");
    if let Some(file) = &args.addition {
        ensure!(batch.len() == 1, "an addition needs one unit");
        let c = &batch[0].1;
        let d: Decision = load(file)?;
        let Action::Correct { claim } = &d.decision else {
            anyhow::bail!("addition requires a claim")
        };
        let id = claim.validate(&source)?;
        ensure!(
            !c.disputed.contains_key(&id) && !c.verified.contains_key(&id),
            "not a new claim"
        );
        let mut card = Card::new(c, vec![], &args.ledger)?;
        card.id = fingerprint(&(&c.inputs, &id))?;
        // Addition requests name the source unit, not a not-yet-created card.
        ensure!(d.card == c.unit, "wrong addition unit");
        let d = Decision {
            card: card.id.clone(),
            ..d
        };
        card.validate(&source, &d, false)?;
        let dir = card.dir.join("additions").join(&card.id);
        fs::create_dir_all(&dir)?;
        store(&dir.join("proposal.json"), &d)?;
        return Ok(json!({"card":card.id,"status":"blind_reread_required"}));
    }
    let mut queue = vec![];
    for (i, c) in &batch {
        for ids in groups(c)? {
            queue.push((*i, Card::new(c, ids, &args.ledger)?));
        }
        let additions = Card::new(c, vec![], &args.ledger)?.dir.join("additions");
        if additions.try_exists()? {
            for entry in fs::read_dir(additions)? {
                let dir = entry?.path();
                let proposal: Decision = load(&dir.join("proposal.json"))?;
                let Action::Correct { claim } = &proposal.decision else {
                    anyhow::bail!("invalid addition")
                };
                let id = fingerprint(&(&c.inputs, claim.validate(&source)?))?;
                ensure!(dir.ends_with(&id), "stale addition");
                let mut card = Card::new(c, vec![], &args.ledger)?;
                card.id = id;
                card.dir = dir;
                card.candidates = json!({"addition":claim});
                collect(&card.candidates, &mut card.spans)?;
                queue.push((*i, card));
            }
        }
    }
    queue.sort_by_cached_key(|(i, c)| (!priority(&c.candidates, &c.spans), *i, c.id.clone()));
    let mut closed = vec![];
    for (i, card) in queue {
        let proposal = card.dir.join("proposal.json");
        let final_file = card.dir.join("decision.json");
        let mut restricted = false;
        if proposal.try_exists()? {
            let d: Decision = load(&proposal)?;
            card.validate(&source, &d, false)?;
            let Action::Correct { claim } = &d.decision else {
                anyhow::bail!("expected a proposed claim")
            };
            let expected = claim.validate(&source)?;
            let blind = card.dir.join("blind");
            if !blind.try_exists()? && args.capture.is_none() {
                ensure!(args.decision.is_none(), "reread required first");
                return Ok(json!({"card":card.id,"status":"blind_reread_required","proposal":d}));
            }
            let capture = args.capture.as_ref() == Some(&card.id);
            if capture {
                ensure!(!blind.try_exists()?, "repeated reread");
                fs::create_dir(&blind)?;
            }
            let pair = read_pair(&source, &units, i, &blind, capture)?;
            if pair.verified.contains_key(&expected) {
                ensure!(!final_file.try_exists()?, "conflicting decisions");
                let result = json!({"card":card.id,"status":"corroborated_correction","claim":claim,"inputs":pair.inputs,"decision":d});
                if capture {
                    return Ok(result);
                }
                closed.push(result);
                continue;
            }
            restricted = true;
        }
        if final_file.try_exists()? {
            let d: Decision = load(&final_file)?;
            card.validate(&source, &d, restricted)?;
            ensure!(
                !matches!(d.decision, Action::Correct { .. }),
                "unverified correction"
            );
            closed.push(json!({"card":card.id,"members":card.ids,"decision":d}));
            continue;
        }
        if let Some(path) = &args.decision {
            let d: Decision = load(path)?;
            card.validate(&source, &d, restricted)?;
            fs::create_dir_all(&card.dir)?;
            let (path, status) = match d.decision {
                Action::Correct { .. } => (proposal, "blind_reread_required"),
                Action::Select { .. } => (final_file, "human_adjudicated"),
                Action::Reject => (final_file, "rejected"),
                Action::SourceIndeterminate => (final_file, "source_indeterminate"),
            };
            store(&path, &d)?;
            return Ok(json!({"card":card.id,"status":status}));
        }
        ensure!(
            args.capture.is_none() || (restricted && args.capture.as_ref() == Some(&card.id)),
            "no pending correction on this card"
        );
        let context = card
            .spans
            .iter()
            .map(|s| highlight(&source, s))
            .collect::<Result<Vec<_>>>()?;
        let mut actions = json!({"reject":"Keep the passage searchable; omit all disputed edges on this card.","source_indeterminate":"Show cited uncertainty without adding an edge."});
        if !restricted {
            actions["select"] = json!("Expose only the chosen reading, labeled human-adjudicated.");
            actions["correct"] = json!(
                "Withhold the proposal until both blind readings independently reproduce it."
            );
        }
        return Ok(
            json!({"card":card.id,"unit":card.unit,"article":units[i].path,"context":context,"candidates":card.candidates,"readers":["GPT-5.6 Sol","DeepSeek V4.1 Flash"],"failed_reread":restricted,"actions":actions}),
        );
    }
    ensure!(
        args.decision.is_none() && args.capture.is_none(),
        "no pending card"
    );
    Ok(json!({"pending":0,"decisions":closed}))
}

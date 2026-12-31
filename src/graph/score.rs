//! Single-method extraction diagnostics, not source verification or publication.
use super::{readings::digest, registry::Relation, unique::Unique};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Frozen independent assertions for one split (JSON array).
    #[arg(long)]
    pub(crate) reference: PathBuf,
    /// Assertions from one method on that split (JSON array).
    #[arg(long)]
    pub(crate) predictions: PathBuf,
    /// Explicit independent approvals for citation boundary variants (JSON array).
    #[arg(long)]
    pub(crate) equivalences: Option<PathBuf>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Anchor {
    pub(super) piece: usize,
    pub(super) scan: usize,
    pub(super) unit: String,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) quote: String,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Qualifier {
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) evidence: Vec<Anchor>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Assertion {
    pub(super) revision: String,
    pub(super) relation: String,
    pub(super) roles: BTreeMap<String, Vec<Anchor>>,
    pub(super) predicate: Vec<Anchor>,
    pub(super) qualifiers: Vec<Qualifier>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Approval {
    reference_id: String,
    prediction_id: String,
    reference_author: String,
    prediction_author: String,
    reviewer: String,
    approved: bool,
    rationale: String,
}

fn validate(spans: &[Anchor]) -> Result<()> {
    ensure!(!spans.is_empty(), "empty citation");
    for a in spans {
        ensure!(
            !a.unit.trim().is_empty()
                && a.start < a.end
                && a.end - a.start == a.quote.chars().count(),
            "invalid citation or scalar length"
        );
    }
    Ok(())
}

impl Assertion {
    pub(super) fn parse(Unique(mut value): Unique) -> Result<(String, Self)> {
        let Some(Value::String(id)) = value.as_object_mut().and_then(|o| o.remove("id")) else {
            anyhow::bail!("missing assertion ID");
        };
        ensure!(
            id == digest(&serde_json::to_vec(&value)?),
            "assertion ID mismatch: {id}"
        );
        let def = Relation::deserialize(&value["relation"])?.definition();
        let claim: Self = serde_json::from_value(value)?;
        ensure!(!claim.revision.trim().is_empty(), "missing source revision");
        ensure!(
            claim.roles.len() == 2
                && claim.roles.contains_key(def.from)
                && claim.roles.contains_key(def.to),
            "expected {} and {}",
            def.from,
            def.to
        );
        ensure!(
            claim.roles[def.from] != claim.roles[def.to],
            "identical role occurrences"
        );
        for spans in claim.roles.values() {
            validate(spans)?;
        }
        validate(&claim.predicate)?;
        for q in &claim.qualifiers {
            ensure!(
                !q.kind.trim().is_empty() && !q.target.trim().is_empty(),
                "empty qualifier kind or target"
            );
            validate(&q.evidence)?;
        }
        Ok((id, claim))
    }

    pub(super) fn anchors(&self) -> impl Iterator<Item = &Anchor> {
        self.roles
            .values()
            .flatten()
            .chain(&self.predicate)
            .chain(self.qualifiers.iter().flat_map(|q| &q.evidence))
    }

    fn endpoints(&self) -> (&[Anchor], &[Anchor]) {
        // Validated registry keys sort from_* before to_*.
        (
            self.roles.first_key_value().unwrap().1,
            self.roles.last_key_value().unwrap().1,
        )
    }

    fn boundary_variant(&self, other: &Self) -> bool {
        self.relation == other.relation
            && self
                .roles
                .values()
                .zip(other.roles.values())
                .all(|(a, b)| aligned(a, b))
            && aligned(&self.predicate, &other.predicate)
            && self.qualifiers.len() == other.qualifiers.len()
            && self.qualifiers.iter().zip(&other.qualifiers).all(|(a, b)| {
                a.kind == b.kind && a.target == b.target && aligned(&a.evidence, &b.evidence)
            })
    }
}

// Necessary, never sufficient for credit. Compare overlapping text at its
// actual scalar offsets, not a substring search for a repeated phrase.
fn aligned(left: &[Anchor], right: &[Anchor]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(a, b)| {
            let start = a.start.max(b.start);
            let end = a.end.min(b.end);
            a.scan == b.scan
                && a.piece == b.piece
                && a.unit == b.unit
                && start < end
                && a.quote.chars().skip(start - a.start).take(end - start).eq(b
                    .quote
                    .chars()
                    .skip(start - b.start)
                    .take(end - start))
        })
}

type Claims = BTreeMap<String, Assertion>;
type Edges<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

fn approvals<'a>(
    reference: &Claims,
    predictions: &Claims,
    reviews: &'a [Approval],
) -> Result<Edges<'a>> {
    let mut edges = Edges::new();
    for review in reviews {
        let r = review.reference_id.as_str();
        let p = review.prediction_id.as_str();
        let expected = reference
            .get(r)
            .context("unknown reference ID in equivalences")?;
        let actual = predictions
            .get(p)
            .context("unknown prediction ID in equivalences")?;
        let reviewer = review.reviewer.trim();
        ensure!(
            review.approved
                && !review.rationale.trim().is_empty()
                && !reviewer.is_empty()
                && [&review.reference_author, &review.prediction_author]
                    .iter()
                    .all(|author| { !author.trim().is_empty() && author.trim() != reviewer }),
            "missing independent approval for {r} and {p}"
        );
        ensure!(
            r != p && expected.boundary_variant(actual),
            "not a boundary variant: {r} and {p}"
        );
        ensure!(
            edges.entry(r).or_default().insert(p),
            "duplicate equivalence"
        );
    }
    Ok(edges)
}

// Reassign a previously approved boundary variant when that frees a match.
// Exact matches are fixed, so a reviewed alternative cannot displace one.
fn assign<'a>(
    r: &'a str,
    edges: &Edges<'a>,
    matched: &mut BTreeMap<&'a str, &'a str>,
    seen: &mut BTreeSet<&'a str>,
) -> bool {
    for &p in &edges[r] {
        if !seen.insert(p) {
            continue;
        }
        if let Some(previous) = matched.get(p).copied()
            && (previous == p || !assign(previous, edges, matched, seen))
        {
            continue;
        }
        matched.insert(p, r);
        return true;
    }
    false
}

#[derive(Default)]
struct Counts {
    tp: usize,
    fp: usize,
    missed: usize,
}

impl Counts {
    fn metrics(&self) -> Value {
        let rate = |errors: usize| {
            (self.tp + errors != 0).then(|| self.tp as f64 / (self.tp + errors) as f64)
        };
        json!({"tp": self.tp, "fp": self.fp, "fn": self.missed,
            "precision": rate(self.fp), "recall": rate(self.missed)})
    }
}

pub(super) fn score(
    reference: Vec<Unique>,
    predictions: Vec<Unique>,
    reviews: &[Approval],
) -> Result<Value> {
    let mut refs = Claims::new();
    for row in reference {
        let (id, claim) = Assertion::parse(row)?;
        ensure!(
            refs.insert(id, claim).is_none(),
            "duplicate reference assertion"
        );
    }
    let mut preds = Claims::new();
    let mut duplicates = Vec::new();
    for row in predictions {
        let (id, claim) = Assertion::parse(row)?;
        if preds.contains_key(&id) {
            duplicates.push(id);
        } else {
            preds.insert(id, claim);
        }
    }
    let mut revisions = refs
        .values()
        .chain(preds.values())
        .map(|c| c.revision.as_str());
    let revision = revisions.next();
    ensure!(
        revisions.all(|v| Some(v) == revision),
        "mixed source revisions"
    );
    let edges = approvals(&refs, &preds, reviews)?;
    let mut matched = BTreeMap::new();
    for id in refs.keys().filter(|id| preds.contains_key(*id)) {
        matched.insert(id.as_str(), id.as_str());
    }
    for &r in edges.keys().filter(|r| !preds.contains_key(**r)) {
        assign(r, &edges, &mut matched, &mut BTreeSet::new());
    }
    let covered: BTreeSet<_> = matched.values().copied().collect();
    let mut counts = BTreeMap::<&str, Counts>::new();
    let mut missing = Vec::new();
    for (id, claim) in &refs {
        let c = counts.entry(&claim.relation).or_default();
        if covered.contains(id.as_str()) {
            c.tp += 1;
        } else {
            c.missed += 1;
            missing.push(id.as_str());
        }
    }
    let mut extra: Vec<_> = preds
        .keys()
        .map(String::as_str)
        .filter(|id| !matched.contains_key(id))
        .collect();
    // Duplicated submissions are additional false positives, never a second
    // opportunity to match another reference or diagnose another omission.
    let (confusions, directions, qualifiers) = diagnose(&refs, &preds, &missing, &extra);
    extra.extend(duplicates.iter().map(String::as_str));
    extra.sort_unstable();
    for &id in &extra {
        counts.entry(&preds[id].relation).or_default().fp += 1;
    }
    let totals = Counts {
        tp: matched.len(),
        fp: extra.len(),
        missed: missing.len(),
    };
    let pairs: Vec<_> = matched
        .iter()
        .map(|(p, r)| {
            json!({"reference_id": r, "prediction_id": p,
        "basis": if p == r {"exact"} else {"reviewed"}})
        })
        .collect();
    let per_relation: BTreeMap<_, _> = counts
        .into_iter()
        .map(|(key, c)| (key, c.metrics()))
        .collect();
    Ok(
        json!({"revision": revision, "totals": totals.metrics(), "per_relation": per_relation,
        "matched_pairs": pairs, "missing_ids": missing, "extra_ids": extra,
        "confusion_pairs": confusions, "wrong_direction": directions, "wrong_qualifier": qualifiers}),
    )
}

// Pair residual errors only, preferring exact endpoint and predicate citations.
// These comparisons never change TP/FP/FN or consume a missing ID.
fn diagnose(
    refs: &Claims,
    preds: &Claims,
    missing: &[&str],
    extra: &[&str],
) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut by_scan = BTreeMap::<_, Vec<_>>::new();
    for &p in extra {
        by_scan
            .entry(preds[p].predicate[0].scan)
            .or_default()
            .push(p);
    }
    let mut candidates = Vec::new();
    for &r in missing {
        let a = &refs[r];
        let (from, to) = a.endpoints();
        for &p in by_scan.get(&a.predicate[0].scan).into_iter().flatten() {
            let b = &preds[p];
            if !aligned(&a.predicate, &b.predicate) {
                continue;
            }
            let (x, y) = b.endpoints();
            let reversed = !(aligned(from, x) && aligned(to, y));
            if reversed && !(aligned(from, y) && aligned(to, x)) {
                continue;
            }
            let (x, y) = if reversed { (y, x) } else { (x, y) };
            candidates.push((
                from != x || to != y,
                a.predicate != b.predicate,
                a.relation != b.relation,
                reversed,
                r,
                p,
            ));
        }
    }
    candidates.sort_unstable();
    let (mut used_r, mut used_p) = (BTreeSet::new(), BTreeSet::new());
    let (mut confusions, mut directions, mut qualifiers) = (Vec::new(), Vec::new(), Vec::new());
    for (_, _, confused, reversed, r, p) in candidates {
        if used_r.contains(r) || used_p.contains(p) {
            continue;
        }
        used_r.insert(r);
        used_p.insert(p);
        let a = &refs[r];
        let b = &preds[p];
        let pair = || json!({"reference_id": r, "prediction_id": p, "expected": a.relation, "predicted": b.relation});
        if confused {
            confusions.push(pair());
        }
        if reversed {
            directions.push(pair());
        }
        if a.qualifiers != b.qualifiers {
            qualifiers.push(pair());
        }
    }
    (confusions, directions, qualifiers)
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>> {
    let file = File::open(path).with_context(|| path.display().to_string())?;
    serde_json::from_reader(BufReader::new(file)).with_context(|| path.display().to_string())
}

pub(crate) fn run(args: Args) -> Result<Value> {
    let reviews = args
        .equivalences
        .as_deref()
        .map(read::<Approval>)
        .transpose()?
        .unwrap_or_default();
    score(read(&args.reference)?, read(&args.predictions)?, &reviews)
}

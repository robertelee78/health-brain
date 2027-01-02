//! Classify only conflicts that can be paired without guessing an occurrence.
//! This is an exclusion proof, never authority to include a reader's answer.
use super::*;

#[derive(Clone, Copy, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(in crate::graph::readings) enum Mismatch {
    AssertionVsNone,
    Relation,
    Role,
    Occurrence,
    Polarity,
    Qualifier,
    QualifierTarget,
    PatternOrder,
}

// Same wording, different cited occurrence. A substring or an expanded
// boundary is not enough to infer which words the author qualified.
fn repeated(a: &Value, b: &Value) -> bool {
    let (Some(a), Some(b)) = (a.as_array(), b.as_array()) else {
        return false;
    };
    !a.is_empty() && a.len() == b.len() && a.iter().zip(b).all(|(l, r)| l["quote"] == r["quote"])
}

fn mismatch(a: &Value, b: &Value) -> Option<Mismatch> {
    if let (Some(left), Some(right)) = (a["members"].as_array(), b["members"].as_array()) {
        return (a["kind"] == "sequence"
            && b["kind"] == "sequence"
            && left != right
            && left.len() == right.len()
            && left.iter().all(|id| right.contains(id)))
        .then_some(Mismatch::PatternOrder);
    }
    if !a["relation"].is_string() || !b["relation"].is_string() {
        return None;
    }
    let same_roles = a["subject"] == b["subject"] && a["object"] == b["object"];
    if a["predicate"] != b["predicate"] {
        return (same_roles && repeated(&a["predicate"], &b["predicate"]))
            .then_some(Mismatch::Occurrence);
    }
    if !same_roles {
        if a["subject"] == b["object"] && a["object"] == b["subject"] {
            return Some(Mismatch::Role);
        }
        return (repeated(&a["subject"], &b["subject"]) && repeated(&a["object"], &b["object"]))
            .then_some(Mismatch::Occurrence);
    }
    if a["relation"] != b["relation"] {
        return Some(Mismatch::Relation);
    }
    let left = a["qualifiers"].as_array()?;
    let right = b["qualifiers"].as_array()?;
    if left.len() != right.len() {
        return Some(Mismatch::Qualifier);
    }
    // Qualifier order is not meaning. Equal details with different
    // boundaries need a reviewer unless the literal occurrence moved.
    for l in left {
        if right.contains(l) {
            continue;
        }
        if right
            .iter()
            .any(|r| l["detail"] == r["detail"] && l["evidence"] == r["evidence"])
        {
            return Some(Mismatch::QualifierTarget);
        }
        if !right.iter().any(|r| l["detail"] == r["detail"]) {
            return Some(if l["detail"]["kind"] == "polarity" {
                Mismatch::Polarity
            } else {
                Mismatch::Qualifier
            });
        }
        if right.iter().any(|r| {
            l["detail"] == r["detail"]
                && l["target"] == r["target"]
                && repeated(&l["evidence"], &r["evidence"])
        }) {
            return Some(Mismatch::Occurrence);
        }
    }
    None
}

// A shared heading locates a dispute but does not carry it to every claim
// in the article. Use the same unique pairing already required by exclusions.
pub(in crate::graph) fn disputed_spans(
    pair: &Value,
    disputed: &Value,
    reason: &str,
) -> Result<Vec<Evidence>> {
    let mut spans = Vec::new();
    for (side, claim) in pair
        .as_array()
        .context("missing reader pair")?
        .iter()
        .enumerate()
    {
        if claim.is_null() {
            continue;
        }
        if !claim["relation"].is_string() {
            cards::collect(claim, &mut spans)?;
            continue;
        }
        let other = if reason == "assertion_vs_none" {
            None
        } else {
            disputed
                .as_object()
                .context("missing disputes")?
                .values()
                .map(|p| &p[1 - side])
                .find(|c| mismatch(claim, c).is_some())
        };
        if other.is_some_and(|c| c["subject"] != claim["subject"]) {
            cards::collect(&claim["subject"], &mut spans)?;
        }
        cards::collect(&claim["predicate"], &mut spans)?;
        let mut inherited = Vec::new();
        for q in claim["qualifiers"]
            .as_array()
            .context("missing qualifiers")?
        {
            if q["detail"]["kind"] == "inherited_scope"
                && other.is_none_or(|c| c["qualifiers"].as_array().is_some_and(|qs| qs.contains(q)))
            {
                cards::collect(q, &mut inherited)?;
            } else {
                cards::collect(q, &mut spans)?;
            }
        }
        let mut objects = Vec::new();
        cards::collect(&claim["object"], &mut objects)?;
        let disputed_object = other.is_some_and(|c| c["object"] != claim["object"]);
        spans.extend(objects.into_iter().filter(|e| {
            disputed_object
                || !inherited.iter().any(|scope| {
                    scope.unit == e.unit
                        && scope.span.scan == e.span.scan
                        && scope.span.start <= e.span.start
                        && e.span.end <= scope.span.end
                })
        }));
    }
    Ok(spans)
}

impl Comparison {
    // Called only on the initial, current-contract pair from inventory().
    // Its validated bindings and receipt digests are retained in the proof.
    pub(in crate::graph::readings) fn exclusions(&self) -> BTreeMap<&str, Mismatch> {
        let mut result = BTreeMap::new();
        if self.inputs.iter().any(Option::is_none)
            || self.disputed.is_empty()
            || self.cards.values().any(|card| {
                card.decision.is_some()
                    || card.proposal.is_some()
                    || card
                        .reasons
                        .iter()
                        .any(|r| r["kind"] != "disagreement" && r["kind"] != "failed_check")
            })
        {
            return result;
        }
        let [
            Outcome::Completed { reason: left },
            Outcome::Completed { reason: right },
        ] = self.readings.each_ref().map(|r| &r.outcome)
        else {
            return result;
        };
        if matches!(
            (left, right),
            (Reason::Claims, Reason::NoRelevantAssertion)
                | (Reason::NoRelevantAssertion, Reason::Claims)
        ) {
            for id in self
                .disputed
                .keys()
                .filter(|id| id.starts_with("claim:") || id.starts_with("pattern:"))
            {
                result.insert(id.as_str(), Mismatch::AssertionVsNone);
            }
            return result;
        }
        if *left != Reason::Claims || *right != Reason::Claims {
            return result;
        }
        let mut links = BTreeMap::<&str, Vec<(&str, Mismatch)>>::new();
        for (a, x) in &self.disputed {
            if x[0].is_null() || !x[1].is_null() {
                continue;
            }
            for (b, y) in &self.disputed {
                if y[0].is_null()
                    && !y[1].is_null()
                    && let Some(kind) = mismatch(&x[0], &y[1])
                {
                    links.entry(a).or_default().push((b, kind));
                    links.entry(b).or_default().push((a, kind));
                }
            }
        }
        for (&id, matches) in &links {
            if let [(other, kind)] = matches.as_slice()
                && links[other].len() == 1
            {
                result.insert(id, *kind);
            }
        }
        result
    }
}

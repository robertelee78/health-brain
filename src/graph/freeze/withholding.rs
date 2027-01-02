//! Remove affected assertions before either direction of lookup can see them.
//! The private proof retains the original decisions; projection never rewrites them.
use super::*;
use crate::{anchors::Slice, graph::cards};

fn overlaps(a: Slice, b: Slice) -> bool {
    a.scan == b.scan && a.start < b.end && b.start < a.end
}

// Shared wording may veto a preview within one article. It never creates
// identity or a positive relationship between occurrences.
#[derive(Default)]
struct Restrictions {
    names: BTreeSet<String>,
    unbounded: bool,
}

fn wording(text: &str) -> Option<String> {
    let mut name = crate::graph::identity::lookup::words(text);
    if let Some((article, _)) = name.split_once(' ')
        && matches!(article, "the" | "a" | "an")
    {
        name.drain(..=article.len());
    }
    (!matches!(
        name.as_str(),
        "" | "it"
            | "its"
            | "this"
            | "that"
            | "these"
            | "those"
            | "they"
            | "them"
            | "their"
            | "which"
            | "former"
            | "latter"
            | "same"
    ))
    .then_some(name)
}

fn intervention(claim: &Value, role: &str) -> Result<Vec<crate::graph::Evidence>> {
    let mut anchors = Vec::new();
    cards::collect(&claim[role], &mut anchors)?;
    for q in claim["qualifiers"]
        .as_array()
        .context("missing qualifiers")?
    {
        if q["target"] == role && q["detail"]["kind"] == "inherited_scope" {
            cards::collect(&q["evidence"], &mut anchors)?;
        }
    }
    Ok(anchors)
}

impl Restrictions {
    fn add(&mut self, anchors: &[crate::graph::Evidence]) {
        let mut named = false;
        for name in anchors.iter().filter_map(|e| wording(&e.quote)) {
            named = true;
            self.names.insert(name);
        }
        self.unbounded |= !named;
    }

    fn blocks(&self, claim: &Value, relation: registry::Relation) -> Result<bool> {
        if self.unbounded {
            return Ok(true);
        }
        let role = if relation.definition().to == "to_care" {
            "object"
        } else {
            "subject"
        };
        let anchors = intervention(claim, role)?;
        let mut named = false;
        for name in anchors.iter().filter_map(|e| wording(&e.quote)) {
            if self.names.contains(&name) {
                return Ok(true);
            }
            named = true;
        }
        Ok(!named)
    }
}

pub(super) fn apply(m: &mut Manifest, units: &[Unit]) -> Result<()> {
    let mut scope = BTreeSet::new();
    let mut candidates = BTreeSet::new();
    let mut dependencies = BTreeSet::new();
    let mut broad = BTreeSet::new();
    // Index by cited unit, not the unit owning the two readings. A governing
    // restriction may be printed in another unit, even on a different scan.
    let mut notices = BTreeMap::<String, Vec<(Slice, &str)>>::new();
    let mut conflicts = BTreeMap::<String, Vec<(&String, Slice)>>::new();
    let mut restrictions = BTreeMap::<String, Vec<Slice>>::new();
    let mut articles = BTreeMap::<&[String], Restrictions>::new();
    let mut care_scope = BTreeMap::new();
    for u in units {
        let Some(proof) = m.reviews.get(&u.id) else {
            continue;
        };
        let Some(ids) = proof.audit["withheld_dispute"].as_object() else {
            continue;
        };
        candidates.extend(ids.keys());
        let disputed = &proof.audit["original"]["disputed"];
        for (id, reason) in ids {
            let reason = reason.as_str().context("missing conflict reason")?;
            let mut cited = Vec::new();
            cards::collect(&disputed[id], &mut cited)?;
            for e in cited {
                ensure!(
                    m.reviews.contains_key(&e.unit),
                    "unreviewed conflict scope: {}",
                    e.unit
                );
                notices.entry(e.unit).or_default().push((e.span, reason));
            }
            // A shared intervention is material to a disputed restriction,
            // unlike an ordinary shared subject or inherited condition.
            for claim in disputed[id].as_array().context("missing disputed pair")? {
                use registry::Relation::*;
                if claim["relation"].is_string()
                    && matches!(
                        registry::Relation::deserialize(&claim["relation"])?,
                        StopWhen
                            | ChangeWhen
                            | Caution
                            | Contraindication
                            | AdverseEffect
                            | AvoidCombination
                            | AfterFailure
                    )
                {
                    let anchors = intervention(claim, "subject")?;
                    articles
                        .entry(u.path.get(..2).context("unbounded intervention")?)
                        .or_default()
                        .add(&anchors);
                    for e in anchors {
                        restrictions.entry(e.unit).or_default().push(e.span);
                    }
                }
            }
            for e in readings::disputed_spans(&disputed[id], disputed, reason)? {
                conflicts.entry(e.unit).or_default().push((&u.id, e.span));
            }
        }
        if proof.audit["method"] != readings::WITHHELD {
            // Mixed units have independent findings for the retained records
            // and exact conflict scope. Never erase the whole reviewed unit.
            continue;
        }
        dependencies.extend(proof.dependencies.keys());
        let mut spans = Vec::new();
        cards::collect(disputed, &mut spans)?;
        if cards::priority(disputed, &spans) {
            broad.insert(u.path.get(..2).context("unbounded high-risk conflict")?);
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    for u in units {
        if let Some(article) = u.path.get(..2).and_then(|path| articles.get(path)) {
            care_scope.insert(&u.id, article);
        }
        if let Some(spans) = notices.get(&u.id) {
            let notices = m.disputed_pieces.entry(u.id.clone()).or_default();
            for (i, piece) in u.pieces.iter().enumerate() {
                for &(span, reason) in spans {
                    if overlaps(piece.span, span) {
                        notices.entry(i).or_default().insert(reason.into());
                    }
                }
            }
        }
        if u.path.get(..2).is_some_and(|path| broad.contains(path)) {
            ensure!(
                m.reviews.contains_key(&u.id),
                "missing governing article unit {}",
                u.id
            );
            scope.insert(u.id.as_str());
        }
    }
    let mut dependents = BTreeMap::<&String, Vec<&String>>::new();
    let mut pending = Vec::new();
    for (id, r) in &m.records {
        for key in &r.requires {
            ensure!(
                candidates.contains(key) || m.records.contains_key(key),
                "dangling reviewed link {id} requires {key}"
            );
            dependents.entry(key).or_default().push(id);
            // A care preview cannot outlive one of its attached restrictions
            // or steps. Pattern membership, in contrast, is one-way.
            if id.starts_with("claim:") && m.records.contains_key(key) {
                dependents.entry(id).or_default().push(key);
            }
        }
        let mut evidence = Vec::new();
        cards::collect(&r.value, &mut evidence)?;
        let mut affected_care = false;
        if !articles.is_empty() && id.starts_with("claim:") {
            let relation = registry::Relation::deserialize(&r.value["relation"])?;
            if relation.care_target() {
                affected_care = evidence.iter().any(|e| {
                    restrictions
                        .get(&e.unit)
                        .is_some_and(|anchors| anchors.iter().any(|&span| overlaps(e.span, span)))
                });
                for article in r.proofs.keys().filter_map(|u| care_scope.get(u)) {
                    if affected_care || article.blocks(&r.value, relation)? {
                        affected_care = true;
                        break;
                    }
                }
            }
        }
        if candidates.contains(id)
            || affected_care
            || r.requires.iter().any(|k| candidates.contains(k))
            || evidence.iter().any(|e| scope.contains(e.unit.as_str()))
            || evidence.iter().any(|e| {
                conflicts.get(&e.unit).is_some_and(|spans| {
                    spans.iter().any(|&(owner, span)| {
                        // Same-review neighbors already passed the predicate and
                        // qualification checks. Other reviews cannot inherit them.
                        !r.proofs.contains_key(owner) && overlaps(e.span, span)
                    })
                })
            })
            || r.proofs.keys().any(|unit| {
                scope.contains(unit.as_str())
                    || m.reviews[unit]
                        .dependencies
                        .keys()
                        .any(|k| dependencies.contains(k))
            })
        {
            pending.push(id);
        }
    }
    while let Some(id) = pending.pop() {
        if !m.withheld_dependents.insert(id.clone()) {
            continue;
        }
        if let Some(children) = dependents.get(id) {
            pending.extend(children);
        }
    }
    if m.withheld_dependents.is_empty() {
        return Ok(());
    }
    m.records
        .retain(|id, _| !m.withheld_dependents.contains(id));
    m.index.retain(|_, postings| {
        postings.retain(|_, ids| {
            ids.retain(|id| !m.withheld_dependents.contains(id));
            !ids.is_empty()
        });
        !postings.is_empty()
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_name_or_antecedent_protects_only_its_intervention() -> Result<()> {
        let span = |quote: &str, scan| {
            json!({"unit":"u","revision":"r","quote":quote,
            "span":{"scan":scan,"start":0,"end":quote.chars().count()}})
        };
        let care = |name: &str| json!({"subject":[span(name,1)],"qualifiers":[]});
        let restriction = json!({"subject":[span("It",2)],"qualifiers":[{"target":"subject",
            "detail":{"kind":"inherited_scope"},"evidence":[span("the syrup",2)]}]});
        let mut scope = Restrictions::default();
        scope.add(&intervention(&restriction, "subject")?);
        let relation = registry::Relation::RelievesSymptom;
        assert!(scope.blocks(&care("Syrup"), relation)?);
        assert!(!scope.blocks(&care("the powder"), relation)?);
        assert!(scope.blocks(
            &json!({"object":[span("Syrup",1)],"qualifiers":[]}),
            registry::Relation::Procedure
        )?);
        scope.add(&intervention(&care("it"), "subject")?);
        assert!(scope.blocks(&care("the powder"), relation)?);
        Ok(())
    }
}

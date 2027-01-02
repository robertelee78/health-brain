//! Remove affected assertions before either direction of lookup can see them.
//! The private proof retains the original decisions; projection never rewrites them.
use super::*;
use crate::{anchors::Slice, graph::cards};

fn overlaps(a: Slice, b: Slice) -> bool {
    a.scan == b.scan && a.start < b.end && b.start < a.end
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
                    let mut anchors = Vec::new();
                    cards::collect(&claim["subject"], &mut anchors)?;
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
        let affected_care = !restrictions.is_empty()
            && id.starts_with("claim:")
            && registry::Relation::deserialize(&r.value["relation"])?.care_target()
            && evidence.iter().any(|e| {
                restrictions
                    .get(&e.unit)
                    .is_some_and(|anchors| anchors.iter().any(|&span| overlaps(e.span, span)))
            });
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

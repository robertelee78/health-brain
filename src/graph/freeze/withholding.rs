//! Remove affected assertions before either direction of lookup can see them.
//! The private proof retains the original decisions; projection never rewrites them.
use super::*;
use crate::graph::cards;

pub(super) fn apply(m: &mut Manifest, units: &[Unit]) -> Result<()> {
    let mut scope = BTreeSet::new();
    let mut candidates = BTreeSet::new();
    let mut dependencies = BTreeSet::new();
    let mut broad = BTreeSet::new();
    for u in units {
        let Some(proof) = m.reviews.get(&u.id) else {
            continue;
        };
        let Some(ids) = proof.audit["withheld_dispute"].as_object() else {
            continue;
        };
        candidates.extend(ids.keys());
        if proof.audit["method"] != readings::WITHHELD {
            // Mixed units have independent findings for the retained records
            // and exact conflict scope. Never erase the whole reviewed unit.
            continue;
        }
        for id in proof.audit["scope"]
            .as_array()
            .context("missing conflict scope")?
        {
            let unit = id.as_str().context("missing conflict unit")?;
            ensure!(
                m.reviews.contains_key(unit),
                "unreviewed conflict scope: {unit}"
            );
            scope.insert(unit);
        }
        dependencies.extend(proof.dependencies.keys());
        let disputed = &proof.audit["original"]["disputed"];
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
        if u.path.get(..2).is_some_and(|path| broad.contains(path)) {
            ensure!(
                m.reviews.contains_key(&u.id),
                "missing governing article unit {}",
                u.id
            );
            scope.insert(&u.id);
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
        }
        let mut evidence = Vec::new();
        cards::collect(&r.value, &mut evidence)?;
        if candidates.contains(id)
            || r.requires.iter().any(|k| candidates.contains(k))
            || evidence.iter().any(|e| scope.contains(e.unit.as_str()))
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

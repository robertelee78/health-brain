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
struct Restrictions<'a> {
    anchors: Vec<Vec<Name>>,
    care: Vec<(&'a String, Vec<Name>)>,
}

struct Name {
    words: String,
    referential: bool,
    inherited: bool,
}

impl Name {
    fn generic(&self) -> bool {
        matches!(
            self.words.as_str(),
            "remedy"
                | "remedies"
                | "treatment"
                | "treatments"
                | "medicine"
                | "medicines"
                | "preparation"
                | "preparations"
                | "drug"
                | "drugs"
                | "measure"
                | "measures"
        )
    }

    fn explicit(&self) -> bool {
        self.inherited || !self.referential
    }
    fn parse(text: &str) -> Option<Self> {
        let mut words = crate::graph::identity::lookup::words(text);
        let mut referential = false;
        while let Some((first, _)) = words.split_once(' ') {
            match first {
                "a" | "an" => (),
                "the" | "this" | "that" | "these" | "those" | "such" | "said" | "same" | "its"
                | "their" | "both" | "either" => referential = true,
                _ => break,
            }
            words.drain(..=first.len());
        }
        (!matches!(
            words.as_str(),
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
                | "both"
                | "such"
                | "one"
                | "either"
                | "said"
                | "the"
        ))
        .then_some(Self {
            words,
            referential,
            inherited: false,
        })
    }

    fn shortened(&self, other: &Self) -> bool {
        self.referential
            && other
                .words
                .strip_suffix(&self.words)
                .is_some_and(|prefix| prefix.ends_with(' '))
    }

    fn matches(&self, other: &Self) -> bool {
        self.words == other.words || self.shortened(other) || other.shortened(self)
    }
}

fn names(anchors: &[crate::graph::Evidence], inherited: usize) -> Vec<Name> {
    anchors
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let mut name = Name::parse(&e.quote)?;
            // Citation provenance does not change the printed wording.
            name.inherited = i >= inherited;
            Some(name)
        })
        .collect()
}

fn intervention(claim: &Value, role: &str) -> Result<(Vec<crate::graph::Evidence>, Vec<Name>)> {
    let mut anchors = Vec::new();
    cards::collect(&claim[role], &mut anchors)?;
    let inherited = anchors.len();
    for q in claim["qualifiers"]
        .as_array()
        .context("missing qualifiers")?
    {
        if q["target"] == role && q["detail"]["kind"] == "inherited_scope" {
            cards::collect(&q["evidence"], &mut anchors)?;
        }
    }
    let labels = names(&anchors, inherited);
    Ok((anchors, labels))
}

impl<'a> Restrictions<'a> {
    fn exclude(self, pending: &mut Vec<&'a String>) {
        // Resolve against the complete article, not the order of ledger IDs.
        // A bare pronoun or unmatched anaphoric description is not evidence
        // that any of the article's care claims is outside the restriction.
        let mut reached = BTreeSet::new();
        let mut antecedents = Vec::new();
        for anchors in &self.anchors {
            let named = anchors.iter().any(Name::explicit);
            let bounded = anchors
                .iter()
                .any(|a| !a.inherited && !a.referential && !a.generic());
            let mut matched = false;
            for (id, care) in &self.care {
                let explicit = named && care.iter().any(Name::explicit);
                if care.iter().any(|c| {
                    (!explicit || c.explicit())
                        && anchors.iter().any(|a| {
                            (!explicit || a.explicit())
                                && !a.generic()
                                && !c.generic()
                                && a.matches(c)
                        })
                }) {
                    // Repetition of "this remedy" never isolates a restriction.
                    matched = true;
                    if reached.insert(*id) {
                        antecedents.extend(care.iter().filter(|c| c.explicit()));
                    }
                } else if care.iter().all(Name::generic) {
                    reached.insert(*id);
                }
            }
            if !matched && !bounded {
                pending.extend(self.care.iter().map(|(id, _)| *id));
                return;
            }
        }
        // A reviewed mention can bridge a description to its printed
        // antecedent. Follow cited names to closure, never generic wording
        // shared by two different explicitly named interventions.
        while let Some(name) = antecedents.pop() {
            for (id, care) in &self.care {
                if reached.contains(*id) {
                    continue;
                }
                let explicit = care.iter().any(Name::explicit);
                if care
                    .iter()
                    .any(|c| (!explicit || c.explicit()) && name.matches(c))
                {
                    reached.insert(*id);
                    antecedents.extend(care.iter().filter(|c| c.explicit()));
                }
            }
        }
        pending.extend(reached);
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
                    let (anchors, labels) = intervention(claim, "subject")?;
                    articles
                        .entry(crate::graph::context_path(u).context("unbounded intervention")?)
                        .or_default()
                        .anchors
                        .push(labels);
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
            broad.insert(crate::graph::context_path(u).context("unbounded high-risk conflict")?);
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    for u in units {
        if let Some(path) =
            crate::graph::context_path(u).filter(|path| articles.contains_key(*path))
        {
            care_scope.insert(&u.id, path);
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
        if crate::graph::context_path(u).is_some_and(|path| broad.contains(path)) {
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
                for path in r.proofs.keys().filter_map(|u| care_scope.get(u)) {
                    let role = if relation.definition().to == "to_care" {
                        "object"
                    } else {
                        "subject"
                    };
                    let (_, labels) = intervention(&r.value, role)?;
                    articles
                        .get_mut(*path)
                        .context("missing care scope")?
                        .care
                        .push((id, labels));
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
    for article in articles.into_values() {
        article.exclude(&mut pending);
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

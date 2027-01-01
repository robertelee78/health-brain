//! Discovery searches reviewed text, never model summaries or claim labels.
//! A text match is not a graph assertion, including when it names a remedy.
use super::*;
use unicode_casefold::UnicodeCaseFold;

#[derive(Default, clap::Args)]
#[group(id = "source_discovery")]
pub(super) struct Options {
    /// Find literal wording in reviewed source pieces, including pieces with no claims.
    #[arg(long,requires="expect",conflicts_with_all=["source_piece","coverage","lookup","expand","check_paths","audit_plan"])]
    pub source_search: Option<String>,
    /// Also locate passages by exact modern alias in this edition's pinned hint bundle.
    #[arg(long, requires = "source_search")]
    pub hint_root: Option<PathBuf>,
    /// Open a citation returned by --source-search at the same revision.
    #[arg(long,requires="expect",conflicts_with_all=["coverage","lookup","expand","check_paths","audit_plan"])]
    pub source_piece: Option<String>,
    #[arg(long, requires = "source_search")]
    pub offset: Option<usize>,
    #[arg(long,requires="source_search",value_parser=clap::value_parser!(u32).range(1..=100))]
    pub limit: Option<u32>,
}

impl Options {
    pub fn requested(&self) -> bool {
        self.source_search.is_some() || self.source_piece.is_some()
    }

    pub fn run(&self, source: &Source, snapshot: &Snapshot) -> Result<Value> {
        let revision = &snapshot.evidence_revision;
        let query = self
            .source_search
            .as_deref()
            .map(|q| q.trim().case_fold().collect::<String>());
        ensure!(
            query.as_ref().is_none_or(|q| !q.is_empty()),
            "empty source search"
        );
        let passages = match (&self.hint_root, &query) {
            (Some(root), Some(term)) => crate::graph::hints::matching_passages(source, root, term)?,
            _ => BTreeSet::new(),
        };
        let start = self.offset.unwrap_or(0);
        let limit = self.limit.unwrap_or(10) as usize;
        let mut hits = Vec::new();
        let mut skipped = 0;
        let mut next = None;
        'units: for unit in source.units()? {
            let Some(proof) = snapshot.manifest.reviews.get(&unit.id) else {
                continue;
            };
            let a = &proof.audit;
            ensure!(
                a["status"] == "complete"
                    && (a["method"] == readings::SOURCE_METHOD
                        || a["method"] == audit::METHOD
                        || a["method"] == readings::WITHHELD),
                "source discovery requires reviewed units"
            );
            for (i, piece) in unit.pieces.iter().enumerate() {
                let s = piece.span;
                let id = || format!("{revision}:{}:{i}", unit.id);
                if self.source_piece.as_ref().is_some_and(|key| *key != id()) {
                    continue;
                }
                let quote = source.quote(s)?;
                if let Some(q) = &query {
                    if !passages.contains(&piece.passage)
                        && !quote.case_fold().collect::<String>().contains(q)
                    {
                        continue;
                    }
                    if skipped < start {
                        skipped += 1;
                        continue;
                    }
                    if hits.len() == limit {
                        next = Some(start + limit);
                        break 'units;
                    }
                }
                let affected = |ids: &[Value]| {
                    ids.iter()
                        .filter_map(Value::as_str)
                        .any(|id| snapshot.manifest.withheld_dependents.contains(id))
                };
                let disputed = a["method"] == readings::WITHHELD
                    || a["withheld_pieces"]
                        .as_array()
                        .is_some_and(|pieces| pieces.iter().any(|p| p.as_u64() == Some(i as u64)));
                let disposition = if disputed {
                    "withheld_dispute"
                } else if a["method"] == audit::METHOD {
                    let entries = a["verified"]
                        .as_object()
                        .context("missing verified records")?;
                    if entries
                        .keys()
                        .any(|id| snapshot.manifest.withheld_dependents.contains(id))
                    {
                        "withheld_dispute"
                    } else if entries.is_empty() {
                        "no_relevant_assertion"
                    } else {
                        "include"
                    }
                } else {
                    let d = &a["decisions"][format!("piece:{i}")]["disposition"];
                    if d["include"].as_array().is_some_and(|ids| affected(ids)) {
                        "withheld_dispute"
                    } else if d["include"].is_array() {
                        "include"
                    } else {
                        d.as_str().context("missing piece decision")?
                    }
                };
                let hit = json!({"source_piece":id(),"path":unit.path,"unit":unit.id,"span":s,"disposition":disposition});
                if self.source_piece.is_some() {
                    let mut result = json!({"evidence_revision":revision,"source_revision":source.revision,"citation":hit,"quote":quote,"kind":"source_text"});
                    if disposition == "withheld_dispute" {
                        result["reasons"] = if disputed {
                            json!(
                                a["withheld_dispute"]
                                    .as_object()
                                    .context("missing conflicts")?
                                    .values()
                                    .filter_map(Value::as_str)
                                    .collect::<BTreeSet<_>>()
                            )
                        } else {
                            json!(["dependency"])
                        };
                    }
                    return Ok(result);
                }
                hits.push(hit);
            }
        }
        ensure!(
            self.source_piece.is_none(),
            "unknown or stale source citation"
        );
        Ok(
            json!({"evidence_revision":revision,"kind":"source_matches","matches":hits,"next_offset":next}),
        )
    }
}

//! Discovery only. Neither passage aliases nor term matches grant unit scope.
use super::{Evidence, Source};
use crate::inventory;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::PathBuf};
use unicode_casefold::UnicodeCaseFold;

#[derive(clap::Args)]
pub(crate) struct Args {
    file: PathBuf,
    /// Original bundle containing the inventory-pinned hints file
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// JSON array of reviewed hint scopes
    #[arg(long)]
    reviews: Option<PathBuf>,
    /// Exact modern alias; omit the structural map and all other hints
    #[arg(long)]
    lookup: Option<String>,
}

#[derive(Deserialize)]
struct Inventory {
    revision: String,
    inputs: Inputs,
    hint_lines: BTreeMap<String, usize>,
}

#[derive(Deserialize)]
struct Inputs {
    hints: inventory::Source,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Original {
    id: String,
    modern: Vec<String>,
    ask: Vec<String>,
    gist: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Modern,
    Ask,
    Gist,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Review {
    passage: String,
    kind: Kind,
    ordinal: usize,
    text: String,
    reviewer: String,
    rationale: String,
    evidence: Vec<Evidence>,
}

#[derive(Serialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
enum Scope<'a> {
    PassageOnly { reason: &'static str },
    ReviewedUnit { unit: &'a str, review: &'a Review },
}

#[derive(Serialize)]
struct Hint<'a> {
    kind: Kind,
    ordinal: usize,
    text: String,
    #[serde(flatten)]
    scope: Scope<'a>,
}

#[derive(Serialize)]
struct Set<'a> {
    passage: String,
    line: usize,
    hints: Vec<Hint<'a>>,
}

#[derive(Default, Serialize)]
struct Coverage {
    sets: usize,
    split_sets: usize,
    modern_aliases: usize,
    questions: usize,
    summaries: usize,
    passage_only: usize,
    reviewed_unit: usize,
    passage_aliases: usize,
}

type Aliases = BTreeMap<String, Vec<String>>;

#[derive(Serialize)]
struct Ledger<'a> {
    schema: u32,
    revision: String,
    discovery_source: inventory::Source,
    coverage: Coverage,
    #[serde(skip_serializing_if = "Option::is_none")]
    passage_aliases: Option<Aliases>,
    sets: Vec<Set<'a>>,
}

// Check navigation independently against the ordered piece ownership, including
// joined units, split passages and the original IDs that have no hint set.
fn aliases(source: &Source) -> Result<Aliases> {
    let mut map = Aliases::new();
    let mut query = source.db.prepare(
        "SELECT a.passage,n.unit FROM alias a LEFT JOIN node n ON n.id=a.id ORDER BY a.id",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        map.entry(row.get(0)?).or_default().push(row.get(1)?);
    }
    let mut positions = BTreeMap::new();
    for unit in source.units()? {
        for pieces in unit.pieces.chunk_by(|a, b| a.passage == b.passage) {
            let (passage, units) = map
                .get_key_value(&pieces[0].passage)
                .context("missing passage alias")?;
            let i = positions.entry(passage).or_insert(0);
            ensure!(
                units.get(*i) == Some(&unit.id),
                "passage alias differs from unit evidence"
            );
            *i += 1;
        }
    }
    ensure!(
        map.iter()
            .all(|(p, ids)| positions.get(p) == Some(&ids.len())),
        "unmatched passage alias"
    );
    Ok(map)
}

impl Review {
    fn check<'a>(&'a self, source: &Source, units: &[String], text: &str) -> Result<Scope<'a>> {
        ensure!(self.text == text, "review names different hint text");
        ensure!(
            !self.reviewer.trim().is_empty() && !self.rationale.trim().is_empty(),
            "missing scope reviewer or rationale"
        );
        source.verify(&self.evidence)?;
        let id = &self.evidence[0].unit;
        ensure!(units.contains(id), "review outside passage");
        let unit = source.unit(id)?;
        ensure!(
            unit.scoped && unit.unresolved.is_empty(),
            "unresolved unit scope"
        );
        for e in &self.evidence {
            ensure!(
                e.unit == *id
                    && !e.quote.trim().is_empty()
                    && unit.pieces.iter().any(|p| {
                        p.passage == self.passage
                            && p.span.scan == e.span.scan
                            && p.span.start <= e.span.start
                            && e.span.end <= p.span.end
                    }),
                "evidence must belong to one unit and the original passage"
            );
        }
        Ok(Scope::ReviewedUnit {
            unit: id,
            review: self,
        })
    }
}

fn reconcile<'a>(
    source: &Source,
    mut inventory: Inventory,
    bytes: &[u8],
    reviews: &'a [Review],
    lookup: Option<&str>,
) -> Result<Ledger<'a>> {
    ensure!(source.revision == inventory.revision, "wrong hint edition");
    let aliases = aliases(source)?;
    let mut pending = BTreeMap::new();
    for review in reviews {
        let key = (review.passage.as_str(), review.kind, review.ordinal);
        ensure!(
            pending.insert(key, review).is_none(),
            "duplicate scope review"
        );
    }
    let mut coverage = Coverage {
        passage_aliases: aliases.values().map(Vec::len).sum(),
        ..Coverage::default()
    };
    let mut sets = Vec::new();
    inventory::json_lines(bytes, |line, row: Original| {
        let passage = row.id;
        ensure!(
            inventory.hint_lines.remove(&passage) == Some(line),
            "missing, repeated or moved hint set {passage}"
        );
        let (id, units) = aliases
            .get_key_value(&passage)
            .context("hint has no unit evidence")?;
        coverage.sets += 1;
        coverage.split_sets += usize::from(units.len() > 1);
        coverage.modern_aliases += row.modern.len();
        coverage.questions += row.ask.len();
        coverage.summaries += 1;
        let mut hints = Vec::new();
        let mut add = |kind, ordinal, text: String| -> Result<()> {
            ensure!(!text.trim().is_empty(), "empty hint");
            let scope = match pending.remove(&(id.as_str(), kind, ordinal)) {
                Some(review) => {
                    coverage.reviewed_unit += 1;
                    review.check(source, units, &text)?
                }
                None => {
                    coverage.passage_only += 1;
                    Scope::PassageOnly {
                        reason: if units.len() > 1 {
                            "split_passage_without_reviewed_scope"
                        } else {
                            "no_reviewed_unit_scope"
                        },
                    }
                }
            };
            if lookup
                .is_none_or(|term| kind == Kind::Modern && term.case_fold().eq(text.case_fold()))
            {
                hints.push(Hint {
                    kind,
                    ordinal,
                    text,
                    scope,
                });
            }
            Ok(())
        };
        for (kind, values) in [(Kind::Modern, row.modern), (Kind::Ask, row.ask)] {
            for (index, text) in values.into_iter().enumerate() {
                add(kind, index + 1, text)?;
            }
        }
        add(Kind::Gist, 1, row.gist)?;
        if !hints.is_empty() {
            sets.push(Set {
                passage,
                line,
                hints,
            });
        }
        Ok(())
    })?;
    ensure!(
        inventory.hint_lines.is_empty(),
        "missing original hint sets"
    );
    ensure!(pending.is_empty(), "review has no matching hint ordinal");
    Ok(Ledger {
        schema: 1,
        revision: inventory.revision,
        discovery_source: inventory.inputs.hints,
        coverage,
        passage_aliases: lookup.is_none().then_some(aliases),
        sets,
    })
}

fn inputs(source: &Source, root: &std::path::Path) -> Result<(Inventory, Vec<u8>)> {
    let record: String = source.db.query_row(
        "SELECT record FROM evidence WHERE kind='edition' AND key='inventory'",
        [],
        |row| row.get(0),
    )?;
    let inventory: Inventory = serde_json::from_str(&record)?;
    let bytes = inventory
        .inputs
        .hints
        .read_verified(&root.canonicalize()?)?;
    Ok((inventory, bytes))
}

// Return only passage handles. The original hints are discovery inputs,
// never text to display as evidence for a withheld relationship.
pub(super) fn matching_passages(
    source: &Source,
    root: &std::path::Path,
    term: &str,
) -> Result<std::collections::BTreeSet<String>> {
    let (inventory, bytes) = inputs(source, root)?;
    let ledger = reconcile(source, inventory, &bytes, &[], Some(term))?;
    Ok(ledger.sets.into_iter().map(|s| s.passage).collect())
}

pub(crate) fn run(args: Args) -> Result<()> {
    let source = Source::open(&args.file)?;
    let (inventory, bytes) = inputs(&source, &args.root)?;
    let reviews: Vec<Review> = match args.reviews {
        Some(path) => serde_json::from_slice(&fs::read(path)?)?,
        None => Vec::new(),
    };
    crate::emit(&reconcile(
        &source,
        inventory,
        &bytes,
        &reviews,
        args.lookup.as_deref(),
    )?)
}

#[cfg(test)]
mod tests;

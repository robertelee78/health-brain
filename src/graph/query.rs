//! A snapshot checks source bindings, not editorial approval. Never infer a link
//! between two assertions from the section, their spelling, or a shared role.
use super::{Source, score::Assertion, unique::Unique};
use crate::{anchors::Slice, overlay::Unit};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
};
use unicode_casefold::UnicodeCaseFold;

#[cfg(test)]
pub(super) mod tests;

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Released edition database.
    #[arg(long)]
    pub(crate) db: PathBuf,
    /// JSON array of source-anchored assertions (not a publication ledger).
    #[arg(long)]
    pub(crate) graph: PathBuf,
    /// Exact edition unit ID; include its entire article and subheadings.
    #[arg(long)]
    pub(crate) unit: String,
    /// Case-insensitive literal substring of a cited occurrence.
    #[arg(long)]
    pub(crate) term: Option<String>,
    /// Exact registry relation in the author's direction.
    #[arg(long)]
    pub(crate) relation: Option<String>,
    /// Show one complete assertion and the ordered pieces of its cited units.
    #[arg(long, conflicts_with_all = ["term", "relation", "offset", "limit"])]
    pub(crate) expand: Option<String>,
    #[arg(long, default_value_t = 0)]
    pub(crate) offset: usize,
    /// Number of matches per page (1–100). Restrictions are separate.
    #[arg(long, default_value_t = 10)]
    pub(crate) limit: usize,
}

#[derive(Serialize)]
struct Claim {
    id: String,
    #[serde(flatten)]
    body: Assertion,
}

impl Claim {
    fn restriction(&self) -> bool {
        matches!(
            self.body.relation.as_str(),
            "warning_sign"
                | "stop_when"
                | "change_when"
                | "adverse_effect"
                | "caution"
                | "contraindication"
                | "avoid_combination"
                | "after_failure"
        ) || self.body.qualifiers.iter().any(|q| {
            matches!(
                q.kind.as_str(),
                "exception"
                    | "minimum_age"
                    | "maximum_age"
                    | "population"
                    | "condition"
                    | "inherited_scope"
            )
        })
    }

    fn preview(&self) -> Value {
        // Show the complete limiting wording and target even on a filtered page.
        // Other role occurrences can be inspected by ID, without eliding text.
        let roles: BTreeMap<_, _> = self
            .body
            .roles
            .iter()
            .map(|(k, v)| (k, v.iter().map(|a| &a.quote).collect::<Vec<_>>()))
            .collect();
        json!({"id":self.id, "relation":self.body.relation, "roles":roles,
            "predicate":self.body.predicate, "qualifiers":self.body.qualifiers})
    }
}

// The piece number is one-based within an entire article, not within the
// individual unit or scan. Build the index once in edition reading order.
fn index(units: &[Unit]) -> BTreeMap<&str, (&Unit, usize)> {
    let mut counts = BTreeMap::new();
    let mut index = BTreeMap::new();
    for unit in units {
        if let Some(section) = unit.path.get(..2) {
            let next = counts.entry(section).or_insert(1);
            index.insert(unit.id.as_str(), (unit, *next));
            *next += unit.pieces.len();
        }
    }
    index
}

pub(crate) struct Snapshot {
    source: Source,
    articles: BTreeMap<Vec<String>, Vec<Claim>>,
}

impl Snapshot {
    pub(crate) fn load(db: &Path, graph: &Path) -> Result<Self> {
        let source = Source::open(db)?;
        Self::bind(
            source,
            serde_json::from_reader(BufReader::new(File::open(graph)?))?,
        )
    }

    pub(super) fn bind(source: Source, records: Vec<Unique>) -> Result<Self> {
        let units = source.units()?;
        let positions = index(&units);
        let mut articles: BTreeMap<Vec<String>, Vec<Claim>> = BTreeMap::new();
        for record in records {
            let (id, claim) = Assertion::parse(record)?;
            ensure!(claim.revision == source.revision, "wrong assertion edition");
            let section = &positions
                .get(claim.predicate[0].unit.as_str())
                .context("unknown predicate unit")?
                .0
                .path[..2];
            for a in claim.anchors() {
                let &(unit, first) = positions
                    .get(a.unit.as_str())
                    .context("unknown assertion unit")?;
                let p = a
                    .piece
                    .checked_sub(first)
                    .and_then(|i| unit.pieces.get(i))
                    .context("wrong article piece")?
                    .span;
                ensure!(
                    unit.path.starts_with(section)
                        && a.scan == p.scan
                        && p.start <= a.start
                        && a.start < a.end
                        && a.end <= p.end,
                    "citation outside article piece"
                );
                ensure!(
                    !a.quote.trim().is_empty()
                        && source.quote(Slice {
                            scan: a.scan,
                            start: a.start,
                            end: a.end
                        })? == a.quote,
                    "source quotation differs"
                );
            }
            articles
                .entry(section.to_vec())
                .or_default()
                .push(Claim { id, body: claim });
        }
        for claims in articles.values_mut() {
            claims.sort_unstable_by(|a, b| {
                let key = |c: &Claim| (c.body.predicate[0].piece, c.body.predicate[0].start);
                key(a).cmp(&key(b)).then_with(|| a.id.cmp(&b.id))
            });
            ensure!(
                claims.windows(2).all(|pair| pair[0].id != pair[1].id),
                "duplicate assertion"
            );
        }
        Ok(Self { source, articles })
    }

    pub(crate) fn query(&self, args: &Args) -> Result<Value> {
        ensure!((1..=100).contains(&args.limit), "limit must be 1–100");
        let unit = self.source.unit(&args.unit)?;
        let section = unit.path.get(..2).context("unit lacks an article")?;
        let article = self.articles.get(section).map_or(&[][..], Vec::as_slice);
        let term = args
            .term
            .as_deref()
            .map(|s| s.case_fold().collect::<String>());
        ensure!(
            term.as_ref().is_none_or(|t| !t.trim().is_empty()),
            "empty search term"
        );
        let relation = args.relation.as_deref();
        let mut matches = Vec::new();
        let mut total = 0;
        let mut restrictions = Vec::new();
        for claim in article {
            let selected = if let Some(id) = &args.expand {
                claim.id == *id
            } else {
                relation.is_none_or(|r| r == claim.body.relation)
                    && term.as_ref().is_none_or(|t| {
                        claim
                            .body
                            .anchors()
                            .any(|a| a.quote.as_str().case_fold().collect::<String>().contains(t))
                    })
            };
            if selected {
                if total >= args.offset && matches.len() < args.limit {
                    matches.push(claim);
                }
                total += 1;
            }
            if claim.restriction() {
                restrictions.push(claim.preview());
            }
        }
        let end = args.offset.saturating_add(matches.len());
        let mut result = json!({"revision":self.source.revision,"section":section,"status":"unverified",
            "total":total,"next_offset":(end < total).then_some(end),
            "restriction_scope":"Independent section records; not inferred to apply to other claims."});
        if matches.is_empty() {
            restrictions.clear();
        }
        result["section_restrictions"] = Value::Array(restrictions);
        if args.expand.is_some() {
            let claim = matches.first().context("unknown assertion in article")?;
            result["claims"] = serde_json::to_value(&matches)?;
            let units: BTreeSet<_> = claim.body.anchors().map(|a| a.unit.as_str()).collect();
            let mut context = Vec::new();
            for id in units {
                context.extend(self.source.evidence(id)?);
            }
            context.sort_unstable_by_key(|e| (e.span.scan, e.span.start));
            result["context"] = serde_json::to_value(context)?;
        } else {
            result["claims"] = Value::Array(matches.into_iter().map(Claim::preview).collect());
        }
        Ok(result)
    }
}

pub(crate) fn run(args: Args) -> Result<Value> {
    Snapshot::load(&args.db, &args.graph)?.query(&args)
}

//! Offline ADR-002 inventory. No reader, graph inference or reference labels.
use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

#[path = "section-inventory/reference.rs"]
mod reference;

const BOOK_1892: &str = "7f403803c114d3206af7ab254a21fa0686773839c02510ff4c45db02fa2b2d16";
const SELECTION: &[u8] = include_bytes!("../../benchmarks/1892/sections/selection.json");
const SCORING: &[u8] = include_bytes!("../../benchmarks/1892/sections/scoring.json");

#[derive(Parser)]
#[command(about = "Re-resolve the 1892 whole-section benchmark offline")]
struct Args {
    #[arg(long)]
    db: PathBuf,
    #[arg(long, default_value = "benchmarks/1892/sections/inventory.json")]
    inventory: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Rebuild private question evidence from the edition. Prints counts and digest only.
    Reference { seal: PathBuf },
    /// Print a newly resolved inventory for review, without overwriting the freeze.
    Resolve,
    /// Reject any difference from the frozen inventory, including missing context.
    Verify,
    /// Verify first, then print only source headings and complete evidence, in order.
    Context { split: Split },
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Split {
    Development,
    HeldOut,
    FreshRegression,
}

type Article = [String; 2];

#[derive(Deserialize)]
struct Selection {
    development: Article,
    held_out: Article,
    fresh_regression: Article,
    excluded_passages: BTreeMap<String, Vec<String>>,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    book_sha256: String,
    revision: String,
    selection_sha256: String,
    scoring_sha256: String,
    excluded_articles: BTreeSet<Article>,
    sections: Vec<Section>,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Section {
    split: Split,
    article: Article,
    units: Vec<Unit>,
}

// Projection of ADR-001 evidence records. Never use the node's first span as
// the extent of a unit: lists, plates and qualifications can continue later.
#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct Unit {
    id: String,
    path: Vec<String>,
    pieces: Vec<Piece>,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct Piece {
    passage: String,
    segment: usize,
    span: Span,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct Span {
    scan: usize,
    start: usize,
    end: usize,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn resolve(db: &Connection, selection: Selection) -> Result<Inventory> {
    // Same trust boundary and read snapshot as graph::Source::open.
    db.execute_batch("BEGIN")?;
    let book_sha256 = digest(&db.serialize("main")?);
    ensure!(book_sha256 == BOOK_1892, "not the released 1892 snapshot");
    let revision = db.query_row(
        "SELECT json_extract(record,'$.revision') FROM evidence WHERE kind='edition' AND key='coverage'",
        [],
        |row| row.get(0),
    )?;
    let mut sections = [
        (Split::Development, selection.development),
        (Split::HeldOut, selection.held_out),
        (Split::FreshRegression, selection.fresh_regression),
    ]
    .map(|(split, article)| Section {
        split,
        article,
        units: Vec::new(),
    });
    let excluded: BTreeSet<_> = selection
        .excluded_passages
        .into_values()
        .flatten()
        .map(|id| format!("home-physician:{id}"))
        .collect();
    let mut found = BTreeSet::new();
    let mut excluded_articles = BTreeSet::new();
    let mut stmt = db.prepare("SELECT record FROM evidence WHERE kind='unit'")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let unit: Unit = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
        for piece in &unit.pieces {
            if let Some(id) = excluded.get(&piece.passage) {
                found.insert(id);
                let article = unit.path.get(..2).context("diagnostic lacks an article")?;
                excluded_articles.insert([article[0].clone(), article[1].clone()]);
            }
        }
        // Path prefix, not contiguous page numbers or only direct children.
        if let Some(section) = sections
            .iter_mut()
            .find(|s| unit.path.starts_with(&s.article))
        {
            section.units.push(unit);
        }
    }
    ensure!(found.len() == excluded.len(), "unresolved diagnostic passage");
    for section in &mut sections {
        section.units.sort_unstable_by_key(|unit| {
            let first = &unit.pieces[0].span;
            (first.scan, first.start)
        });
    }
    let inventory = Inventory {
        book_sha256,
        revision,
        selection_sha256: digest(SELECTION),
        scoring_sha256: digest(SCORING),
        excluded_articles,
        sections: sections.into(),
    };
    inventory.validate()?;
    Ok(inventory)
}

impl Inventory {
    fn validate(&self) -> Result<usize> {
        let mut articles = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let mut passages = BTreeSet::new();
        let mut scans = BTreeSet::new();
        for section in &self.sections {
            ensure!(articles.insert(&section.article), "section overlap");
            ensure!(
                !self.excluded_articles.contains(&section.article),
                "prior diagnostic article"
            );
            ensure!(!section.units.is_empty(), "empty article");
            let mut local_passages = BTreeSet::new();
            let mut local_scans = BTreeSet::new();
            for unit in &section.units {
                ensure!(ids.insert(&unit.id), "unit overlap: {}", unit.id);
                ensure!(
                    unit.path.starts_with(&section.article),
                    "unit outside article"
                );
                for piece in &unit.pieces {
                    local_passages.insert(&piece.passage);
                    local_scans.insert(piece.span.scan);
                }
            }
            ensure!(passages.is_disjoint(&local_passages), "passage overlap");
            ensure!(scans.is_disjoint(&local_scans), "scan overlap");
            passages.extend(local_passages);
            scans.extend(local_scans);
        }
        ensure!((5..=15).contains(&scans.len()), "expected 5–15 source pages");
        Ok(scans.len())
    }

    fn verify(&self, frozen: &[u8]) -> Result<usize> {
        let expected: Inventory = serde_json::from_slice(frozen)?;
        let pages = expected.validate()?;
        ensure!(
            *self == expected,
            "frozen inventory differs from re-resolved edition or protocol"
        );
        Ok(pages)
    }
}

#[derive(Serialize)]
struct ContextUnit<'a> {
    path: &'a [String],
    evidence: Vec<Evidence<'a>>,
}

#[derive(Serialize)]
struct Evidence<'a> {
    revision: &'a str,
    unit: &'a str,
    span: &'a Span,
    quote: String,
}

fn context<'a>(
    db: &Connection,
    revision: &'a str,
    units: &'a [Unit],
) -> Result<Vec<ContextUnit<'a>>> {
    // graph::Evidence spans are half-open scalar offsets, SQLite TEXT is one-based.
    let mut quote = db.prepare("SELECT substr(body,?+1,?) FROM page WHERE scan=?")?;
    let mut result = Vec::with_capacity(units.len());
    for unit in units {
        let mut evidence = Vec::with_capacity(unit.pieces.len());
        for piece in &unit.pieces {
            let span = &piece.span;
            let len = span.end - span.start;
            let text: String = quote.query_row([span.start, len, span.scan], |row| row.get(0))?;
            ensure!(text.chars().count() == len && len > 0, "invalid source span");
            evidence.push(Evidence {
                revision,
                unit: &unit.id,
                span,
                quote: text,
            });
        }
        result.push(ContextUnit {
            path: &unit.path,
            evidence,
        });
    }
    Ok(result)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let db = Connection::open_with_flags(args.db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let inventory = resolve(&db, serde_json::from_slice(SELECTION)?)?;
    if let Command::Reference { seal } = &args.command {
        return reference::verify(&db, &inventory, &fs::read(seal)?);
    }
    if matches!(args.command, Command::Resolve) {
        println!("{}", serde_json::to_string_pretty(&inventory)?);
        return Ok(());
    }
    let pages = inventory.verify(&fs::read(args.inventory)?)?;
    let mut count = 0;
    for section in &inventory.sections {
        if matches!(args.command, Command::Context { split } if split != section.split) {
            continue;
        }
        let units = context(&db, &inventory.revision, &section.units)?;
        if matches!(args.command, Command::Context { .. }) {
            println!("{}", serde_json::to_string(&units)?);
            return Ok(());
        }
        count += units.len();
    }
    println!(
        "Verified {} sections, {count} units, {pages} scans; {} prior articles excluded.",
        inventory.sections.len(),
        inventory.excluded_articles.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frozen() -> Inventory {
        serde_json::from_slice(include_bytes!(
            "../../benchmarks/1892/sections/inventory.json"
        ))
        .unwrap()
    }

    #[test]
    fn rejects_leakage_even_with_distinct_unit_ids() {
        let mut inventory = frozen();
        let passage = inventory.sections[0].units[0].pieces[0].passage.clone();
        inventory.sections[1].units[0].pieces[0].passage = passage;
        assert_eq!(
            inventory.validate().unwrap_err().to_string(),
            "passage overlap"
        );

        let mut inventory = frozen();
        let scan = inventory.sections[0].units[0].pieces[0].span.scan;
        inventory.sections[2].units[0].pieces[0].span.scan = scan;
        assert_eq!(inventory.validate().unwrap_err().to_string(), "scan overlap");

        let mut inventory = frozen();
        let article = inventory.sections[1].article.clone();
        inventory.excluded_articles.insert(article);
        assert_eq!(
            inventory.validate().unwrap_err().to_string(),
            "prior diagnostic article"
        );
    }

    #[test]
    fn rejects_missing_continuation_even_if_page_count_is_unchanged() {
        let inventory = frozen();
        let mut truncated = frozen();
        let treatment = truncated.sections[1]
            .units
            .iter_mut()
            .find(|unit| unit.pieces[0].passage == "home-physician:0714")
            .unwrap();
        treatment.pieces.retain(|p| p.span.scan != 456);
        assert_eq!(inventory.validate().unwrap(), truncated.validate().unwrap());
        assert!(
            inventory
                .verify(&serde_json::to_vec(&truncated).unwrap())
                .is_err()
        );
    }

    #[test]
    fn reader_context_is_only_headings_and_ordered_scalar_anchors() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE page(scan INTEGER, body TEXT);
             INSERT INTO page VALUES (1,'æX—'), (2,'Y.');",
        )?;
        let unit: Unit = serde_json::from_value(serde_json::json!({
            "id":"u", "path":["Chapter","Article"], "role":"label",
            "pieces":[
                {"passage":"p","segment":1,"span":{"scan":1,"start":1,"end":3}},
                {"passage":"p","segment":2,"span":{"scan":2,"start":0,"end":1}}
            ]
        }))?;
        let units = [unit];
        assert_eq!(
            serde_json::to_value(context(&db, "r", &units)?)?,
            serde_json::json!([{
                "path":["Chapter","Article"],
                "evidence":[
                    {"revision":"r","unit":"u","span":{"scan":1,"start":1,"end":3},"quote":"X—"},
                    {"revision":"r","unit":"u","span":{"scan":2,"start":0,"end":1},"quote":"Y"}
                ]
            }])
        );
        Ok(())
    }
}

pub(crate) mod benchmark;
pub(crate) mod cards;
pub(crate) mod claims;
pub(crate) mod freeze;
pub(crate) mod hints;
pub(crate) mod identity;
pub(crate) mod names;
pub(crate) mod paths;
pub(crate) mod query;
pub(crate) mod readings;
pub(crate) mod registry;
pub(crate) mod score;
pub(crate) mod shadow;
pub(crate) mod tables;
mod transport;
mod unique;

use crate::{anchors::Slice, overlay::Unit};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

// Trust the released ADR-001 snapshot, not a revision claimed by the input file.
const BOOK_1892: &str = "7f403803c114d3206af7ab254a21fa0686773839c02510ff4c45db02fa2b2d16";

#[derive(Debug, Clone, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    revision: String,
    unit: String,
    span: Slice,
    quote: String,
}

pub struct Source {
    db: Connection,
    revision: String,
}

// Chapter introductions and standalone indexes have no article heading.
// Their exact one-element context is distinct from every named article.
fn context_path(unit: &Unit) -> Option<&[String]> {
    (!unit.path.is_empty()).then(|| &unit.path[..unit.path.len().min(2)])
}

impl Source {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // Pin the same SQLite read snapshot for verification and all subsequent queries.
        db.execute_batch("BEGIN")?;
        let digest = Sha256::digest(&*db.serialize("main")?);
        ensure!(
            format!("{digest:x}") == BOOK_1892,
            "not the released 1892 book and review ledger"
        );
        let revision = db.query_row("SELECT json_extract(record,'$.revision') FROM evidence WHERE kind='edition' AND key='coverage'", [], |row| row.get(0))?;
        Ok(Self { db, revision })
    }

    fn units(&self) -> Result<Vec<Unit>> {
        let mut units = self
            .db
            .prepare("SELECT record FROM evidence WHERE kind='unit'")?
            .query_map([], |r| r.get::<_, String>(0))?
            .map(|row| Ok(serde_json::from_str::<Unit>(&row?)?))
            .collect::<Result<Vec<_>>>()?;
        units.sort_unstable_by_key(|u| {
            let first = &u.pieces[0];
            (first.span.scan, first.span.start)
        });
        Ok(units)
    }

    fn text(&self, unit: &Unit) -> Result<String> {
        let mut text = String::new();
        for (i, p) in unit.pieces.iter().enumerate() {
            if i != 0 {
                text.push('\n');
            }
            text.push_str(&self.quote(p.span)?);
        }
        Ok(text)
    }

    // Map a parser's UTF-8 range back to real page spans. Joining newlines
    // belong to neither scan and are never evidence.
    fn anchor(&self, unit: &Unit, range: std::ops::Range<usize>) -> Result<Vec<Evidence>> {
        let text = self.text(unit)?;
        ensure!(
            text.get(range.clone()).is_some(),
            "invalid parser byte range"
        );
        let mut start = text[..range.start].chars().count();
        let mut end = start + text[range].chars().count();
        let mut result = Vec::new();
        for piece in &unit.pieces {
            let p = piece.span;
            let len = p.end - p.start;
            if start < len && start < end {
                let span = Slice {
                    scan: p.scan,
                    start: p.start + start,
                    end: p.start + end.min(len),
                };
                result.push(Evidence {
                    revision: self.revision.clone(),
                    unit: unit.id.clone(),
                    span,
                    quote: self.quote(span)?,
                });
            }
            if end <= len + 1 {
                break;
            }
            start = start.saturating_sub(len + 1);
            end -= len + 1;
        }
        ensure!(!result.is_empty(), "range has no source characters");
        Ok(result)
    }

    fn unit(&self, id: &str) -> Result<Unit> {
        let json: String = self
            .db
            .prepare_cached("SELECT record FROM evidence WHERE kind='unit' AND key=?")?
            .query_row([id], |r| r.get(0))
            .context("unknown unit")?;
        Ok(serde_json::from_str(&json)?)
    }

    fn quote(&self, span: Slice) -> Result<String> {
        // SQLite substr on TEXT counts Unicode scalar values, starting at one.
        Ok(self
            .db
            .prepare_cached("SELECT substr(body,?+1,?) FROM page WHERE scan=?")?
            .query_row([span.start, span.end - span.start, span.scan], |r| r.get(0))?)
    }

    pub fn evidence(&self, id: &str) -> Result<Vec<Evidence>> {
        self.unit(id)?
            .pieces
            .into_iter()
            .map(|piece| {
                Ok(Evidence {
                    revision: self.revision.clone(),
                    unit: id.to_owned(),
                    span: piece.span,
                    quote: self.quote(piece.span)?,
                })
            })
            .collect()
    }

    pub fn verify(&self, records: &[Evidence]) -> Result<()> {
        ensure!(!records.is_empty(), "missing evidence");
        for record in records {
            ensure!(record.revision == self.revision, "wrong source revision");
            let span = record.span;
            ensure!(
                span.start < span.end
                    && self.unit(&record.unit)?.pieces.iter().any(|p| {
                        p.span.scan == span.scan
                            && p.span.start <= span.start
                            && span.end <= p.span.end
                    }),
                "range outside cited unit piece"
            );
            ensure!(
                self.quote(span)? == record.quote,
                "source quotation differs"
            );
        }
        Ok(())
    }
}

pub fn reading(source: &Source, tables: bool, reviews: Option<&Path>) -> Result<()> {
    let units = source.units()?;
    if let Some(path) = reviews {
        let links: Vec<tables::ScopeReview> =
            serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?;
        crate::emit(&tables::build_with_reviews(source, &units, &links)?)
    } else if tables {
        crate::emit(&tables::build(source, &units)?)
    } else {
        crate::emit(&paths::build(source, &units)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_subrange_must_belong_to_the_cited_piece() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(r#"CREATE TABLE page(scan,body); INSERT INTO page VALUES(3,'Aé漢字B');
        CREATE TABLE evidence(kind,key,record); INSERT INTO evidence VALUES('unit','u',
        '{"id":"u","path":[],"role":"text","unresolved":[],"scoped":true,"pieces":[{"passage":"p","segment":1,"span":{"scan":3,"start":1,"end":4}}]}');"#)?;
        let source = Source {
            db,
            revision: "r".into(),
        };
        let mut records = source.evidence("u")?;
        assert_eq!(records[0].quote, "é漢字");
        records[0].span.end = 3;
        records[0].quote = "é漢".into();
        source.verify(&records)?;
        records[0].span.start = 0;
        records[0].quote = "Aé漢".into();
        assert!(source.verify(&records).is_err());
        Ok(())
    }
}

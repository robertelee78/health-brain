use crate::{anchors::Slice, overlay::Unit};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

// Trust the released ADR-001 snapshot, not a revision claimed by the input file.
const BOOK_1892: &str = "7f403803c114d3206af7ab254a21fa0686773839c02510ff4c45db02fa2b2d16";

#[derive(Deserialize, Serialize)]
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

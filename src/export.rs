use crate::{Reviewed, anchors::Kind, navigation, resolution::Action};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde_json::json;
use std::{collections::BTreeSet, path::Path};

// Consume both streams independently: equality of counts alone misses a
// duplicated slice paired with a dropped one, or a moved subject boundary.
fn reconstruction(r: &Reviewed) -> Result<()> {
    let a = &r.anchors;
    let s = &r.structure;
    let b = &r.book;
    ensure!(
        a.work == b.work
            && a.edition == b.edition
            && a.revision == b.revision
            && a.transcription_sha256 == b.inputs.transcription_sha256,
        "anchor revision mismatch"
    );
    ensure!(
        a.segments.len() == b.counts.segments && s.passages.len() == b.passages.len(),
        "incomplete coverage"
    );
    let mut ids = BTreeSet::new();
    for u in &s.units {
        ensure!(
            !u.pieces.is_empty() && ids.insert(&u.id),
            "empty or duplicate unit"
        );
        ensure!(u.unresolved.is_empty(), "unresolved subject boundary");
    }
    for targets in s.successors.values() {
        ensure!(
            !targets.is_empty() && targets.iter().all(|id| ids.contains(id)),
            "dangling successor"
        );
    }
    let mut segments = a.segments.iter();
    let mut pieces = s
        .units
        .iter()
        .flat_map(|u| u.pieces.iter().map(move |p| (&u.id, p)));
    for passage in &b.passages {
        let mut mapped = s
            .passages
            .get(&passage.id)
            .context("missing passage mapping")?
            .iter();
        let mut current = None;
        for ordinal in 1..=passage.segments {
            let seg = segments.next().context("missing segment")?;
            ensure!(
                seg.passage_id == passage.id
                    && seg.ordinal == ordinal
                    && seg.span.start < seg.span.end,
                "incorrect source segment"
            );
            let mut at = seg.span.start;
            while at < seg.span.end {
                let (id, p) = pieces.next().context("missing slice")?;
                ensure!(
                    p.passage == passage.id
                        && p.segment == ordinal
                        && p.span.scan == seg.span.scan
                        && p.span.start == at
                        && p.span.end > at
                        && p.span.end <= seg.span.end,
                    "misaligned slice in {} segment {ordinal} at {at}",
                    passage.id
                );
                if current != Some(id) {
                    current = Some(id);
                    ensure!(
                        mapped.next() == current,
                        "incorrect unit mapping for {}",
                        passage.id
                    );
                }
                at = p.span.end;
            }
        }
        ensure!(mapped.next().is_none(), "extra passage mapping");
    }
    ensure!(
        segments.next().is_none() && pieces.next().is_none(),
        "unmatched segment or slice"
    );
    Ok(())
}

fn stage(db: &Connection, root: &Path, r: &Reviewed) -> Result<()> {
    reconstruction(r)?;
    navigation::index(db, root, &r.book, &r.structure)?;
    db.execute_batch("CREATE TABLE evidence(kind TEXT, key TEXT, record TEXT NOT NULL, PRIMARY KEY(kind,key)) WITHOUT ROWID;
        CREATE TABLE history(path TEXT PRIMARY KEY, original BLOB NOT NULL);
        CREATE VIEW exceptions AS SELECT * FROM evidence WHERE
          (kind='decision' AND json_extract(record,'$.action')='illegible') OR
          (kind='residual' AND json_extract(record,'$.kind')='unclassified');")?;
    let history = &r.book.inputs.corrections;
    db.execute(
        "INSERT INTO history VALUES(?,?)",
        params![
            history.path.to_str().context("non-UTF-8 correction path")?,
            history.read_verified(&root.canonicalize()?)?
        ],
    )?;
    let mut insert = db.prepare("INSERT INTO evidence VALUES(?,?,?)")?;
    let mut buffer = Vec::new();
    // Reuse serialization storage, including for frequent words with many hits.
    macro_rules! record {
        ($kind:expr,$key:expr,$value:expr) => {{
            buffer.clear();
            serde_json::to_writer(&mut buffer, $value)?;
            insert.execute(params![$kind, $key, std::str::from_utf8(&buffer)?])?;
        }};
    }
    let a = &r.anchors;
    let s = &r.structure;
    let coverage = json!({"schema":1,"revision":r.book.revision,"inputs":r.book.counts,"multi_page_passages":a.multi_page_passages,
        "units":s.units.len(),"reviewed":r.review.scans.len(),"decisions":r.register.decisions.len(),
        "supplements":r.register.decisions.iter().filter(|d|d.action==Action::Supplement).count(),
        "illegible":r.register.decisions.iter().filter(|d|d.action==Action::Illegible).count(),
        "unclassified":a.residuals.iter().filter(|x|x.kind==Kind::Unclassified).count()});
    record!("edition", "coverage", &coverage);
    record!("edition", "inventory", &r.book);
    record!("edition", "overlay", &s.overlay);
    record!("edition", "review", &r.review);
    record!("edition", "resolutions", &r.register);
    for (i, d) in r.register.decisions.iter().enumerate() {
        record!("decision", i + 1, d);
    }
    for (i, seg) in a.segments.iter().enumerate() {
        record!("segment", i + 1, seg);
    }
    for (i, x) in a.residuals.iter().enumerate() {
        record!("residual", i + 1, x);
    }
    for (word, hits) in &a.tokens {
        record!("token", word, hits);
    }
    for u in &s.units {
        record!("unit", u.id, u);
    }
    for (passage, units) in &s.passages {
        record!("passage", passage, units);
    }
    for (old, units) in &s.successors {
        record!("successor", old, units);
    }
    Ok(())
}

pub fn export(path: &Path, root: &Path, r: &Reviewed) -> Result<()> {
    navigation::create(path, |db| stage(db, root, r))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::Piece;

    #[test]
    #[ignore = "requires original 1892 bundle"]
    fn reject_corrupt_streams() -> Result<()> {
        let root = Path::new(".");
        let mut r = crate::Edition {
            source: crate::Source {
                root: root.into(),
                manifest: "editions/1892/manifest.json".into(),
            },
            ledger: "editions/1892/review.json".into(),
            overlay: "editions/1892/overlay.json".into(),
            resolutions: "editions/1892/resolutions.json".into(),
        }
        .load()?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("edition.db");
        export(&path, root, &r)?;
        let db = Connection::open(&path)?;
        let count = || {
            db.query_row(
                "SELECT count(*) FROM evidence WHERE kind='segment'",
                [],
                |row| row.get::<_, usize>(0),
            )
        };
        assert_eq!(count()?, 7489);
        let bad = |r: &Reviewed, message: &str| -> Result<()> {
            let error = export(&path, root, r).unwrap_err();
            assert!(error.to_string().contains(message), "{error:#}");
            assert_eq!(count()?, 7489);
            assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
            Ok(())
        };
        let i = r
            .structure
            .units
            .iter()
            .position(|u| u.pieces.len() > 1)
            .unwrap();
        let p = r.structure.units[i].pieces.remove(0);
        bad(&r, "misaligned slice")?;
        let duplicate = Piece {
            passage: p.passage.clone(),
            segment: p.segment,
            span: p.span,
        };
        r.structure.units[i].pieces.insert(0, p);
        r.structure.units[i].pieces.insert(1, duplicate);
        bad(&r, "misaligned slice")?;
        r.structure.units[i].pieces.remove(1);
        r.structure.units[i].pieces[0].span.start += 1;
        bad(&r, "misaligned slice")?;
        r.structure.units[i].pieces[0].span.start -= 1;
        r.structure.units[i]
            .unresolved
            .push("two interpretations".into());
        bad(&r, "unresolved subject")?;
        r.structure.units[i].unresolved.clear();
        r.structure
            .successors
            .values_mut()
            .next()
            .unwrap()
            .push("absent".into());
        bad(&r, "dangling successor")?;
        Ok(())
    }
}

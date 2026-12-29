use crate::{inventory::Inventory, overlay::Structure};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct Browse {
    /// Local source index or reviewed export
    pub file: PathBuf,
    /// A section, unit or cited page returned by a prior read
    #[arg(conflicts_with = "passage")]
    pub handle: Option<String>,
    /// Resolve an original passage to its units, in order
    #[arg(long)]
    pub passage: Option<String>,
    /// Opaque continuation returned for this exact parent
    #[arg(long)]
    pub after: Option<String>,
    /// Maximum children or text fragments to return (1–10)
    #[arg(long, default_value_t = 3)]
    pub limit: usize,
}

// Each section denotes a contiguous run, not a global heading string. A
// repeated heading after an intervening section starts a distinct subtree.
pub fn index(db: &Connection, root: &Path, book: &Inventory, structure: &Structure) -> Result<()> {
    db.execute_batch("CREATE TABLE metadata(scope TEXT PRIMARY KEY, revision TEXT, work TEXT, edition TEXT);
        CREATE TABLE node(id INTEGER PRIMARY KEY,parent INTEGER,heading TEXT,unit TEXT UNIQUE,role TEXT,scan INTEGER,start INTEGER,stop INTEGER,scoped INTEGER);
        CREATE INDEX siblings ON node(parent,id);
        CREATE TABLE page(scan INTEGER PRIMARY KEY,body TEXT);
        CREATE TABLE alias(passage TEXT,id INTEGER,PRIMARY KEY(passage,id));
        CREATE TABLE fragment(id INTEGER,seq INTEGER,scan INTEGER,start INTEGER,stop INTEGER,PRIMARY KEY(id,seq));")?;
    let mut h = Sha256::new();
    serde_json::to_writer(
        &mut h,
        &(
            "directory-v1",
            &book.work,
            &book.edition,
            &book.revision,
            &structure.overlay,
        ),
    )?;
    let scope = format!("hb1-{:x}", h.finalize());
    db.execute(
        "INSERT INTO metadata VALUES(?,?,?,?)",
        params![scope, book.revision, book.work, book.edition],
    )?;
    let root = root.canonicalize()?;
    let mut page = db.prepare("INSERT INTO page VALUES(?,?)")?;
    for s in &book.ledger {
        if let Some(p) = &s.page {
            page.execute(params![s.scan, String::from_utf8(p.read_verified(&root)?)?])?;
        }
    }
    let mut add = db.prepare(
        "INSERT INTO node(parent,heading,unit,role,scan,start,stop,scoped) VALUES(?,?,?,?,?,?,?,?)",
    )?;
    let mut alias = db.prepare("INSERT OR IGNORE INTO alias VALUES(?,?)")?;
    let mut fragment = db.prepare("INSERT INTO fragment VALUES(?,?,?,?,?)")?;
    let mut stack: Vec<(&str, i64)> = Vec::new();
    for unit in &structure.units {
        let s = unit.pieces.first().context("empty unit")?.span;
        let mut parent = 0;
        let mut depth = 0;
        for title in std::iter::once(book.work.as_str()).chain(unit.path.iter().map(String::as_str))
        {
            if stack.get(depth).is_none_or(|(old, _)| *old != title) {
                stack.truncate(depth);
                let id = add.insert(params![
                    parent,
                    title,
                    None::<String>,
                    "section",
                    s.scan,
                    s.start,
                    s.end,
                    false
                ])?;
                stack.push((title, id));
            }
            parent = stack[depth].1;
            depth += 1;
        }
        stack.truncate(depth);
        let id = add.insert(params![
            parent,
            unit.role,
            unit.id,
            unit.role,
            s.scan,
            s.start,
            s.end,
            unit.scoped
        ])?;
        let mut seq = 0;
        for p in &unit.pieces {
            alias.execute(params![p.passage, id])?;
            let s = p.span;
            for start in (s.start..s.end).step_by(800) {
                seq += 1;
                fragment.execute(params![id, seq, s.scan, start, (start + 800).min(s.end)])?;
            }
        }
    }
    ensure!(!stack.is_empty(), "empty source directory");
    Ok(())
}

/// The output must be a new path. Neither a source file nor another database
/// can be silently replaced by the exploratory index command.
pub fn create(path: &Path, build: impl FnOnce(&Connection) -> Result<()>) -> Result<()> {
    let temp = tempfile::NamedTempFile::new_in(path.parent().context("missing output directory")?)?;
    {
        let mut db = Connection::open(temp.path())?;
        let tx = db.transaction()?;
        build(&tx)?;
        tx.commit()?;
        db.close().map_err(|(_, e)| e)?;
    }
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path)?;
    Ok(())
}

struct Reader {
    db: Connection,
    scope: String,
}

impl Reader {
    fn node(&self, id: i64) -> String {
        format!("{}:n:{id}", self.scope)
    }
    fn page(&self, scan: i64) -> String {
        format!("{}:p:{scan}", self.scope)
    }
    fn entry(&self, id: i64) -> Result<Value> {
        let (parent, unit, role, scan, start, stop, scoped, count, prev, next): (
            i64,
            Option<String>,
            String,
            i64,
            i64,
            i64,
            bool,
            i64,
            Option<i64>,
            Option<i64>,
        ) = self.db.query_row(
            "SELECT parent,unit,role,scan,start,stop,scoped,
            (SELECT count(*) FROM node WHERE parent=n.id),
            (SELECT max(id) FROM node WHERE parent=n.parent AND id<n.id),
            (SELECT min(id) FROM node WHERE parent=n.parent AND id>n.id)
            FROM node n WHERE id=?",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            },
        )?;
        let mut path=self.db.prepare_cached("WITH RECURSIVE trail(id,parent,heading,depth) AS (
            SELECT id,parent,heading,0 FROM node WHERE id=? UNION ALL
            SELECT n.id,n.parent,n.heading,t.depth+1 FROM node n JOIN trail t ON n.id=t.parent WHERE t.depth<5)
            SELECT substr(heading,1,100) FROM trail ORDER BY depth DESC")?;
        let headings = path
            .query_map([id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(
            json!({"handle":self.node(id),"parent":(parent!=0).then(||self.node(parent)),"path":headings,"children":count,"unit":unit,"role":role,"scoped":scoped,"previous":prev.map(|i|self.node(i)),"next":next.map(|i|self.node(i)),"first_page":self.page(scan),"anchor":{"scan":scan,"start":start,"end":stop}}),
        )
    }

    fn read(&self, query: &Browse) -> Result<Value> {
        let limit = query.limit;
        ensure!((1..=10).contains(&limit), "limit must be 1–10");
        let handle = query.handle.clone().unwrap_or_else(|| self.node(1));
        let parent = if let Some(p) = &query.passage {
            format!("{}:a:{:x}", self.scope, Sha256::digest(p.as_bytes()))
        } else {
            handle.clone()
        };
        let cursor = |last: i64| format!("{parent}:after:{last}");
        let last = if let Some(token) = &query.after {
            let last = token
                .rsplit(':')
                .next()
                .context("invalid cursor")?
                .parse::<i64>()?;
            ensure!(
                last > 0 && token == &cursor(last),
                "stale or mismatched cursor"
            );
            last
        } else {
            0
        };
        let mut out = json!({"more":false,"after":null});
        let mut items = Vec::new();
        let mut keys = Vec::new();
        if let Some(passage) = &query.passage {
            self.children("alias", "passage", passage, last, limit, &mut keys)?;
            ensure!(!keys.is_empty(), "unknown passage or exhausted cursor");
            out["passage"] = json!(passage);
        } else {
            let id = handle
                .rsplit(':')
                .next()
                .context("invalid handle")?
                .parse::<i64>()?;
            ensure!(id > 0, "invalid handle");
            if handle == self.page(id) {
                let size: i64 =
                    self.db
                        .query_row("SELECT length(body) FROM page WHERE scan=?", [id], |r| {
                            r.get(0)
                        })?;
                ensure!(
                    last == 0 || last < size && last % 800 == 0,
                    "invalid page continuation"
                );
                let end = (last + 800 * limit as i64).min(size);
                let text: String = self.db.query_row(
                    "SELECT substr(body,?,?) FROM page WHERE scan=?",
                    params![last + 1, end - last, id],
                    |r| r.get(0),
                )?;
                return Ok(
                    json!({"handle":handle,"scan":id,"start":last,"end":end,"text":text,"more":end<size,"after":(end<size).then(||cursor(end))}),
                );
            }
            ensure!(handle == self.node(id), "stale or mismatched handle");
            out["entry"] = self.entry(id)?;
            if out["entry"]["unit"].is_null() {
                self.children("node", "parent", id, last, limit, &mut keys)?;
            } else {
                let mut stmt=self.db.prepare("SELECT seq,scan,start,stop,substr(body,start+1,stop-start) FROM fragment JOIN page USING(scan) WHERE id=? AND seq>? ORDER BY seq LIMIT ?")?;
                let mut rows = stmt.query(params![id, last, limit + 1])?;
                while let Some(r) = rows.next()? {
                    let seq: i64 = r.get(0)?;
                    keys.push(seq);
                    if keys.len() > limit {
                        break;
                    }
                    let scan: i64 = r.get(1)?;
                    items.push(json!({"page":self.page(scan),"scan":scan,"start":r.get::<_,i64>(2)?,"end":r.get::<_,i64>(3)?,"text":r.get::<_,String>(4)?}));
                }
                ensure!(!items.is_empty(), "invalid unit continuation");
            }
        }
        if keys.len() > limit {
            keys.pop();
            out["more"] = json!(true);
            out["after"] = json!(cursor(keys[limit - 1]));
        }
        if items.is_empty() {
            for id in keys {
                items.push(self.entry(id)?);
            }
        }
        out["items"] = Value::Array(items);
        Ok(out)
    }

    fn children(
        &self,
        table: &str,
        column: &str,
        parent: impl rusqlite::ToSql,
        last: i64,
        limit: usize,
        keys: &mut Vec<i64>,
    ) -> Result<()> {
        // Both identifiers are internal constants, never caller strings.
        let mut stmt = self.db.prepare(&format!(
            "SELECT id FROM {table} WHERE {column}=? AND id>=? ORDER BY id LIMIT ?"
        ))?;
        let mut rows = stmt.query(params![parent, last, limit + 2])?;
        if last != 0 {
            ensure!(
                rows.next()?.map(|r| r.get::<_, i64>(0)).transpose()? == Some(last),
                "cursor is not a child of this parent"
            );
        }
        while let Some(row) = rows.next()? {
            keys.push(row.get(0)?);
            if keys.len() > limit {
                break;
            }
        }
        ensure!(last == 0 || !keys.is_empty(), "exhausted cursor");
        Ok(())
    }
}

pub fn lookup(book: &Path, index: &Path, word: &str, after: u64) -> Result<Value> {
    let mut key = String::new();
    crate::anchors::fold(&mut key, word);
    ensure!(
        !key.is_empty() && key.len() <= 256,
        "expected a word of at most 256 bytes"
    );
    let db = Connection::open_with_flags(index, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let source = Connection::open_with_flags(book, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let scope: String = source.query_row("SELECT scope FROM metadata", [], |r| r.get(0))?;
    let indexed: String = db.query_row("SELECT scope FROM metadata", [], |r| r.get(0))?;
    ensure!(
        scope == indexed,
        "word index does not match installed edition"
    );
    let mut stmt=db.prepare("SELECT ordinal, spans FROM occurrence WHERE word=? AND ordinal>? ORDER BY ordinal LIMIT 11")?;
    let mut rows = stmt.query(params![key, after])?;
    let mut items = Vec::new();
    let mut next = None;
    while let Some(row) = rows.next()? {
        if items.len() == 10 {
            next = Some(after + 10);
            break;
        }
        let mut spans: Vec<Value> = serde_json::from_str(&row.get::<_, String>(1)?)?;
        for span in &mut spans {
            span["page"] = json!(format!("{scope}:p:{}", span["scan"]));
        }
        items.push(json!({"occurrence":row.get::<_,u64>(0)?,"spans":spans}));
    }
    Ok(json!({"word":key,"items":items,"after":next,"more":next.is_some()}))
}

pub fn browse(query: Browse) -> Result<Value> {
    let db = Connection::open_with_flags(&query.file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let scope = db.query_row("SELECT scope FROM metadata", [], |r| r.get(0))?;
    Reader { db, scope }.read(&query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{anchors, inventory, overlay};
    #[test]
    #[ignore = "requires the original 1892 edition"]
    fn traverse() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let book = inventory::import(root, &root.join("editions/1892/manifest.json"))?;
        let anchors = anchors::build(root, &book)?;
        let structure = overlay::apply(
            root,
            &book,
            &anchors,
            overlay::read(&root.join("editions/1892/overlay.json"))?,
        )?;
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("index.db");
        create(&file, |db| index(db, root, &book, &structure))?;
        let db = Connection::open(&file)?;
        let scope = db.query_row("SELECT scope FROM metadata", [], |r| r.get(0))?;
        let reader = Reader { db, scope };
        let widest: i64 = reader.db.query_row(
            "SELECT parent FROM node GROUP BY parent ORDER BY count(*) DESC LIMIT 1",
            [],
            |r| r.get(0),
        )?;
        let expected = reader
            .db
            .prepare("SELECT id FROM node WHERE parent=? ORDER BY id")?
            .query_map([widest], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        let mut q = Browse {
            file,
            handle: Some(reader.node(widest)),
            passage: None,
            after: None,
            limit: 2,
        };
        let mut found = Vec::new();
        loop {
            let result = reader.read(&q)?;
            for child in result["items"].as_array().unwrap() {
                assert!(child.get("text").is_none());
                found.push(child["handle"].as_str().unwrap().to_owned());
            }
            if !result["more"].as_bool().unwrap() {
                assert!(result["after"].is_null());
                break;
            }
            q.after = Some(result["after"].as_str().unwrap().into());
            assert!(found.len() <= expected.len());
        }
        assert_eq!(
            found,
            expected
                .into_iter()
                .map(|i| reader.node(i))
                .collect::<Vec<_>>()
        );
        q.handle = None;
        q.passage = Some("home-physician:0219".into());
        q.after = None;
        let resolved = reader.read(&q)?;
        q.handle = Some(resolved["items"][1]["handle"].as_str().unwrap().into());
        q.passage = None;
        q.after = Some(resolved["after"].as_str().unwrap().into());
        assert!(reader.read(&q).is_err());
        q.after = None;
        let child = reader.read(&q)?;
        assert_eq!(child["more"], false);
        assert_eq!(child["entry"]["children"], 0);
        let part = &child["items"][0];
        assert_eq!(part["scan"], 139);
        assert!(
            part["text"]
                .as_str()
                .unwrap()
                .starts_with("*Acute Bronchitis in Young Children*")
        );
        assert!(!child.to_string().contains("Water enough"));
        q.handle = Some(part["page"].as_str().unwrap().into());
        let page = reader.read(&q)?;
        let offset = part["start"].as_u64().unwrap() as usize;
        assert!(
            page["text"]
                .as_str()
                .unwrap()
                .chars()
                .skip(offset)
                .collect::<String>()
                .starts_with(part["text"].as_str().unwrap())
        );
        q.handle = Some("hb1-stale:p:139".into());
        assert!(reader.read(&q).is_err());
        Ok(())
    }
}

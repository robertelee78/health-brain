use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    work: String,
    edition: String,
    pdf: PathBuf,
    pages: PathBuf,
    passages: PathBuf,
    corrections: PathBuf,
    hints: Option<PathBuf>,
    #[serde(default)]
    annotations: Vec<Annotation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Annotation {
    scan: usize,
    observed: Option<Label>,
    candidate: Option<u32>,
    reason: Option<String>,
    replacement: Option<Replacement>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Label {
    Number(u32),
    Text(String),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub edition: String,
    pub correction_line: usize,
    pub active_scan: usize,
}

#[derive(Debug, Serialize)]
pub struct Inventory {
    pub schema: u32,
    pub work: String,
    pub edition: String,
    pub revision: String,
    pub inputs: Inputs,
    pub counts: Counts,
    pub ledger: Vec<Scan>,
    pub passages: Vec<Passage>,
    pub hint_lines: BTreeMap<String, usize>,
}

#[derive(Debug, Serialize)]
pub struct Inputs {
    pub manifest_sha256: String,
    pub pdf: Source,
    pub transcription_sha256: String,
    pub passages: Source,
    pub corrections: Source,
    pub hints: Option<Source>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Source {
    pub path: PathBuf,
    pub bytes: usize,
    pub sha256: String,
}

#[derive(Debug, Serialize)]
pub struct Counts {
    pub scans: usize,
    pub pages: usize,
    pub passages: usize,
    pub segments: usize,
    pub corrections: usize,
    pub hints: usize,
}

/// One row per physical PDF position, scoped by the enclosing work, edition and revision.
#[derive(Debug, Default, Serialize)]
pub struct Scan {
    pub scan: usize,
    pub page: Option<Source>,
    /// The original passages' claim, not a resolved or interpolated folio.
    pub printed: Option<u32>,
    /// A label witnessed in Markdown, not a new reading of the image.
    pub observed: Option<Label>,
    pub candidate: Option<u32>,
    pub reason: Option<String>,
    pub replacement: Option<Replacement>,
    pub passage_lines: Vec<usize>,
    pub correction_lines: Vec<usize>,
}

#[derive(Debug, Serialize)]
pub struct Passage {
    pub line: usize,
    pub id: String,
    pub path: Vec<String>,
    pub kind: String,
    pub segments: usize,
}

#[derive(Deserialize)]
pub(crate) struct PassageRow {
    pub(crate) id: String,
    path: Vec<String>,
    kind: String,
    pub(crate) segments: Vec<(usize, String)>,
    pdf: Vec<usize>,
    printed: Vec<Option<u32>>,
}

#[derive(Deserialize)]
struct Correction {
    page: usize,
    kind: String,
    note: Option<String>,
}

#[derive(Deserialize)]
struct Hint {
    id: String,
}

fn bundle_path(root: &Path, relative: &Path) -> Result<PathBuf> {
    ensure!(
        relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            && !relative.as_os_str().is_empty(),
        "invalid bundle path: {}",
        relative.display()
    );
    let path = root.join(relative).canonicalize()?;
    ensure!(
        path.starts_with(root),
        "path escapes bundle: {}",
        relative.display()
    );
    Ok(path)
}

fn read_source(root: &Path, path: &Path) -> Result<(Source, Vec<u8>)> {
    let bytes = fs::read(bundle_path(root, path)?)?;
    let source = Source {
        path: path.to_owned(),
        bytes: bytes.len(),
        sha256: format!("{:x}", Sha256::digest(&bytes)),
    };
    Ok((source, bytes))
}

impl Source {
    /// Reread inside the canonical bundle root, binding the bytes to this inventory.
    pub(crate) fn read_verified(&self, root: &Path) -> Result<Vec<u8>> {
        let (source, bytes) = read_source(root, &self.path)?;
        ensure!(
            source.sha256 == self.sha256 && source.bytes == self.bytes,
            "source changed since inventory: {}",
            self.path.display()
        );
        Ok(bytes)
    }
}

fn pdf_ledger(root: &Path, path: &Path) -> Result<(Source, Vec<Scan>)> {
    let (source, bytes) = read_source(root, path)?;
    // Walk the page tree without decoding the book's image and content streams.
    use pdf::object::{PagesNode, Resolve};
    let document = pdf::file::FileOptions::uncached().load(bytes)?;
    let resolver = document.resolver();
    let tree = &document.get_root().pages;
    let mut pending = tree.kids.clone();
    let mut objects = HashSet::new();
    let mut count = 0;
    while let Some(id) = pending.pop() {
        ensure!(objects.insert(id), "repeated PDF page object {id:?}");
        match &*resolver.get(id)? {
            PagesNode::Tree(branch) => pending.extend_from_slice(&branch.kids),
            PagesNode::Leaf(_) => count += 1,
        }
    }
    ensure!(
        count > 0 && tree.count == count,
        "PDF declares {} scans but contains {count}",
        tree.count
    );
    let ledger = (1..=count as usize)
        .map(|scan| Scan {
            scan,
            ..Scan::default()
        })
        .collect();
    Ok((source, ledger))
}

fn row(ledger: &mut [Scan], scan: usize) -> Result<&mut Scan> {
    let n = ledger.len();
    ledger
        .get_mut(scan.wrapping_sub(1))
        .with_context(|| format!("scan {scan} outside 1..={n}"))
}

pub(crate) fn json_lines<T: DeserializeOwned>(
    bytes: &[u8],
    mut visit: impl FnMut(usize, T) -> Result<()>,
) -> Result<usize> {
    let mut count = 0;
    for line in std::str::from_utf8(bytes)?.lines() {
        count += 1;
        serde_json::from_str(line)
            .map_err(anyhow::Error::from)
            .and_then(|value| visit(count, value))
            .with_context(|| format!("line {count}"))?;
    }
    Ok(count)
}

fn index_passages(bytes: &[u8], ledger: &mut [Scan]) -> Result<Vec<Passage>> {
    let mut passages = Vec::new();
    let mut previous = 0;
    json_lines(bytes, |line, p: PassageRow| {
        ensure!(
            !p.id.trim().is_empty() && !p.kind.trim().is_empty(),
            "missing passage identity or kind"
        );
        ensure!(
            !p.segments.is_empty() && p.pdf.len() == p.printed.len(),
            "empty passage or inconsistent label count for {}",
            p.id
        );
        let mut scans = p.pdf.iter();
        let mut last = None;
        for (scan, text) in &p.segments {
            ensure!(
                *scan >= previous && !text.is_empty(),
                "out-of-order or empty segment in {}",
                p.id
            );
            if last != Some(*scan) {
                ensure!(
                    scans.next() == Some(scan),
                    "segment and PDF scans disagree for {}",
                    p.id
                );
                last = Some(*scan);
            }
            previous = *scan;
        }
        ensure!(scans.next().is_none(), "extra PDF scan in {}", p.id);
        for (scan, label) in p.pdf.into_iter().zip(p.printed) {
            let entry = row(ledger, scan)?;
            ensure!(
                entry.passage_lines.is_empty() || entry.printed == label,
                "conflicting printed labels at scan {scan}"
            );
            entry.printed = label;
            entry.passage_lines.push(line);
        }
        passages.push(Passage {
            line,
            id: p.id,
            path: p.path,
            kind: p.kind,
            segments: p.segments.len(),
        });
        Ok(())
    })?;
    Ok(passages)
}

fn annotate(ledger: &mut [Scan], annotations: Vec<Annotation>) -> Result<()> {
    let mut seen = HashSet::new();
    for a in annotations {
        let scan = a.scan;
        ensure!(seen.insert(scan), "duplicate annotation for scan {scan}");
        let entry = row(ledger, scan)?;
        if let (Some(printed), Some(observed)) = (entry.printed, &a.observed) {
            ensure!(
                observed == &Label::Number(printed),
                "conflicting labels at scan {scan}"
            );
        }
        if a.candidate.is_some() {
            ensure!(
                entry.printed.is_none() && a.reason.as_ref().is_some_and(|s| !s.trim().is_empty()),
                "candidate at scan {scan} needs an unresolved folio and reason"
            );
        }
        entry.observed = a.observed;
        entry.candidate = a.candidate;
        entry.reason = a.reason;
        entry.replacement = a.replacement;
    }
    Ok(())
}

fn witnessed(text: &str, label: &Label) -> bool {
    let number;
    let token = match label {
        Label::Number(n) => {
            number = n.to_string();
            number.as_str()
        }
        Label::Text(s) => s.as_str(),
    };
    let text = text.trim();
    // Folios may stand alone directly below a title, or appear in the footer.
    let lines = text.lines().filter(|s| !s.trim().is_empty());
    lines
        .clone()
        .take(2)
        .chain(lines.rev().take(1))
        .any(|line| {
            line.split(|c: char| !c.is_alphanumeric())
                .any(|word| !word.is_empty() && word == token)
        })
}

fn index_pages(root: &Path, dir: &Path, ledger: &mut [Scan]) -> Result<()> {
    for item in fs::read_dir(bundle_path(root, dir)?)? {
        let path = dir.join(item?.file_name());
        if path.extension().is_none_or(|ext| ext != "md") {
            continue;
        }
        let scan = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_prefix('p'))
            .filter(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse().ok())
            .with_context(|| format!("invalid page filename: {}", path.display()))?;
        let entry = row(ledger, scan)?;
        ensure!(
            entry.page.is_none(),
            "multiple Markdown pages for scan {scan}"
        );
        let (source, bytes) =
            read_source(root, &path).with_context(|| path.display().to_string())?;
        let text = std::str::from_utf8(&bytes).with_context(|| path.display().to_string())?;
        if let Some(label) = &entry.observed {
            ensure!(
                witnessed(text, label),
                "unverified observed label at scan {scan}"
            );
        } else if let Some(printed) = entry.printed {
            entry.observed = Some(Label::Number(printed)).filter(|label| witnessed(text, label));
        }
        entry.page = Some(source);
    }
    for entry in ledger {
        ensure!(
            entry.page.is_some() || (entry.passage_lines.is_empty() && entry.observed.is_none()),
            "missing referenced Markdown at scan {}",
            entry.scan
        );
    }
    Ok(())
}

fn index_corrections(bytes: &[u8], ledger: &mut [Scan]) -> Result<usize> {
    let count = json_lines(bytes, |line, c: Correction| {
        let entry = row(ledger, c.page)?;
        ensure!(!c.kind.trim().is_empty(), "missing correction kind");
        entry.correction_lines.push(line);
        if let Some(r) = &entry.replacement
            && line == r.correction_line
        {
            let note = c.note.context("missing replacement provenance")?;
            ensure!(
                !r.edition.trim().is_empty()
                    && note
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|s| s == r.edition),
                "replacement edition does not match correction"
            );
            entry.reason = Some(note);
        }
        Ok(())
    })?;
    for entry in ledger.iter() {
        if let Some(r) = &entry.replacement {
            ensure!(
                entry.correction_lines.contains(&r.correction_line),
                "wrong replacement correction at scan {}",
                entry.scan
            );
            let active = ledger
                .get(r.active_scan.wrapping_sub(1))
                .context("active scan outside PDF")?;
            ensure!(
                entry.page.is_some()
                    && entry.passage_lines.is_empty()
                    && active.replacement.is_none()
                    && !active.passage_lines.is_empty()
                    && entry.observed.is_some()
                    && entry.observed == active.observed,
                "invalid replacement or active reading at scan {}",
                entry.scan
            );
        }
    }
    Ok(count)
}

fn index_hints(
    root: &Path,
    path: Option<&Path>,
    passages: &[Passage],
) -> Result<(Option<Source>, BTreeMap<String, usize>)> {
    let mut ids = HashSet::with_capacity(passages.len());
    for p in passages {
        ensure!(ids.insert(p.id.as_str()), "duplicate passage ID {}", p.id);
    }
    let mut lines = BTreeMap::new();
    let Some(path) = path else {
        return Ok((None, lines));
    };
    let (source, bytes) = match read_source(root, path) {
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            return Ok((None, lines));
        }
        result => result.with_context(|| path.display().to_string())?,
    };
    json_lines(&bytes, |line, hint: Hint| {
        ensure!(
            ids.contains(hint.id.as_str()),
            "unknown passage ID {}",
            hint.id
        );
        ensure!(lines.insert(hint.id, line).is_none(), "duplicate hint ID");
        Ok(())
    })
    .with_context(|| path.display().to_string())?;
    Ok((Some(source), lines))
}

pub fn import(root: &Path, manifest: &Path) -> Result<Inventory> {
    let root = root
        .canonicalize()
        .with_context(|| root.display().to_string())?;
    let bytes = fs::read(manifest).with_context(|| manifest.display().to_string())?;
    let m: Manifest =
        serde_json::from_slice(&bytes).with_context(|| manifest.display().to_string())?;
    ensure!(
        m.schema == 1 && !m.work.trim().is_empty() && !m.edition.trim().is_empty(),
        "expected schema 1 with work and edition"
    );
    let (pdf, mut ledger) =
        pdf_ledger(&root, &m.pdf).with_context(|| m.pdf.display().to_string())?;
    let (passage_source, passage_bytes) =
        read_source(&root, &m.passages).with_context(|| m.passages.display().to_string())?;
    let passages = index_passages(&passage_bytes, &mut ledger)
        .with_context(|| m.passages.display().to_string())?;
    annotate(&mut ledger, m.annotations)?;
    index_pages(&root, &m.pages, &mut ledger).with_context(|| m.pages.display().to_string())?;
    let (corrections, correction_bytes) =
        read_source(&root, &m.corrections).with_context(|| m.corrections.display().to_string())?;
    let correction_count = index_corrections(&correction_bytes, &mut ledger)
        .with_context(|| m.corrections.display().to_string())?;
    let (hints, hint_lines) = index_hints(&root, m.hints.as_deref(), &passages)?;

    // Hash ordered, framed source records, not directory iteration order, local
    // absolute paths, editorial notes, or optional discovery data.
    let mut hash = Sha256::new();
    for entry in &ledger {
        serde_json::to_writer(&mut hash, &(entry.scan, &entry.page))?;
    }
    let transcription_sha256 = format!("{:x}", hash.finalize());
    let mut hash = Sha256::new();
    serde_json::to_writer(
        &mut hash,
        &(
            m.schema,
            &m.work,
            &m.edition,
            &pdf,
            &transcription_sha256,
            &passage_source,
            &corrections,
        ),
    )?;
    let revision = format!("{:x}", hash.finalize());
    let counts = Counts {
        scans: ledger.len(),
        pages: ledger.iter().filter(|s| s.page.is_some()).count(),
        passages: passages.len(),
        segments: passages.iter().map(|p| p.segments).sum(),
        corrections: correction_count,
        hints: hint_lines.len(),
    };
    let inputs = Inputs {
        manifest_sha256: format!("{:x}", Sha256::digest(bytes)),
        pdf,
        transcription_sha256,
        passages: passage_source,
        corrections,
        hints,
    };
    Ok(Inventory {
        schema: m.schema,
        work: m.work,
        edition: m.edition,
        revision,
        inputs,
        counts,
        ledger,
        passages,
        hint_lines,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use lopdf::{Document, Object, dictionary};
    use tempfile::{TempDir, tempdir};

    const MANIFEST: &str = r#"{
        "schema":1, "work":"sample", "edition":"revised",
        "pdf":"source.pdf", "pages":"pages", "passages":"passages.jsonl",
        "corrections":"changes.jsonl", "hints":"hints.jsonl",
        "annotations":[
            {"scan":1,"observed":7,"replacement":{"edition":"1880","correction_line":1,"active_scan":3}},
            {"scan":4,"observed":3,"candidate":8,"reason":"Uncertain header"}
        ]
    }"#;
    const FIRST: &str = r#"{"id":"z","path":["Introduction","Été"],"kind":"text","segments":[[3,"Été"],[3,"au"]],"pdf":[3],"printed":[7]}"#;
    const SECOND: &str = r#"{"id":"b","path":["Introduction"],"kind":"text","segments":[[3,"sud"],[4,"fin"]],"pdf":[3,4],"printed":[7,null]}"#;

    pub(crate) fn bundle() -> Result<TempDir> {
        let dir = tempdir()?;
        let root = dir.path();
        let mut doc = Document::with_version("1.4");
        let pages = doc.new_object_id();
        let kids: Vec<Object> = (0..4)
            .map(|_| {
                doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages })
                    .into()
            })
            .collect();
        doc.set_object(
            pages,
            dictionary! { "Type" => "Pages", "Count" => 4, "Kids" => kids },
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        doc.save(root.join("source.pdf"))?;
        fs::write(root.join("manifest.json"), MANIFEST)?;
        fs::create_dir(root.join("pages"))?;
        fs::write(root.join("pages/p0004.md"), "3\nfin")?;
        fs::write(root.join("pages/p1.md"), "7\nEarlier text")?;
        fs::write(root.join("pages/p3.md"), "7\r\nÉté au sud")?;
        fs::write(root.join("passages.jsonl"), format!("{FIRST}\n{SECOND}\n"))?;
        fs::write(
            root.join("changes.jsonl"),
            r#"{"page":1,"kind":"copy","note":"Damaged film, supplied from 1880"}"#,
        )?;
        Ok(dir)
    }

    fn inventory(root: &Path) -> Result<Inventory> {
        import(root, &root.join("manifest.json"))
    }

    #[test]
    #[ignore = "requires the original local 1892 source bundle"]
    fn original_1892() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let book = import(root, &root.join("editions/1892/manifest.json"))?;
        assert_eq!(
            (
                book.counts.scans,
                book.counts.pages,
                book.counts.passages,
                book.counts.segments
            ),
            (1465, 1380, 2481, 7489)
        );
        assert_eq!((book.counts.corrections, book.counts.hints), (291, 2393));
        let copy = &book.ledger[188];
        let replacement = copy.replacement.as_ref().unwrap();
        assert_eq!(replacement.edition, "1884");
        assert_eq!(replacement.active_scan, 194);
        assert!(copy.reason.as_ref().unwrap().contains("washed out"));
        let active = &book.ledger[193];
        assert_eq!(active.printed, Some(179));
        assert_eq!(
            book.passages[active.passage_lines[0] - 1].id,
            "home-physician:0297"
        );
        let uncertain = &book.ledger[592];
        assert_eq!(uncertain.observed, Some(Label::Number(510)));
        assert_eq!(uncertain.candidate, Some(516));
        assert_eq!(uncertain.printed, None);
        for scan in &book.ledger {
            assert!(!matches!(scan.printed, Some(1305 | 1306)));
            assert!(!matches!(scan.observed, Some(Label::Number(1305 | 1306))));
            assert!(!matches!(scan.candidate, Some(1305 | 1306)));
        }
        Ok(())
    }

    #[test]
    fn inventories_physical_gaps_and_preserves_provenance() -> Result<()> {
        let dir = bundle()?;
        let root = dir.path();
        let book = inventory(root)?;
        assert_eq!(
            (
                book.counts.scans,
                book.counts.pages,
                book.counts.passages,
                book.counts.segments
            ),
            (4, 3, 2, 4)
        );
        let [copy, gap, active, uncertain] = book.ledger.as_slice() else {
            panic!("expected four physical scans")
        };
        assert_eq!(copy.replacement.as_ref().unwrap().active_scan, active.scan);
        assert_eq!(
            copy.reason.as_deref(),
            Some("Damaged film, supplied from 1880")
        );
        assert!(gap.page.is_none() && gap.printed.is_none());
        assert_eq!(active.passage_lines, [1, 2]);
        assert_eq!(active.page.as_ref().unwrap().path, Path::new("pages/p3.md"));
        assert_eq!(book.passages[0].path, ["Introduction", "Été"]);
        assert_eq!(uncertain.printed, None);
        assert_eq!(uncertain.observed, Some(Label::Number(3)));
        assert_eq!(uncertain.candidate, Some(8));
        assert_eq!(
            fs::read(root.join("pages/p3.md"))?,
            "7\r\nÉté au sud".as_bytes()
        );
        fs::write(root.join("pages/p3.md"), "7\nÉté au sud")?;
        let edited = inventory(root)?;
        assert_ne!(
            book.inputs.transcription_sha256,
            edited.inputs.transcription_sha256
        );
        assert_ne!(book.revision, edited.revision);
        Ok(())
    }

    #[test]
    fn hints_join_by_id_without_affecting_source_identity() -> Result<()> {
        let dir = bundle()?;
        let root = dir.path();
        let absent = inventory(root)?;
        let hints = root.join("hints.jsonl");
        fs::write(&hints, "{\"id\":\"b\"}\n{\"id\":\"z\"}")?;
        let first = inventory(root)?;
        fs::write(&hints, "{\"id\":\"z\"}\n{\"id\":\"b\"}")?;
        let second = inventory(root)?;
        assert_eq!(first.hint_lines["z"], 2);
        assert_eq!(second.hint_lines["z"], 1);
        assert_eq!(first.revision, second.revision);
        assert_eq!(first.revision, absent.revision);
        assert_eq!(
            serde_json::to_value(first.ledger)?,
            serde_json::to_value(absent.ledger)?
        );
        assert_ne!(
            first.inputs.hints.unwrap().sha256,
            second.inputs.hints.unwrap().sha256
        );
        for invalid in ["{\"id\":\"b\"}\n{\"id\":\"b\"}", "{\"id\":\"other\"}"] {
            fs::write(&hints, invalid)?;
            assert!(inventory(root).is_err());
        }
        Ok(())
    }

    #[test]
    fn rejects_conflicting_or_stale_source_references() -> Result<()> {
        let dir = bundle()?;
        let root = dir.path();
        let passages = root.join("passages.jsonl");
        for invalid in [
            SECOND.replace("[7,null]", "[null,null]"),
            SECOND.replace("[3,4]", "[4,3]"),
            SECOND.replace("\"b\"", "\"z\""),
            SECOND.replace("[4,", "[5,").replace("[3,4]", "[3,5]"),
        ] {
            fs::write(&passages, format!("{FIRST}\n{invalid}"))?;
            assert!(inventory(root).is_err(), "{invalid}");
        }
        fs::write(&passages, format!("{FIRST}\n{SECOND}"))?;
        for invalid in [
            MANIFEST.replace("\"active_scan\":3", "\"active_scan\":4"),
            MANIFEST.replace("\"correction_line\":1", "\"correction_line\":2"),
            MANIFEST.replace("\"scan\":4", "\"scan\":1"),
            MANIFEST.replace("\"observed\":3", "\"observed\":8"),
            MANIFEST.replace("\"1880\"", "\"1881\""),
        ] {
            fs::write(root.join("manifest.json"), &invalid)?;
            assert!(inventory(root).is_err(), "{invalid}");
        }
        fs::write(root.join("manifest.json"), MANIFEST)?;
        fs::write(root.join("pages/p003.md"), "7")?;
        assert!(inventory(root).is_err());
        Ok(())
    }
}

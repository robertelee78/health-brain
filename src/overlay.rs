use crate::{
    anchors::{Anchors, Slice},
    inventory::Inventory,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    schema: u32,
    work: String,
    edition: String,
    revision: String,
    layer: String,
    transcription_sha256: String,
    reviewer: String,
    blocks: Vec<Block>,
}

/// Replace the structure, not the text, of an inclusive range of passages.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Block {
    first: String,
    last: String,
    reason: String,
    steps: Vec<Step>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Step {
    passage: String,
    segment: usize,
    scan: usize,
    start: usize,
    expected: String,
    subject: String,
    role: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unresolved: Vec<String>,
}

#[derive(Serialize)]
pub struct Structure {
    pub revision: String,
    pub units: Vec<Unit>,
    pub passages: BTreeMap<String, Vec<String>>,
    pub successors: BTreeMap<String, Vec<String>>,
    pub overlay: Overlay,
}

#[derive(Serialize, Deserialize)]
pub struct Unit {
    pub id: String,
    pub path: Vec<String>,
    pub role: String,
    pub unresolved: Vec<String>,
    pub scoped: bool,
    pub pieces: Vec<Piece>,
}

#[derive(Serialize, Deserialize)]
pub struct Piece {
    pub passage: String,
    pub segment: usize,
    pub span: Slice,
}

impl Unit {
    fn new(path: Vec<String>, role: String, unresolved: Vec<String>) -> Self {
        let scoped = unresolved.is_empty() && role != "plate label";
        Self {
            id: String::new(),
            path,
            role,
            unresolved,
            scoped,
            pieces: Vec::new(),
        }
    }

    fn identify(&mut self, book: &Inventory) -> Result<()> {
        let mut hash = Sha256::new();
        serde_json::to_writer(&mut hash, &(&book.work, &book.edition, &self.pieces))?;
        self.id = format!("{}:{}:u:{:x}", book.work, book.edition, hash.finalize());
        Ok(())
    }
}

pub fn read(path: &Path) -> Result<Overlay> {
    serde_json::from_slice(&fs::read(path)?).with_context(|| format!("reading {}", path.display()))
}

/// Each step starts where the preceding unit ends. Resolve anchors against the
/// original layer before exposing any structure. A later block never edits the
/// result of an earlier one.
pub fn apply(
    root: &Path,
    book: &Inventory,
    anchors: &Anchors,
    overlay: Overlay,
) -> Result<Structure> {
    ensure!(
        overlay.schema == 1
            && overlay.layer == "edited-markdown"
            && overlay.work == book.work
            && overlay.edition == book.edition
            && overlay.revision == book.revision
            && anchors.revision == book.revision
            && overlay.transcription_sha256 == book.inputs.transcription_sha256
            && anchors.transcription_sha256 == overlay.transcription_sha256
            && !overlay.reviewer.trim().is_empty(),
        "stale or wrong-layer overlay"
    );
    let root = root.canonicalize()?;
    let mut units = Vec::with_capacity(book.passages.len());
    let mut passages = BTreeMap::new();
    let mut successors = BTreeMap::new();
    let mut blocks = overlay.blocks.iter().peekable();
    let mut active = None;
    let mut steps = [].iter().peekable();
    let mut segments = anchors.segments.iter();
    let mut cached = (0, String::new());
    for p in &book.passages {
        let begins = blocks.peek().is_some_and(|b| b.first == p.id);
        if begins {
            ensure!(active.is_none(), "overlapping block at {}", p.id);
            let block = blocks.next().unwrap();
            ensure!(
                !block.reason.trim().is_empty() && !block.steps.is_empty(),
                "empty editorial block"
            );
            active = Some(&block.last);
            steps = block.steps.iter().peekable();
        }
        let mut original = active.map(|_| Unit::new(Vec::new(), String::new(), Vec::new()));
        let mut first = units.len();
        if active.is_none() {
            units.push(Unit::new(p.path.clone(), p.kind.clone(), Vec::new()));
        }
        for ordinal in 1..=p.segments {
            let seg = segments.next().context("missing segment")?;
            ensure!(
                seg.passage_id == p.id && seg.ordinal == ordinal,
                "out of order source segment"
            );
            let span = seg.span;
            let piece = |start, end| Piece {
                passage: p.id.clone(),
                segment: ordinal,
                span: Slice {
                    scan: span.scan,
                    start,
                    end,
                },
            };
            if let Some(original) = &mut original {
                original.pieces.push(piece(span.start, span.end));
            }
            let mut pos = span.start;
            if begins && ordinal == 1 {
                ensure!(
                    steps
                        .peek()
                        .is_some_and(|s| s.passage == p.id && s.segment == 1 && s.start == pos),
                    "block must start at first source scalar of {}",
                    p.id
                );
            }
            while let Some(s) = steps.next_if(|s| s.passage == p.id && s.segment == ordinal) {
                ensure!(
                    s.scan == span.scan
                        && (pos..span.end).contains(&s.start)
                        && !s.expected.trim().is_empty()
                        && !s.subject.trim().is_empty()
                        && !s.role.trim().is_empty()
                        && s.unresolved.iter().all(|r| !r.trim().is_empty()),
                    "invalid boundary in {}",
                    p.id
                );
                if cached.0 != s.scan {
                    let page = book.ledger[s.scan - 1]
                        .page
                        .as_ref()
                        .context("missing anchor page")?;
                    cached = (s.scan, String::from_utf8(page.read_verified(&root)?)?);
                }
                ensure!(
                    s.expected.chars().count() <= span.end - s.start
                        && cached
                            .1
                            .chars()
                            .skip(s.start)
                            .take(s.expected.chars().count())
                            .eq(s.expected.chars()),
                    "changed anchor in {} segment {ordinal}",
                    p.id
                );
                if s.start > pos {
                    first = first.min(units.len() - 1);
                    units.last_mut().unwrap().pieces.push(piece(pos, s.start));
                    pos = s.start;
                } else if units.last().is_some_and(|u| u.pieces.is_empty()) {
                    anyhow::bail!("contradictory edits at scan {} scalar {}", s.scan, pos);
                }
                let mut path: Vec<_> = p.path.first().cloned().into_iter().collect();
                path.push(s.subject.clone());
                units.push(Unit::new(path, s.role.clone(), s.unresolved.clone()));
            }
            first = first.min(units.len() - 1);
            units.last_mut().unwrap().pieces.push(piece(pos, span.end));
        }
        if active == Some(&p.id) {
            ensure!(
                steps.peek().is_none(),
                "unmatched or out-of-order boundary before end of {}",
                p.id
            );
            active = None;
        }
        if let Some(old) = &mut original {
            old.identify(book)?;
        }
        passages.insert(p.id.clone(), (first, units.len(), original.map(|u| u.id)));
    }
    ensure!(
        segments.next().is_none() && blocks.peek().is_none() && active.is_none(),
        "unknown or overlapping source range"
    );
    for unit in &mut units {
        unit.identify(book)?;
    }
    let passages = passages
        .into_iter()
        .map(|(key, (first, end, old))| {
            let ids: Vec<_> = units[first..end].iter().map(|u| u.id.clone()).collect();
            if let Some(old) = old
                && (ids.len() != 1 || ids[0] != old)
            {
                successors.insert(old, ids.clone());
            }
            (key, ids)
        })
        .collect();
    Ok(Structure {
        revision: book.revision.clone(),
        units,
        passages,
        successors,
        overlay,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{anchors, inventory};

    #[test]
    #[ignore = "requires the original 1892 edition"]
    fn edition_revisions() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let book = inventory::import(root, &root.join("editions/1892/manifest.json"))?;
        let a = anchors::build(root, &book)?;
        let load = || read(&root.join("editions/1892/overlay.json"));
        let build = |edits| apply(root, &book, &a, edits);
        let revised = build(load()?)?;
        let mut empty = load()?;
        empty.blocks.clear();
        let original = build(empty)?;
        let units = |n: usize| {
            revised.passages[&book.passages[n].id]
                .iter()
                .map(|id| revised.units.iter().find(|u| &u.id == id).unwrap())
                .collect::<Vec<_>>()
        };
        assert!(!units(196)[0].scoped);
        assert_eq!(units(218)[0].id, units(219)[0].id);
        assert_eq!(units(219)[1].pieces[0].segment, 2);
        assert_eq!(
            units(219)[1].path.last().unwrap(),
            "Acute Bronchitis in Young Children"
        );
        assert_eq!(units(394)[0].path.last().unwrap(), "Lead colic");
        assert_eq!(units(394)[1].path.last().unwrap(), "Uterine colic");
        assert_eq!(units(395)[0].path.last().unwrap(), "Infant colic");
        assert_eq!(units(1280)[1].pieces[0].segment, 2);
        assert_eq!(units(1284)[0].path.last().unwrap(), "Lacerated wounds");
        assert_eq!(units(1285)[0].path.last().unwrap(), "Contused wounds");
        assert_eq!(units(1936)[0].role, "comparison");
        assert_eq!(units(1938)[0].path.last().unwrap(), "False croup");
        assert_eq!(units(1941)[0].path.last().unwrap(), "True croup");
        let causes = units(1943);
        assert_eq!(causes[0].path.last().unwrap(), "False croup");
        assert_eq!(causes[1].path.last().unwrap(), "True croup");
        assert_eq!(causes[0].pieces[0].span.end, causes[1].pieces[0].span.start);
        for n in [218, 219, 394, 1280, 1943] {
            assert_eq!(
                revised.successors[&original.units[n].id],
                revised.passages[&book.passages[n].id]
            );
        }
        assert_eq!(revised.passages, build(load()?)?.passages);
        let mut uncertain = load()?;
        uncertain.blocks[1].steps[1].unresolved = vec!["two possible readings".into()];
        let held = build(uncertain)?;
        assert!(
            !held
                .units
                .iter()
                .find(|u| u.id == units(219)[1].id)
                .unwrap()
                .scoped
        );
        let mut bad = load()?;
        bad.layer = "raw".into();
        assert!(build(bad).is_err());
        let mut bad = load()?;
        bad.transcription_sha256.clear();
        assert!(build(bad).is_err());
        let mut bad = load()?;
        bad.blocks[1].steps[1].expected.push('!');
        assert!(build(bad).is_err());
        let mut bad = load()?;
        bad.blocks[1].last = bad.blocks[2].last.clone();
        assert!(build(bad).is_err());
        let mut bad = load()?;
        let conflict = load()?.blocks.remove(1).steps.remove(1);
        bad.blocks[1].steps.insert(2, conflict);
        assert!(build(bad).is_err());
        Ok(())
    }
}

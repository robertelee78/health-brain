use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use unicode_casefold::UnicodeCaseFold;

use crate::inventory::{Inventory, PassageRow, json_lines};

/// One-based PDF scan; zero-based, half-open Unicode scalar offsets in its Markdown.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slice {
    pub scan: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Serialize)]
pub struct Segment {
    pub passage_id: String,
    pub ordinal: usize,
    pub span: Slice,
}

#[derive(Debug, Serialize)]
pub struct Residual {
    pub span: Slice,
    pub kind: Kind,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Whitespace,
    Heading,
    RunningHead,
    Folio,
    RepeatedPlateTitleBeforeCaption,
    FigureDescription,
    Table,
    Replacement,
    Unclassified,
}

/// Both variants serialize as an ordered array. Ordinary words need no heap allocation.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Hit {
    Single([Slice; 1]),
    Joined(Vec<Slice>),
}

#[derive(Debug, Serialize)]
pub struct Anchors {
    pub work: String,
    pub edition: String,
    pub revision: String,
    pub transcription_sha256: String,
    pub multi_page_passages: usize,
    pub segments: Vec<Segment>,
    pub residuals: Vec<Residual>,
    pub tokens: BTreeMap<String, Vec<Hit>>,
}

impl Anchors {
    pub fn lookup(&self, word: &str) -> &[Hit] {
        let mut key = String::new();
        fold(&mut key, word);
        self.tokens.get(&key).map_or(&[], Vec::as_slice)
    }
}

struct Expected<'a> {
    passage_id: &'a str,
    ordinal: usize,
    scan: usize,
    text: String,
}

/// For fixed nonempty strings, the forward greedy placement is a lower bound
/// on every ordered solution, and the backward placement an upper bound.
/// Agreement proves uniqueness, even for overlapping occurrences of a string.
fn locate(page: &str, rows: &[Expected<'_>]) -> Result<Vec<usize>> {
    let mut starts = Vec::with_capacity(rows.len());
    let mut cursor = 0;
    for row in rows {
        let start = cursor
            + page[cursor..].find(&row.text).with_context(|| {
                format!(
                    "missing or out-of-order {} segment {}",
                    row.passage_id, row.ordinal
                )
            })?;
        starts.push(start);
        cursor = start + row.text.len();
    }
    cursor = page.len();
    for (i, row) in rows.iter().enumerate().rev() {
        let latest = page[..cursor]
            .rfind(&row.text)
            .context("inconsistent segment order")?;
        if starts[i] != latest {
            // A plate may repeat its title above a caption. Only the title
            // contiguous with the anchored subtitle and figure belongs to it.
            ensure!(
                i == 0 && plate_caption(page, rows, &starts, latest),
                "ambiguous {} segment {} at byte offsets {} and {latest}",
                row.passage_id,
                row.ordinal,
                starts[i]
            );
            starts[i] = latest;
        }
        cursor = latest;
    }
    Ok(starts)
}

fn plate_caption(page: &str, rows: &[Expected<'_>], starts: &[usize], latest: usize) -> bool {
    let [title, subtitle, figure, ..] = rows else {
        return false;
    };
    let gap = |start: usize, end: usize| {
        page.get(start..end)
            .is_some_and(|s| s.contains('\n') && s.trim().is_empty())
    };
    title.passage_id == subtitle.passage_id
        && title.passage_id == figure.passage_id
        && page[..starts[0]].trim().is_empty()
        && subtitle.text.starts_with('(')
        && subtitle.text.ends_with(')')
        && figure.text.starts_with("[Figure:")
        && gap(starts[0] + title.text.len(), latest)
        && gap(latest + title.text.len(), starts[1])
        && gap(starts[1] + subtitle.text.len(), starts[2])
}

struct Page<'a> {
    scan: usize,
    text: &'a str,
    // Include the exclusive sentinel so that slices ending at EOF work too.
    bytes: Vec<usize>,
}

impl<'a> Page<'a> {
    fn new(scan: usize, text: &'a str) -> Self {
        let bytes = text
            .char_indices()
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect();
        Self { scan, text, bytes }
    }

    fn extract(&self, span: Slice) -> Result<&'a str> {
        ensure!(
            span.scan == self.scan && span.start < span.end && span.end < self.bytes.len(),
            "invalid source span {span:?}"
        );
        Ok(&self.text[self.bytes[span.start]..self.bytes[span.end]])
    }

    fn anchor(&self, rows: &[Expected<'_>], replacement: bool, out: &mut Anchors) -> Result<()> {
        let starts = locate(self.text, rows)?;
        let mut cursor = 0;
        for (row, byte) in rows.iter().zip(starts) {
            let start = self
                .bytes
                .binary_search(&byte)
                .map_err(|_| anyhow::anyhow!("invalid scalar boundary"))?;
            self.residuals(cursor, start, replacement, Some(&row.text), out)?;
            let span = Slice {
                scan: self.scan,
                start,
                end: start + row.text.chars().count(),
            };
            ensure!(
                self.extract(span)? == row.text,
                "shifted {} segment {}",
                row.passage_id,
                row.ordinal
            );
            out.segments.push(Segment {
                passage_id: row.passage_id.to_owned(),
                ordinal: row.ordinal,
                span,
            });
            cursor = span.end;
        }
        self.residuals(cursor, self.bytes.len() - 1, replacement, None, out)
    }

    fn residuals(
        &self,
        mut start: usize,
        end: usize,
        replacement: bool,
        next: Option<&str>,
        out: &mut Anchors,
    ) -> Result<()> {
        if start == end {
            return Ok(());
        }
        let scan = self.scan;
        let gap = self.extract(Slice { scan, start, end })?;
        for line in gap.split_inclusive('\n') {
            let text = line.trim();
            let leading = line.len() - line.trim_start().len();
            let trailing = &line[leading + text.len()..];
            for part in [&line[..leading], text, trailing] {
                if part.is_empty() {
                    continue;
                }
                let span = Slice {
                    scan,
                    start,
                    end: start + part.chars().count(),
                };
                let kind = if part != text {
                    Kind::Whitespace
                } else if replacement {
                    Kind::Replacement
                } else if Some(part) == next && gap.trim() == part {
                    Kind::RepeatedPlateTitleBeforeCaption
                } else {
                    classify(part, self.text[..self.bytes[start]].trim().is_empty())
                };
                out.residuals.push(Residual { span, kind });
                start = span.end;
            }
        }
        ensure!(start == end, "unaccounted source at scan {scan}");
        Ok(())
    }
}

fn classify(line: &str, first: bool) -> Kind {
    if line.starts_with('#')
        && line
            .trim_start_matches('#')
            .starts_with(char::is_whitespace)
    {
        Kind::Heading
    } else if line.starts_with("[Figure:") {
        Kind::FigureDescription
    } else if line.starts_with('|') {
        Kind::Table
    } else if line.trim_matches(['(', ')', '.']).parse::<usize>().is_ok() {
        Kind::Folio
    } else if first && (line.starts_with(char::is_numeric) || line.ends_with(char::is_numeric)) {
        Kind::RunningHead
    } else {
        Kind::Unclassified
    }
}

// Historical ligatures are expanded only in the lookup key. Even a fold
// producing several scalars still highlights the one original scalar.
pub(crate) fn fold(key: &mut String, text: &str) {
    for c in text.case_fold() {
        match c {
            'æ' => key.push_str("ae"),
            'œ' => key.push_str("oe"),
            _ => key.push(c),
        }
    }
}

#[derive(Default)]
struct Words {
    key: String,
    hit: Option<Hit>,
}

impl Words {
    fn emit(&mut self, tokens: &mut BTreeMap<String, Vec<Hit>>) {
        if let Some(hit) = self.hit.take() {
            if let Some(hits) = tokens.get_mut(&self.key) {
                hits.push(hit);
            } else {
                tokens.insert(self.key.clone(), vec![hit]);
            }
            self.key.clear();
        }
    }

    fn index(
        &mut self,
        text: &str,
        span: Slice,
        continues: bool,
        tokens: &mut BTreeMap<String, Vec<Hit>>,
    ) {
        let mut offset = span.start;
        let mut rest = text;
        while !rest.is_empty() {
            let word_end = rest
                .find(|c: char| !c.is_alphanumeric())
                .unwrap_or(rest.len());
            let (word, tail) = rest.split_at(word_end);
            if !word.is_empty() {
                let end = offset + word.chars().count();
                let piece = Slice {
                    scan: span.scan,
                    start: offset,
                    end,
                };
                fold(&mut self.key, word);
                match &mut self.hit {
                    None => self.hit = Some(Hit::Single([piece])),
                    Some(Hit::Single([first])) => self.hit = Some(Hit::Joined(vec![*first, piece])),
                    Some(Hit::Joined(pieces)) => pieces.push(piece),
                }
                offset = end;
            }
            let sep_end = tail.find(char::is_alphanumeric).unwrap_or(tail.len());
            let (sep, next) = tail.split_at(sep_end);
            let joins = sep.strip_prefix(['-', '‐', '\u{ad}']).is_some_and(|after| {
                word.ends_with(char::is_alphabetic)
                    && after.trim().is_empty()
                    && ((next.is_empty() && continues)
                        || (next.starts_with(char::is_alphabetic)
                            && (after.contains('\n') || sep == "\u{ad}")))
            });
            if !joins {
                self.emit(tokens);
            }
            offset += sep.chars().count();
            rest = next;
        }
    }
}

pub fn build(root: &Path, inventory: &Inventory) -> Result<Anchors> {
    let root = root.canonicalize()?;
    let mut out = Anchors {
        work: inventory.work.clone(),
        edition: inventory.edition.clone(),
        revision: inventory.revision.clone(),
        transcription_sha256: inventory.inputs.transcription_sha256.clone(),
        multi_page_passages: 0,
        segments: Vec::with_capacity(inventory.counts.segments),
        residuals: Vec::new(),
        tokens: BTreeMap::new(),
    };
    let mut rows = Vec::with_capacity(inventory.counts.segments);
    let count = json_lines(
        &inventory.inputs.passages.read_verified(&root)?,
        |line, p: PassageRow| {
            let passage = inventory
                .passages
                .get(line - 1)
                .context("unrecorded passage")?;
            ensure!(
                passage.line == line && passage.id == p.id && passage.segments == p.segments.len(),
                "passage differs from inventory"
            );
            if p.segments.first().map(|s| s.0) != p.segments.last().map(|s| s.0) {
                out.multi_page_passages += 1;
            }
            for (i, (scan, text)) in p.segments.into_iter().enumerate() {
                rows.push(Expected {
                    passage_id: &passage.id,
                    ordinal: i + 1,
                    scan,
                    text,
                });
            }
            Ok(())
        },
    )?;
    ensure!(
        count == inventory.counts.passages && rows.len() == inventory.counts.segments,
        "incomplete passage inventory"
    );
    let mut remaining = rows.as_slice();
    for scan in &inventory.ledger {
        let Some(source) = &scan.page else { continue };
        let bytes = source.read_verified(&root)?;
        let page = Page::new(scan.scan, std::str::from_utf8(&bytes)?);
        let n = remaining.iter().take_while(|r| r.scan == scan.scan).count();
        let (here, rest) = remaining.split_at(n);
        page.anchor(here, scan.replacement.is_some(), &mut out)
            .with_context(|| source.path.display().to_string())?;
        remaining = rest;
    }
    ensure!(
        remaining.is_empty() && out.segments.len() == rows.len(),
        "unaccounted source segments"
    );
    let mut words = Words::default();
    for (i, (row, segment)) in rows.iter().zip(&out.segments).enumerate() {
        let continues = rows.get(i + 1).is_some_and(|next| {
            next.passage_id == row.passage_id
                && row.scan < next.scan
                && next.text.starts_with(char::is_alphabetic)
        });
        words.index(&row.text, segment.span, continues, &mut out.tokens);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory;
    use std::fs;

    fn expected<'a>(words: &[&str]) -> Vec<Expected<'a>> {
        words
            .iter()
            .enumerate()
            .map(|(i, text)| Expected {
                passage_id: "source",
                ordinal: i + 1,
                scan: 1,
                text: text.to_string(),
            })
            .collect()
    }

    #[test]
    fn only_unique_ordered_assignments_are_accepted() -> Result<()> {
        assert_eq!(
            locate("one two one", &expected(&["one", "two", "one"]))?,
            [0, 4, 8]
        );
        assert_eq!(locate("aa", &expected(&["a", "a"]))?, [0, 1]);
        for (page, words) in [
            ("one one two", vec!["one", "two"]),
            ("aaa", vec!["aa"]),
            ("a a a", vec!["a", "a"]),
            ("a", vec!["a", "a"]),
            ("ab", vec!["b", "a"]),
            ("a\r\nb", vec!["a\nb"]),
            ("É", vec!["E\u{301}"]),
        ] {
            assert!(locate(page, &expected(&words)).is_err(), "{page:?}");
        }
        Ok(())
    }

    #[test]
    fn plate_requires_an_uninterrupted_anchored_caption() -> Result<()> {
        let mut rows = expected(&["ABC", "(DEF)", "[Figure: image]"]);
        let page = "ABC\n\nABC\n\n(DEF)\n\n[Figure: image]";
        assert_eq!(locate(page, &rows)?, [5, 10, 17]);
        for altered in [
            page.replace("(DEF)", "extra\n(DEF)"),
            page.replace("[Figure:", "extra\n[Figure:"),
            page.replacen("ABC", "ABC\nABC", 1),
        ] {
            assert!(locate(&altered, &rows).is_err());
        }
        rows[2].passage_id = "other";
        assert!(locate(page, &rows).is_err());
        Ok(())
    }

    #[test]
    fn exact_scalar_partition_and_changed_inputs() -> Result<()> {
        let dir = inventory::tests::bundle()?;
        let root = dir.path();
        let path = root.join("pages/p3.md");
        let original = "7\r\n## 𐐀é\r\nÉté au sud";
        fs::write(&path, original)?;
        let manifest = root.join("manifest.json");
        let book = inventory::import(root, &manifest)?;
        let anchors = build(root, &book)?;
        let page = Page::new(3, original);
        assert_eq!(
            anchors.segments[0].span,
            Slice {
                scan: 3,
                start: 10,
                end: 13
            }
        );
        let heading = anchors
            .residuals
            .iter()
            .find(|r| r.kind == Kind::Heading)
            .unwrap();
        assert_eq!(page.extract(heading.span)?, "## 𐐀é");
        let mut partition: Vec<_> = anchors
            .segments
            .iter()
            .map(|s| s.span)
            .chain(anchors.residuals.iter().map(|r| r.span))
            .filter(|s| s.scan == 3)
            .collect();
        partition.sort_by_key(|s| s.start);
        let mut cursor = 0;
        let mut quote = String::new();
        for span in partition {
            assert_eq!(span.start, cursor);
            quote.push_str(page.extract(span)?);
            cursor = span.end;
        }
        assert_eq!(quote.as_bytes(), original.as_bytes());
        fs::write(&path, format!("7\r\n{original}"))?;
        assert!(build(root, &book).is_err());
        fs::write(&path, original.replace("Été", "Ete"))?;
        let changed = inventory::import(root, &manifest)?;
        assert!(build(root, &changed).is_err());
        fs::write(&path, original)?;
        fs::write(root.join("passages.jsonl"), "")?;
        assert!(build(root, &book).is_err());
        Ok(())
    }

    #[test]
    fn folds_and_joins_only_lookup_text() -> Result<()> {
        let dir = inventory::tests::bundle()?;
        let root = dir.path();
        let a = "Straße\r\nfœ-\r\ntus";
        let b = "Æs-";
        let c = "ther";
        fs::write(root.join("pages/p3.md"), format!("7\r\n{a} {b}"))?;
        fs::write(root.join("pages/p0004.md"), format!("3\n{c}"))?;
        let row = serde_json::json!({
            "id":"a","path":[],"kind":"text","segments":[[3,a],[3,b],[4,c]],
            "pdf":[3,4],"printed":[7,null]
        });
        fs::write(root.join("passages.jsonl"), row.to_string())?;
        let book = inventory::import(root, &root.join("manifest.json"))?;
        let anchors = build(root, &book)?;
        let [Hit::Single([street])] = anchors.lookup("STRASSE") else {
            panic!("missing expansion")
        };
        assert_eq!((street.start, street.end), (3, 9));
        let [Hit::Joined(pieces)] = anchors.lookup("FOETUS") else {
            panic!("missing line join")
        };
        assert_eq!(
            pieces.as_slice(),
            [
                Slice {
                    scan: 3,
                    start: 11,
                    end: 13
                },
                Slice {
                    scan: 3,
                    start: 16,
                    end: 19
                }
            ]
        );
        let [Hit::Joined(pieces)] = anchors.lookup("AESTHER") else {
            panic!("missing page join")
        };
        assert_eq!(
            pieces.as_slice(),
            [
                Slice {
                    scan: 3,
                    start: 20,
                    end: 22
                },
                Slice {
                    scan: 4,
                    start: 2,
                    end: 6
                }
            ]
        );
        assert!(anchors.lookup("ther").is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "requires the original local 1892 source bundle"]
    fn original_1892() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let book = inventory::import(root, &root.join("editions/1892/manifest.json"))?;
        let anchors = build(root, &book)?;
        assert_eq!(
            (anchors.segments.len(), anchors.multi_page_passages),
            (7489, 1058)
        );
        let pages: BTreeMap<_, _> = book
            .ledger
            .iter()
            .filter_map(|s| s.page.as_ref().map(|p| (s.scan, p)))
            .map(|(scan, source)| Ok((scan, fs::read_to_string(root.join(&source.path))?)))
            .collect::<Result<_>>()?;
        // Decode independently of the builder's byte table.
        let quote = |s: Slice| {
            pages[&s.scan]
                .chars()
                .skip(s.start)
                .take(s.end - s.start)
                .collect::<String>()
        };
        let mut segments = anchors.segments.iter();
        let mut last = (0, 0);
        let mut multi = 0;
        let passages = fs::read_to_string(root.join(&book.inputs.passages.path))?;
        for line in passages.lines() {
            let p: PassageRow = serde_json::from_str(line)?;
            let mut scans = Vec::new();
            for (i, (scan, text)) in p.segments.iter().enumerate() {
                let segment = segments.next().unwrap();
                let s = segment.span;
                assert_eq!(
                    (&segment.passage_id, segment.ordinal, s.scan),
                    (&p.id, i + 1, *scan)
                );
                assert!((s.scan, s.start) >= last);
                last = (s.scan, s.end);
                assert_eq!(quote(s).as_bytes(), text.as_bytes());
                if scans.last() != Some(scan) {
                    scans.push(*scan);
                }
            }
            multi += usize::from(scans.len() > 1);
        }
        assert!(segments.next().is_none());
        assert_eq!(multi, 1058);
        assert!(
            anchors
                .lookup("TRANSMISSION")
                .iter()
                .any(|hit| matches!(hit, Hit::Joined(pieces)
            if pieces.len() == 2 && pieces[0].scan == 21 && pieces[1].scan == 22
            && quote(pieces[0]) == "transmis" && quote(pieces[1]) == "sion"))
        );
        let alternate = anchors
            .residuals
            .iter()
            .find(|r| r.span.scan == 452 && r.kind == Kind::RepeatedPlateTitleBeforeCaption)
            .unwrap();
        assert_eq!(quote(alternate.span), "PSORIASIS.");
        Ok(())
    }
}

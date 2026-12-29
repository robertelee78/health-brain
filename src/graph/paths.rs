use super::{Evidence, Source};
use crate::overlay::Unit;
use anyhow::Result;
use serde::Serialize;
use std::{collections::BTreeMap, ops::Range};

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Relation {
    Contains,
    Next,
    ListItem,
    Continues,
    Directions,
    ConditionalAddition,
    Exception,
    Comparison,
    CareReference,
    PageReference,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
enum Endpoint {
    Unit(String),
    // The same heading can recur later, even under the same parent.
    Section {
        section: Vec<String>,
        first_unit: String,
    },
    Scan {
        scan: usize,
    },
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Verified,
    Missing,
    Ambiguous,
    Illegible,
    Unverified,
}

#[derive(Debug, Serialize)]
pub(crate) struct Link {
    from: Endpoint,
    relation: Relation,
    // Only this field can be traversed. A candidate is never an endpoint.
    to: Option<Endpoint>,
    status: Status,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<Endpoint>,
    support: Vec<Evidence>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    uncertain: Vec<Evidence>,
}

impl Link {
    fn verified(from: Endpoint, relation: Relation, to: Endpoint, support: Vec<Evidence>) -> Self {
        Self {
            from,
            relation,
            to: Some(to),
            status: Status::Verified,
            candidates: Vec::new(),
            support,
            uncertain: Vec::new(),
        }
    }

    // Structural links within a unit are distinguished by their ordered spans.
    fn between(from: &[Evidence], relation: Relation, to: &[Evidence]) -> Self {
        Self::verified(
            Endpoint::Unit(from[0].unit.clone()),
            relation,
            Endpoint::Unit(to[0].unit.clone()),
            from.iter().chain(to).cloned().collect(),
        )
    }
}

#[derive(Default)]
struct Folio {
    printed: Vec<usize>,
    candidates: Vec<usize>,
}

type Ledger = BTreeMap<usize, Folio>;

fn ledger(source: &Source) -> Result<Ledger> {
    let mut pages = Ledger::new();
    let mut query = source.db.prepare(
        "SELECT value->>'scan', value->>'printed', value->>'candidate',
                CASE WHEN json_type(value,'$.observed')='integer' THEN value->>'observed' END
         FROM evidence, json_each(record,'$.ledger')
         WHERE evidence.kind='edition' AND evidence.key='inventory' ORDER BY 1",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let scan = row.get(0)?;
        if let Some(page) = row.get::<_, Option<usize>>(1)? {
            pages.entry(page).or_default().printed.push(scan);
        } else {
            // An observed number on a duplicate/replacement scan is not the
            // edition's active reading. Never derive folios from scan offsets.
            for column in [2, 3] {
                if let Some(page) = row.get::<_, Option<usize>>(column)? {
                    pages.entry(page).or_default().candidates.push(scan);
                }
            }
        }
    }
    Ok(pages)
}

fn resolve(pages: &Ledger, token: &str) -> (Status, Option<Endpoint>, Vec<Endpoint>) {
    let uncertain = token.starts_with('[');
    let number = token.trim_matches(['[', ']', '?']).parse::<usize>();
    let Ok(number) = number else {
        return (Status::Illegible, None, Vec::new());
    };
    let Some(page) = pages.get(&number) else {
        return (Status::Missing, None, Vec::new());
    };
    if !uncertain && let [scan] = page.printed.as_slice() {
        return (
            Status::Verified,
            Some(Endpoint::Scan { scan: *scan }),
            Vec::new(),
        );
    }
    let candidates = page
        .printed
        .iter()
        .chain(&page.candidates)
        .map(|&scan| Endpoint::Scan { scan })
        .collect::<Vec<_>>();
    let status = if candidates.len() > 1 {
        Status::Ambiguous
    } else {
        Status::Unverified
    };
    (status, None, candidates)
}

// Retain repeated-header suggestions separately, even when the first header
// in reading order is the illegible one. Only identical local wording counts.
#[derive(Default)]
struct Repeated {
    scans: Vec<usize>,
    illegible: Vec<usize>,
}

type Headers<'a> = BTreeMap<(&'a [String], String), Repeated>;

fn references<'a>(
    source: &Source,
    unit: &'a Unit,
    text: &str,
    pages: &Ledger,
    headers: &mut Headers<'a>,
    links: &mut Vec<Link>,
) -> Result<()> {
    for (start, _) in text.match_indices(['p', 'P']) {
        if text[..start].ends_with(char::is_alphanumeric) {
            continue;
        }
        let tail = &text[start..];
        let Some(label) = ["page", "p."].into_iter().find(|s| {
            tail.get(..s.len())
                .is_some_and(|t| t.eq_ignore_ascii_case(s))
                && tail[s.len()..].starts_with(char::is_whitespace)
        }) else {
            continue;
        };
        let rest = tail[label.len()..].trim_start();
        let len = if rest.starts_with('[') {
            let Some(end) = rest.find(']') else { continue };
            end + 1
        } else {
            rest.bytes().take_while(u8::is_ascii_digit).count()
        };
        if len == 0 || rest[len..].starts_with(char::is_alphanumeric) {
            continue;
        }
        let token = &rest[..len];
        let (status, to, candidates) = resolve(pages, token);
        let line = text[..start].rsplit('\n').next().unwrap_or_default().trim();
        if line.starts_with('|') {
            let repeated = headers.entry((&unit.path, line.to_owned())).or_default();
            if let Some(Endpoint::Scan { scan }) = to {
                if !repeated.scans.contains(&scan) {
                    repeated.scans.push(scan);
                }
            } else if status == Status::Illegible {
                repeated.illegible.push(links.len());
            }
        }
        links.push(Link {
            from: Endpoint::Unit(unit.id.clone()),
            relation: Relation::PageReference,
            to,
            status,
            candidates,
            uncertain: Vec::new(),
            support: source.anchor(unit, start..text.len() - rest.len() + len)?,
        });
    }
    Ok(())
}

// A normalized piece can end at a transcription chunk boundary rather than
// a paragraph boundary. Count scalars once and keep offsets in joined UTF-8.
fn paragraphs(unit: &Unit, text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut offset = 0;
    for pair in unit.pieces.windows(2) {
        let (a, b) = (pair[0].span, pair[1].span);
        let end = offset
            + text[offset..]
                .char_indices()
                .nth(a.end - a.start)
                .unwrap()
                .0;
        let continues = if a.scan == b.scan {
            a.end == b.start
        } else {
            !text[start..end]
                .trim_end()
                .ends_with(['.', '!', '?', ':', '|'])
                && text[end + 1..].trim_start().starts_with(char::is_lowercase)
        };
        if !continues {
            ranges.push(start..end);
            start = end + 1;
        }
        offset = end + 1;
    }
    ranges.push(start..text.len());
    ranges
}

fn ordinal(text: &str) -> Option<usize> {
    let text = text.trim_start_matches(['*', ' ', '"']);
    let end = text.find(['.', ')', '*', '—'])?;
    ordinal_word(&text[..end])
}

fn ordinal_word(word: &str) -> Option<usize> {
    if let Ok(n) = word.parse() {
        return Some(n);
    }
    [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
        "tenth", "eleventh", "twelfth",
    ]
    .iter()
    .position(|s| word.eq_ignore_ascii_case(s))
    .map(|i| i + 1)
}

struct List<'a> {
    path: &'a [String],
    intro: Vec<Evidence>,
    next: usize,
    last_item: Vec<Evidence>,
}

impl List<'_> {
    fn accepts(&self, path: &[String], text: &str) -> bool {
        // The item may itself have acquired a heading (e.g. *First*—).
        (path == self.path
            || (path.starts_with(self.path)
                && path.len() == self.path.len() + 1
                && ordinal_word(&path[self.path.len()]) == Some(self.next)))
            && ordinal(text) == Some(self.next)
    }
}

fn formula(text: &str) -> bool {
    let mut rows = text.lines().filter(|line| {
        (line.starts_with('|') || line.contains(", -"))
            && line.contains(',')
            && ["ounce", "drachm", "grain", "drop", "pint", "minim", "pound"]
                .iter()
                .any(|measure| line.contains(measure))
    });
    rows.nth(1).is_some()
}

fn directions(text: &str) -> bool {
    [
        "Mix",
        "Boil",
        "Dissolve",
        "Melt",
        "Shake",
        "Rub",
        "Make",
        "These are to be melted",
        "These are to be mixed",
    ]
    .iter()
    .any(|prefix| {
        text.strip_prefix(*prefix)
            .is_some_and(|s| s.starts_with([' ', ',', '.']))
    })
}

struct Preparation {
    support: Vec<Evidence>,
    uncertain: Vec<Evidence>,
    directed: bool,
}

impl Preparation {
    fn link(&self, relation: Relation, target: &[Evidence]) -> Link {
        let mut link = Link::between(&self.support, relation, target);
        link.uncertain.clone_from(&self.uncertain);
        link
    }
}

fn preparation(
    source: &Source,
    unit: &Unit,
    text: &str,
    offset: usize,
    pending: &mut Option<Preparation>,
    links: &mut Vec<Link>,
) -> Result<()> {
    if formula(text) {
        let mut uncertain = Vec::new();
        for (i, _) in text.match_indices('[') {
            if let Some(end) = text[i..].find(']') {
                let marker = &text[i..=i + end];
                if marker.starts_with("[?") || matches!(marker, "[illegible]" | "[unclear]") {
                    uncertain.extend(source.anchor(unit, offset + i..offset + i + marker.len())?);
                }
            }
        }
        *pending = Some(Preparation {
            support: source.anchor(unit, offset..offset + text.len())?,
            uncertain,
            directed: false,
        });
    } else if let Some(mut prep) = pending.take() {
        if !prep.directed && directions(text) {
            // Do not capture the next prescription introduced later in this paragraph.
            let end = text.find(". ").map_or(text.len(), |i| i + 1);
            let target = source.anchor(unit, offset..offset + end)?;
            if prep.support[0].unit != unit.id {
                links.push(prep.link(Relation::Continues, &target));
            }
            links.push(prep.link(Relation::Directions, &target));
            prep.directed = true;
            *pending = Some(prep);
        } else if text.starts_with("Except ")
            || text.starts_with("Unless ")
            || (text.starts_with("If ") && text.contains("in addition"))
        {
            let target = source.anchor(unit, offset..offset + text.len())?;
            let relation = if text.starts_with("If ") {
                Relation::ConditionalAddition
            } else {
                Relation::Exception
            };
            links.push(prep.link(relation, &target));
        }
    }
    // A restriction can straddle the page turn inside a single unit. Its
    // antecedent is the preceding clause, not an earlier formula by proximity.
    for (i, marker) in text.match_indices(", except when ") {
        let start = text[..i].rfind(['.', ';']).map_or(0, |j| j + 1);
        let end = text[i..].find(['.', ';']).map_or(text.len(), |j| i + j);
        if !text[start..i].trim().is_empty() && end > i + marker.len() {
            let rule = source.anchor(unit, offset + start..offset + i)?;
            let exception = source.anchor(unit, offset + i + 2..offset + end)?;
            links.push(Link::between(&rule, Relation::Exception, &exception));
        }
    }
    Ok(())
}

// Match an explicit comparison or care citation against an exact sibling
// article heading. A shared word, a common subheading or a hint is not a link.
struct Article<'a> {
    first: &'a Unit,
    care: Option<&'a Unit>,
}

type Articles<'a> = BTreeMap<&'a str, BTreeMap<String, Article<'a>>>;

fn named_links(
    source: &Source,
    unit: &Unit,
    text: &str,
    articles: &Articles<'_>,
    links: &mut Vec<Link>,
) -> Result<()> {
    let [chapter, subject, ..] = &unit.path[..] else {
        return Ok(());
    };
    let Some(siblings) = articles.get(chapter.as_str()) else {
        return Ok(());
    };
    let lower = text.to_ascii_lowercase();
    for (start, sentence) in sentences(&lower) {
        for cue in [
            "unlike ",
            "than that of ",
            "same as in ",
            "similar to ",
            "treatment of ",
        ] {
            let Some((before, rest)) = sentence.split_once(cue) else {
                continue;
            };
            if before.ends_with(char::is_alphanumeric) {
                continue;
            }
            let care = cue == "treatment of ";
            if care && !before.ends_with("recommended for the ") {
                continue;
            }
            let Some((name, target)) = siblings
                .iter()
                .filter(|(name, _)| {
                    rest.strip_prefix(name.as_str())
                        .is_some_and(|tail| !tail.starts_with(char::is_alphanumeric))
                })
                .max_by_key(|(name, _)| name.len())
            else {
                continue;
            };
            if subject.eq_ignore_ascii_case(name) {
                continue;
            }
            if !care || (rest.contains("applicable also") && rest.contains(", yet ")) {
                links.push(Link::verified(
                    Endpoint::Unit(unit.id.clone()),
                    Relation::Comparison,
                    Endpoint::Unit(target.first.id.clone()),
                    source.anchor(unit, start..start + sentence.len())?,
                ));
            }
            if care && let Some(treatment) = target.care {
                let end = start + before.len() + cue.len() + name.len();
                links.push(Link::verified(
                    Endpoint::Unit(unit.id.clone()),
                    Relation::CareReference,
                    Endpoint::Unit(treatment.id.clone()),
                    source.anchor(unit, start..end)?,
                ));
            }
            break;
        }
    }
    Ok(())
}

fn sentences(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut start = 0;
    text.split_inclusive(['.', '!', '?']).map(move |sentence| {
        let offset = start;
        start += sentence.len();
        (offset, sentence)
    })
}

pub(crate) fn build(source: &Source, units: &[Unit]) -> Result<Vec<Link>> {
    let pages = ledger(source)?;
    let mut articles = Articles::new();
    for unit in units {
        if let [chapter, subject, rest @ ..] = &unit.path[..] {
            let siblings = articles.entry(chapter).or_default();
            let article = siblings
                .entry(subject.to_ascii_lowercase())
                .or_insert(Article {
                    first: unit,
                    care: None,
                });
            if rest
                .first()
                .is_some_and(|s| s.eq_ignore_ascii_case("treatment"))
                || unit.role == "treatment"
            {
                article.care.get_or_insert(unit);
            }
        }
    }
    let mut headers = Headers::new();
    let mut links = Vec::new();
    let mut sections: Vec<Endpoint> = Vec::new();
    let mut previous: Option<(&Unit, Vec<Evidence>)> = None;
    let mut list: Option<List<'_>> = None;
    let mut pending = None;
    for unit in units {
        let text = source.text(unit)?;
        let first = text.trim_start();
        let begin = text.len() - first.len();
        let head = source.anchor(
            unit,
            begin..begin + first.find(char::is_whitespace).unwrap_or(first.len()),
        )?;
        if let Some((prev, tail)) = previous.take() {
            links.push(Link::between(&tail, Relation::Next, &head));
            let shared = prev
                .path
                .iter()
                .zip(&unit.path)
                .take_while(|(a, b)| a == b)
                .count();
            sections.truncate(shared);
            if prev.path != unit.path {
                pending = None;
            }
        }
        for depth in sections.len()..unit.path.len() {
            let section = Endpoint::Section {
                section: unit.path[..=depth].to_vec(),
                first_unit: unit.id.clone(),
            };
            if let Some(parent) = sections.last() {
                links.push(Link::verified(
                    parent.clone(),
                    Relation::Contains,
                    section.clone(),
                    head.clone(),
                ));
            }
            sections.push(section);
        }
        if let Some(parent) = sections.last() {
            links.push(Link::verified(
                parent.clone(),
                Relation::Contains,
                Endpoint::Unit(unit.id.clone()),
                head,
            ));
        }
        let last = text.trim_end();
        let start = last
            .split_whitespace()
            .next_back()
            .map_or(0, |s| last.len() - s.len());
        previous = Some((unit, source.anchor(unit, start..last.len())?));
        references(source, unit, &text, &pages, &mut headers, &mut links)?;
        if !unit.scoped || matches!(unit.role.as_str(), "front" | "index" | "glossary") {
            list = None;
            pending = None;
            continue;
        }
        named_links(source, unit, &text, &articles, &mut links)?;
        for range in paragraphs(unit, &text) {
            let paragraph = &text[range.clone()];
            if paragraph.trim_end().ends_with(':') {
                list = Some(List {
                    path: &unit.path,
                    intro: source.anchor(unit, range.clone())?,
                    next: 1,
                    last_item: Vec::new(),
                });
            } else if let Some(mut active) = list.take() {
                if active.accepts(&unit.path, paragraph) {
                    let item = source.anchor(unit, range.clone())?;
                    links.push(Link::between(&active.intro, Relation::ListItem, &item));
                    active.next += 1;
                    active.last_item = item;
                    list = Some(active);
                } else if unit.role == "continuation"
                    && unit.path.starts_with(active.path)
                    && !active.last_item.is_empty()
                {
                    let continued = source.anchor(unit, range.clone())?;
                    links.push(Link::between(
                        &active.last_item,
                        Relation::Continues,
                        &continued,
                    ));
                    active.last_item = continued;
                    list = Some(active);
                }
            }
            preparation(
                source,
                unit,
                paragraph,
                range.start,
                &mut pending,
                &mut links,
            )?;
        }
    }
    for repeated in headers.into_values() {
        for index in repeated.illegible {
            links[index]
                .candidates
                .extend(repeated.scans.iter().map(|&scan| Endpoint::Scan { scan }));
        }
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{anchors::Slice, overlay::Piece};
    use rusqlite::Connection;

    fn book(rows: &[(&[&str], &str)]) -> Result<(Source, Vec<Unit>)> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE page(scan INTEGER PRIMARY KEY, body TEXT);
             CREATE TABLE evidence(kind TEXT, key TEXT, record TEXT);
             INSERT INTO evidence VALUES('edition','inventory',
               '{\"ledger\":[{\"scan\":3,\"printed\":90},{\"scan\":4,\"candidate\":92}]}');",
        )?;
        let mut units = Vec::new();
        for (i, &(path, body)) in rows.iter().enumerate() {
            let scan = i + 1;
            db.execute("INSERT INTO page VALUES(?,?)", (scan, body))?;
            units.push(Unit {
                id: scan.to_string(),
                path: path.iter().map(|s| s.to_string()).collect(),
                role: "text".into(),
                unresolved: Vec::new(),
                scoped: true,
                pieces: vec![Piece {
                    passage: scan.to_string(),
                    segment: 1,
                    span: Slice {
                        scan,
                        start: 0,
                        end: body.chars().count(),
                    },
                }],
            });
        }
        Ok((
            Source {
                db,
                revision: "test".into(),
            },
            units,
        ))
    }

    #[test]
    fn unrelated_paragraph_and_peer_end_a_list_even_if_numbering_resumes() -> Result<()> {
        let root: &[&str] = &["Chapter", "Subject"];
        let (source, units) = book(&[
            (root, "Several observations:"),
            (&["Chapter", "Subject", "First"], "*First*—One."),
            (&["Chapter", "Subject", "Second"], "*Second*—Two."),
            (root, "Unrelated prose."),
            (&["Chapter", "Subject", "Third"], "*Third*—Three."),
            (root, "Other observations:"),
            (root, "1. Some text."),
            (&["Chapter", "Peer"], "2. Some text."),
            (root, "Another list:"),
            (root, "1. First item."),
            (root, "A replacement list:"),
            (root, "1. New first item."),
        ])?;
        let links = build(&source, &units)?;
        let items: Vec<_> = links
            .iter()
            .filter(|l| l.relation == Relation::ListItem)
            .map(|l| (l.support[0].unit.as_str(), l.support[1].unit.as_str()))
            .collect();
        assert_eq!(
            items,
            [
                ("1", "2"),
                ("1", "3"),
                ("6", "7"),
                ("9", "10"),
                ("11", "12")
            ]
        );
        Ok(())
    }

    #[test]
    fn repeated_header_suggests_but_cannot_verify_a_target() -> Result<()> {
        let path: &[&str] = &["Chapter"];
        let (source, units) = book(&[
            (path, "| Dosage | See page [illegible] |"),
            (path, "| Dosage | See page 90 |"),
            (path, "See page 92 and page 91."),
            (&["Another"], "| Dosage | See page [illegible] |"),
        ])?;
        let links = build(&source, &units)?;
        let refs: Vec<_> = links
            .iter()
            .filter(|l| l.relation == Relation::PageReference)
            .collect();
        assert_eq!(refs[0].support[0].quote, "page [illegible]");
        assert_eq!(refs[0].candidates, [Endpoint::Scan { scan: 3 }]);
        assert_eq!(refs[1].to, Some(Endpoint::Scan { scan: 3 }));
        assert_eq!(refs[2].status, Status::Unverified);
        assert_eq!(refs[3].status, Status::Missing);
        assert!(refs[4].candidates.is_empty());
        assert!(
            refs.iter()
                .filter(|l| l.status != Status::Verified)
                .all(|l| l.to.is_none())
        );
        Ok(())
    }

    #[test]
    fn multiple_or_uncertain_folios_are_not_traversable() {
        let pages = Ledger::from([
            (
                45,
                Folio {
                    printed: vec![60, 62],
                    candidates: vec![],
                },
            ),
            (
                46,
                Folio {
                    printed: vec![63],
                    candidates: vec![],
                },
            ),
        ]);
        assert_eq!(
            resolve(&pages, "45"),
            (
                Status::Ambiguous,
                None,
                vec![Endpoint::Scan { scan: 60 }, Endpoint::Scan { scan: 62 }]
            )
        );
        assert_eq!(
            resolve(&pages, "[?46?]"),
            (Status::Unverified, None, vec![Endpoint::Scan { scan: 63 }])
        );
    }

    #[test]
    fn a_page_break_does_not_detach_the_exception_from_its_rule() -> Result<()> {
        let path: &[&str] = &["Care"];
        let (source, mut units) = book(&[
            (path, "Do not use the préparation under three"),
            (
                path,
                "months of age, except when directed; a warning follows.",
            ),
        ])?;
        let second = units.pop().unwrap();
        units[0].pieces.extend(second.pieces);
        let links = build(&source, &units)?;
        let exception = links
            .iter()
            .find(|l| l.relation == Relation::Exception)
            .unwrap();
        let quotes: Vec<_> = exception
            .support
            .iter()
            .map(|e| (e.span.scan, e.quote.as_str()))
            .collect();
        assert_eq!(
            quotes,
            [
                (1, "Do not use the préparation under three"),
                (2, "months of age"),
                (2, "except when directed"),
            ]
        );
        Ok(())
    }

    #[test]
    fn article_comparison_and_care_citation_have_distinct_targets() -> Result<()> {
        let (source, units) = book(&[
            (&["Chapter", "Other fever"], "Another condition."),
            (
                &["Chapter", "Other fever", "Treatment"],
                "Care for this condition.",
            ),
            (
                &["Chapter", "This fever", "Treatment"],
                "Measures recommended for the treatment of other fever are applicable also here, yet differ in detail.",
            ),
            (
                &["Chapter", "Unrelated", "Treatment"],
                "Other fever was mentioned.",
            ),
        ])?;
        let links = build(&source, &units)?;
        let named: Vec<_> = links
            .iter()
            .filter(|l| matches!(l.relation, Relation::Comparison | Relation::CareReference))
            .collect();
        assert_eq!(named.len(), 2);
        assert_eq!(named[0].relation, Relation::Comparison);
        assert_eq!(named[0].to, Some(Endpoint::Unit("1".into())));
        assert_eq!(named[1].relation, Relation::CareReference);
        assert_eq!(named[1].to, Some(Endpoint::Unit("2".into())));
        Ok(())
    }

    #[test]
    fn uncertain_ingredient_stays_local_to_its_formula() -> Result<()> {
        let path: &[&str] = &["Chapter", "One", "Treatment"];
        let (source, units) = book(&[
            (path, "Salt, - One grain.\n[?Sugar?], - Two grains."),
            (path, "Mix, and set aside."),
            (path, "Unless instructed otherwise, discard it."),
            (path, "Water, - One pint.\nSalt, - One grain."),
            (&["Chapter", "Two", "Treatment"], "Mix thoroughly."),
        ])?;
        let links = build(&source, &units)?;
        let directions: Vec<_> = links
            .iter()
            .filter(|l| l.relation == Relation::Directions)
            .collect();
        assert_eq!(directions.len(), 1);
        assert_eq!(directions[0].uncertain[0].quote, "[?Sugar?]");
        assert!(
            links
                .iter()
                .any(|l| l.relation == Relation::Continues
                    && l.to == Some(Endpoint::Unit("2".into())))
        );
        assert!(
            links
                .iter()
                .any(|l| l.relation == Relation::Exception
                    && l.to == Some(Endpoint::Unit("3".into())))
        );
        Ok(())
    }
}

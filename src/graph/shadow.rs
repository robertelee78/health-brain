//! Pilot only. A complete proposal is not an approved reading. The only inputs
//! are the pinned edition, frozen section protocol and compiled contract.
use super::{
    BOOK_1892, Evidence, Source, Unit,
    claims::{Claim, Detail, Qualifier, Target, cue},
    registry::{self, Relation},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::Path,
};

const INVENTORY: &[u8] = include_bytes!("../../benchmarks/1892/sections/inventory.json");
const LOCK: &str = "cf2c12f506a967124b9609ed2eddb31a1aca0ed1061e5550fc7ee3dfe4e103e7";
const RULES: &str = "shadow:4/structure:1/lexical:3/constructions:3/support:4";

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Deserialize)]
struct Inventory {
    book_sha256: String,
    revision: String,
    selection_sha256: String,
    scoring_sha256: String,
    sections: Vec<Section>,
}
#[derive(Deserialize)]
struct Section {
    split: String,
    article: [String; 2],
    units: Vec<FrozenUnit>,
}
#[derive(Deserialize)]
struct FrozenUnit {
    id: String,
    path: Vec<String>,
    pieces: serde_json::Value,
}

// A title is a possible location, never an identity. No reviewed #26 link
// set ships with this freeze. Do not infer aliases from shared wording.
type Titles<'a> = BTreeMap<String, BTreeSet<&'a [String]>>;
fn titles(units: &[Unit]) -> Titles<'_> {
    let mut names = Titles::new();
    for unit in units {
        for (i, title) in unit.path.iter().enumerate().skip(1) {
            if !title.trim().is_empty() {
                names
                    .entry(title.to_ascii_lowercase())
                    .or_default()
                    .insert(&unit.path[..=i]);
            }
        }
    }
    names
}

#[derive(Serialize)]
struct Candidate<'a> {
    method: &'static str,
    evidence: Vec<Evidence>,
    locations: Option<&'a BTreeSet<&'a [String]>>,
}
#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case", tag = "disposition", content = "detail")]
enum Prediction {
    Complete(Claim),
    Empty(&'static str),
    Escalated(&'static str),
}
#[derive(Serialize)]
struct Decision<'a> {
    split: &'a str,
    unit: &'a Unit,
    rules: &'static str,
    coverage: Vec<Evidence>,
    candidates: Vec<Candidate<'a>>,
    #[serde(flatten)]
    prediction: Prediction,
    cost: Cost,
}
#[derive(Serialize)]
struct Cost {
    source_scalars: usize,
    inference_calls: usize,
    inference_usd_micros: usize,
}

// Whole-unit grammar only. These exact lexical forms are not aliases or
// medical classifications. The predicate supplies the role and direction.
const SIGNS: &[&str] = &["hoarseness", "rash", "fever", "headache", "cough"];
const CONSTRUCTIONS: &[(&str, bool)] = &[
    ("a symptom of", true),
    ("a sign of", true),
    ("absent in", true),
    ("presents with", false),
    ("present with", false),
];

fn occurrences<'a>(
    text: &'a str,
    term: &'a str,
) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut words = term.split_whitespace();
    let first = words.next().expect("nonempty lexical form");
    text.match_indices(first).filter_map(move |(start, hit)| {
        let mut end = start + hit.len();
        for next in words.clone() {
            let rest = &text[end..];
            let trimmed = rest.trim_start();
            if trimmed.len() == rest.len() || !trimmed.starts_with(next) {
                return None;
            }
            end = text.len() - trimmed.len() + next.len();
        }
        (!text[..start].ends_with(word) && !text[end..].starts_with(word)).then_some(start..end)
    })
}

fn decide<'a>(
    source: &Source,
    unit: &'a Unit,
    names: &'a Titles<'a>,
    split: &'a str,
) -> Result<Decision<'a>> {
    let coverage = source.evidence(&unit.id)?;
    source.verify(&coverage)?;
    let source_scalars = coverage.iter().map(|e| e.span.end - e.span.start).sum();
    let mut text = source.text(unit)?;
    text.make_ascii_lowercase(); // byte offsets unchanged
    let mut candidates = Vec::new();
    let mut collect = |term: &str, method, locations| -> Result<()> {
        for range in occurrences(&text, term) {
            let evidence = source.anchor(unit, range)?;
            source.verify(&evidence)?;
            candidates.push(Candidate {
                method,
                evidence,
                locations,
            });
        }
        Ok(())
    };
    for (name, paths) in names {
        collect(name, "edition_title", Some(paths))?;
    }
    for word in SIGNS {
        collect(word, "literal", None)?;
    }
    for (cue, _) in CONSTRUCTIONS {
        collect(cue, "predicate", None)?;
    }
    let mut prediction = parse(source, unit, &text, 0)?;
    if let Prediction::Complete(claim) = &prediction {
        if ambiguous_article(names, unit) {
            prediction = Prediction::Escalated("ambiguous_name");
        } else if claim.validate(source).is_err()
            || (unit.pieces.len() == 1 && claim.check_support(source).is_err())
        {
            prediction = Prediction::Escalated("failed_claim_checks");
        }
    }
    Ok(Decision {
        split,
        unit,
        rules: RULES,
        coverage,
        candidates,
        prediction,
        cost: Cost {
            source_scalars,
            inference_calls: 0,
            inference_usd_micros: 0,
        },
    })
}

// Prospective audit only. No title index, candidate spelling, or partial
// construction can close a unit. Keep complex and negative signs in review.
pub(super) fn audit_candidate(
    source: &Source,
    unit: &Unit,
) -> Result<Option<(&'static str, Option<Claim>)>> {
    if unit.path.len() < 2 || !unit.scoped || !unit.unresolved.is_empty() {
        return Ok(None);
    }
    let mut text = source.text(unit)?;
    text.make_ascii_lowercase();
    Ok(match parse(source, unit, &text, 0)? {
        Prediction::Complete(c)
            if c.qualifiers.is_empty()
                && unit.pieces.len() == 1
                && check_continuation(source, unit, &c).is_ok()
                && c.check_support(source).is_ok() =>
        {
            Some(("explicit_sign:1", Some(c)))
        }
        Prediction::Empty("standalone_section_label") => Some(("section_label:1", None)),
        _ => None,
    })
}
// Parsing requires the exact article as the condition. Only competing article
// destinations for that spelling count, never repeated subheadings.
fn ambiguous_article(names: &Titles<'_>, unit: &Unit) -> bool {
    names
        .get(&unit.path[1].to_ascii_lowercase())
        .is_some_and(|paths| paths.iter().filter(|p| p.len() == 2).nth(1).is_some())
}

// One supported assertion does not discharge coverage of its siblings. Accept
// independent sentences only when each restates both roles. A fragment such
// as "Except in infancy." can still change the preceding assertion.
pub(super) fn check_continuation(source: &Source, unit: &Unit, claim: &Claim) -> Result<()> {
    let mut text = source.text(unit)?;
    text.make_ascii_lowercase();
    let mut offset = 0;
    let mut found = false;
    for sentence in text.trim_end().split_inclusive('.') {
        let Prediction::Complete(expected) = parse(source, unit, sentence, offset)? else {
            anyhow::bail!("unresolved continuation or governing restriction at byte {offset}");
        };
        found |= &expected == claim;
        offset += sentence.len();
    }
    ensure!(
        found,
        "no matching sign with these roles, occurrences and qualifications"
    );
    // Match titles()'s ASCII fold and distinct two-component paths without
    // loading, sorting and indexing the whole edition for each reviewed claim.
    let collision: bool = source.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM evidence WHERE kind='unit'
          AND json_extract(record,'$.path[1]') = ?1 COLLATE NOCASE
          AND (json_extract(record,'$.path[0]') != ?2
            OR json_extract(record,'$.path[1]') != ?1))",
        [&unit.path[1], &unit.path[0]],
        |row| row.get(0),
    )?;
    ensure!(!collision, "ambiguous article for continued sign");
    Ok(())
}

fn parse(source: &Source, unit: &Unit, text: &str, base: usize) -> Result<Prediction> {
    use Prediction::*;
    if !unit.scoped || !unit.unresolved.is_empty() {
        return Ok(Escalated("unresolved_scope_or_continuation"));
    }
    let line = text.trim();
    if line.is_empty() {
        return Ok(Empty("whitespace_only"));
    }
    if unit.role == "heading"
        && unit
            .path
            .last()
            .is_some_and(|s| s.eq_ignore_ascii_case(line))
        && line.chars().all(char::is_alphabetic)
    {
        return Ok(Empty("standalone_section_label"));
    }
    if unit.role != "text" {
        return Ok(Escalated("unsupported_structure"));
    }
    let mut predicates = CONSTRUCTIONS.iter().flat_map(|&(term, inverse)| {
        occurrences(text, term).map(move |range| (term, inverse, range))
    });
    let Some((construction, inverse, range)) = predicates.next() else {
        return Ok(Escalated("unsupported_construction"));
    };
    if predicates.next().is_some() {
        return Ok(Escalated("multiple_predicates"));
    }
    let Some(sentence) = line.strip_suffix('.') else {
        return Ok(Escalated("uncovered_text"));
    };
    // Only consume an expression with two explicit endpoints and no residual
    // prose. An ambiguous title elsewhere in the article is not a failed parse.
    let offset = text.len() - text.trim_start().len();
    let end = offset + sentence.len();
    let before = &text[offset..range.start];
    let after = &text[range.end..end];
    if !before.ends_with(char::is_whitespace) || !after.starts_with(char::is_whitespace) {
        return Ok(Escalated("uncovered_text"));
    }
    let Some((left, rest)) = before.split_once(char::is_whitespace) else {
        return Ok(Escalated("uncovered_text"));
    };
    let start = range.start - rest.trim_start().len();
    let right = after.trim_start();
    let (condition, sign) = if inverse {
        (right, left)
    } else {
        (left, right)
    };
    if !SIGNS.contains(&sign)
        || condition.is_empty()
        || !condition.chars().all(char::is_alphabetic)
        || condition == sign
        || !unit
            .path
            .get(1)
            .is_some_and(|title| title.eq_ignore_ascii_case(condition))
    {
        return Ok(Escalated("uncovered_text_or_role"));
    }
    // The grammar consumes every word except the endpoints as a predicate
    // or modifier. A title that is itself a cue cannot silently lose its scope.
    if cue(condition).is_some()
        || matches!(condition, "neither" | "nor")
        || !Claim::clear_scope(line)
    {
        return Ok(Escalated("failed_claim_checks"));
    }
    let first = source.anchor(unit, base + offset..base + offset + left.len())?;
    let last = source.anchor(unit, base + end - right.len()..base + end)?;
    let (subject, object) = if inverse {
        (last, first)
    } else {
        (first, last)
    };
    let Some(qualifiers) = sign_qualifiers(
        source,
        unit,
        &text[start..range.start],
        base + start,
        construction,
        inverse,
    )?
    else {
        return Ok(Escalated("uncovered_text_or_role"));
    };
    let claim = Claim {
        subject,
        relation: Relation::Sign,
        predicate: source.anchor(unit, base + start..base + range.end)?,
        object,
        qualifiers,
    };
    Ok(Complete(claim))
}

fn sign_qualifiers(
    source: &Source,
    unit: &Unit,
    prefix: &str,
    start: usize,
    construction: &str,
    inverse: bool,
) -> Result<Option<Vec<Qualifier>>> {
    let mut words = prefix.split_whitespace();
    let pair = (words.next(), words.next());
    if words.next().is_some() {
        return Ok(None);
    }
    let modifier = match (inverse, construction, pair) {
        (true, _, (Some("is"), None)) | (false, "presents with", (None, None)) => None,
        (true, _, (Some("may"), Some("be"))) | (false, "present with", (Some("may"), None)) => {
            Some(("may", 0, true))
        }
        (true, _, (Some("is"), Some(word))) => {
            Some((word, prefix.trim_end().len() - word.len(), false))
        }
        (false, "presents with", (Some(word), None)) => Some((word, 0, false)),
        _ => return Ok(None),
    };
    let mut qualifiers = Vec::new();
    let mut add = |detail, at: usize, word: &str| -> Result<()> {
        qualifiers.push(Qualifier {
            target: Target::Relation,
            detail,
            evidence: source.anchor(unit, start + at..start + at + word.len())?,
        });
        Ok(())
    };
    if let Some((word, at, modal)) = modifier {
        let Some(detail) = cue(word) else {
            return Ok(None);
        };
        // Reject adjectives in an adverb slot and send "never" (which may
        // reverse a negative predicate) to review rather than losing polarity.
        if !modal
            && (!matches!(detail, Detail::Frequency(_))
                || matches!(word, "usual" | "frequent" | "never"))
        {
            return Ok(None);
        }
        add(detail, at, word)?;
    }
    if construction == "absent in" {
        add(cue("absent").expect("negative cue"), prefix.len(), "absent")?;
    }
    Ok(Some(qualifiers))
}

fn decisions<'a>(
    source: &Source,
    units: &'a [Unit],
    inventory: &'a Inventory,
    names: &'a Titles<'a>,
) -> Result<Vec<Decision<'a>>> {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for section in &inventory.sections {
        let mut actual = units
            .iter()
            .filter(|u| u.path.starts_with(&section.article));
        for frozen in &section.units {
            let unit = actual
                .next()
                .ok_or_else(|| anyhow::anyhow!("missing unit"))?;
            ensure!(
                seen.insert(&unit.id)
                    && unit.id == frozen.id
                    && unit.path == frozen.path
                    && serde_json::to_value(&unit.pieces)? == frozen.pieces,
                "frozen unit or context mismatch"
            );
            rows.push(decide(source, unit, names, &section.split)?);
        }
        ensure!(actual.next().is_none(), "uncovered unit");
    }
    Ok(rows)
}

fn protocol(path: Option<&Path>) -> Result<(Inventory, &'static str)> {
    let Some(path) = path else {
        let inventory: Inventory = serde_json::from_slice(INVENTORY)?;
        ensure!(
            digest(INVENTORY) == LOCK
                && inventory.selection_sha256
                    == digest(include_bytes!(
                        "../../benchmarks/1892/sections/selection.json"
                    ))
                && inventory.scoring_sha256
                    == digest(include_bytes!(
                        "../../benchmarks/1892/sections/scoring.json"
                    )),
            "incompatible frozen protocol"
        );
        return Ok((inventory, LOCK));
    };
    // Only article paths, split and unit coordinates. No questions or answer data.
    // The old #42 cohort is exposed. Replay its sealed outputs with benchmark;
    // never present a v2 screen of it as a fresh first pass.
    const BLIND: &str = "bad782e72178d57e9cb3fadf0667129e82198ef823dca5a34388c01c46ce8eb7";
    let bytes = std::fs::read(path)?;
    ensure!(digest(&bytes) == BLIND, "wrong blind inventory");
    ensure!(
        registry::pin() == "410aafcbc9eb9fedd80410b552e7b59462b041ba71ab05da1ca7d74ca0e16fae",
        "wrong blind registry"
    );
    Ok((serde_json::from_slice(&bytes)?, BLIND))
}

pub(crate) fn run(db: &Path, output: &Path, path: Option<&Path>) -> Result<()> {
    let (inventory, lock) = protocol(path)?;
    let source = Source::open(db)?;
    ensure!(
        inventory.book_sha256 == BOOK_1892 && inventory.revision == source.revision,
        "incompatible edition"
    );
    let units = source.units()?;
    let names = titles(&units);
    let rows = decisions(&source, &units, &inventory, &names)?;
    let pieces = rows.iter().flat_map(|row| &row.coverage);
    let scans = pieces
        .clone()
        .map(|e| e.span.scan)
        .collect::<BTreeSet<_>>()
        .len();
    let coverage = json!({"sections":inventory.sections.len(),"units":rows.len(),"scans":scans,"pieces":pieces.count(),
        "scalars": rows.iter().map(|r|r.cost.source_scalars).sum::<usize>()});
    #[derive(Serialize)]
    struct Pilot<'a> {
        schema: &'static str,
        inventory_sha256: &'static str,
        registry: &'static str,
        source_revision: &'a str,
        reviewed_identity_sets: [&'static str; 0],
        decisions: &'a [Decision<'a>],
    }
    let bytes = serde_json::to_vec(&Pilot {
        schema: "pilot_only:1",
        inventory_sha256: lock,
        registry: registry::pin(),
        source_revision: &source.revision,
        reviewed_identity_sets: [],
        decisions: &rows,
    })?;
    let mut file = tempfile::NamedTempFile::new_in(output.parent().unwrap_or(Path::new(".")))?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(output)?;
    crate::emit(
        &json!({"operational_pass":true,"inventory_sha256":lock,"registry":registry::pin(),"decisions_sha256":digest(&bytes),"coverage":coverage}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn exposed_pilot_cannot_be_submitted_as_blind_inventory() -> Result<()> {
        let mut exposed = tempfile::NamedTempFile::new()?;
        exposed.write_all(INVENTORY)?;
        assert!(protocol(Some(exposed.path())).is_err());
        assert_eq!(protocol(None)?.1, LOCK);
        Ok(())
    }

    fn fixture(text: &str, role: &str, article: &str) -> Result<(Source, Unit)> {
        pages(&[text], role, article)
    }

    fn pages(parts: &[&str], role: &str, article: &str) -> Result<(Source, Unit)> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE page(scan,body); CREATE TABLE evidence(kind,key,record);")?;
        let mut pieces = Vec::new();
        for (i, text) in parts.iter().enumerate() {
            let scan = i + 1;
            db.execute(
                "INSERT INTO page VALUES(?,?)",
                rusqlite::params![scan, format!("æ{text}")],
            )?;
            pieces.push(json!({"passage":format!("p{scan}"),"segment":1,
                "span":{"scan":scan,"start":1,"end":1+text.chars().count()}}));
        }
        let unit: Unit = serde_json::from_value(json!({
            "id":"u","role":role,"scoped":true,"unresolved":[],"path":["Chapter",article],
            "pieces":pieces
        }))?;
        db.execute(
            "INSERT INTO evidence VALUES('unit','u',?)",
            [serde_json::to_string(&unit)?],
        )?;
        Ok((
            Source {
                db,
                revision: "r".into(),
            },
            unit,
        ))
    }

    #[test]
    fn named_treatment_requires_an_action_and_an_earlier_condition() -> Result<()> {
        let text = "Fever is described. The most useful medicines are X and Y. Give Z. A draught may be administered.";
        let (source, mut u) = fixture(text, "text", "Fever")?;
        u.path.push("Treatment".into());
        source.db.execute(
            "UPDATE evidence SET record=? WHERE kind='unit'",
            [serde_json::to_string(&u)?],
        )?;
        let cite = |s: &str| {
            let start = text.find(s).unwrap();
            source.anchor(&u, start..start + s.len())
        };
        for (subject, verb) in [
            ("X and Y", "The most useful medicines are"),
            ("Z", "Give"),
            ("A draught", "may be administered"),
        ] {
            let mut c = Claim {
                subject: cite(subject)?,
                predicate: cite(verb)?,
                object: cite("Fever")?,
                relation: Relation::TreatsCondition,
                qualifiers: vec![Qualifier {
                    target: Target::Object,
                    detail: Detail::InheritedScope,
                    evidence: cite("Fever")?,
                }],
            };
            if verb.contains("may") {
                c.qualifiers.push(Qualifier {
                    target: Target::Relation,
                    detail: cue("may").unwrap(),
                    evidence: cite("may")?,
                });
            }
            c.check_source_review(&source)?;
            c.qualifiers[0].target = Target::Subject;
            assert!(c.check_source_review(&source).is_err());
            c.qualifiers[0].target = Target::Object;
            c.object = cite("described")?;
            c.qualifiers[0].evidence = c.object.clone();
            assert!(c.check_source_review(&source).is_err());
        }
        Ok(())
    }

    #[test]
    fn reviewed_care_keeps_real_anchors_across_every_word_break() -> Result<()> {
        let text = "Heat may relieve severe pain.";
        for (at, _) in text.match_indices(' ') {
            let (source, unit) = pages(&[&text[..at], &text[at + 1..]], "text", "Pain")?;
            let cite = |s: &str| {
                let start = text.find(s).unwrap();
                source.anchor(&unit, start..start + s.len())
            };
            let mut c = Claim {
                subject: cite("Heat")?,
                predicate: cite("may relieve")?,
                object: cite("severe pain")?,
                relation: Relation::RelievesSymptom,
                qualifiers: vec![Qualifier {
                    target: Target::Relation,
                    detail: cue("may").unwrap(),
                    evidence: cite("may")?,
                }],
            };
            let id = c.validate(&source)?;
            c.check_source_review(&source)?;
            assert_eq!(c.validate(&source)?, id);
            assert_eq!(c.object.last().unwrap().span.scan, 2);
            std::mem::swap(&mut c.subject, &mut c.object);
            assert!(c.check_source_review(&source).is_err());
            std::mem::swap(&mut c.subject, &mut c.object);
            c.qualifiers.clear();
            assert!(c.check_source_review(&source).is_err());
        }
        for tail in ["except in infancy.", "unless otherwise directed."] {
            let (source, unit) = pages(&["Heat relieves pain", tail], "text", "Pain")?;
            let c = Claim {
                subject: source.anchor(&unit, 0..4)?,
                predicate: source.anchor(&unit, 5..13)?,
                object: source.anchor(&unit, 14..18)?,
                relation: Relation::RelievesSymptom,
                qualifiers: vec![],
            };
            assert!(c.check_source_review(&source).is_err());
        }
        Ok(())
    }

    #[test]
    fn independent_timing_does_not_inherit_formatting_or_hide_conditions() -> Result<()> {
        for (prior, ok) in [
            (
                "***Care.***—The patient may rest. Keep warm until dry.",
                true,
            ),
            (
                "If cold, prepare the following. Keep warm until dry.",
                false,
            ),
            (
                "***Care.***—The patient may rest. If cold, use the following.",
                false,
            ),
        ] {
            let text = format!("{prior} Heat relieves");
            let (s, u) = pages(&[&text, "pain."], "text", "Pain")?;
            let at = prior.len() + 1;
            let c = Claim {
                subject: s.anchor(&u, at..at + 4)?,
                predicate: s.anchor(&u, at + 5..at + 13)?,
                object: s.anchor(&u, at + 14..at + 18)?,
                relation: Relation::RelievesSymptom,
                qualifiers: vec![],
            };
            assert_eq!(c.check_source_review(&s).is_ok(), ok, "{prior}");
        }
        Ok(())
    }

    #[test]
    fn reviewed_coordinated_signs_keep_shared_frequency_but_not_their_neighbors_modality()
    -> Result<()> {
        let line = "Y is usually developed with fatigue. In most cases the patient feels weak and may have chills.";
        let (s, u) = pages(&[line, "Unrelated prose follows."], "text", "Y")?;
        let cite = |word: &str| {
            let start = line.find(word).unwrap();
            s.anchor(&u, start..start + word.len())
        };
        let qualifier = |detail, word: &str| -> Result<Qualifier> {
            Ok(Qualifier {
                target: Target::Relation,
                detail,
                evidence: cite(word)?,
            })
        };
        let mut c = Claim {
            subject: cite("Y")?,
            predicate: cite("is usually developed with")?,
            object: cite("fatigue")?,
            relation: Relation::Sign,
            qualifiers: vec![qualifier(cue("usually").unwrap(), "usually")?],
        };
        c.check_source_review(&s)?;
        c.predicate = cite("feels")?;
        c.object = cite("weak")?;
        c.qualifiers[0] = qualifier(cue("usually").unwrap(), "In most cases")?;
        assert!(c.check_source_review(&s).is_err());
        c.qualifiers.push(qualifier(Detail::InheritedScope, "Y")?);
        c.check_source_review(&s)?;
        c.qualifiers.push(qualifier(cue("may").unwrap(), "may")?);
        assert!(c.check_source_review(&s).is_err());
        c.predicate = cite("may have")?;
        c.object = cite("chills")?;
        c.check_source_review(&s)?;
        c.qualifiers.remove(0);
        assert!(c.check_source_review(&s).is_err());
        Ok(())
    }

    #[test]
    fn comparisons_do_not_transfer_modality_or_drop_frequency_rank() -> Result<()> {
        let text = "É. Rain may cover hill and dale, in just the same way snow covers the valley. The most frequent cause of X is Y. In many cases X is accompanied by Z.";
        let (source, u) = fixture(text, "text", "X")?;
        let cite = |s: &str| {
            let start = text.find(s).unwrap();
            source.anchor(&u, start..start + s.len())
        };
        let mut c = Claim {
            subject: cite("snow")?,
            predicate: cite("covers")?,
            object: cite("the valley")?,
            relation: Relation::Outcome,
            qualifiers: vec![],
        };
        c.check_source_review(&source)?;
        c.qualifiers.push(Qualifier {
            detail: cue("may").unwrap(),
            target: Target::Subject,
            evidence: cite("may")?,
        });
        assert!(c.check_source_review(&source).is_err());
        c.relation = Relation::Resembles;
        c.subject = cite("Rain may cover hill and dale")?;
        c.predicate = cite("in just the same way")?;
        c.object = cite("snow covers the valley")?;
        c.check_source_review(&source)?;
        c.relation = Relation::AttributedCause;
        c.subject = cite("X")?;
        c.predicate = cite("cause of")?;
        c.object = cite("Y")?;
        c.qualifiers[0] = Qualifier {
            detail: cue("frequent").unwrap(),
            target: Target::Relation,
            evidence: cite("frequent")?,
        };
        assert!(c.check_source_review(&source).is_err());
        c.qualifiers[0].evidence = cite("most frequent")?;
        assert!(c.check_source_review(&source).is_err());
        c.qualifiers[0].detail = Detail::Degree;
        c.check_source_review(&source)?;
        c.qualifiers[0].detail = cue("frequent").unwrap();
        c.relation = Relation::Sign;
        let at = text.rfind('X').unwrap();
        c.subject = source.anchor(&u, at..at + 1)?;
        c.predicate = cite("is accompanied by")?;
        c.object = cite("Z")?;
        c.qualifiers[0].evidence = cite("In many cases")?;
        c.check_source_review(&source)?;
        c.qualifiers.clear();
        assert!(c.check_source_review(&source).is_err());
        Ok(())
    }

    #[test]
    fn a_hedged_rank_is_not_a_hedged_cause_or_an_absolute_rate() -> Result<()> {
        for rank in [
            "perhaps the most frequent",
            "probably the least frequent",
            "possibly more frequent",
        ] {
            let text = format!("É. But {rank} of the causes of X is Y.");
            let (source, unit) = fixture(&text, "text", "X")?;
            let cite = |s: &str| {
                let start = text.find(s).unwrap();
                source.anchor(&unit, start..start + s.len())
            };
            let mut c = Claim {
                subject: cite("X")?,
                predicate: cite("causes of")?,
                relation: Relation::AttributedCause,
                object: cite("Y")?,
                qualifiers: vec![Qualifier {
                    target: Target::Relation,
                    detail: Detail::Degree,
                    evidence: cite(rank)?,
                }],
            };
            assert!(c.check_source_review(&source).is_err());
            let (hedge, rest) = rank.split_once(' ').unwrap();
            c.qualifiers[0].evidence = cite(rest.trim_start_matches("the "))?;
            c.qualifiers[0].evidence.extend(cite("of the causes of X")?);
            assert!(c.check_source_review(&source).is_err());
            c.qualifiers.push(Qualifier {
                target: Target::Degree,
                detail: cue(hedge)
                    .unwrap_or(Detail::Modality(crate::graph::claims::Modality::Uncertain)),
                evidence: cite(hedge)?,
            });
            c.validate(&source)?;
            c.check_source_review(&source)?;
            assert!(!c.uncertain_link());
            c.qualifiers[0].target = Target::Object;
            assert!(c.validate(&source).is_err());
            c.qualifiers[0].target = Target::Relation;
            c.qualifiers[0].evidence.pop();
            assert!(c.check_source_review(&source).is_err());
            c.qualifiers[0].evidence.extend(cite("of the causes of X")?);
            c.qualifiers[1].target = Target::Relation;
            assert!(c.check_source_review(&source).is_err());
            c.qualifiers[0].detail = cue("frequent").unwrap();
            c.qualifiers[0].evidence = cite(rest.trim_start_matches("the "))?;
            assert!(c.check_source_review(&source).is_err());
        }
        Ok(())
    }

    #[test]
    fn a_rank_crossing_scans_requires_the_stated_comparison_and_antecedent() -> Result<()> {
        let text =
            "Several causes are named. Perhaps the most\nfrequent of those causes of X is Y.";
        let (source, unit) = pages(&text.lines().collect::<Vec<_>>(), "text", "X")?;
        let cite = |s: &str| {
            let start = text.find(s).unwrap();
            source.anchor(&unit, start..start + s.len())
        };
        let mut degree = cite("Several causes")?;
        degree.extend(cite("most\nfrequent")?);
        degree.extend(cite("of those causes")?);
        let mut c = Claim {
            relation: Relation::AttributedCause,
            subject: cite("X")?,
            predicate: cite("causes of")?,
            object: cite("Y")?,
            qualifiers: vec![
                Qualifier {
                    target: Target::Relation,
                    detail: Detail::Degree,
                    evidence: degree,
                },
                Qualifier {
                    target: Target::Degree,
                    detail: Detail::Modality(crate::graph::claims::Modality::Uncertain),
                    evidence: cite("Perhaps")?,
                },
            ],
        };
        c.validate(&source)?;
        c.check_source_review(&source)?;
        let mut missing = c.clone();
        missing.qualifiers[0].evidence.remove(0);
        assert!(missing.check_source_review(&source).is_err());
        c.qualifiers[1].evidence = cite("Several")?;
        assert!(c.check_source_review(&source).is_err());
        Ok(())
    }

    #[test]
    fn every_word_boundary_can_continue_a_sign() -> Result<()> {
        for sentence in [
            "Fever is usually absent in croup.",
            "Fever may be a symptom of croup.",
            "Croup often presents with fever.",
            "Croup may present with fever.",
        ] {
            for (at, _) in sentence.match_indices(' ') {
                let (source, unit) =
                    pages(&[&sentence[..at], &sentence[at + 1..]], "text", "Croup")?;
                let names = titles(std::slice::from_ref(&unit));
                let d = decide(&source, &unit, &names, "test")?;
                let Prediction::Complete(c) = d.prediction else {
                    panic!("{sentence} at {at}: {:?}", d.prediction);
                };
                assert!(c.subject[0].quote.eq_ignore_ascii_case("croup"));
                assert!(c.object[0].quote.eq_ignore_ascii_case("fever"));
                c.check_support(&source)?;
            }
        }
        Ok(())
    }

    #[test]
    fn split_cues_and_constructions_keep_raw_page_offsets() -> Result<()> {
        let (source, unit) = pages(
            &[
                "\u{2003}Fever\tis",
                "  usually\u{2002}absent",
                "in\tCrôup.  ",
            ],
            "text",
            "Crôup",
        )?;
        let names = titles(std::slice::from_ref(&unit));
        let d = decide(&source, &unit, &names, "test")?;
        let hit = d
            .candidates
            .iter()
            .find(|c| c.method == "predicate")
            .unwrap();
        assert_eq!(hit.evidence[0].quote, "absent");
        assert_eq!(hit.evidence[1].quote, "in");
        let Prediction::Complete(mut c) = d.prediction else {
            panic!("expected a qualified sign");
        };
        assert_eq!(c.object[0].span.start, 2);
        assert_eq!(c.subject[0].quote, "Crôup");
        assert_eq!(c.subject[0].span.scan, 3);
        assert_eq!(c.predicate[0].quote, "is");
        assert_eq!(c.predicate[1].quote, "  usually\u{2002}absent");
        assert_eq!(c.predicate[2].quote, "in");
        assert_eq!(c.qualifiers[0].evidence[0].quote, "usually");
        assert_eq!(c.qualifiers[1].evidence[0].quote, "absent");
        assert_eq!(c.qualifiers[1].evidence[0].span.start, 11);
        c.check_support(&source)?;
        let frequency = c.qualifiers.remove(0);
        assert!(c.check_support(&source).is_err());
        c.qualifiers[0] = frequency;
        assert!(c.check_support(&source).is_err());
        Ok(())
    }

    #[test]
    fn independent_signs_keep_their_occurrences_without_closing_the_unit() -> Result<()> {
        let (source, unit) = pages(
            &[
                "Croup presents with fever.\u{2003}Fever is usually",
                "absent in croup.",
            ],
            "text",
            "Croup",
        )?;
        let names = titles(std::slice::from_ref(&unit));
        let decision = decide(&source, &unit, &names, "test")?;
        assert!(matches!(
            decision.prediction,
            Prediction::Escalated("multiple_predicates")
        ));
        let anchor = |start, end| source.anchor(&unit, start..end);
        let sign = Claim {
            subject: anchor(0, 5)?,
            relation: Relation::Sign,
            predicate: anchor(6, 19)?,
            object: anchor(20, 25)?,
            qualifiers: vec![],
        };
        sign.check_support(&source)?;
        let text = source.text(&unit)?;
        let at = text.find("Fever").unwrap();
        let last = text.rfind("croup").unwrap();
        let mut negative = Claim {
            subject: anchor(last, last + 5)?,
            relation: Relation::Sign,
            predicate: anchor(at + 6, last - 1)?,
            object: anchor(at, at + 5)?,
            qualifiers: vec![
                Qualifier {
                    target: Target::Relation,
                    detail: cue("usually").unwrap(),
                    evidence: anchor(at + 9, at + 16)?,
                },
                Qualifier {
                    target: Target::Relation,
                    detail: cue("absent").unwrap(),
                    evidence: anchor(at + 17, at + 23)?,
                },
            ],
        };
        negative.check_support(&source)?;
        negative.object = sign.object;
        assert!(negative.check_support(&source).is_err());
        Ok(())
    }

    #[test]
    fn a_local_predicate_does_not_hide_unread_continuation_prose() -> Result<()> {
        let text = "Croup presents with fever.";
        let (source, unit) = fixture(text, "text", "Croup")?;
        let names = titles(std::slice::from_ref(&unit));
        let Prediction::Complete(c) = decide(&source, &unit, &names, "test")?.prediction else {
            panic!("expected a complete sign");
        };
        let (continued, _) = pages(&[text, "Except in infancy."], "text", "Croup")?;
        c.validate(&continued)?;
        assert!(c.check_support(&continued).is_err());
        assert!(c.check_source_review(&continued).is_err());
        let (sibling, _) = pages(&[text, "Fever is a symptom of influenza."], "text", "Croup")?;
        c.check_source_review(&sibling)?;
        assert!(c.check_support(&sibling).is_err());
        let (frequency, _) = pages(&[text, "Sometimes."], "text", "Croup")?;
        assert!(c.check_source_review(&frequency).is_err());
        Ok(())
    }

    #[test]
    fn incomplete_or_ambiguous_continuations_stay_in_review() -> Result<()> {
        for parts in [
            ["Fever is usually absent", "in croup except in infancy."],
            ["Croup presents with fever.", "Sometimes."],
            ["Croup presents", "with fever. Croup presents with cough."],
            ["Absent presents", "with rash."],
        ] {
            let article = if parts[0].starts_with("Absent") {
                "Absent"
            } else {
                "Croup"
            };
            let (source, unit) = pages(&parts, "text", article)?;
            let names = titles(std::slice::from_ref(&unit));
            let d = decide(&source, &unit, &names, "test")?;
            assert!(matches!(d.prediction, Prediction::Escalated(_)));
            assert_eq!(d.coverage[1].quote, parts[1]);
        }
        let (source, mut unit) = pages(&["Croup presents", "with fever."], "text", "Croup")?;
        let names = titles(std::slice::from_ref(&unit));
        let Prediction::Complete(c) = decide(&source, &unit, &names, "test")?.prediction else {
            panic!("expected a complete sign");
        };
        unit.unresolved.push("scope".into());
        source.db.execute(
            "UPDATE evidence SET record=?",
            [serde_json::to_string(&unit)?],
        )?;
        let names = titles(std::slice::from_ref(&unit));
        assert!(matches!(
            decide(&source, &unit, &names, "test")?.prediction,
            Prediction::Escalated(_)
        ));
        assert!(c.check_support(&source).is_err());
        unit.unresolved.clear();
        source.db.execute(
            "UPDATE evidence SET record=?",
            [serde_json::to_string(&unit)?],
        )?;
        unit.path[0] = "Other chapter".into();
        unit.id = "other".into();
        source.db.execute(
            "INSERT INTO evidence VALUES('unit','other',?)",
            [serde_json::to_string(&unit)?],
        )?;
        assert!(c.check_support(&source).is_err());
        Ok(())
    }

    #[test]
    fn two_locations_remain_candidates_not_an_identity() -> Result<()> {
        let (source, unit) = fixture("Hoarseness is a symptom of croup.", "text", "Croup")?;
        let (_, mut other) = fixture("Croup", "heading", "Croup")?;
        other.path[0] = "Another chapter".into();
        let units = [unit, other];
        let names = titles(&units);
        let decision = decide(&source, &units[0], &names, "test")?;
        assert_eq!(decision.prediction, Prediction::Escalated("ambiguous_name"));
        let hit = &decision.candidates[0];
        assert_eq!(hit.evidence[0].quote, "croup");
        assert_eq!(hit.locations.unwrap().len(), 2);
        Ok(())
    }

    #[test]
    fn common_subheadings_do_not_veto_structural_or_explicit_readings() -> Result<()> {
        for (text, role, article) in [
            ("Symptoms", "heading", "Symptoms"),
            ("Fever is a sign of croup.", "text", "Croup"),
        ] {
            let (source, unit) = fixture(text, role, article)?;
            let (_, mut a) = fixture(text, role, article)?;
            let (_, mut b) = fixture(text, role, article)?;
            a.path = vec![
                "A".into(),
                "Other".into(),
                if role == "heading" {
                    "Symptoms".into()
                } else {
                    "Fever".into()
                },
            ];
            b.path = a.path.clone();
            b.path[0] = "B".into();
            let units = [unit, a, b];
            let names = titles(&units);
            let d = decide(&source, &units[0], &names, "test")?;
            assert!(
                d.candidates
                    .iter()
                    .any(|c| c.locations.is_some_and(|p| p.len() > 1))
            );
            if role == "heading" {
                assert_eq!(d.prediction, Prediction::Empty("standalone_section_label"));
            } else {
                assert!(matches!(d.prediction, Prediction::Complete(_)));
            }
        }
        Ok(())
    }

    #[test]
    fn qualified_signs_preserve_frequency_absence_and_possibility() -> Result<()> {
        for (text, expected) in [
            (
                "Fever is usually absent in croup.",
                vec!["usually", "absent"],
            ),
            ("Croup often presents with fever.", vec!["often"]),
            ("Fever may be a symptom of croup.", vec!["may"]),
            ("Croup may present with fever.", vec!["may"]),
        ] {
            let (source, unit) = fixture(text, "text", "Croup")?;
            let names = titles(std::slice::from_ref(&unit));
            let d = decide(&source, &unit, &names, "test")?;
            let Prediction::Complete(c) = d.prediction else {
                panic!("{text}: {:?}", d.prediction)
            };
            assert_eq!(c.subject[0].quote.to_ascii_lowercase(), "croup");
            assert_eq!(
                c.qualifiers
                    .iter()
                    .map(|q| q.evidence[0].quote.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            assert!(c.qualifiers.iter().all(|q| q.target == Target::Relation));
        }
        Ok(())
    }

    #[test]
    fn complete_sign_uses_occurrence_not_sentence_direction() -> Result<()> {
        for text in [
            "Hoarseness is a symptom of croup.",
            "Croup presents with hoarseness.",
        ] {
            let (source, unit) = fixture(text, "text", "Croup")?;
            let names = titles(std::slice::from_ref(&unit));
            let decision = decide(&source, &unit, &names, "test")?;
            let Prediction::Complete(c) = decision.prediction else {
                panic!("expected complete proposal")
            };
            assert_eq!(c.relation, Relation::Sign);
            assert!(c.subject[0].quote.eq_ignore_ascii_case("croup"));
            assert!(c.object[0].quote.eq_ignore_ascii_case("hoarseness"));
            assert_eq!(
                c.object[0].span.start,
                1 + text.to_ascii_lowercase().find("hoarseness").unwrap()
            );
        }
        Ok(())
    }

    #[test]
    fn only_structural_label_is_empty_not_unsupported_prose() -> Result<()> {
        let (source, unit) = fixture("Croup", "heading", "Croup")?;
        let names = titles(std::slice::from_ref(&unit));
        assert_eq!(
            decide(&source, &unit, &names, "test")?.prediction,
            Prediction::Empty("standalone_section_label")
        );
        for text in [
            "Croup",
            "Hoarseness may be mistaken for croup.",
            "Croup presents with cough and rash.",
            "Croup presents with cough. Except in infants.",
            "Croup presents with cough. Croup presents with rash.",
            "Hoarseness is usually absent in croup except in infancy.",
            "Croup possibly but not usually presents with cough.",
            "Croup may presents with cough.",
            "Hoarseness is never absent in croup.",
        ] {
            let (source, unit) = fixture(text, "text", "Croup")?;
            let names = titles(std::slice::from_ref(&unit));
            let decision = decide(&source, &unit, &names, "test")?;
            assert!(matches!(decision.prediction, Prediction::Escalated(_)));
            assert_eq!(decision.coverage[0].quote, text);
        }
        Ok(())
    }

    #[test]
    fn failed_support_check_escalates() -> Result<()> {
        let (source, unit) = fixture("Absent presents with rash.", "text", "Absent")?;
        let names = titles(std::slice::from_ref(&unit));
        assert_eq!(
            decide(&source, &unit, &names, "test")?.prediction,
            Prediction::Escalated("failed_claim_checks")
        );
        Ok(())
    }

    #[test]
    fn missing_inventory_row_or_piece_is_fatal() -> Result<()> {
        let (source, unit) = fixture("Croup", "heading", "Croup")?;
        let units = [unit];
        let names = titles(&units);
        let mut inventory = Inventory {
            book_sha256: String::new(),
            revision: String::new(),
            selection_sha256: String::new(),
            scoring_sha256: String::new(),
            sections: vec![Section {
                split: "test".into(),
                article: ["Chapter".into(), "Croup".into()],
                units: vec![],
            }],
        };
        assert!(decisions(&source, &units, &inventory, &names).is_err());
        inventory.sections[0].units.push(FrozenUnit {
            id: "u".into(),
            path: units[0].path.clone(),
            pieces: json!([]),
        });
        assert!(decisions(&source, &units, &inventory, &names).is_err());
        Ok(())
    }
}

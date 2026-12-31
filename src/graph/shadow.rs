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
const RULES: &str = "shadow:2/structure:1/lexical:2/constructions:2/support:2";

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
    text.match_indices(term).filter_map(move |(start, hit)| {
        let end = start + hit.len();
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
    let text = source.text(unit)?.to_ascii_lowercase(); // byte offsets unchanged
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
    let prediction = predict(source, unit, &text, &candidates)?;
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

fn predict(
    source: &Source,
    unit: &Unit,
    text: &str,
    candidates: &[Candidate<'_>],
) -> Result<Prediction> {
    use Prediction::*;
    if !unit.scoped || !unit.unresolved.is_empty() || unit.pieces.len() != 1 {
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
    let mut predicates = candidates.iter().filter(|c| c.method == "predicate");
    if predicates.next().is_none() {
        return Ok(Escalated("unsupported_construction"));
    }
    if predicates.next().is_some() {
        return Ok(Escalated("multiple_predicates"));
    }
    let Some(sentence) = line.strip_suffix('.') else {
        return Ok(Escalated("uncovered_text"));
    };
    // Only consume an expression with two explicit endpoints and no residual
    // prose. An ambiguous title elsewhere in the article is not a failed parse.
    let Some((left, rest)) = sentence.split_once(' ') else {
        return Ok(Escalated("uncovered_text"));
    };
    let Some((predicate, right)) = rest.rsplit_once(' ') else {
        return Ok(Escalated("uncovered_text"));
    };
    let Some(&(construction, inverse)) = CONSTRUCTIONS.iter().find(|(s, _)| predicate.ends_with(s))
    else {
        return Ok(Escalated("uncovered_text"));
    };
    let (condition, sign) = if inverse {
        (right, left)
    } else {
        (left, right)
    };
    if !SIGNS.contains(&sign)
        || !condition.chars().all(char::is_alphabetic)
        || condition == sign
        || !unit
            .path
            .get(1)
            .is_some_and(|title| title.eq_ignore_ascii_case(condition))
    {
        return Ok(Escalated("uncovered_text_or_role"));
    }
    let offset = text.len() - text.trim_start().len();
    let first = source.anchor(unit, offset..offset + left.len())?;
    let end = offset + sentence.len();
    let last = source.anchor(unit, end - right.len()..end)?;
    let (subject, object) = if inverse {
        (last, first)
    } else {
        (first, last)
    };
    // Distinct chapter/article destinations at the actual condition occurrence
    // still require disambiguation. Repeated subheadings never establish identity.
    if candidates.iter().any(|candidate| {
        candidate.evidence == subject
            && candidate.locations.is_some_and(|paths| {
                let mut articles = paths.iter().filter(|path| path.len() == 2);
                articles.next().is_some() && articles.next().is_some()
            })
    }) {
        return Ok(Escalated("ambiguous_name"));
    }
    let start = offset + left.len() + 1;
    let Some(qualifiers) = sign_qualifiers(source, unit, predicate, start, construction, inverse)?
    else {
        return Ok(Escalated("uncovered_text_or_role"));
    };
    let claim = Claim {
        subject,
        relation: Relation::Sign,
        predicate: source.anchor(unit, start..start + predicate.len())?,
        object,
        qualifiers,
    };
    if claim
        .validate(source)
        .and_then(|_| claim.check_support(source))
        .is_err()
    {
        return Ok(Escalated("failed_claim_checks"));
    }
    Ok(Complete(claim))
}

fn sign_qualifiers(
    source: &Source,
    unit: &Unit,
    predicate: &str,
    start: usize,
    construction: &str,
    inverse: bool,
) -> Result<Option<Vec<Qualifier>>> {
    let prefix = &predicate[..predicate.len() - construction.len()];
    let modifier = match (inverse, construction, prefix) {
        (true, _, "is ") | (false, "presents with", "") => None,
        (true, _, "may be ") | (false, "present with", "may ") => Some(("may", 0, true)),
        (true, _, p) if p.starts_with("is ") && p.ends_with(' ') => {
            Some((&p[3..p.len() - 1], 3, false))
        }
        (false, "presents with", p) if p.ends_with(' ') => Some((&p[..p.len() - 1], 0, false)),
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
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE page(scan,body); CREATE TABLE evidence(kind,key,record);")?;
        db.execute("INSERT INTO page VALUES(1,?)", [format!("æ{text}")])?;
        let unit: Unit = serde_json::from_value(json!({
            "id":"u","role":role,"scoped":true,"unresolved":[],"path":["Chapter",article],
            "pieces":[{"passage":"p","segment":1,"span":{"scan":1,"start":1,"end":1+text.chars().count()}}]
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

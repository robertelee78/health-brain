//! The pinned edition has 72 index and 34 glossary pieces, not one piece
//! per entry. Use original page coordinates, including repeated headwords.
use super::*;
use crate::{anchors::Slice, graph::cards};

pub(super) struct Entry<'a> {
    pub(super) piece: usize,
    pub(super) span: Slice,
    record: Option<&'a str>,
    reason: Option<&'a str>,
    withheld: Option<&'a str>,
}

impl Entry<'_> {
    pub(super) fn key(&self) -> String {
        format!("entry:{}:{}:{}", self.piece, self.span.start, self.span.end)
    }

    pub(super) fn unresolved(&self) -> bool {
        self.record.is_none() && self.reason.is_none() && self.withheld.is_none()
    }
}

#[derive(Default, Serialize)]
pub(super) struct Summary<'a> {
    resolved: usize,
    reviewed_reason: usize,
    withheld_dispute: usize,
    unresolved: usize,
    citations: Vec<Citation<'a>>,
}

#[derive(Serialize)]
struct Citation<'a> {
    unit: &'a str,
    passage: &'a str,
    span: Slice,
    disposition: &'static str,
    reference: Option<&'a str>,
}

impl<'a> Summary<'a> {
    pub(super) fn add(&mut self, unit: &'a Unit, entry: Entry<'a>) {
        let (disposition, reference) = if let Some(id) = entry.withheld {
            self.withheld_dispute += 1;
            ("withheld_dispute", Some(id))
        } else if let Some(id) = entry.record {
            self.resolved += 1;
            ("resolved", Some(id))
        } else if let Some(key) = entry.reason {
            self.reviewed_reason += 1;
            ("reviewed_reason", Some(key))
        } else {
            self.unresolved += 1;
            ("unresolved", None)
        };
        self.citations.push(Citation {
            unit: &unit.id,
            passage: &unit.pieces[entry.piece].passage,
            span: entry.span,
            disposition,
            reference,
        });
    }
}

fn reference(unit: &Unit) -> bool {
    matches!(unit.role.as_str(), "index" | "glossary")
}

// Running heads and column labels appear both alone and after a page number.
fn column_label(line: &str) -> bool {
    let mut words = line.trim_end_matches('.').split_whitespace();
    words
        .next_back()
        .is_some_and(|w| w.eq_ignore_ascii_case("page"))
        && words.all(|w| {
            w.trim_end_matches('.').eq_ignore_ascii_case("index")
                || w.chars().all(|c| c.is_ascii_digit())
        })
}

// A second headword may be printed inline after the previous definition.
fn inline_headword(text: &str) -> Option<usize> {
    text.match_indices(". ").find_map(|(i, _)| {
        let (term, _) = text[i + 2..].split_once(',')?;
        (!term.is_empty() && term.chars().all(char::is_uppercase)).then_some(i + 2)
    })
}

pub(super) fn inventory<'a>(unit: &Unit, pieces: &[Evidence]) -> Result<Vec<Entry<'a>>> {
    let mut rows: Vec<Entry> = Vec::new();
    if !reference(unit) {
        return Ok(rows);
    }
    ensure!(pieces.len() == unit.pieces.len(), "missing reference piece");
    let mut in_note = false;
    for (piece, evidence) in pieces.iter().enumerate() {
        let mut offset = evidence.span.start;
        for raw in evidence.quote.split_inclusive('\n') {
            let mut start = offset + raw.chars().take_while(|c| c.is_whitespace()).count();
            offset += raw.chars().count();
            let mut text = raw.trim();
            if text.is_empty() {
                continue;
            }
            if unit.role == "index" {
                if column_label(text) {
                    continue;
                }
                if let Some(prefix) = text.strip_suffix(" Page") {
                    text = prefix.trim_end();
                }
                // A wrapped list of page references is still the preceding
                // entry. Ditto marks with a new subheading start a new one.
                if !text.chars().any(char::is_alphabetic)
                    && let Some(last) = rows.last_mut().filter(|r| r.piece == piece)
                {
                    last.span.end = start + text.chars().count();
                    continue;
                }
            } else {
                // The glossary begins with a two-paragraph editorial note,
                // not a headword. It remains subject to ordinary piece review.
                let first = text.split_whitespace().next().unwrap();
                in_note =
                    first.contains(".—") || (in_note && first.chars().any(char::is_lowercase));
                if in_note {
                    continue;
                }
            }
            loop {
                let next = if unit.role == "glossary" {
                    inline_headword(text)
                } else {
                    None
                };
                let part = text[..next.unwrap_or(text.len())].trim_end();
                let end = start + part.chars().count();
                rows.push(Entry {
                    piece,
                    span: Slice {
                        scan: evidence.span.scan,
                        start,
                        end,
                    },
                    record: None,
                    reason: None,
                    withheld: None,
                });
                let Some(i) = next else { break };
                start = end + 1;
                text = &text[i..];
            }
        }
    }
    Ok(rows)
}

// Replayed proofs have already checked exact quotes, unit membership and
// independent findings. Never credit a whole-column citation to every row.
fn bind<'a>(
    rows: &mut [Entry<'a>],
    unit: &Unit,
    audit: &'a Value,
    admitted: impl Fn(&str) -> bool,
    withheld: &BTreeSet<String>,
) -> Result<()> {
    let mut spans = Vec::new();
    let mut visit = |value: &Value, mark: &mut dyn FnMut(&mut Entry<'a>, Slice)| -> Result<()> {
        spans.clear();
        cards::collect(value, &mut spans)?;
        for e in &spans {
            if e.unit != unit.id || e.quote.trim().is_empty() {
                continue;
            }
            let s = e.span;
            let at = rows.partition_point(|r| (r.span.scan, r.span.end) <= (s.scan, s.start));
            if let Some(row) = rows.get_mut(at)
                && row.span.scan == s.scan
                && row.span.start <= s.start
                && s.end <= row.span.end
            {
                mark(row, s);
            }
        }
        Ok(())
    };
    for field in [
        "verified",
        "model_verified",
        "human_adjudicated",
        "corroborated_corrections",
    ] {
        if let Some(records) = audit[field].as_object() {
            for (id, value) in records {
                if withheld.contains(id) {
                    visit(value, &mut |row, _| row.withheld = Some(id))?;
                } else if admitted(id) {
                    visit(value, &mut |row, _| row.record = Some(id))?;
                }
            }
        }
    }
    if let Some(excluded) = audit["withheld_dispute"].as_object() {
        for id in excluded.keys() {
            let pair = &audit["original"]["disputed"][id];
            visit(pair, &mut |row, _| row.withheld = Some(id))?;
        }
    }
    if audit["method"] == readings::SOURCE_METHOD
        && let Some(decisions) = audit["decisions"].as_object()
    {
        for (key, item) in decisions {
            if matches!(
                item["disposition"].as_str(),
                Some("rejected" | "source_indeterminate" | "no_relevant_assertion")
            ) && item["evidence"].as_array().is_some_and(|e| e.len() == 1)
            {
                let mut conflict = false;
                visit(&item["evidence"], &mut |row, span| {
                    if span == row.span {
                        conflict = row.record.is_some() || row.withheld.is_some();
                        row.reason = Some(key);
                    }
                })?;
                ensure!(
                    !conflict || !key.starts_with("entry:"),
                    "contradictory reference disposition: {key}"
                );
            }
        }
    }
    Ok(())
}

pub(super) fn account<'a>(
    source: &Source,
    unit: &Unit,
    audit: &'a Value,
    manifest: &Manifest,
) -> Result<Vec<Entry<'a>>> {
    if !reference(unit) {
        return Ok(Vec::new());
    }
    let mut rows = inventory(unit, &source.evidence(&unit.id)?)?;
    bind(
        &mut rows,
        unit,
        audit,
        |id| manifest.records.contains_key(id),
        &manifest.withheld_dependents,
    )?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(role: &str, text: &str) -> Result<(Unit, Evidence)> {
        let evidence = Evidence {
            revision: "book".into(),
            unit: "column".into(),
            span: Slice {
                scan: 1,
                start: 10,
                end: 10 + text.chars().count(),
            },
            quote: text.into(),
        };
        let unit = serde_json::from_value(json!({
            "id":"column","role":role,"path":[],"scoped":true,"unresolved":[],
            "pieces":[{"passage":"column-passage","segment":1,"span":evidence.span}]
        }))?;
        Ok((unit, evidence))
    }

    #[test]
    fn printed_reference_boundaries_use_page_characters() -> Result<()> {
        let (u, p) = fixture("index", "Page.\nÆon 2,\n 3\n\" later 4\nÆon 5")?;
        assert_eq!(
            entry_keys(&u, &[p])?,
            ["entry:0:16:25", "entry:0:26:35", "entry:0:36:41"]
        );
        let (u, p) = fixture(
            "glossary",
            "NOTE.—Preface\nSome words\nÆ. A. TERM, B.\nZ. C.",
        )?;
        assert_eq!(
            entry_keys(&u, &[p])?,
            ["entry:0:35:40", "entry:0:41:49", "entry:0:50:55"]
        );
        Ok(())
    }

    #[test]
    fn each_occurrence_needs_its_own_proof() -> Result<()> {
        let (u, p) = fixture("index", "A 1\nA 1\nB 2")?;
        let cite = |start: usize, quote: &str| {
            json!({"unit":"column","revision":"book","quote":quote,
                "span":{"scan":1,"start":start,"end":start+quote.chars().count()}})
        };
        let mut audit = json!({
            "method":readings::SOURCE_METHOD,
            "human_adjudicated":{
                "claim:a":{"subject":[cite(10, "A")]},
                "claim:removed":{"subject":[cite(14, "A")]}
            },
            "decisions":{"piece:0":{"disposition":"no_relevant_assertion","evidence":[p]}},
            "withheld_dispute":{"claim:b":"qualifier"},
            "original":{"disputed":{"claim:b":[null,{"predicate":[cite(18, "B")]}]}}
        });
        {
            let mut rows = inventory(&u, std::slice::from_ref(&p))?;
            let withheld = BTreeSet::from(["claim:removed".to_string()]);
            bind(&mut rows, &u, &audit, |id| id != "claim:removed", &withheld)?;
            assert_eq!(rows[0].record, Some("claim:a"));
            assert_eq!(rows[1].withheld, Some("claim:removed"));
            assert_eq!(rows[2].withheld, Some("claim:b"));
            let mut rows = inventory(&u, std::slice::from_ref(&p))?;
            bind(
                &mut rows,
                &u,
                &audit,
                |id| id != "claim:removed",
                &BTreeSet::new(),
            )?;
            assert!(rows[1].unresolved());
        }
        audit["decisions"]["entry:0:14:17"] =
            json!({"disposition":"source_indeterminate","evidence":[cite(14, "A 1")]});
        let mut rows = inventory(&u, std::slice::from_ref(&p))?;
        bind(
            &mut rows,
            &u,
            &audit,
            |id| id != "claim:removed",
            &BTreeSet::new(),
        )?;
        let mut totals = Summary::default();
        for row in rows {
            totals.add(&u, row);
        }
        assert_eq!(
            (
                totals.resolved,
                totals.reviewed_reason,
                totals.withheld_dispute
            ),
            (1, 1, 1)
        );
        assert_eq!(totals.citations[2].passage, "column-passage");
        assert_eq!(totals.citations[2].reference, Some("claim:b"));
        let mut rows = inventory(&u, &[p])?;
        assert!(bind(&mut rows, &u, &audit, |_| true, &BTreeSet::new()).is_err());
        Ok(())
    }
}

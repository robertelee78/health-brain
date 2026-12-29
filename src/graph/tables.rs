use super::{Evidence, Slice, Source, Unit};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

/// A new printed header starts a part, not necessarily a new logical table.
/// Row and column references are zero-based within the enclosing row and part.
#[derive(Serialize)]
pub(crate) struct Table {
    id: String,
    section_heading: Option<Heading>,
    caption: Option<Evidence>,
    parts: Vec<Part>,
    notes: Vec<Note>,
}

// Printed headings excluded from ADR-001 units have their own ledger identity.
#[derive(Clone, Serialize)]
struct Heading {
    residual: String,
    revision: String,
    span: Slice,
    quote: String,
}

#[derive(Serialize)]
struct Part {
    header: Evidence,
    columns: Vec<Column>,
    rows: Vec<Row>,
}

#[derive(Serialize)]
struct Column {
    label: Option<Evidence>,
    note: Option<Evidence>,
}

#[derive(Serialize)]
struct Row {
    evidence: Evidence,
    cells: Vec<Cell>,
}

#[derive(Serialize)]
struct Cell {
    evidence: Option<Evidence>,
    column: usize,
    row_header: Option<usize>,
    scope: Scope,
    reviews: Vec<ScopeReview>,
}

#[derive(Serialize)]
struct Note {
    evidence: Evidence,
    // Adjacent directions may contain restrictions. Proximity alone is not
    // evidence that a particular restriction applies to any particular cell.
    kind: NoteKind,
}

#[derive(Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum NoteKind {
    Explicit,
    FollowingContext,
}

#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
enum Scope {
    Withheld,
    Disputed,
    ReviewedLinksOnly,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Role {
    Population,
    Unit,
    Exception,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Decision {
    Supported,
    Disputed,
}

/// Structural reviews do not confer independent verification on a claim.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScopeReview {
    cell: Evidence,
    role: Role,
    support: Evidence,
    reviewer: String,
    decision: Decision,
}

pub(crate) fn build(source: &Source, units: &[Unit]) -> Result<Vec<Table>> {
    build_with_reviews(source, units, &[])
}

pub(crate) fn build_with_reviews(
    source: &Source,
    units: &[Unit],
    reviews: &[ScopeReview],
) -> Result<Vec<Table>> {
    let headings = headings(source)?;
    let mut tables: Vec<Table> = Vec::new();
    let mut previous_path = None;
    let mut adjacent = false;
    let mut after_note = false;
    let mut caption: Option<Evidence> = None;
    for unit in units {
        if previous_path != Some(&unit.path) {
            adjacent = false;
            // A printed subheading can fall between an explicit introduction
            // and the grid. Never transfer a generic colon across that boundary.
            if !caption
                .as_ref()
                .is_some_and(|c| c.quote.contains("following table"))
            {
                caption = None;
            }
            previous_path = Some(&unit.path);
            after_note = false;
        }
        let text = source.text(unit)?;
        if !adjacent
            && !after_note
            && !text.contains('|')
            && !text.trim_end().ends_with(':')
            && !text
                .lines()
                .next_back()
                .is_some_and(|s| s.starts_with("Table"))
        {
            caption = None;
            continue;
        }
        let mut offset = 0;
        let mut lines = text
            .split_inclusive('\n')
            .map(|raw| {
                let line = raw.trim();
                let start = offset + raw.len() - raw.trim_start().len();
                offset += raw.len();
                (start, line)
            })
            .peekable();
        while let Some((start, line)) = lines.next() {
            if line.is_empty() {
                continue;
            }
            let anchor = || -> Result<Evidence> {
                // Piece boundaries introduce newlines, so a line belongs to one piece.
                source
                    .anchor(unit, start..start + line.len())?
                    .pop()
                    .context("empty table line")
            };
            if !line.starts_with('|') || !line.ends_with('|') || line.len() < 2 {
                let explicit = line.starts_with(['†', '‡'])
                    || line.starts_with("* ")
                    || line.starts_with("Note:")
                    || line.starts_with("Note.")
                    || line.starts_with("Exception:");
                after_note = explicit && (adjacent || after_note);
                if let Some(table) = tables.last_mut()
                    && (adjacent || after_note)
                    && (explicit
                        || table
                            .parts
                            .last()
                            .unwrap()
                            .rows
                            .last()
                            .is_some_and(|r| r.evidence.unit == unit.id))
                {
                    table.notes.push(Note {
                        evidence: anchor()?,
                        kind: if explicit {
                            NoteKind::Explicit
                        } else {
                            NoteKind::FollowingContext
                        },
                    });
                }
                let introduces =
                    line.ends_with(':') || line.starts_with("Table ") || line.starts_with("Table:");
                caption = if !explicit && introduces {
                    Some(anchor()?)
                } else {
                    None
                };
                adjacent = false;
                continue;
            }
            after_note = false;
            let evidence = anchor()?;
            if let Some((_, rule)) = lines.peek().copied().filter(|(_, s)| separator(s)) {
                lines.next();
                let columns = fields(&evidence).map(column).collect::<Vec<_>>();
                ensure!(
                    columns.len() == rule.matches('|').count() - 1,
                    "table header width mismatch"
                );
                let repeated = adjacent
                    && tables.last().is_some_and(|t| {
                        let previous = t.parts.last().unwrap();
                        previous
                            .rows
                            .last()
                            .is_some_and(|row| row.evidence.span.scan + 1 == evidence.span.scan)
                            && same_labels(&previous.columns, &columns)
                    });
                if !repeated {
                    let end = headings.partition_point(|h| {
                        (h.span.scan, h.span.end) <= (evidence.span.scan, evidence.span.start)
                    });
                    let section_heading = headings[..end]
                        .last()
                        .filter(|h| {
                            unit.path.last().is_some_and(|name| {
                                h.quote
                                    .trim_start_matches('#')
                                    .trim()
                                    .trim_end_matches('.')
                                    .eq_ignore_ascii_case(name)
                            })
                        })
                        .cloned();
                    tables.push(Table {
                        id: format!(
                            "{}:table:{}:{}",
                            unit.id, evidence.span.scan, evidence.span.start
                        ),
                        section_heading,
                        caption: caption.take(),
                        parts: Vec::new(),
                        notes: Vec::new(),
                    });
                }
                tables.last_mut().unwrap().parts.push(Part {
                    header: evidence,
                    columns,
                    rows: Vec::new(),
                });
                adjacent = true;
            } else {
                ensure!(adjacent, "table row without a header in {}", unit.id);
                let part = tables.last_mut().unwrap().parts.last_mut().unwrap();
                let mut cells = fields(&evidence)
                    .enumerate()
                    .map(|(column, evidence)| Cell {
                        evidence,
                        column,
                        row_header: None,
                        scope: Scope::Withheld,
                        reviews: Vec::new(),
                    })
                    .collect::<Vec<_>>();
                ensure!(
                    cells.len() == part.columns.len(),
                    "table row width mismatch in {}",
                    unit.id
                );
                bind_row_headers(&part.columns, &mut cells);
                part.rows.push(Row { evidence, cells });
            }
        }
    }
    for table in &tables {
        ensure!(
            table.parts.iter().all(|p| !p.rows.is_empty()),
            "empty table part in {}",
            table.id
        );
    }
    for review in reviews {
        validate_link(source, &mut tables, review)?;
    }
    Ok(tables)
}

fn headings(source: &Source) -> Result<Vec<Heading>> {
    let mut statement = source.db.prepare(
        "SELECT key, record->>'$.span.scan', record->>'$.span.start', record->>'$.span.end'
         FROM evidence WHERE kind='residual' AND record->>'$.kind'='heading' ORDER BY 2,3",
    )?;
    let mut rows = statement.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let span = Slice {
            scan: row.get(1)?,
            start: row.get(2)?,
            end: row.get(3)?,
        };
        result.push(Heading {
            residual: row.get(0)?,
            revision: source.revision.clone(),
            span,
            quote: source.quote(span)?,
        });
    }
    Ok(result)
}

fn separator(line: &str) -> bool {
    line.strip_prefix('|')
        .and_then(|s| s.strip_suffix('|'))
        .is_some_and(|s| {
            s.split('|').all(|field| {
                let rule = field.trim().trim_matches(':');
                rule.len() >= 3 && rule.bytes().all(|b| b == b'-')
            })
        })
}

fn fragment(parent: &Evidence, start: usize, text: &str) -> Evidence {
    Evidence {
        unit: parent.unit.clone(),
        revision: parent.revision.clone(),
        span: Slice {
            scan: parent.span.scan,
            start,
            end: start + text.chars().count(),
        },
        quote: text.to_owned(),
    }
}

fn fields(line: &Evidence) -> impl Iterator<Item = Option<Evidence>> {
    let mut pos = line.span.start + 1;
    line.quote[1..line.quote.len() - 1]
        .split('|')
        .map(move |raw| {
            let text = raw.trim();
            let start = pos + raw.chars().take_while(|c| c.is_whitespace()).count();
            pos += raw.chars().count() + 1;
            (!text.is_empty()).then(|| fragment(line, start, text))
        })
}

fn column(mut label: Option<Evidence>) -> Column {
    let mut note = None;
    if let Some(header) = &mut label
        && let Some((title, rest)) = header.quote.split_once(". ")
        && (rest.contains("see page ") || rest.starts_with("Note:") || rest.starts_with("Except "))
    {
        let end = header.span.start + title.chars().count() + 1;
        note = Some(fragment(header, end + 1, rest));
        header.span.end = end;
        header.quote.truncate(title.len() + 1);
    }
    Column { label, note }
}

fn same_labels(previous: &[Column], next: &[Column]) -> bool {
    fn labels(c: &Column) -> Option<&str> {
        c.label.as_ref().map(|e| e.quote.as_str())
    }
    previous.iter().all(|c| c.label.is_some())
        && previous.iter().map(labels).eq(next.iter().map(labels))
}

fn bind_row_headers(columns: &[Column], cells: &mut [Cell]) {
    // The edition also has parallel comparisons (each column stands alone),
    // and unlabeled four-column tables with two independent label/value pairs.
    let blank = columns.iter().all(|c| c.label.is_none());
    let first_is_key = columns[0].label.as_ref().is_none_or(|e| {
        e.quote
            .trim_end_matches('.')
            .split_whitespace()
            .next_back()
            .is_some_and(|w| {
                ["name", "item", "medicine", "age"]
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case(w))
            })
    });
    if first_is_key {
        let width = if blank && cells.len() == 4 {
            2
        } else {
            cells.len()
        };
        for group in cells.chunks_mut(width) {
            if group[0].evidence.is_some() {
                let key = group[0].column;
                for value in &mut group[1..] {
                    value.row_header = Some(key);
                }
            }
        }
    }
}

fn contains(container: &Evidence, support: &Evidence) -> bool {
    container.unit == support.unit
        && container.span.scan == support.span.scan
        && container.span.start <= support.span.start
        && support.span.end <= container.span.end
}

fn validate_link(source: &Source, tables: &mut [Table], review: &ScopeReview) -> Result<()> {
    ensure!(!review.reviewer.trim().is_empty(), "missing table reviewer");
    source.verify(std::slice::from_ref(&review.support))?;
    // Exact cell equality binds both its edition and its literal text. Support
    // can be a narrower span, but never a header from a different printed part.
    for table in tables {
        for part in &mut table.parts {
            for index in 0..part.rows.len() {
                let row = &part.rows[index];
                let Some(column) = row
                    .cells
                    .iter()
                    .position(|c| c.evidence.as_ref() == Some(&review.cell))
                else {
                    continue;
                };
                let header = &part.columns[column];
                let in_support = |e: &Evidence| contains(e, &review.support);
                let row_key = row.cells[column]
                    .row_header
                    .and_then(|i| row.cells[i].evidence.as_ref());
                let allowed = header.label.as_ref().is_some_and(in_support)
                    || row_key.is_some_and(in_support)
                    || table.caption.as_ref().is_some_and(in_support)
                    || match review.role {
                        Role::Population => false,
                        Role::Exception => {
                            header.note.as_ref().is_some_and(in_support)
                                || table.notes.iter().any(|n| in_support(&n.evidence))
                                || in_support(&review.cell)
                        }
                        Role::Unit => {
                            // A separate unit column, or a ditto mark referring
                            // to a preceding value, still needs explicit review.
                            row.cells.iter().any(|other| {
                                other.column != column
                                    && row_key.is_some()
                                    && other.row_header == row.cells[column].row_header
                                    && other.evidence.as_ref().is_some_and(in_support)
                            }) || (review.cell.quote.contains(['"', '〃', '”'])
                                && part.rows[..index].iter().any(|prior| {
                                    prior.cells[column]
                                        .evidence
                                        .as_ref()
                                        .is_some_and(in_support)
                                }))
                        }
                    };
                ensure!(allowed, "scope evidence outside applicable table context");
                let cell = &mut part.rows[index].cells[column];
                ensure!(
                    !cell.reviews.iter().any(|r| {
                        r.role == review.role
                            && r.reviewer == review.reviewer
                            && r.support == review.support
                    }),
                    "duplicate table scope review"
                );
                let disputed = review.decision == Decision::Disputed
                    || cell.reviews.iter().any(|r| {
                        r.role == review.role
                            && r.role != Role::Exception
                            && r.support != review.support
                    });
                if disputed {
                    cell.scope = Scope::Disputed;
                } else if cell.scope != Scope::Disputed {
                    cell.scope = Scope::ReviewedLinksOnly;
                }
                cell.reviews.push(review.clone());
                cell.reviews.sort_unstable_by(|a, b| {
                    let position = |s: Slice| (s.scan, s.start, s.end);
                    (&a.role, position(a.support.span), &a.reviewer).cmp(&(
                        &b.role,
                        position(b.support.span),
                        &b.reviewer,
                    ))
                });
                return Ok(());
            }
        }
    }
    anyhow::bail!("unknown or changed table cell")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::Piece;
    use rusqlite::Connection;

    fn fixture(pages: &[&str]) -> Result<(Source, Vec<Unit>)> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE page(scan,body); CREATE TABLE evidence(kind,key,record);")?;
        let mut units = Vec::new();
        for (i, body) in pages.iter().enumerate() {
            let scan = i + 1;
            db.execute(
                "INSERT INTO page VALUES (?,?)",
                rusqlite::params![scan, body],
            )?;
            let unit = Unit {
                id: format!("unit-{scan}"),
                path: vec!["Medicines".into()],
                role: "text".into(),
                unresolved: vec![],
                scoped: true,
                pieces: vec![Piece {
                    passage: format!("p-{scan}"),
                    segment: 1,
                    span: Slice {
                        scan,
                        start: 0,
                        end: body.chars().count(),
                    },
                }],
            };
            db.execute(
                "INSERT INTO evidence VALUES ('unit',?,?)",
                [&unit.id, &serde_json::to_string(&unit)?],
            )?;
            units.push(unit);
        }
        Ok((
            Source {
                db,
                revision: "r".into(),
            },
            units,
        ))
    }

    #[test]
    fn repeated_headers_keep_local_notes_and_scalar_anchors() -> Result<()> {
        let (source, units) = fixture(&[
            "Table of substances:\n| Name | Dose for adults. For infants see page 1. |\n|---|---|\n| Æther | ½ grain |",
            "| Name | Dose for adults. For infants see page [illegible] |\n|---|---|\n| Écorce | ⅓ grain |\nNote: Except on Sundays.",
        ])?;
        let tables = build(&source, &units)?;
        let [table] = tables.as_slice() else {
            panic!("expected one continued table")
        };
        let [first, second] = table.parts.as_slice() else {
            panic!("missing repeated header")
        };
        assert_eq!(
            table.caption.as_ref().unwrap().quote,
            "Table of substances:"
        );
        assert_eq!(table.notes[0].evidence.quote, "Note: Except on Sundays.");
        let note = second.columns[1].note.as_ref().unwrap();
        assert_eq!(note.quote, "For infants see page [illegible]");
        let value = &second.rows[0].cells[1];
        assert_eq!(value.row_header, Some(0));
        assert_eq!(value.scope, Scope::Withheld);
        let cell = value.evidence.as_ref().unwrap();
        assert_eq!(cell.quote, "⅓ grain");
        source.verify(&[cell.clone(), note.clone()])?;
        let mut review = ScopeReview {
            cell: cell.clone(),
            role: Role::Population,
            support: first.columns[1].label.clone().unwrap(),
            reviewer: "reader".into(),
            decision: Decision::Supported,
        };
        assert!(build_with_reviews(&source, &units, std::slice::from_ref(&review)).is_err());
        review.support = note.clone();
        assert!(build_with_reviews(&source, &units, std::slice::from_ref(&review)).is_err());
        review.support = second.columns[1].label.clone().unwrap();
        let reviewed = build_with_reviews(&source, &units, std::slice::from_ref(&review))?;
        assert_eq!(
            reviewed[0].parts[1].rows[0].cells[1].scope,
            Scope::ReviewedLinksOnly
        );
        let mut dispute = review.clone();
        dispute.reviewer = "other".into();
        dispute.decision = Decision::Disputed;
        let disputed = build_with_reviews(&source, &units, &[dispute, review])?;
        assert_eq!(disputed[0].parts[1].rows[0].cells[1].scope, Scope::Disputed);
        Ok(())
    }

    #[test]
    fn parallel_pairs_and_comparisons_do_not_share_a_row_heading() -> Result<()> {
        let (source, units) = fixture(&[
            "| | | | |\n|---|---|---|---|\n| A | | B | 1 |\n| X | Y |\n|---|---|\n| left | right |",
        ])?;
        let tables = build(&source, &units)?;
        let pairs = &tables[0].parts[0].rows[0].cells;
        assert!(pairs[1].evidence.is_none());
        assert_eq!(pairs[3].row_header, Some(2));
        assert_eq!(tables[1].parts[0].rows[0].cells[1].row_header, None);
        Ok(())
    }

    #[test]
    fn changed_population_or_intervening_prose_stops_continuation() -> Result<()> {
        let (source, units) = fixture(&[
            "| Name | Adults |\n|---|---|\n| A | 1 |",
            "| Name | Children |\n|---|---|\n| B | 2 |\nOther instructions.",
            "| Name | Children |\n|---|---|\n| C | 3 |",
        ])?;
        let tables = build(&source, &units)?;
        assert_eq!(
            tables[2].parts[0].rows[0].cells[0]
                .evidence
                .as_ref()
                .unwrap()
                .quote,
            "C"
        );
        Ok(())
    }
}

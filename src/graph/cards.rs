//! One display card per disputed candidate or independent check. Related
//! readings are for comparison only; never conflate their IDs or verdicts.
use super::{Evidence, Source};
use anyhow::Result;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(clap::Args)]
pub(crate) struct Args {
    pub(super) file: PathBuf,
    #[arg(long)]
    pub(super) ledger: PathBuf,
    /// Repeat to prioritize risks across complete units. Inspection requires one unit.
    #[arg(long, required = true)]
    pub(super) unit: Vec<String>,
    /// Inspect one partial reading's original zero-based claim (e.g. glm:0), read-only.
    #[arg(long, value_name = "FAMILY:INDEX", conflicts_with_all = ["decision", "addition", "capture"])]
    pub(super) inspect: Option<String>,
    /// Walk the offline source review queue, including incomplete attempts. Read-only.
    #[arg(long, conflicts_with_all = ["inspect", "decision", "addition", "capture"])]
    pub(super) queue: bool,
    /// Resume the same queue after a displayed cursor.
    #[arg(long, requires = "queue")]
    pub(super) after: Option<String>,
    /// Include the whole governing article for the displayed queue item.
    #[arg(long, requires = "queue")]
    pub(super) context: bool,
    /// Record one decision for the displayed card (JSON).
    #[arg(long, conflicts_with_all=["addition","capture"])]
    pub(super) decision: Option<PathBuf>,
    /// Stage a new claim for a single unit, before its blind reread.
    #[arg(long, conflicts_with = "capture")]
    pub(super) addition: Option<PathBuf>,
    /// Only with prior owner authorization: one blind pair for the frozen batch digest.
    #[arg(long)]
    pub(super) capture: Option<String>,
}

pub(super) fn collect(value: &Value, spans: &mut Vec<Evidence>) -> Result<()> {
    match value {
        Value::Object(v) if v.contains_key("span") => {
            spans.push(serde::Deserialize::deserialize(value)?)
        }
        Value::Object(v) => {
            for x in v.values() {
                collect(x, spans)?
            }
        }
        Value::Array(v) => {
            for x in v {
                collect(x, spans)?
            }
        }
        _ => (),
    }
    Ok(())
}

pub(super) fn priority(value: &Value, spans: &[Evidence]) -> bool {
    fn risk(v: &Value) -> bool {
        match v {
            Value::Object(o) => o.values().any(risk),
            Value::Array(a) => a.iter().any(risk),
            Value::String(s) => matches!(
                s.as_str(),
                "minimum_age"
                    | "maximum_age"
                    | "quantity"
                    | "measure"
                    | "population"
                    | "exception"
                    | "negative"
                    | "forbidden"
                    | "warning"
                    | "warning_sign"
                    | "contraindication"
                    | "caution"
                    | "adverse_effect"
                    | "stop_when"
                    | "failed_check"
                    | "missing_label"
            ),
            _ => false,
        }
    }
    risk(value)
        || spans.windows(2).any(|p| p[0].span.scan != p[1].span.scan)
        || spans.iter().any(|e| {
            e.quote.split(|c: char| !c.is_alphanumeric()).any(|word| {
                word.chars().any(|c| c.is_ascii_digit())
                    || matches!(
                        word.to_ascii_lowercase().as_str(),
                        "never"
                            | "not"
                            | "no"
                            | "absent"
                            | "except"
                            | "unless"
                            | "children"
                            | "age"
                            | "under"
                            | "over"
                            | "avoid"
                            | "danger"
                            | "dose"
                    )
            })
        })
}

pub(super) fn highlights(source: &Source, spans: &[Evidence]) -> Result<Vec<Value>> {
    spans
        .iter()
        .map(|e| {
            let s = e.span;
            let (before, after): (String, String) = source.db.query_row(
                "SELECT substr(body,?1+1,?2-?1),substr(body,?3+1,96) FROM page WHERE scan=?4",
                [s.start.saturating_sub(96), s.start, s.end, s.scan],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok(json!({"before":before,"highlight":e.quote,"after":after,"citation":e}))
        })
        .collect()
}

pub(super) const CONSEQUENCES: &[(&str, &str)] = &[
    (
        "select",
        "Use exactly this reading and its restrictions for retrieval as human-adjudicated, not reader agreement. No reverse assertion.",
    ),
    (
        "rejected",
        "Keep the source searchable; omit this disputed reading.",
    ),
    (
        "correct",
        "Withhold the old reading. Admit the new claim only on exact independent reproduction of all roles and qualifications.",
    ),
    (
        "source_indeterminate",
        "Expose the uncertainty, reason and cited passage; no disputed edge.",
    ),
];

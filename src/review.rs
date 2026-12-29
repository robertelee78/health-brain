use crate::inventory::Inventory;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

/// The ledger is an editorial layer, not a replacement for the transcription.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub schema: u32,
    pub revision: String,
    pub pdf_sha256: String,
    pub manifest_sha256: String,
    pub scans: Vec<Disposition>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Disposition {
    pub scan: usize,
    pub page_sha256: Option<String>,
    pub reviewer: String,
    pub kind: Kind,
    pub evidence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained: Option<usize>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Illustration,
    Blank,
    Target,
    Duplicate,
    Unreadable,
    Untranscribed,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub kind: Concern,
    pub region: String,
    pub detail: String,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Concern {
    Omission,
    Discrepancy,
    Boundary,
    Illegible,
    Uncertain,
}

#[derive(Serialize)]
pub struct Summary<'a> {
    revision: &'a str,
    scans: usize,
    by_disposition: BTreeMap<Kind, usize>,
    findings: usize,
    flagged_scans: Vec<usize>,
}

fn blank_marker_digest() -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(b"[blank page]\n"))
}

impl Review {
    pub fn read(path: &Path, book: &Inventory) -> Result<Self> {
        let review: Self = serde_json::from_slice(&fs::read(path)?)
            .with_context(|| format!("reading review {}", path.display()))?;
        review.validate(book)?;
        Ok(review)
    }

    pub fn validate(&self, book: &Inventory) -> Result<()> {
        ensure!(
            self.schema == 1
                && self.revision == book.revision
                && self.pdf_sha256 == book.inputs.pdf.sha256
                && self.manifest_sha256 == book.inputs.manifest_sha256,
            "review is for a different source bundle or manifest"
        );
        ensure!(
            self.scans.len() == book.ledger.len(),
            "expected {} scan reviews, found {}",
            book.ledger.len(),
            self.scans.len()
        );
        for (entry, source) in self.scans.iter().zip(&book.ledger) {
            let n = source.scan;
            ensure!(entry.scan == n, "missing or misplaced review at scan {n}");
            ensure!(
                entry.page_sha256.as_ref() == source.page.as_ref().map(|p| &p.sha256),
                "stale transcription review at scan {n}"
            );
            ensure!(
                !entry.reviewer.trim().is_empty() && !entry.evidence.trim().is_empty(),
                "reviewer and visual evidence required at scan {n}"
            );
            for finding in &entry.findings {
                ensure!(
                    !finding.region.trim().is_empty() && !finding.detail.trim().is_empty(),
                    "unlocated finding at scan {n}"
                );
            }
            match entry.kind {
                Kind::Text | Kind::Illustration => {
                    ensure!(source.page.is_some(), "missing transcription at scan {n}")
                }
                Kind::Blank | Kind::Target => {
                    let marker = entry.kind == Kind::Blank
                        && source
                            .page
                            .as_ref()
                            .is_some_and(|page| page.sha256 == blank_marker_digest());
                    ensure!(
                        (source.page.is_none() || marker) && entry.findings.is_empty(),
                        "cannot exclude transcribed or disputed content at scan {n}"
                    );
                }
                Kind::Duplicate => {
                    let retained = entry
                        .retained
                        .and_then(|r| self.scans.get(r.wrapping_sub(1)))
                        .context("duplicate needs a retained scan")?;
                    ensure!(
                        matches!(retained.kind, Kind::Text | Kind::Illustration),
                        "invalid retained copy for scan {n}"
                    );
                }
                Kind::Unreadable => ensure!(
                    entry.findings.iter().any(|f| f.kind == Concern::Illegible),
                    "missing illegibility finding at scan {n}"
                ),
                Kind::Untranscribed => ensure!(
                    source.page.is_none()
                        && entry.findings.iter().any(|f| f.kind == Concern::Omission),
                    "missing omission evidence at scan {n}"
                ),
            }
            if let Some(replacement) = &source.replacement {
                ensure!(
                    entry.retained == Some(replacement.active_scan),
                    "replacement does not cite active scan at {n}"
                );
            } else if entry.kind != Kind::Duplicate {
                ensure!(
                    entry.retained.is_none(),
                    "unexpected retained copy at scan {n}"
                );
            }
        }
        Ok(())
    }

    pub fn summary(&self) -> Summary<'_> {
        let mut by_disposition = BTreeMap::new();
        let mut flagged_scans = Vec::new();
        let mut findings = 0;
        for row in &self.scans {
            *by_disposition.entry(row.kind).or_default() += 1;
            if !row.findings.is_empty() {
                flagged_scans.push(row.scan);
                findings += row.findings.len();
            }
        }
        Summary {
            revision: &self.revision,
            scans: self.scans.len(),
            by_disposition,
            findings,
            flagged_scans,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires the original 1892 edition"]
    fn join_rejects_gaps_and_misattribution() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let book = crate::inventory::import(root, &root.join("editions/1892/manifest.json"))?;
        let mut review = Review::read(&root.join("editions/1892/review.json"), &book)?;
        assert_eq!(review.scans[188].retained, Some(194));
        assert!(
            review.scans[49]
                .findings
                .iter()
                .any(|f| f.kind == Concern::Omission)
        );
        let tail = review.scans.pop().unwrap();
        assert!(review.validate(&book).is_err());
        review.scans.push(tail);
        review.scans.swap(50, 51);
        assert!(review.validate(&book).is_err());
        review.scans.swap(50, 51);
        review.scans[188].retained = None;
        assert!(review.validate(&book).is_err());
        review.scans[188].retained = Some(194);
        review.scans[49].page_sha256 = None;
        assert!(review.validate(&book).is_err());
        Ok(())
    }
}

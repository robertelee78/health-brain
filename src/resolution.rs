use crate::{
    inventory::Inventory,
    overlay::Structure,
    review::{Concern, Review},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Register {
    schema: u32,
    revision: String,
    transcription_sha256: String,
    ledger_sha256: String,
    overlay_sha256: String,
    reviewer: String,
    pub decisions: Vec<Decision>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub scan: usize,
    pub finding: usize,
    visual_anchor: String,
    region: String,
    layer: Layer,
    pub action: Action,
    reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    anchor: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reading: Option<String>,
}

/// The observations are immutable. Corrections and missing print are separate
/// readings; neither is spliced into the transcription or original segments.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Layer {
    EditedMarkdown,
    SupplementalPrint,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Confirm,
    Illegible,
    Correct,
    Supplement,
    Retained,
    Description,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Anchor {
    start: usize,
    expected: String,
    before: String,
    after: String,
}

impl Anchor {
    fn check(&self, text: &str) -> bool {
        let n = self.before.chars().count();
        let Some(start) = self.start.checked_sub(n) else {
            return false;
        };
        let mut actual = text.chars().skip(start);
        let matches = self
            .before
            .chars()
            .chain(self.expected.chars())
            .chain(self.after.chars())
            .all(|ch| actual.next() == Some(ch));
        matches
            && !self.expected.is_empty()
            && (self.start == 0 || n > 0)
            && (!self.after.is_empty() || actual.next().is_none())
    }
}

impl Register {
    pub fn read(path: &Path) -> Result<Self> {
        serde_json::from_slice(&fs::read(path)?)
            .with_context(|| format!("reading {}", path.display()))
    }

    pub fn validate(
        &self,
        root: &Path,
        book: &Inventory,
        review: &Review,
        structure: &Structure,
    ) -> Result<()> {
        let root = root.canonicalize()?;
        ensure!(
            self.schema == 1
                && !self.reviewer.trim().is_empty()
                && self.revision == book.revision
                && self.transcription_sha256 == book.inputs.transcription_sha256
                && self.revision == review.revision
                && self.revision == structure.revision,
            "wrong resolution layer or source revision"
        );
        let mut decisions = self.decisions.iter();
        for row in &review.scans {
            if row.findings.is_empty() {
                continue;
            }
            let n = row.scan;
            let page = book.ledger[n - 1]
                .page
                .as_ref()
                .map(|p| p.read_verified(&root))
                .transpose()?
                .map(String::from_utf8)
                .transpose()?;
            let mut edits = Vec::new();
            let mut regions = std::collections::BTreeSet::new();
            for (i, f) in row.findings.iter().enumerate() {
                let number = i + 1;
                let d = decisions
                    .next()
                    .with_context(|| format!("unresolved scan {n} finding {number}"))?;
                ensure!(
                    d.scan == n
                        && d.finding == number
                        && d.visual_anchor == row.anchor
                        && d.region == f.region
                        && !d.reason.trim().is_empty(),
                    "missing, reordered or stale decision at scan {n} finding {number}"
                );
                match (&page, &d.anchor) {
                    (Some(text), Some(a)) => ensure!(
                        a.check(text),
                        "changed textual anchor at scan {n} finding {number}"
                    ),
                    (None, None)
                        if d.action == Action::Supplement
                            || (f.kind == Concern::Illegible && d.action == Action::Illegible) =>
                    {
                        ()
                    }
                    _ => anyhow::bail!("missing source anchor at scan {n} finding {number}"),
                }
                let supplement = d.action == Action::Supplement;
                ensure!(
                    supplement == (d.layer == Layer::SupplementalPrint),
                    "incorrect editorial layer at scan {n}"
                );
                if supplement || d.action == Action::Correct {
                    let text = d.reading.as_deref().context("missing printed reading")?;
                    ensure!(
                        !text.trim().is_empty()
                            && !text.contains("[Figure:")
                            && !text.contains("[illegible]")
                            && !text.contains("[?"),
                        "invalid printed reading at scan {n}"
                    );
                    ensure!(
                        regions.insert(&d.region),
                        "conflicting readings at scan {n}"
                    );
                    if !supplement {
                        let anchor = d
                            .anchor
                            .as_ref()
                            .context("correction without source text")?;
                        let span = anchor.start..anchor.start + anchor.expected.chars().count();
                        ensure!(
                            text != anchor.expected
                                && edits
                                    .iter()
                                    .all(|other: &std::ops::Range<usize>| span.end <= other.start
                                        || other.end <= span.start),
                            "redundant or overlapping correction at scan {n}"
                        );
                        edits.push(span);
                    }
                } else {
                    ensure!(d.reading.is_none(), "unexpected printed text at scan {n}");
                }
                if d.action == Action::Retained {
                    ensure!(row.retained.is_some(), "no retained source at scan {n}");
                }
                if f.kind == Concern::Boundary {
                    ensure!(
                        matches!(
                            d.action,
                            Action::Confirm | Action::Correct | Action::Retained
                        ),
                        "unresolved boundary at scan {n}"
                    );
                }
            }
        }
        ensure!(decisions.next().is_none(), "unmatched review decisions");
        ensure!(
            structure.units.iter().all(|u| u.unresolved.is_empty()),
            "unresolved subject boundary"
        );
        ensure!(
            self.ledger_sha256 == digest(review)?
                && self.overlay_sha256 == digest(&structure.overlay)?,
            "review findings or overlay have changed; repeat adjudication"
        );
        Ok(())
    }
}

fn digest(value: &impl Serialize) -> Result<String> {
    let mut h = Sha256::new();
    serde_json::to_writer(&mut h, value)?;
    Ok(format!("{:x}", h.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{Finding, Kind};

    #[test]
    fn between_paragraphs() {
        let mut a = Anchor {
            start: 5,
            expected: "second".into(),
            before: "αβγ\n\n".into(),
            after: "!".into(),
        };
        assert!(a.check("αβγ\n\nsecond!"));
        assert!(!a.check("αβΔ\n\nsecond!"));
        assert!(!a.check("αβγ\n\nsecond?"));
        a.start = 4;
        assert!(!a.check("αβγ\n\nsecond!"));
    }

    #[test]
    #[ignore = "requires original 1892 bundle"]
    fn adjudication() -> Result<()> {
        let root = Path::new(".");
        let mut r = crate::Edition {
            source: crate::Source {
                root: root.into(),
                manifest: "editions/1892/manifest.json".into(),
            },
            ledger: "editions/1892/review.json".into(),
            overlay: "editions/1892/overlay.json".into(),
            resolutions: "editions/1892/resolutions.json".into(),
        }
        .load()?;
        let reg = &mut r.register;
        let check = |reg: &Register| reg.validate(root, &r.book, &r.review, &r.structure);
        let last = reg.decisions.pop().unwrap();
        assert!(check(reg).is_err());
        reg.decisions.push(last);
        reg.decisions[0].layer = Layer::SupplementalPrint;
        assert!(check(reg).is_err());
        reg.decisions[0].layer = Layer::EditedMarkdown;
        let other = reg.decisions[0].anchor.clone();
        let old = std::mem::replace(&mut reg.decisions[2].anchor, other);
        assert!(check(reg).unwrap_err().to_string().contains("overlapping"));
        reg.decisions[2].anchor = old;
        reg.decisions[0].anchor.as_mut().unwrap().after.push('!');
        assert!(check(reg).is_err());
        reg.decisions[0].anchor.as_mut().unwrap().after.pop();
        reg.decisions[0].visual_anchor.push('!');
        assert!(check(reg).is_err());
        reg.decisions[0].visual_anchor.pop();
        let boundary = reg.decisions.iter().position(|d| d.scan == 1314).unwrap();
        reg.decisions[boundary].action = Action::Illegible;
        assert!(check(reg).is_err());
        reg.decisions[boundary].action = Action::Confirm;
        check(reg)?;
        let row = r
            .review
            .scans
            .iter_mut()
            .find(|s| s.kind == Kind::Blank && s.page_sha256.is_none())
            .unwrap();
        row.kind = Kind::Untranscribed;
        row.exclusion_reason = None;
        row.findings.push(Finding {
            kind: Concern::Omission,
            region: "whole page".into(),
            detail: "missing page".into(),
        });
        let i = reg.decisions.partition_point(|d| d.scan < row.scan);
        reg.decisions.insert(
            i,
            Decision {
                scan: row.scan,
                finding: 1,
                visual_anchor: row.anchor.clone(),
                region: "whole page".into(),
                layer: Layer::SupplementalPrint,
                action: Action::Supplement,
                reason: "fixture title page".into(),
                anchor: None,
                reading: Some("Title".into()),
            },
        );
        r.review.validate(&r.book)?;
        reg.ledger_sha256 = digest(&r.review)?;
        let check = |reg: &Register| reg.validate(root, &r.book, &r.review, &r.structure);
        check(reg)?;
        reg.decisions[i].reading = None;
        assert!(check(reg).is_err());
        reg.decisions[i].action = Action::Illegible;
        assert!(check(reg).is_err());
        reg.decisions.remove(i);
        assert!(check(reg).is_err());
        Ok(())
    }
}

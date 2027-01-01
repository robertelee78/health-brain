//! Review evidence only. A partial reading never produces comparison entries.
use super::*;

#[derive(Serialize)]
pub(super) struct Partial {
    error: String,
    retained: Vec<Retained>,
    rejected: Vec<Rejected>,
    deferred: serde_json::Map<String, Value>,
}

#[derive(Serialize)]
struct Retained {
    index: usize,
    id: String,
    claim: Claim,
    support_error: Option<String>,
}

#[derive(Serialize)]
struct Rejected {
    index: usize,
    error: String,
    // Only the offline source plan inspects these. Never change a receipt,
    // comparison hash or original rejection when offering an anchor.
    #[serde(skip)]
    raw: Value,
}

impl Partial {
    pub(super) fn isolate(data: Value, w: &Window, error: &anyhow::Error) -> Option<Self> {
        // Require the exact affirmative envelope. Leave dependent rows untouched:
        // pattern indices refer to the original array, never to `retained`.
        let Value::Object(mut deferred) = data else {
            return None;
        };
        if deferred.remove("none")? != false || deferred.remove("reason")? != "claims" {
            return None;
        }
        let Value::Array(claims) = deferred.remove("claims")? else {
            return None;
        };
        if deferred.len() != 3
            || !["changes", "flags", "patterns"]
                .iter()
                .all(|key| deferred.get(*key).is_some_and(Value::is_array))
        {
            return None;
        }

        let schema = &w.schema()["properties"]["claims"]["items"];
        let mut seen = BTreeSet::new();
        let mut retained = vec![];
        let mut rejected = vec![];
        for (index, raw) in claims.into_iter().enumerate() {
            let mut isolate = || -> Result<Retained> {
                ensure!(conforms(&raw, schema), "claim violates reader grammar");
                let (id, claim) = Proposal::deserialize(&raw)?.normalize(w)?;
                claim.check_targets(&BTreeMap::new())?;
                ensure!(seen.insert(id.clone()), "duplicate claim");
                let support_error = claim
                    .check_support(w.source)
                    .err()
                    .map(|e| format!("{e:#}"));
                Ok(Retained {
                    index,
                    id,
                    claim,
                    support_error,
                })
            };
            match isolate() {
                Ok(row) => retained.push(row),
                Err(e) => rejected.push(Rejected {
                    index,
                    error: format!("{e:#}"),
                    raw,
                }),
            }
        }
        if retained.is_empty() {
            return None;
        }
        Some(Self {
            error: format!("{error:#}"),
            retained,
            rejected,
            deferred,
        })
    }

    pub(super) fn rejected_rows(&self) -> impl Iterator<Item = (usize, &Value)> {
        self.rejected.iter().map(|r| (r.index, &r.raw))
    }

    pub(super) fn review_rows(&self) -> impl Iterator<Item = (&'static str, Value)> {
        let retained = self.retained.iter().map(|row| ("proposal", json!(row)));
        let rejected = self.rejected.iter().map(|row| ("rejected_row", json!(row)));
        let deferred = self.deferred.iter().flat_map(|(field, rows)| {
            rows.as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(move |(index, raw)| {
                    (
                        "deferred",
                        json!({"field":field, "index":index, "unverified":raw}),
                    )
                })
        });
        retained.chain(rejected).chain(deferred)
    }

    pub(super) fn inspect(&self, index: usize) -> Result<Value> {
        let row = self
            .retained
            .iter()
            .find(|row| row.index == index)
            .context("no retained claim at that index")?;
        Ok(serde_json::to_value(row)?)
    }
}

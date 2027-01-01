//! A scoped rebuild is not an edition publication. A caller pins the previous
//! evidence revision; only ledger replay can supply new records.
use super::{
    Source, Unit,
    readings::{self, digest},
    registry,
    unique::Unique,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
};

mod audit;
mod dependencies;
mod withholding;
pub(super) use dependencies::Dependencies;
#[cfg(test)]
mod tests;

#[derive(clap::Args)]
pub(crate) struct Args {
    file: PathBuf,
    #[arg(long)]
    ledger: PathBuf,
    /// Explicit review scope. Repeat for more units, in any order.
    #[arg(long, required_unless_present = "edition", conflicts_with = "edition")]
    unit: Vec<String>,
    /// Reconcile every unit in the pinned edition, never just the ledger directories.
    #[arg(long)]
    edition: bool,
    /// Show reviewed dispositions by article and relation instead of the snapshot.
    #[arg(long, conflicts_with_all=["lookup","expand","check_paths"])]
    coverage: bool,
    #[command(flatten)]
    audit: audit::Options,
    /// Previously frozen snapshot for an incremental rebuild.
    #[arg(long, requires = "revision")]
    previous: Option<PathBuf>,
    /// Independently retained evidence revision of --previous.
    #[arg(long, requires = "previous")]
    revision: Option<String>,
    /// Reject a rebuild that would change this citation revision.
    #[arg(long)]
    expect: Option<String>,
    #[command(flatten)]
    actions: super::identity::Actions,
    #[command(flatten)]
    discovery: discovery::Options,
}

fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let Unique(value) = serde_json::from_reader(BufReader::new(File::open(path)?))?;
    Ok(serde_json::from_value(value)?)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contract {
    pub(super) digest: String,
    contract: Value,
    // The prompt has struct field order, not JSON object key order.
    pub(super) instructions: String,
}

impl Contract {
    fn current() -> Result<Self> {
        Ok(Self {
            digest: registry::pin().into(),
            contract: registry::contract(),
            instructions: serde_json::to_string(registry::DEFINITIONS)?,
        })
    }

    pub(super) fn check_reuse(&self, relations: &BTreeSet<String>) -> Result<()> {
        let Unique(defs) = serde_json::from_str(&self.instructions)?;
        ensure!(
            digest(&serde_json::to_vec(&self.contract)?) == self.digest
                && defs == self.contract["definitions"],
            "invalid historical contract"
        );
        // Permit definition-only revisions, not changes to the grammar,
        // support rules, roles, query templates or validation constraints.
        let mut current = registry::contract();
        let active = current["definitions"].take();
        let old = defs.as_array().context("missing definitions")?;
        let new = active.as_array().context("missing active definitions")?;
        ensure!(old.len() == new.len(), "changed relation set");
        // An empty review excludes the entire vocabulary. It cannot establish
        // that the unit is still empty under a broader definition.
        ensure!(
            !relations.is_empty() || old == new,
            "empty review needs reevaluation under changed definitions"
        );
        for (before, after) in old.iter().zip(new) {
            ensure!(
                before["relation"] == after["relation"]
                    && before["from"] == after["from"]
                    && before["to"] == after["to"],
                "incompatible historical roles"
            );
            let label = after["relation"].as_str().context("missing relation")?;
            ensure!(
                !relations.contains(label) || before == after,
                "changed definition: {label}"
            );
        }
        current["definitions"] = defs;
        ensure!(
            self.contract["version"]
                .as_u64()
                .is_some_and(|v| v > 0 && v <= current["version"].as_u64().unwrap()),
            "incompatible historical version"
        );
        current["version"] = self.contract["version"].clone();
        ensure!(current == self.contract, "incompatible historical contract");
        Ok(())
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Proof {
    pub(super) contract: String,
    pub(super) bindings: Value,
    pub(super) audit: Value,
    pub(super) dependencies: BTreeMap<String, String>,
    pub(super) relations: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    value: Value,
    proofs: BTreeMap<String, String>,
    requires: BTreeSet<String>,
}

type Index = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    source_revision: String,
    registry: String,
    contracts: BTreeMap<String, Contract>,
    policy: Value,
    dependencies: Dependencies,
    reviews: BTreeMap<String, Proof>,
    records: BTreeMap<String, Record>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    withheld_dependents: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    disputed_pieces: BTreeMap<String, BTreeMap<usize, BTreeSet<String>>>,
    // Registry endpoint role -> cited unit -> ordered record IDs.
    index: Index,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    evidence_revision: String,
    manifest: Manifest,
}

fn revision(manifest: &Manifest) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, manifest)?;
    Ok(format!("evidence:1:{:x}", hash.finalize()))
}

impl Manifest {
    fn insert(&mut self, unit: &str, proof: Proof, entries: BTreeMap<String, Value>) -> Result<()> {
        let pin = digest(&serde_json::to_vec(&proof)?);
        self.reviews.insert(unit.into(), proof);
        for (id, value) in entries {
            if let Some(existing) = self.records.get_mut(&id) {
                ensure!(existing.value == value, "conflicting semantic ID");
                existing.proofs.insert(unit.into(), pin.clone());
                continue;
            }
            let mut requires = BTreeSet::new();
            if let Some(members) = value["members"].as_array() {
                for member in members {
                    requires.insert(member.as_str().context("missing member")?.to_owned());
                }
            }
            if id.starts_with("claim:") {
                let relation = registry::Relation::deserialize(&value["relation"])?;
                let def = relation.definition();
                for (key, role) in [("subject", def.from), ("object", def.to)] {
                    for span in value[key].as_array().context("missing role")? {
                        let cited = span["unit"].as_str().context("missing cited unit")?;
                        self.index
                            .entry(role.into())
                            .or_default()
                            .entry(cited.into())
                            .or_default()
                            .insert(id.clone());
                    }
                }
                for q in value["qualifiers"]
                    .as_array()
                    .context("missing qualifiers")?
                {
                    if q["detail"]["kind"] == "applies_to" {
                        requires.insert(
                            q["detail"]["value"]
                                .as_str()
                                .context("missing target")?
                                .to_owned(),
                        );
                    }
                }
            }
            self.records.insert(
                id,
                Record {
                    value,
                    proofs: BTreeMap::from([(unit.into(), pin.clone())]),
                    requires,
                },
            );
        }
        Ok(())
    }
}

// A failed review has no successor proof. A changed review or upstream record
// invalidates every dependent posting/link, never the older snapshot itself.
#[derive(Default, Serialize)]
struct Impact<'a> {
    reviews: BTreeSet<&'a str>,
    proofs: BTreeSet<String>,
    records: BTreeSet<&'a str>,
    index: Index,
}

fn impact<'a>(old: &'a Manifest, new: &Manifest) -> Impact<'a> {
    let mut out = Impact::default();
    for (unit, proof) in &old.reviews {
        if new.reviews.get(unit) != Some(proof) {
            out.reviews.insert(unit);
            out.proofs
                .insert(digest(&serde_json::to_vec(proof).expect("review proof")));
        }
    }
    let mut dependents = BTreeMap::<&str, Vec<&str>>::new();
    let mut todo = Vec::new();
    for (id, record) in &old.records {
        for req in &record.requires {
            dependents.entry(req).or_default().push(id);
        }
        if record
            .proofs
            .keys()
            .any(|unit| out.reviews.contains(unit.as_str()))
        {
            todo.push(id.as_str());
        }
    }
    while let Some(id) = todo.pop() {
        if out.records.insert(id)
            && let Some(links) = dependents.get(id)
        {
            todo.extend(links);
        }
    }
    for (role, postings) in &old.index {
        for (unit, ids) in postings {
            for id in ids {
                if out.records.contains(id.as_str()) {
                    out.index
                        .entry(role.clone())
                        .or_default()
                        .entry(unit.clone())
                        .or_default()
                        .insert(id.clone());
                }
            }
        }
    }
    out
}

fn rebuild(source: &Source, args: &Args) -> Result<Snapshot> {
    let units = source.units()?;
    let mut wanted: BTreeSet<_> = if args.edition {
        units.iter().map(|u| &u.id).collect()
    } else {
        args.unit.iter().collect()
    };
    ensure!(
        !wanted.is_empty()
            && wanted.len()
                == if args.edition {
                    units.len()
                } else {
                    args.unit.len()
                },
        "empty or duplicate scope"
    );
    let mut previous = if let Some(path) = &args.previous {
        let old: Snapshot = load(path)?;
        ensure!(
            Some(&old.evidence_revision) == args.revision.as_ref()
                && revision(&old.manifest)? == old.evidence_revision,
            "wrong previous evidence revision"
        );
        ensure!(
            old.manifest.source_revision == source.revision,
            "different source revision"
        );
        ensure!(
            old.manifest.reviews.keys().eq(wanted.iter().copied()),
            "different rebuild scope"
        );
        Some(old.manifest)
    } else {
        None
    };
    let mut manifest = Manifest {
        source_revision: source.revision.clone(),
        registry: registry::pin().into(),
        contracts: BTreeMap::from([(registry::pin().into(), Contract::current()?)]),
        policy: readings::policy(),
        dependencies: Dependencies::load(&args.ledger, &units)?,
        reviews: BTreeMap::new(),
        records: BTreeMap::new(),
        withheld_dependents: BTreeSet::new(),
        disputed_pieces: BTreeMap::new(),
        index: BTreeMap::new(),
    };
    let mut rules = audit::approved(source, &units, &manifest.dependencies, args)?;
    let mut errors = BTreeMap::new();
    for (i, u) in units.iter().enumerate() {
        if !wanted.remove(&u.id) {
            continue;
        }
        if let Some((proof, entries)) = rules.remove(&u.id) {
            manifest.insert(&u.id, proof, entries)?;
            continue;
        }
        let old_method = previous
            .as_ref()
            .map(|old| &old.reviews[&u.id].audit["method"]);
        let require_source = args.edition
            || args.coverage
            || args.discovery.requested()
            || args.actions.requested()
            || old_method.is_some_and(|m| {
                m == readings::WITHHELD || m == readings::SOURCE_METHOD || m == audit::METHOD
            });
        if require_source && !readings::has_source_review(&args.ledger, &u.id)? {
            if old_method.is_some_and(|m| m == readings::SOURCE_METHOD || m == audit::METHOD) {
                errors.insert(&u.id, "missing independent source review".to_owned());
                continue;
            }
            match readings::exclusion(source, &units, i, &args.ledger, &manifest.dependencies) {
                Ok(proof) => manifest.insert(&u.id, proof, BTreeMap::new())?,
                Err(e) => {
                    errors.insert(&u.id, format!("{e:#}"));
                }
            }
            continue;
        }
        let prior = if let Some(old) = &previous {
            let proof = &old.reviews[&u.id];
            let origin = old
                .contracts
                .get(&proof.contract)
                .context("missing frozen contract")?;
            ensure!(origin.digest == proof.contract, "wrong frozen contract");
            Some((origin, proof))
        } else {
            None
        };
        match readings::replay(
            source,
            &units,
            i,
            &args.ledger,
            &manifest.dependencies,
            prior,
        ) {
            Ok((proof, entries)) => manifest.insert(&u.id, proof, entries)?,
            Err(e) => {
                errors.insert(&u.id, format!("{e:#}"));
            }
        }
    }
    ensure!(wanted.is_empty(), "unknown review unit");
    if !errors.is_empty() {
        let invalidated = previous.as_ref().map(|old| impact(old, &manifest));
        crate::emit(
            &json!({"errors":errors,"invalidated":invalidated,"reusable":manifest.reviews.keys().collect::<Vec<_>>()}),
        )?;
        anyhow::bail!("incomplete rebuild; no evidence revision issued");
    }
    if let Some(old) = &mut previous {
        for proof in manifest.reviews.values() {
            if !manifest.contracts.contains_key(&proof.contract) {
                let origin = old
                    .contracts
                    .remove(&proof.contract)
                    .context("missing original contract")?;
                manifest.contracts.insert(proof.contract.clone(), origin);
            }
        }
    }
    withholding::apply(&mut manifest, &units)?;
    coverage::require_entries(source, &units, &manifest)?;
    for (id, record) in &manifest.records {
        for key in &record.requires {
            ensure!(
                manifest.records.contains_key(key),
                "dangling reviewed link {id} requires {key}; review units: {:?}",
                record.proofs.keys()
            );
        }
    }
    manifest.dependencies.scope(&manifest.reviews);
    let evidence_revision = revision(&manifest)?;
    ensure!(
        args.expect.as_ref().is_none_or(|r| r == &evidence_revision),
        "citation revision changed"
    );
    Ok(Snapshot {
        evidence_revision,
        manifest,
    })
}

mod coverage;
pub(super) use coverage::entry_keys;
mod discovery;
mod projection;

pub(crate) fn run(args: Args) -> Result<()> {
    let source = Source::open(&args.file)?;
    ensure!(
        !args.actions.requested() || args.expect.is_some(),
        "lookup requires --expect with the frozen evidence revision"
    );
    if args.audit.audit_plan {
        return audit::preview(&source, &args);
    }
    let snapshot = rebuild(&source, &args)?;
    if args.coverage {
        crate::emit(&coverage::report(&source, &snapshot, args.edition)?)
    } else if args.discovery.requested() {
        crate::emit(&args.discovery.run(&source, &snapshot)?)
    } else if args.actions.requested() {
        projection::mount(&source, snapshot)?.run(source, args.actions)
    } else {
        crate::emit(&snapshot)
    }
}

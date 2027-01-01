//! Deterministic decisions are eligible only after source replay of both
//! held-out contexts and a disjoint, precommitted rollout sample.
use super::*;
use crate::graph::shadow;

pub(super) const METHOD: &str = "audited_construction:1";
type Records = BTreeMap<String, Value>;
type Approved = BTreeMap<String, (Proof, Records)>;

#[derive(Default, clap::Args)]
#[group(id = "rule_audit")]
pub(super) struct Options {
    /// JSON list of predeclared held-out [chapter, article] paths.
    #[arg(long, requires = "edition", conflicts_with = "unit")]
    pub(super) held_out: Option<PathBuf>,
    /// Show the proposed sample and digest without consulting any source answers.
    #[arg(long,requires="held_out",conflicts_with_all=["audit_sha256","previous","coverage","expect","lookup","expand","check_paths"])]
    pub(super) audit_plan: bool,
    /// Independently retained plan digest. Replay individual reviews on any failure.
    #[arg(long, requires = "held_out")]
    pub(super) audit_sha256: Option<String>,
}

#[derive(Serialize)]
struct Candidate {
    rule: &'static str,
    records: Records,
}
#[derive(Serialize)]
pub(super) struct Plan<'a> {
    method: &'static str,
    source: &'a str,
    registry: &'static str,
    review: &'static str,
    held_out: BTreeSet<String>,
    pub(super) sample: BTreeSet<String>,
    candidates: BTreeMap<String, Candidate>,
}
impl Plan<'_> {
    pub(super) fn digest(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(self)?))
    }
}

pub(super) fn plan<'a>(source: &'a Source, units: &[Unit], path: &Path) -> Result<Plan<'a>> {
    let paths: Vec<[String; 2]> = load(path)?;
    let mut missing: BTreeSet<_> = paths.iter().map(|p| p.as_slice()).collect();
    ensure!(
        !paths.is_empty() && missing.len() == paths.len(),
        "empty or duplicate held-out context"
    );
    let held = missing.clone();
    let mut plan = Plan {
        method: METHOD,
        source: &source.revision,
        registry: registry::pin(),
        review: readings::SOURCE_METHOD,
        held_out: BTreeSet::new(),
        sample: BTreeSet::new(),
        candidates: BTreeMap::new(),
    };
    let mut strata = BTreeMap::new();
    for u in units {
        let Some(article) = u.path.get(..2) else {
            continue;
        };
        let test = held.contains(article);
        if test {
            missing.remove(article);
            plan.held_out.insert(u.id.clone());
        }
        let Some((rule, claim)) = shadow::audit_candidate(source, u)? else {
            continue;
        };
        let mut records = Records::new();
        if let Some(c) = claim {
            records.insert(c.validate(source)?, serde_json::to_value(c)?);
        }
        if !test {
            let rank = digest(&serde_json::to_vec(&(
                METHOD,
                &source.revision,
                rule,
                &u.id,
            ))?);
            let entry = strata
                .entry((rule, &u.path[0], records.is_empty()))
                .or_insert_with(|| (rank.clone(), article));
            if rank < entry.0 {
                *entry = (rank, article);
            }
        }
        plan.candidates
            .insert(u.id.clone(), Candidate { rule, records });
    }
    ensure!(missing.is_empty(), "unknown held-out article");
    let contexts: BTreeSet<_> = strata.values().map(|x| x.1).collect();
    for u in units {
        if u.path.get(..2).is_some_and(|a| contexts.contains(a)) {
            plan.sample.insert(u.id.clone());
        }
    }
    Ok(plan)
}

pub(super) fn preview(source: &Source, args: &Args) -> Result<()> {
    let plan = plan(
        source,
        &source.units()?,
        args.audit
            .held_out
            .as_deref()
            .context("missing held-out list")?,
    )?;
    crate::emit(&json!({"sha256":plan.digest()?,"plan":plan}))
}

pub(super) fn approved(
    source: &Source,
    units: &[Unit],
    deps: &Dependencies,
    args: &Args,
) -> Result<Approved> {
    let mut approved = Approved::new();
    let Some(path) = args.audit.held_out.as_deref() else {
        return Ok(approved);
    };
    ensure!(args.edition, "audits require whole-edition scope");
    let plan = plan(source, units, path)?;
    let pin = plan.digest()?;
    ensure!(
        args.audit.audit_sha256.as_ref() == Some(&pin),
        "missing or changed rule audit pin"
    );
    let mut exercised = BTreeSet::new();
    let mut failed = BTreeSet::new();
    let mut checks = BTreeMap::new();
    let mut pending = Vec::new();
    for (i, u) in units.iter().enumerate() {
        let held = plan.held_out.contains(&u.id);
        let required = held || plan.sample.contains(&u.id);
        let candidate = plan.candidates.get(&u.id);
        if !required && candidate.is_none() {
            continue;
        }
        // A partial ledger or a recorded attempt is never overwritten by
        // an automatic decision. Existing individual findings also veto rules.
        let dir = args.ledger.join(digest(u.id.as_bytes()));
        if !required && !dir.try_exists()? {
            if let Some(c) = candidate {
                pending.push((u, c));
            }
            continue;
        }
        if !readings::has_source_review(&args.ledger, &u.id)? {
            ensure!(!required, "audit needs independent review: {}", u.id);
            // Never grant a rule pass over a partial ledger. Normal replay
            // must verify an exclusion or reject the rebuild.
            continue;
        }
        let (proof, entries) = readings::replay(source, units, i, &args.ledger, deps, None)?;
        ensure!(
            proof.audit["method"] == readings::SOURCE_METHOD,
            "unreviewed audit decision"
        );
        checks.insert(&u.id, digest(&serde_json::to_vec(&proof)?));
        if let Some(c) = candidate {
            if held {
                exercised.insert(c.rule);
            }
            if entries != c.records
                || proof.audit["decisions"]
                    .as_object()
                    .context("missing decisions")?
                    .values()
                    .any(|v| v["disposition"] == "source_indeterminate")
            {
                failed.insert(c.rule);
            }
        }
        approved.insert(u.id.clone(), (proof, entries));
    }
    let evidence = digest(&serde_json::to_vec(&checks)?);
    for (u, c) in pending {
        if !exercised.contains(c.rule) || failed.contains(c.rule) {
            continue;
        }
        let dependencies = deps.for_unit(&u.id);
        if !dependencies.is_empty() {
            continue;
        }
        let proof = Proof {
            contract: registry::pin().into(),
            bindings: json!({"plan":pin,"checks":evidence}),
            audit: json!({"method":METHOD,"rule":c.rule,"status":"complete","verified":c.records,"coverage":source.evidence(&u.id)?}),
            dependencies,
            relations: c
                .records
                .values()
                .filter_map(|v| v["relation"].as_str().map(str::to_owned))
                .collect(),
        };
        approved.insert(u.id.clone(), (proof, c.records.clone()));
    }
    Ok(approved)
}

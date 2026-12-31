//! Offline projection of exactly the same gate that powers `readings`.
use super::*;
use crate::graph::freeze::Proof;

pub(in crate::graph) fn replay(
    source: &Source,
    units: &[Unit],
    i: usize,
    ledger: &Path,
    deps: &Dependencies,
    prior: Option<(&Contract, &Proof)>,
) -> Result<(Proof, Entries)> {
    let mut w = Window::bound(source, units, i, deps)?;
    let dir = ledger.join(digest(units[i].id.as_bytes()));
    // Only the contract used by this exact, previously frozen review is
    // eligible. Reconstruct its actual prompt, including blind rereads. Never
    // rewrite a receipt or accept a registry supplied by the receipt itself.
    if let Some((contract, _)) = prior
        && contract.digest != registry::pin()
    {
        let start: Binding =
            serde_json::from_slice(&fs::read(dir.join(format!("{}.started", MODELS[0].2)))?)?;
        if start.contract == contract.digest {
            w.original = Some(contract);
        }
    }
    let origin = w.original;
    let (proof, entries) = project(w, &dir)?;
    if let Some(origin) = origin {
        ensure!(
            prior.is_some_and(|(_, old)| old == &proof),
            "changed historical proof"
        );
        origin.check_reuse(&proof.relations)?;
    }
    Ok((proof, entries))
}

fn project(w: Window, dir: &Path) -> Result<(Proof, Entries)> {
    let pair = Pair::new(&w, None)?;
    let c = pair.review(&w, dir)?;
    c.require(true)?;
    let proof = Proof {
        contract: pair.bindings[MODELS[0].2].contract.clone(),
        dependencies: w.dependencies,
        bindings: serde_json::to_value(pair.bindings)?,
        audit: serde_json::to_value(&c)?,
        relations: c.relations,
    };
    let mut entries = c.verified;
    entries.extend(c.human_adjudicated);
    entries.extend(c.corroborated_corrections);
    Ok((proof, entries))
}

#[cfg(test)]
pub(in crate::graph) fn fixture(
    source: &Source,
    dir: &Path,
    index: usize,
    answer: &Value,
    origin: Option<&Contract>,
) -> Result<(Proof, Entries)> {
    let units = source.units()?;
    let deps = Dependencies::load(dir, &units)?;
    let mut w = Window::bound(source, &units, index, &deps)?;
    w.original = origin;
    let pair = Pair::new(&w, None)?;
    let path = dir.join(digest(units[index].id.as_bytes()));
    fs::create_dir(&path)?;
    for (provider, model, base) in MODELS {
        let binding = &pair.bindings[base];
        store(&path.join(format!("{base}.started")), binding)?;
        store(
            &path.join(format!("{base}.json")),
            &json!({
                "binding":binding, "message":{"provider":provider,"model":model,"role":"assistant",
                "stopReason":"toolUse","content":[{"type":"toolCall","name":"yield","arguments":{"data":answer}}]}
            }),
        )?;
    }
    project(w, &path)
}

pub(in crate::graph) fn policy() -> Value {
    json!({"family_registry":REGISTRY,"readers":MODELS,"rules":RULES})
}

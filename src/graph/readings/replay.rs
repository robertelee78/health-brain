//! Offline projection of exactly the same gate that powers `readings`.
use super::*;
use crate::graph::freeze::Proof;
use std::borrow::Cow;

// Historical yield payloads could be JSON objects or encoded once by OMP.
// This decoder is never used by the live transport or an unpinned review.
pub(super) fn frozen_result(message: &Value) -> Result<Cow<'_, Value>> {
    ensure!(
        message["stopReason"] == "toolUse",
        "expected historical tool completion"
    );
    let blocks = message["content"]
        .as_array()
        .context("missing historical answer")?;
    let [call] = blocks.as_slice() else {
        anyhow::bail!("expected one frozen yield")
    };
    let args = &call["arguments"];
    ensure!(
        call["type"] == "toolCall"
            && call["name"] == "yield"
            && args["error"].is_null()
            && (args["type"].is_null() || args["type"] == "result"),
        "expected a successful frozen yield"
    );
    match &args["data"] {
        data @ Value::Object(_) => Ok(Cow::Borrowed(data)),
        Value::String(text) => {
            let crate::graph::unique::Unique(data) = serde_json::from_str(text)
                .map_err(|_| anyhow::anyhow!("invalid encoded historical answer"))?;
            ensure!(data.is_object(), "expected historical object");
            Ok(Cow::Owned(data))
        }
        _ => anyhow::bail!("expected historical object"),
    }
}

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
    if let Some((contract, proof)) = prior {
        if proof.audit["method"] == source_review::METHOD {
            ensure!(
                source_review::present(&dir)?,
                "missing independent source ledger"
            );
            return project(w, &dir);
        }
        let base = MODELS[0].2;
        let start: Binding =
            serde_json::from_slice(&fs::read(dir.join(format!("{base}.started")))?)?;
        if start.contract == contract.digest
            && (contract.digest != registry::pin()
                || (start.transport.is_none() && proof.bindings[base].get("transport").is_none()))
        {
            w.original = Some(contract);
            w.frozen_yield = start.transport.is_none();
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
    if source_review::present(dir)? {
        return source_review::project(&pair, &w, dir);
    }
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
pub(in crate::graph) fn first_readings(
    source: &Source,
    ledger: &Path,
    index: usize,
    answers: [&Value; 2],
) -> Result<()> {
    let units = source.units()?;
    let deps = Dependencies::load(ledger, &units)?;
    let w = Window::bound(source, &units, index, &deps)?;
    let pair = Pair::new(&w, None)?;
    let dir = ledger.join(digest(units[index].id.as_bytes()));
    fs::create_dir(&dir)?;
    for ((provider, model, base), answer) in MODELS.into_iter().zip(answers) {
        let binding = &pair.bindings[base];
        let message = transport::synthetic(provider, model, &answer.to_string())?;
        store(&dir.join(format!("{base}.started")), binding)?;
        store(
            &dir.join(format!("{base}.json")),
            &json!({"binding":binding,"message":message}),
        )?;
    }
    Ok(())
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
    w.frozen_yield = origin.is_some();
    let pair = Pair::new(&w, None)?;
    let path = dir.join(digest(units[index].id.as_bytes()));
    fs::create_dir(&path)?;
    for (provider, model, base) in MODELS {
        let binding = &pair.bindings[base];
        store(&path.join(format!("{base}.started")), binding)?;
        let message = if w.frozen_yield {
            json!({"provider":provider,"model":model,"role":"assistant",
                "stopReason":"toolUse","content":[{"type":"toolCall","name":"yield","arguments":{"data":answer}}]})
        } else {
            transport::synthetic(provider, model, &answer.to_string())?
        };
        store(
            &path.join(format!("{base}.json")),
            &json!({"binding":binding, "message":message}),
        )?;
    }
    project(w, &path)
}

pub(in crate::graph) fn policy() -> Value {
    json!({"family_registry":REGISTRY,"readers":MODELS,"rules":RULES,"transport":transport::policy()})
}

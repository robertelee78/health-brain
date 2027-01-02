//! Capture one source-only proposal. The review ledger, never this output,
//! authorizes a graph assertion. Reader input contains no draft or gold spans.
use super::*;
use crate::graph::shadow;

const START: &str = "source-extraction.started";
const FAILED: &str = "source-extraction.failed";
const ANSWER: &str = "source-extraction.json";
pub(super) const AUTHOR: &str = "anthropic/claude-opus-5-6";

pub(super) fn attempted(dir: &Path) -> Result<bool> {
    Ok(dir.join(START).try_exists()?
        || dir.join(FAILED).try_exists()?
        || dir.join(ANSWER).try_exists()?)
}

// Provider grammar enforces label and field choices. Local validation still
// enforces positive occurrence numbers, nonempty text and empty-only arrays.
fn native(node: &mut Value) {
    match node {
        Value::Object(obj) => {
            if obj.get("type").is_some_and(|t| t == "integer") {
                obj.remove("minimum");
            }
            if obj.get("const").is_some_and(|v| v.is_array()) {
                *node = json!({"type":"array","items":{"type":"null"}});
                return;
            }
            for v in obj.values_mut() {
                native(v);
            }
        }
        Value::Array(items) => {
            for v in items {
                native(v)
            }
        }
        _ => (),
    }
}

const ROUTED: &str = "source-residual:3";

struct Request {
    binding: Value,
    prompt: String,
    schema: Value,
    decoder: Value,
}

fn request(w: &Window, method: &str) -> Result<Request> {
    let unit = w.parts["target"].unit;
    ensure!(
        unit.scoped && unit.unresolved.is_empty(),
        "unresolved structure, not a reader task"
    );
    ensure!(
        shadow::audit_candidate(w.source, unit)?.is_none(),
        "whole deterministic proposal needs audit, not another reading"
    );
    let causes = causes::candidates(w)?;
    let orders = temporal::extract(w)?;
    // Historical attempts used the full ontology. Replay their exact decoder,
    // never validate a new branch-only response against the wider schema.
    let mode = match method {
        "source-residual:1" => "all",
        "source-residual:2" => "replay-v2",
        ROUTED => "auto",
        _ => anyhow::bail!("unknown source extraction method"),
    };
    let mut routed = routing::request(w, mode)?;
    let schema = routed["schema"].take();
    let prompt = routed.to_string();
    let mut binding = json!({"method":method,"author":AUTHOR,"source":w.source.revision,"unit":unit.id,"registry":registry::pin(),"deterministic":digest(&serde_json::to_vec(&(METHOD,causes,orders))?)});
    if method != "source-residual:1" {
        binding["branch"] = routed["branch"].take();
        binding["scope"] = routed["scope"].take();
    }
    let mut decoder = object(json!({"reading":schema}));
    native(&mut decoder);
    binding["request"] = json!(digest(&serde_json::to_vec(&(
        &prompt,
        &decoder,
        transport::review_policy()
    ))?));
    Ok(Request {
        binding,
        prompt,
        schema,
        decoder,
    })
}

pub(in crate::graph::readings) fn extract(
    pair: &Pair,
    w: &Window,
    dir: &Path,
    send: impl FnOnce(&str, &str, &str, &str) -> Result<Value>,
) -> Result<Value> {
    ensure!(
        !present(dir)?,
        "existing source work or attempt; never retry"
    );
    for (_, _, family) in MODELS {
        for ext in ["json", "started", "failed"] {
            ensure!(
                !dir.join(format!("{family}.{ext}")).try_exists()?,
                "preserve existing reader attempt"
            );
        }
    }
    inventory(pair, w, dir)?;
    let Request {
        binding,
        prompt,
        decoder,
        ..
    } = request(w, ROUTED)?;
    let start = json!({"binding":binding,"started":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs()});
    fs::create_dir_all(dir)?;
    store(&dir.join(START), &start)?;
    let time = std::time::Instant::now();
    let (provider, model) = AUTHOR.split_once('/').unwrap();
    match send(provider, model, &prompt, &decoder.to_string()) {
        Ok(m) => store(
            &dir.join(ANSWER),
            &json!({"start":start,"message":transport::answer(&m),"elapsed_ms":time.elapsed().as_millis()}),
        )?,
        Err(e) => {
            store(
                &dir.join(FAILED),
                &json!({"start":start,"message":transport::failed_message(&e).map(transport::answer),"elapsed_ms":time.elapsed().as_millis()}),
            )?;
            return Err(e);
        }
    }
    plan(pair, w, dir)
}

pub(super) fn load(w: &Window, dir: &Path) -> Result<Option<Value>> {
    if !attempted(dir)? {
        return Ok(None);
    }
    ensure!(
        !dir.join(FAILED).try_exists()?,
        "failed extraction; do not retry"
    );
    let Unique(start) = serde_json::from_slice(&fs::read(dir.join(START))?)?;
    let Unique(receipt) =
        serde_json::from_slice(&fs::read(dir.join(ANSWER)).context("unfinished extraction")?)?;
    let method = start["binding"]["method"]
        .as_str()
        .context("missing source extraction method")?;
    let Request {
        binding, schema, ..
    } = request(w, method)?;
    let msg = &receipt["message"];
    let (provider, model) = AUTHOR.split_once('/').unwrap();
    ensure!(
        start["binding"] == binding
            && start["started"].is_u64()
            && receipt["start"] == start
            && receipt["elapsed_ms"].is_u64()
            && msg["provider"] == provider
            && msg["model"] == model,
        "stale or mismatched extraction"
    );
    let mut payload = transport::result(msg)?;
    ensure!(
        payload
            .as_object()
            .is_some_and(|o| o.len() == 1 && o.contains_key("reading")),
        "invalid extraction envelope"
    );
    let raw = payload["reading"].take();
    ensure!(conforms(&raw, &schema), "schema failure; not an abstention");
    let result = match Reading::parse(&raw, w) {
        Ok(report) => {
            let mut checks = BTreeMap::new();
            for (id, v) in &report.entries {
                if id.starts_with("claim:") {
                    let c: Claim = serde_json::from_value(v.clone())?;
                    if let Err(e) = c.check_source_review(w.source) {
                        checks.insert(id, e.to_string());
                    }
                }
            }
            json!({"status":"anchored","records":report.entries,"pending_support":checks})
        }
        Err(e) => {
            json!({"status":"invalid_evidence","error":e.to_string(),"partial":partial::Partial::isolate(raw.clone(),w,&e)})
        }
    };
    Ok(Some(
        json!({"receipt":receipt,"reading":raw,"inspection":result}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::readings::tests::{fixture, sign};

    #[test]
    #[ignore = "explicit subscription-backed synthetic closed ontology check"]
    fn native_closed_ontology_supports_an_actual_target() -> Result<()> {
        let s = fixture()?;
        let text = "Hoarseness is a symptom of croup.";
        s.db.execute("UPDATE page SET body=?", [text])?;
        s.db.execute("UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?,'$.path',json_array('Chapter','Observation'))",[text.len()])?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let dir = tempfile::tempdir()?;
        let out = extract(
            &Pair::new(&w, None)?,
            &w,
            dir.path(),
            transport::review_request,
        )?;
        let records = out["extraction"]["inspection"]["records"]
            .as_object()
            .context("missing anchored record")?;
        let c = records
            .values()
            .find(|x| x["relation"] == "sign")
            .context("missing sign")?;
        ensure!(
            c["subject"][0]["quote"] == "croup" && c["object"][0]["quote"] == "Hoarseness",
            "incorrect direction"
        );
        Ok(())
    }
    #[test]
    fn gap_disposition_binds_original_occurrence_and_cannot_approve_itself() -> Result<()> {
        let s = fixture()?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let pair = Pair::new(&w, None)?;
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut answer = sign();
        answer["flags"] = json!([{"kind":"missing_label","detail":"symptom wording","evidence":[{"where":"target","quote":"X","occurrence":1}]}]);
        let p = extract(&pair, &w, root, |provider, model, _, _| {
            transport::synthetic(provider, model, &json!({"reading":answer}).to_string())
        })?;
        let key = "extraction:flags:0";
        assert_eq!(p["status"], "vocabulary_blocked");
        let evidence = &p["vocabulary_gaps"][key];
        assert_eq!(evidence[0]["quote"], "X");
        let mut owner = json!({"binding":p["binding"],"owner":"robertelee78","approval":"test decision","items":{(key):{"disposition":{"existing":"sign"},"rationale":"explicit symptom","evidence":evidence}}});
        let file = root.join(vocabulary::FILE);
        for field in ["owner", "binding"] {
            let mut changed = owner.clone();
            changed[field] = json!("wrong");
            fs::write(&file, changed.to_string())?;
            assert!(plan(&pair, &w, root).is_err());
        }
        let mut changed = owner.clone();
        changed["items"][key]["evidence"] = p["pieces"].clone();
        fs::write(&file, changed.to_string())?;
        assert!(plan(&pair, &w, root).is_err());
        fs::write(&file, owner.to_string())?;
        let ready = plan(&pair, &w, root)?;
        assert_ne!(ready["binding"], p["binding"]);
        let entries = Reading::parse(&sign(), &w)?.entries;
        let (id, c) = entries.first_key_value().unwrap();
        let mut decisions = json!({});
        for k in ready["obligations"].as_array().unwrap() {
            let k = k.as_str().unwrap();
            decisions[k] = json!({"disposition":{"include":[id]},"evidence":if k==key {evidence} else {&p["pieces"]},"rationale":"explicit symptom"});
        }
        let mut d = json!({"binding":ready["binding"],"author":AUTHOR,"contributors":[AUTHOR],"claims":[c],"patterns":[],"decisions":decisions});
        fs::write(root.join(DRAFT), d.to_string())?;
        assert_eq!(plan(&pair, &w, root)?["records"][id], *c);
        assert!(project(&pair, &w, root).is_err());
        owner["items"][key]["disposition"] = json!("context");
        fs::write(&file, owner.to_string())?;
        assert!(project(&pair, &w, root).is_err());
        d["binding"] = json!(inventory(&pair, &w, root)?.binding);
        fs::write(root.join(DRAFT), d.to_string())?;
        assert!(plan(&pair, &w, root).is_err());
        Ok(())
    }
    #[test]
    fn routed_receipts_cannot_widen_their_grammar_or_clear_unread_work() -> Result<()> {
        let s = fixture()?;
        s.db.execute("UPDATE evidence SET record=json_set(record,'$.path',json_array('Chapter','Illness','Treatment'))", [])?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let pair = Pair::new(&w, None)?;
        let old = request(&w, "source-residual:1")?;
        assert!(conforms(&sign(), &old.schema));
        assert!(old.binding.get("branch").is_none());
        let dir = tempfile::tempdir()?;
        let invalid = extract(&pair, &w, dir.path(), |provider, model, prompt, _| {
            let task: Value = serde_json::from_str(prompt)?;
            assert_eq!(task["branch"], "care");
            assert_eq!(task["scope"], "branch_only");
            transport::synthetic(provider, model, &json!({"reading":sign()}).to_string())
        });
        assert!(invalid.unwrap_err().to_string().contains("schema failure"));
        let fresh = tempfile::tempdir()?;
        let none = json!({"none":true,"reason":"no_relevant_assertion","claims":[],"patterns":[],"flags":[],"changes":[]});
        let plan = extract(&pair, &w, fresh.path(), |provider, model, _, _| {
            transport::synthetic(provider, model, &json!({"reading":none}).to_string())
        })?;
        assert_eq!(
            plan["extraction"]["receipt"]["start"]["binding"]["branch"],
            "care"
        );
        assert!(
            plan["obligations"]
                .as_array()
                .unwrap()
                .contains(&json!("piece:0"))
        );
        assert!(project(&pair, &w, fresh.path()).is_err());
        Ok(())
    }

    #[test]
    fn extracted_candidates_are_not_approvals_or_retry_permissions() -> Result<()> {
        let s = fixture()?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let pair = Pair::new(&w, None)?;
        let dir = tempfile::tempdir()?;
        let p = extract(&pair, &w, dir.path(), |provider, model, prompt, schema| {
            assert!(!prompt.contains("source-draft") && !prompt.contains("gold"));
            assert!(!schema.contains("\"minimum\""));
            transport::synthetic(provider, model, &json!({"reading":sign()}).to_string())
        })?;
        assert_eq!(p["extraction"]["inspection"]["status"], "anchored");
        assert!(
            p["obligations"]
                .as_array()
                .unwrap()
                .contains(&json!("extraction:claims:0"))
        );
        assert!(project(&pair, &w, dir.path()).is_err());
        assert!(extract(&pair, &w, dir.path(), |_, _, _, _| panic!("retry")).is_err());
        Ok(())
    }
}

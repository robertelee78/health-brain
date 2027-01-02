use super::*;
use crate::graph::readings::tests::{fixture, sign};

#[test]
fn independent_human_can_close_only_a_bound_empty_provider_failure() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let entries = Reading::parse(&sign(), &w)?.entries;
    let (id, c) = entries.first_key_value().unwrap();
    let author = "openai-codex/gpt-6.3-astra";
    write(
        root,
        DRAFT,
        &json!({"binding":p["binding"],"author":author,"contributors":[author],"claims":[c],"patterns":[],"decisions":{"piece:0":{"disposition":{"include":[id]},"evidence":p["pieces"],"rationale":"explicit sign"}}}),
    )?;
    assert!(
        capture(&pair, &w, root, "opus", |_, _, _, _| anyhow::bail!(
            "provider failure"
        ))
        .is_err()
    );
    let mut failed: Value = serde_json::from_slice(&fs::read(root.join("source-model.failed"))?)?;
    failed["message"] = json!({"provider":"anthropic","model":"claude-opus-5-6","stopReason":"error","content":[],"errorStatus":429});
    write(root, "source-model.failed", &failed)?;
    assert!(project(&pair, &w, root).is_err());
    let p = plan(&pair, &w, root)?;
    let mut spans = vec![];
    crate::graph::cards::collect(c, &mut spans)?;
    let finding = |e: Value| json!({"supported":true,"entailment":"X is explicitly a sign of Y","qualifications":"no stated restrictions","evidence":e});
    let mut handoff = json!({"failed_sha256":p["failed_sha256"],"check":{"draft_sha256":p["draft_sha256"],"reviewer":"independent reader","findings":{(id):finding(json!(spans)),"decision:piece:0":finding(p["pieces"].clone())}}});
    write(root, HANDOFF, &handoff)?;
    let (proof, actual) = project(&pair, &w, root)?;
    assert_eq!(actual, entries);
    assert_eq!(proof.audit["failed_model_attempt"], failed);
    assert!(proof.audit.get("model_verified").is_none());
    assert!(capture(&pair, &w, root, "glm", |_, _, _, _| panic!("retry")).is_err());
    for identity in [
        author,
        "anthropic/claude-sonnet-5",
        "claude-opus-4-5",
        "openai-codex/gpt-6.3-astra:high",
        "  ZAI / GLM-7 : high  ",
        "modal/DeepSeek-V9",
        "kimi-code-global/k9.1-pro:high",
        "openrouter/anthropic/claude-sonnet-5",
        "github-copilot/gpt-5",
        "bedrock/anthropic.claude-opus",
        "sonnet-5",
        "haiku-5",
        "grok-4",
        "xai-grok",
        "llama-4",
        "moonshot-k3",
        "reader/generic-provider",
        "reviewer.gpt-5",
        "Reviewer GPT-5",
        "Independent Claude Opus",
        "ChatGPT",
        "codex-5",
        "G P T-5",
    ] {
        handoff["check"]["reviewer"] = json!(identity);
        write(root, HANDOFF, &handoff)?;
        assert!(project(&pair, &w, root).is_err(), "{identity}");
    }
    handoff["check"]["reviewer"] = json!("independent reader");
    handoff["failed_sha256"] = json!("stale");
    write(root, HANDOFF, &handoff)?;
    assert!(project(&pair, &w, root).is_err());
    failed["message"]["content"] = json!([{"text":"dispute"}]);
    write(root, "source-model.failed", &failed)?;
    assert!(plan(&pair, &w, root).is_err());
    Ok(())
}
#[test]
fn authorized_alternate_replays_without_changing_the_failed_attempt() -> Result<()> {
    for status in [None, Some(429)] {
        let s = fixture()?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let pair = Pair::new(&w, None)?;
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let p = plan(&pair, &w, root)?;
        let entries = Reading::parse(&sign(), &w)?.entries;
        let (id, c) = entries.first_key_value().unwrap();
        let author = "openai-codex/gpt-6.3-astra";
        write(
            root,
            DRAFT,
            &json!({"binding":p["binding"],"author":author,
            "contributors":[author],"claims":[c],"patterns":[],
            "decisions":{"piece:0":{"disposition":{"include":[id]},
                "evidence":p["pieces"],"rationale":"explicit sign"}}}),
        )?;
        assert!(
            capture(&pair, &w, root, "opus", |_, _, _, _| anyhow::bail!(
                "synthetic unavailable"
            ))
            .is_err()
        );
        let mut failed: Value =
            serde_json::from_slice(&fs::read(root.join("source-model.failed"))?)?;
        if let Some(status) = status {
            failed["message"] = json!({"provider":"anthropic","model":"claude-opus-5-6",
                "stopReason":"error","content":[],"errorStatus":status});
            write(root, "source-model.failed", &failed)?;
        }
        assert!(capture(&pair, &w, root, "glm", |_, _, _, _| panic!("no grant")).is_err());
        let p = plan(&pair, &w, root)?;
        assert_eq!(p["failed_sha256"], digest(&serde_json::to_vec(&failed)?));
        let retained: Vec<_> = [DRAFT, "source-model.started", "source-model.failed"]
            .iter()
            .map(|name| Ok((*name, fs::read(root.join(name))?)))
            .collect::<Result<_>>()?;
        let alternate = root.join("alternate");
        fs::create_dir(&alternate)?;
        let mut grant = json!({"draft_sha256":p["draft_sha256"],
            "failed_sha256":p["failed_sha256"],"owner":"test editor",
            "reviewer":"glm","rationale":"one alternate after transport uncertainty"});
        write(&alternate, "authorization.json", &grant)?;
        capture(&pair, &w, root, "glm", |provider, model, prompt, _| {
            assert!(!prompt.contains("synthetic unavailable"));
            assert!(!prompt.contains("transport uncertainty"));
            assert!(!prompt.contains("test editor"));
            transport::synthetic(
                provider,
                model,
                &json!({"issues":[],"findings":approved_source_findings(prompt)?}).to_string(),
            )
        })?;
        let (proof, records) = project(&pair, &w, root)?;
        assert_eq!(records, entries);
        assert_eq!(proof.audit["failed_model_attempt"], failed);
        assert_eq!(proof.audit["alternate"]["authorization"], grant);
        let binding = &proof.audit["model_verification"]["start"]["binding"]["alternate"];
        assert_eq!(binding["failed_sha256"], p["failed_sha256"]);
        assert_eq!(
            binding["authorization_sha256"],
            digest(&serde_json::to_vec(&grant)?)
        );
        for (name, bytes) in retained {
            assert_eq!(fs::read(root.join(name))?, bytes);
        }
        assert!(
            capture(&pair, &w, root, "kimi", |_, _, _, _| panic!(
                "second alternate"
            ))
            .is_err()
        );
        grant["rationale"] = json!("changed authorization");
        write(&alternate, "authorization.json", &grant)?;
        assert!(project(&pair, &w, root).is_err());
        grant["rationale"] = json!("one alternate after transport uncertainty");
        write(&alternate, "authorization.json", &grant)?;
        fs::create_dir(alternate.join("alternate"))?;
        assert!(project(&pair, &w, root).is_err());
    }
    Ok(())
}

#[test]
fn alternate_admission_rejects_unbound_answered_or_conflicting_routes() -> Result<()> {
    for case in [
        "draft_hash",
        "failure_hash",
        "missing_hash",
        "model_owner",
        "author_owner",
        "empty_owner",
        "empty_rationale",
        "unknown_reviewer",
        "same_reviewer",
        "contributor_family",
        "changed_draft",
        "missing_start",
        "wrong_start",
        "missing_timing",
        "missing_message",
        "malformed_message",
        "provider_content",
        "answered",
        "human_check",
        "human_handoff",
        "alternate_failed",
        "alternate_started",
        "wrong_cli_alias",
    ] {
        let s = fixture()?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let pair = Pair::new(&w, None)?;
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let p = plan(&pair, &w, root)?;
        let entries = Reading::parse(&sign(), &w)?.entries;
        let (id, c) = entries.first_key_value().unwrap();
        let author = "openai-codex/gpt-6.3-astra";
        let mut proposal = json!({"binding":p["binding"],"author":author,
            "contributors":[author],"claims":[c],"patterns":[],
            "decisions":{"piece:0":{"disposition":{"include":[id]},
                "evidence":p["pieces"],"rationale":"explicit sign"}}});
        write(root, DRAFT, &proposal)?;
        assert!(
            capture(&pair, &w, root, "opus", |_, _, _, _| anyhow::bail!(
                "unavailable"
            ))
            .is_err()
        );
        let mut failed: Value =
            serde_json::from_slice(&fs::read(root.join("source-model.failed"))?)?;
        match case {
            "wrong_start" => failed["start"]["started"] = json!(0),
            "missing_timing" => {
                failed.as_object_mut().unwrap().remove("elapsed_ms");
            }
            "missing_message" => {
                failed.as_object_mut().unwrap().remove("message");
            }
            "malformed_message" => failed["message"] = json!({}),
            "provider_content" => {
                failed["message"] = json!({"provider":"anthropic",
                "model":"claude-opus-5-6","stopReason":"error","errorStatus":429,
                "content":[{"text":"negative source finding"}]})
            }
            _ => (),
        }
        write(root, "source-model.failed", &failed)?;
        let alternate = root.join("alternate");
        fs::create_dir(&alternate)?;
        let mut grant = json!({"draft_sha256":digest(&fs::read(root.join(DRAFT))?),
            "failed_sha256":digest(&serde_json::to_vec(&failed)?),
            "owner":"test editor","reviewer":"glm","rationale":"explicit synthetic authorization"});
        match case {
            "draft_hash" => grant["draft_sha256"] = json!("wrong"),
            "failure_hash" => grant["failed_sha256"] = json!("wrong"),
            "missing_hash" => {
                grant.as_object_mut().unwrap().remove("failed_sha256");
            }
            "model_owner" => grant["owner"] = json!("opus"),
            "author_owner" => grant["owner"] = json!(author),
            "empty_owner" => grant["owner"] = json!(" "),
            "empty_rationale" => grant["rationale"] = json!(" "),
            "unknown_reviewer" => grant["reviewer"] = json!("unregistered"),
            "same_reviewer" => grant["reviewer"] = json!("opus"),
            "contributor_family" => grant["reviewer"] = json!("gpt"),
            "changed_draft" => {
                proposal["decisions"]["piece:0"]["rationale"] = json!("changed");
                write(root, DRAFT, &proposal)?;
            }
            "missing_start" => fs::remove_file(root.join("source-model.started"))?,
            "answered" => write(root, "source-model.json", &json!({"message":"any answer"}))?,
            "human_check" => write(root, CHECK, &json!({}))?,
            "human_handoff" => write(root, HANDOFF, &json!({}))?,
            "alternate_failed" => write(&alternate, "source-model.failed", &json!({}))?,
            "alternate_started" => write(&alternate, "source-model.started", &json!({}))?,
            _ => (),
        }
        write(&alternate, "authorization.json", &grant)?;
        let alias = if case == "wrong_cli_alias" {
            "kimi"
        } else {
            grant["reviewer"].as_str().unwrap()
        };
        assert!(
            capture(&pair, &w, root, alias, |_, _, _, _| panic!("denied {case}")).is_err(),
            "{case}"
        );
        assert!(!alternate.join("source-model.json").try_exists()?, "{case}");
    }
    Ok(())
}

#[test]
fn alternate_verdicts_and_failures_cannot_authorize_another_attempt() -> Result<()> {
    for outcome in ["negative", "malformed", "failed"] {
        let s = fixture()?;
        let units = s.units()?;
        let w = Window::new(&s, &units, 0)?;
        let pair = Pair::new(&w, None)?;
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let p = plan(&pair, &w, root)?;
        let entries = Reading::parse(&sign(), &w)?.entries;
        let (id, c) = entries.first_key_value().unwrap();
        let author = "openai-codex/gpt-6.3-astra";
        write(
            root,
            DRAFT,
            &json!({"binding":p["binding"],"author":author,
            "contributors":[author],"claims":[c],"patterns":[],
            "decisions":{"piece:0":{"disposition":{"include":[id]},
                "evidence":p["pieces"],"rationale":"explicit sign"}}}),
        )?;
        assert!(
            capture(&pair, &w, root, "opus", |_, _, _, _| anyhow::bail!(
                "unavailable"
            ))
            .is_err()
        );
        let p = plan(&pair, &w, root)?;
        let alternate = root.join("alternate");
        fs::create_dir(&alternate)?;
        let grant = json!({"draft_sha256":p["draft_sha256"],
            "failed_sha256":p["failed_sha256"],"owner":"test editor",
            "reviewer":"glm","rationale":"explicit synthetic authorization"});
        write(&alternate, "authorization.json", &grant)?;
        let result = capture(&pair, &w, root, "glm", |provider, model, prompt, _| {
            if outcome == "failed" {
                anyhow::bail!("alternate unavailable");
            }
            let reply = if outcome == "malformed" {
                json!({"findings":"invalid provider content"})
            } else {
                let mut findings = approved_source_findings(prompt)?;
                findings[id]["supported"] = json!(false);
                json!({"issues":[],"findings":findings})
            };
            transport::synthetic(provider, model, &reply.to_string())
        });
        assert_eq!(result.is_err(), outcome == "failed");
        assert!(project(&pair, &w, root).is_err());
        assert!(capture(&pair, &w, root, "glm", |_, _, _, _| panic!("no retry")).is_err());
        if outcome == "negative" {
            let disputed = plan(&pair, &w, root)?;
            assert_eq!(disputed["failed_sha256"], p["failed_sha256"]);
            assert_eq!(disputed["negative_ids"], json!([id]));
            let correction = root.join("correction");
            let binding = begin_correction(&pair, &w, root, &correction)?;
            write(
                &correction,
                DRAFT,
                &json!({"binding":binding,"author":author,
                "contributors":[author,"zai/glm-5.4"],"claims":[],"patterns":[],
                "decisions":{"piece:0":{"disposition":"source_indeterminate",
                    "evidence":p["pieces"],"rationale":"withhold disputed sign"}}}),
            )?;
            synthetic_source_review(&pair, &w, root, "kimi", json!([]), None)?;
            let (proof, records) = project(&pair, &w, root)?;
            assert!(records.is_empty());
            let prior = &proof.audit["correction_of"];
            assert_eq!(prior["verification"]["alternate"]["authorization"], grant);
            assert_eq!(
                prior["verification"]["alternate"]["failed_sha256"],
                p["failed_sha256"]
            );
            assert_eq!(
                prior["verification"]["alternate"]["failed_model_attempt"]["message"],
                Value::Null
            );
            assert_eq!(prior["verification"]["start"]["binding"]["reviewer"], "glm");
        } else if outcome == "malformed" {
            assert!(plan(&pair, &w, root).is_err());
        }
    }
    Ok(())
}

#[test]
fn unavailable_null_message_does_not_authorize_a_human_handoff() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let entries = Reading::parse(&sign(), &w)?.entries;
    let (id, c) = entries.first_key_value().unwrap();
    let author = "openai-codex/gpt-6.3-astra";
    write(
        root,
        DRAFT,
        &json!({"binding":p["binding"],"author":author,
        "contributors":[author],"claims":[c],"patterns":[],
        "decisions":{"piece:0":{"disposition":{"include":[id]},
            "evidence":p["pieces"],"rationale":"explicit sign"}}}),
    )?;
    assert!(
        capture(&pair, &w, root, "opus", |_, _, _, _| anyhow::bail!(
            "unavailable"
        ))
        .is_err()
    );
    let p = plan(&pair, &w, root)?;
    let mut spans = vec![];
    crate::graph::cards::collect(c, &mut spans)?;
    let finding = |e: Value| {
        json!({"supported":true,"entailment":"explicit sign",
        "qualifications":"no restrictions","evidence":e})
    };
    write(
        root,
        HANDOFF,
        &json!({"failed_sha256":p["failed_sha256"],"check":{
        "draft_sha256":p["draft_sha256"],"reviewer":"independent reader",
        "findings":{(id):finding(json!(spans)),
            "decision:piece:0":finding(p["pieces"].clone())}}}),
    )?;
    assert!(project(&pair, &w, root).is_err());
    Ok(())
}

#[test]
fn independent_model_replay_requires_actual_family_and_every_source_finding() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let entries = Reading::parse(&sign(), &w)?.entries;
    let (id, c) = entries.iter().next().unwrap();
    let author = "openai-codex/gpt-6.3-astra";
    let mut proposal = json!({"binding":p["binding"],"author":author,"contributors":[author],"claims":[c],"patterns":[],"decisions":{"piece:0":{"disposition":{"include":[id]},"evidence":p["pieces"],"rationale":"private editorial rationale"}}});
    write(root, DRAFT, &proposal)?;
    assert!(capture(&pair, &w, root, "gpt", |_, _, _, _| panic!("self review")).is_err());
    let mut findings = json!({});
    capture(&pair, &w, root, "opus", |provider, model, prompt, _| {
        assert!(!prompt.contains("private editorial rationale"));
        let data: Value = serde_json::from_str(prompt)?;
        for (k, spans) in data["spans"].as_object().unwrap() {
            let checked: BTreeMap<_, _> = spans
                .as_object()
                .unwrap()
                .keys()
                .map(|key| (key, true))
                .collect();
            findings[k] = json!({"supported":true,"entailment":"X is a symptom of Y","qualifications":"No stated restrictions","checked":checked});
        }
        transport::synthetic(
            provider,
            model,
            &json!({"issues":[],"findings":findings}).to_string(),
        )
    })?;
    let (proof, records) = project(&pair, &w, root)?;
    assert_eq!(records, entries);
    assert_eq!(proof.audit["model_verified"][id], *c);
    assert!(proof.audit.get("human_adjudicated").is_none());
    assert!(capture(&pair, &w, root, "glm", |_, _, _, _| panic!("retry")).is_err());
    let name = "source-model.json";
    let original: Value = serde_json::from_slice(&fs::read(root.join(name))?)?;
    let mut wrong = original.clone();
    wrong["message"]["model"] = json!("other");
    write(root, name, &wrong)?;
    assert!(project(&pair, &w, root).is_err());
    assert_eq!(
        findings[id]["checked"],
        json!({"/subject/0":true,"/predicate/0":true,"/object/0":true})
    );
    let mut incomplete = findings.clone();
    incomplete[id]["checked"]
        .as_object_mut()
        .unwrap()
        .remove("/predicate/0");
    let mut rejected = findings.clone();
    rejected[id]["checked"]["/object/0"] = json!(false);
    let mut numeric = findings.clone();
    numeric[id]["checked"] = json!([0, 1, 2]);
    let mut wrong_role = findings.clone();
    wrong_role[id]["checked"] = json!({"/subject/0":true,"/predicate/0":true,"/object/1":true});
    for response in [
        json!({"issues":["Missing warning"],"findings":findings}),
        json!({"issues":[],"findings":incomplete}),
        json!({"issues":[],"findings":numeric}),
        json!({"issues":[],"findings":wrong_role}),
        json!({"issues":[],"findings":rejected}),
        json!({"issues":[],"findings":{}}),
    ] {
        let mut edited = original.clone();
        edited["message"]["content"][0]["text"] = json!(response.to_string());
        write(root, name, &edited)?;
        assert!(project(&pair, &w, root).is_err());
    }
    write(root, name, &original)?;
    proposal["decisions"]["piece:0"]["rationale"] = json!("Changed");
    write(root, DRAFT, &proposal)?;
    assert!(project(&pair, &w, root).is_err());
    Ok(())
}

#[test]
#[ignore = "explicit subscription-backed synthetic citation check"]
fn named_citations_glm_source_review() -> Result<()> {
    mixed_findings("glm", "zai/glm-5.4")
}

#[test]
#[ignore = "explicit subscription-backed synthetic citation check"]
fn named_citations_kimi_source_review() -> Result<()> {
    mixed_findings("kimi", "kimi-code-global/k3.1-pro")
}

fn mixed_findings(alias: &str, identity: &str) -> Result<()> {
    use crate::graph::claims::Relation;
    let s = fixture()?;
    // Different role counts in a single request: four assertions and eight
    // piece decisions, including four non-assertive illustration labels.
    let lines = [
        "Hoarseness is a symptom of croup.",
        "Thirst is a symptom of fever.",
        "Sneezing is a symptom of catarrh.",
        "Wheezing is a symptom of asthma.",
        "Plate I.",
        "Plate II.",
        "Plate III.",
        "Plate IV.",
    ];
    let mut start = 0;
    let mut pieces = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        pieces.push(json!({"passage":"p","segment":i+1,"span":{"scan":1,"start":start,"end":start+line.len()}}));
        start += line.len() + 1;
    }
    s.db.execute("UPDATE page SET body=?", [lines.join("\n")])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces',json(?))",
        [json!(pieces).to_string()],
    )?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let mut claims = Vec::new();
    let mut decisions = json!({});
    let connector = "is a symptom of";
    for (i, line) in lines.iter().enumerate() {
        let mut decision = json!({"disposition":"no_relevant_assertion","evidence":[p["pieces"][i]],"rationale":"illustration number"});
        if let Some((sign, condition)) = line.split_once(connector) {
            let start = pieces[i]["span"]["start"].as_u64().unwrap() as usize;
            let cite = |phrase: &str| {
                let offset = start + line.find(phrase).unwrap();
                s.anchor(&units[0], offset..offset + phrase.len())
            };
            let c = Claim {
                subject: cite(condition.trim().trim_end_matches('.'))?,
                predicate: cite(connector)?,
                object: cite(sign.trim())?,
                relation: Relation::Sign,
                qualifiers: vec![],
            };
            decision["disposition"] = json!({"include":[c.validate(&s)?]});
            decision["rationale"] = json!("explicit sign");
            claims.push(c);
        }
        decisions[format!("piece:{i}")] = decision;
    }
    let author = "openai-codex/gpt-6.3-astra";
    let mut contributors = vec![author];
    if alias == "kimi" {
        contributors.extend(["anthropic/claude-opus-5-6", "zai/glm-5.4"]);
    }
    write(
        root,
        DRAFT,
        &json!({"binding":p["binding"],"author":author,"contributors":contributors,"claims":claims,"patterns":[],"decisions":decisions}),
    )?;
    capture(&pair, &w, root, alias, transport::review_request)?;
    let (proof, actual) = project(&pair, &w, root)?;
    assert_eq!(actual.len(), 4);
    assert_eq!(
        proof.audit["check"]["findings"].as_object().unwrap().len(),
        12
    );
    assert_eq!(proof.audit["check"]["reviewer"], identity);
    Ok(())
}

#[test]
fn three_contributors_exclude_their_families_before_a_provider_start() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let entries = Reading::parse(&sign(), &w)?.entries;
    let (id, c) = entries.first_key_value().unwrap();
    let author = "openai-codex/gpt-6.3-astra";
    let mut d = json!({"binding":p["binding"],"author":author,"contributors":[author,"anthropic/claude-opus-5-6","zai/glm-5.4"],"claims":[c],"patterns":[],"decisions":{"piece:0":{"disposition":{"include":[id]},"evidence":p["pieces"],"rationale":"explicit sign"}}});
    write(root, DRAFT, &d)?;
    for reviewer in ["gpt", "glm", "opus"] {
        assert!(
            capture(&pair, &w, root, reviewer, |_, _, _, _| panic!(
                "self review"
            ))
            .is_err()
        );
    }
    d["contributors"]
        .as_array_mut()
        .unwrap()
        .push(json!("kimi-code-global/k3.1-pro"));
    write(root, DRAFT, &d)?;
    assert!(capture(&pair, &w, root, "kimi", |_, _, _, _| panic!("self review")).is_err());
    assert!(!independent::attempted(root)?);
    Ok(())
}

#[test]
fn disputed_omission_requires_changed_records_and_an_independent_new_family() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let author = "openai-codex/gpt-6.3-astra";
    let mut proposal = json!({"binding":p["binding"],"author":author,"contributors":[author],"claims":[],"patterns":[],"decisions":{"piece:0":{"disposition":"no_relevant_assertion","evidence":p["pieces"],"rationale":"mistakenly treated as a heading"}}});
    write(root, DRAFT, &proposal)?;
    capture(&pair, &w, root, "opus", |provider, model, prompt, _| {
        transport::synthetic(
            provider,
            model,
            &json!({"issues":[{"kind":"omission","detail":"Missing symptom relationship"}],
                "findings":approved_source_findings(prompt)?})
            .to_string(),
        )
    })?;
    assert!(project(&pair, &w, root).is_err());
    let dispute = plan(&pair, &w, root)?;
    let path = root.join("correction");
    fs::create_dir(&path)?;
    let mut owner = json!({"owner":"editor","decision":"include the symptom","rationale":"explicit symptom in body text","evidence":p["pieces"],"draft_sha256":dispute["draft_sha256"],"receipt_sha256":dispute["disputed_receipt_sha256"]});
    for identity in [
        "anthropic/claude-sonnet-5",
        "claude-opus-4-5",
        "openai-codex/gpt-6.3-astra:high",
        "  ZAI / GLM-7 : high  ",
        "modal/DeepSeek-V9",
        "kimi-code-global/k9.1-pro:high",
        "openrouter/anthropic/claude-sonnet-5",
        "github-copilot/gpt-5",
        "bedrock/anthropic.claude-opus",
        "sonnet-5",
        "haiku-5",
        "grok-4",
        "xai-grok",
        "llama-4",
        "moonshot-k3",
        "reader/generic-provider",
        "reviewer.gpt-5",
        "Reviewer GPT-5",
        "Independent Claude Opus",
        "ChatGPT",
        "codex-5",
        "G P T-5",
    ] {
        let mut model_owner = owner.clone();
        model_owner["owner"] = json!(identity);
        write(&path, "resolution.json", &model_owner)?;
        assert!(plan(&pair, &w, root).is_err(), "{identity}");
    }
    write(&path, "resolution.json", &owner)?;
    proposal["binding"] = plan(&pair, &w, root)?["binding"].clone();
    write(&path, DRAFT, &proposal)?;
    assert!(plan(&pair, &w, root).is_err());
    let entries = Reading::parse(&sign(), &w)?.entries;
    let (id, c) = entries.iter().next().unwrap();
    proposal["claims"] = json!([c]);
    proposal["decisions"]["piece:0"]["disposition"] = json!({"include":[id]});
    proposal["decisions"]["piece:0"]["rationale"] = json!("explicitly describes symptom");
    write(&path, DRAFT, &proposal)?;
    assert!(plan(&pair, &w, root).is_err());
    proposal["contributors"] = json!([author, "anthropic/claude-opus-5-6"]);
    write(&path, DRAFT, &proposal)?;
    for alias in ["opus", "gpt"] {
        assert!(
            capture(&pair, &w, root, alias, |_, _, _, _| panic!(
                "not independent"
            ))
            .is_err()
        );
    }
    capture(&pair, &w, root, "glm", |provider, model, prompt, _| {
        assert!(!prompt.contains("Missing symptom relationship"));
        let data: Value = serde_json::from_str(prompt)?;
        let mut findings = json!({});
        for (k, spans) in data["spans"].as_object().unwrap() {
            let checked: BTreeMap<_, _> = spans
                .as_object()
                .unwrap()
                .keys()
                .map(|key| (key, true))
                .collect();
            findings[k] = json!({"supported":true,"entailment":"X is a symptom of Y","qualifications":"No stated restrictions","checked":checked});
        }
        transport::synthetic(
            provider,
            model,
            &json!({"issues":[],"findings":findings}).to_string(),
        )
    })?;
    let (proof, actual) = project(&pair, &w, root)?;
    assert_eq!(actual, entries);
    assert_eq!(proof.audit["correction_of"]["resolution"], owner);
    assert!(capture(&pair, &w, root, "glm", |_, _, _, _| panic!("retry")).is_err());
    owner["receipt_sha256"] = json!("different");
    write(&path, "resolution.json", &owner)?;
    assert!(project(&pair, &w, root).is_err());
    Ok(())
}

#[test]
fn mapping_uses_reviewed_roles_but_cannot_dispose_a_piece() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let path = root.join("proposals.json");
    let binding = inventory(&pair, &w, root)?.binding;
    let entries = Reading::parse(&sign(), &w)?.entries;
    let (id, c) = entries.first_key_value().unwrap();
    let mut proposed = json!({"binding":binding,"claims":[c],"patterns":[]});
    let inspect = |v: &Value| -> Result<Value> {
        write(root, "proposals.json", v)?;
        map_records(&pair, &w, root, &path)
    };
    let result = inspect(&proposed)?;
    assert_eq!(result["piece_records"]["piece:0"], json!([id]));
    assert_eq!(result["records"][id], *c);
    assert!(!present(root)?);
    assert!(project(&pair, &w, root).is_err());
    proposed["claims"][0]["object"] = c["subject"].clone();
    assert!(inspect(&proposed).is_err());
    proposed["claims"] = json!([]);
    assert_eq!(inspect(&proposed)?["unmapped"], json!(["piece:0"]));
    proposed["binding"] = json!("old");
    assert!(inspect(&proposed).is_err());
    Ok(())
}

#[test]
fn unscoped_label_can_be_reviewed_but_never_supplies_an_assertion() -> Result<()> {
    let s = fixture()?;
    s.db.execute("UPDATE page SET body='HEART.'", [])?;
    s.db.execute("UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',6,'$.path',json_array('Atlas','Heart'),'$.role','plate label','$.scoped',json('false'))",[])?;
    let dir = tempfile::tempdir()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let p = inventory(&pair, &w, dir.path())?;
    let mut draft = json!({"binding":p.binding,"author":"A","claims":[],"patterns":[],"decisions":{"piece:0":{"disposition":"no_relevant_assertion","evidence":p.pieces,"rationale":"Only the illustration title"}}});
    write(dir.path(), DRAFT, &draft)?;
    let ready = plan(&pair, &w, dir.path())?;
    assert!(project(&pair, &w, dir.path()).is_err());
    write(
        dir.path(),
        CHECK,
        &json!({"draft_sha256":ready["draft_sha256"],"reviewer":"B","findings":{"decision:piece:0":{"supported":true,"entailment":"Identifies an illustration only","qualifications":"No predicate","evidence":p.pieces}}}),
    )?;
    assert!(project(&pair, &w, dir.path())?.1.is_empty());
    draft["decisions"]["piece:0"]["disposition"] = json!("source_indeterminate");
    write(dir.path(), DRAFT, &draft)?;
    assert!(plan(&pair, &w, dir.path()).is_err());
    s.db.execute("UPDATE page SET body='ACHE!!'", [])?;
    let changed = Window::new(&s, &units, 0)?;
    assert!(inventory(&Pair::new(&changed, None)?, &changed, dir.path()).is_err());
    Ok(())
}

#[test]
fn reasons_keep_the_original_comparison_not_a_nearby_duplicate() -> Result<()> {
    use crate::graph::claims::{Detail, Qualifier, Relation, Target};
    let s = fixture()?;
    let text = "Café. It is better to rest than to run; first, because pain passes sooner; and second, because fatigue is less. Do not run.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.chars().count()],
    )?;
    let unit = s.unit("u")?;
    let cite = |t: &str| {
        let start = text.find(t).unwrap();
        s.anchor(&unit, start..start + t.len())
    };
    let mut c = Claim {
        subject: cite("rest")?,
        relation: Relation::ExpectedBenefit,
        predicate: cite("passes")?,
        object: cite("pain")?,
        qualifiers: vec![],
    };
    assert!(c.check_source_review(&s).is_err());
    c.qualifiers.push(Qualifier {
        target: Target::Relation,
        detail: Detail::Alternative,
        evidence: cite("run")?,
    });
    c.check_source_review(&s)?;
    assert!(c.check_support(&s).is_err());
    c.predicate = cite("fatigue is")?;
    assert!(c.check_source_review(&s).is_err());
    c.object = cite("fatigue")?;
    c.check_source_review(&s)?;
    let last = text.rfind("run").unwrap();
    c.qualifiers[0].evidence = s.anchor(&unit, last..last + 3)?;
    assert!(c.check_source_review(&s).is_err());
    Ok(())
}

#[test]
fn an_embedded_outcome_keeps_its_frequency_off_the_care_plan() -> Result<()> {
    use crate::graph::claims::{Detail, Frequency, Qualifier, Relation, Target};
    let s = fixture()?;
    let text = "Escape from the usually severe result of X depends on rest.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.chars().count()],
    )?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let cite = |t: &str| {
        let start = text.find(t).unwrap();
        s.anchor(&units[0], start..start + t.len())
    };
    let result = Claim {
        subject: cite("X")?,
        predicate: cite("result of")?,
        object: cite("severe result")?,
        relation: Relation::Outcome,
        qualifiers: vec![Qualifier {
            target: Target::Relation,
            detail: Detail::Frequency(Frequency::Usual),
            evidence: cite("usually")?,
        }],
    };
    let mut care = Claim {
        subject: cite("X")?,
        predicate: cite("depends on")?,
        object: cite("rest")?,
        relation: Relation::GeneralCare,
        qualifiers: vec![Qualifier {
            target: Target::Relation,
            detail: Detail::Degree,
            evidence: cite("Escape from the usually severe result")?,
        }],
    };
    assert!(validate_records(&w, vec![care.clone()], &[]).is_err());
    let records = validate_records(&w, vec![care.clone(), result.clone()], &[])?;
    assert_eq!(
        records[&care.validate(&s)?]["qualifiers"][0]["detail"]["kind"],
        "degree"
    );
    assert_eq!(
        records[&result.validate(&s)?]["qualifiers"][0]["detail"]["value"],
        "usual"
    );
    care.qualifiers.push(result.qualifiers[0].clone());
    assert!(validate_records(&w, vec![care.clone(), result.clone()], &[]).is_err());
    care.qualifiers[0].evidence = cite("Escape")?;
    assert!(validate_records(&w, vec![care, result], &[]).is_err());
    Ok(())
}

#[test]
fn prospective_frequency_and_relief_require_exact_roles_and_occurrences() -> Result<()> {
    use crate::graph::claims::{Detail, Frequency, Qualifier, Relation, Target};
    let s = fixture()?;
    let text = "É. In most cases the swelling recedes. Warmth will diminish pain.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.chars().count()],
    )?;
    let unit = s.unit("u")?;
    let cite = |t: &str| {
        let start = text.find(t).unwrap();
        s.anchor(&unit, start..start + t.len())
    };
    let mut c = Claim {
        subject: cite("swelling")?,
        relation: Relation::Progression,
        predicate: cite("recedes")?,
        object: cite("recedes")?,
        qualifiers: vec![],
    };
    assert!(c.check_source_review(&s).is_err());
    c.qualifiers.push(Qualifier {
        target: Target::Claim,
        detail: Detail::Frequency(Frequency::Usual),
        evidence: cite("In most cases")?,
    });
    c.check_source_review(&s)?;
    assert!(c.check_support(&s).is_err());
    c.qualifiers[0].evidence = cite("most")?;
    assert!(c.check_source_review(&s).is_err());
    c.qualifiers[0].evidence = cite("In most cases")?;
    c.qualifiers[0].detail = Detail::Frequency(Frequency::Always);
    assert!(c.check_source_review(&s).is_err());
    let mut relief = Claim {
        subject: cite("Warmth")?,
        relation: Relation::RelievesSymptom,
        predicate: cite("will diminish")?,
        object: cite("pain")?,
        qualifiers: vec![],
    };
    relief.check_source_review(&s)?;
    assert!(relief.check_support(&s).is_err());
    std::mem::swap(&mut relief.subject, &mut relief.object);
    assert!(relief.check_source_review(&s).is_err());
    Ok(())
}

#[test]
fn offline_rebuild_replays_independent_empty_units_and_rejects_missing_check() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let ledger = tempfile::tempdir()?;
    let dir = ledger.path().join(digest(b"u"));
    fs::create_dir(&dir)?;
    s.db.execute("UPDATE page SET body='Chapter heading    '", [])?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let p = plan(&pair, &w, &dir)?;
    let evidence = &p["pieces"];
    let proposal = json!({"binding":p["binding"],"author":"A","claims":[],"patterns":[],
        "decisions":{"piece:0":{"disposition":"no_relevant_assertion","evidence":evidence,"rationale":"Heading only"}}});
    write(&dir, DRAFT, &proposal)?;
    let ready = plan(&pair, &w, &dir)?;
    write(
        &dir,
        CHECK,
        &json!({"draft_sha256":ready["draft_sha256"],"reviewer":"B",
        "findings":{"decision:piece:0":{"supported":true,"entailment":"Only chapter label",
        "qualifications":"No claims to qualify","evidence":evidence}}}),
    )?;
    let rebuild = || replay(&s, &units, 0, ledger.path(), &Dependencies::default(), None);
    let (proof, entries) = rebuild()?;
    assert!(entries.is_empty());
    assert_eq!(proof.audit["method"], METHOD);
    assert_eq!(
        proof.audit["decisions"]["piece:0"]["disposition"],
        "no_relevant_assertion"
    );
    fs::remove_file(dir.join(CHECK))?;
    assert!(rebuild().is_err());
    Ok(())
}

pub(in crate::graph) fn source_fixture(
    source: &Source,
    ledger: &Path,
    i: usize,
    answer: &Value,
) -> Result<Entries> {
    let units = source.units()?;
    let w = Window::new(source, &units, i)?;
    let pair = Pair::new(&w, None)?;
    let dir = ledger.join(digest(units[i].id.as_bytes()));
    fs::create_dir(&dir)?;
    let p = plan(&pair, &w, &dir)?;
    let result = Reading::parse(answer, &w)?.entries;
    let claims: Vec<_> = result
        .iter()
        .filter(|(id, _)| id.starts_with("claim:"))
        .map(|(_, c)| c)
        .collect();
    let patterns: Vec<_> = result
        .iter()
        .filter(|(id, _)| id.starts_with("pattern:"))
        .map(|(_, c)| c)
        .collect();
    let ids = result.keys().collect::<Vec<_>>();
    let (disposition, reason) = if ids.is_empty() {
        (json!("no_relevant_assertion"), "Label only")
    } else {
        (json!({"include":ids}), "Explicit assertion")
    };
    let draft = json!({"binding":p["binding"],"author":"A","claims":claims,"patterns":patterns,
        "decisions":{"piece:0":{"disposition":disposition,"evidence":p["pieces"],"rationale":reason}}});
    write(&dir, DRAFT, &draft)?;
    let mut findings = BTreeMap::new();
    for id in result
        .keys()
        .map(String::as_str)
        .chain(["decision:piece:0"])
    {
        findings.insert(id,json!({"supported":true,"entailment":reason,"qualifications":"Stated order preserved","evidence":p["pieces"]}));
    }
    let checked = plan(&pair, &w, &dir)?;
    write(
        &dir,
        CHECK,
        &json!({"draft_sha256":checked["draft_sha256"],"reviewer":"B","findings":findings}),
    )?;
    Ok(result)
}

// Synthetic receipts exercise provenance and correction without live inference.
fn approved_source_findings(prompt: &str) -> Result<Value> {
    let data: Value = serde_json::from_str(prompt)?;
    let mut findings = json!({});
    for (id, spans) in data["spans"].as_object().unwrap() {
        let checked: BTreeMap<_, _> = spans
            .as_object()
            .unwrap()
            .keys()
            .map(|key| (key, true))
            .collect();
        findings[id] = json!({"supported":true,"entailment":"Explicit source assertion",
            "qualifications":"No stated restriction omitted","checked":checked});
    }
    Ok(findings)
}

#[test]
fn negative_findings_without_issues_remain_correctable_and_bad_receipts_are_visible() -> Result<()>
{
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    for false_citation in [false, true] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let p = plan(&pair, &w, root)?;
        let entries = Reading::parse(&sign(), &w)?.entries;
        let (id, claim) = entries.first_key_value().unwrap();
        let proposal = json!({"binding":p["binding"],"author":"openai-codex/gpt-6.3-astra",
            "contributors":["openai-codex/gpt-6.3-astra"],"claims":[claim],"patterns":[],
            "decisions":{"piece:0":{"disposition":{"include":[id]},"evidence":p["pieces"],"rationale":"sign"}}});
        write(root, DRAFT, &proposal)?;
        capture(&pair, &w, root, "opus", |provider, model, prompt, _| {
            let mut findings = approved_source_findings(prompt)?;
            if false_citation {
                findings[id]["checked"]["/object/0"] = json!(false);
            } else {
                findings[id]["supported"] = json!(false);
            }
            transport::synthetic(
                provider,
                model,
                &json!({"issues":[],"findings":findings}).to_string(),
            )
        })?;
        assert!(project(&pair, &w, root).is_err());
        let disputed = plan(&pair, &w, root)?;
        assert_eq!(disputed["negative_ids"], json!([id]));
        assert_eq!(disputed["pure_omission"], false);
        let receipt: Value = serde_json::from_slice(&fs::read(root.join("source-model.json"))?)?;
        for response in [
            json!({"issues":[],"findings":{}}),
            json!({"issues":[],"findings":{"unknown":{"supported":false}}}),
            json!({"issues":["omission"],"findings":null}),
        ] {
            let mut malformed = receipt.clone();
            malformed["message"]["content"][0]["text"] = json!(response.to_string());
            write(root, "source-model.json", &malformed)?;
            assert!(plan(&pair, &w, root).is_err());
        }
        let mut malformed = receipt.clone();
        let mut response: Value =
            serde_json::from_str(receipt["message"]["content"][0]["text"].as_str().unwrap())?;
        response["issues"] = json!(["Missing assertion"]);
        response["findings"][id]["checked"]
            .as_object_mut()
            .unwrap()
            .remove("/object/0");
        malformed["message"]["content"][0]["text"] = json!(response.to_string());
        write(root, "source-model.json", &malformed)?;
        assert!(plan(&pair, &w, root).is_err());
        let mut stale = receipt.clone();
        stale["start"]["binding"]["draft_sha256"] = json!("stale");
        write(root, "source-model.json", &stale)?;
        assert!(plan(&pair, &w, root).is_err());
        write(root, "source-model.json", &receipt)?;
        let correction = root.join("correction");
        fs::create_dir(&correction)?;
        write(
            &correction,
            "resolution.json",
            &json!({"owner":"editor",
            "decision":"remove rejected assertion","rationale":"bound negative finding",
            "evidence":p["pieces"],"draft_sha256":disputed["draft_sha256"],
            "receipt_sha256":disputed["disputed_receipt_sha256"]}),
        )?;
        let binding = plan(&pair, &w, root)?["binding"].clone();
        let mut corrected = proposal;
        corrected["binding"] = binding;
        corrected["contributors"] =
            json!(["openai-codex/gpt-6.3-astra", "anthropic/claude-opus-5-6"]);
        corrected["claims"] = json!([]);
        corrected["decisions"]["piece:0"]["disposition"] = json!("source_indeterminate");
        write(&correction, DRAFT, &corrected)?;
        capture(&pair, &w, root, "glm", |provider, model, prompt, _| {
            transport::synthetic(
                provider,
                model,
                &json!({"issues":[],"findings":approved_source_findings(prompt)?}).to_string(),
            )
        })?;
        let (_, admitted) = project(&pair, &w, root)?;
        assert!(admitted.is_empty());
    }
    Ok(())
}

#[test]
fn historical_missing_findings_are_disputable_but_never_additively_approved() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    for omit_findings in [false, true] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let p = plan(&pair, &w, root)?;
        let entries = Reading::parse(&sign(), &w)?.entries;
        let (id, claim) = entries.first_key_value().unwrap();
        write(
            root,
            DRAFT,
            &json!({"binding":p["binding"],"author":"openai-codex/gpt-6.3-astra",
            "contributors":["openai-codex/gpt-6.3-astra"],"claims":[claim],"patterns":[],
            "decisions":{"piece:0":{"disposition":{"include":[id]},"evidence":p["pieces"],"rationale":"sign"}}}),
        )?;
        let mut historical_request = (String::new(), String::new());
        capture(
            &pair,
            &w,
            root,
            "opus",
            |provider, model, prompt, schema| {
                historical_request = (prompt.to_owned(), schema.to_owned());
                transport::synthetic(
                    provider,
                    model,
                    &json!({"issues":[],"findings":
                approved_source_findings(prompt)?})
                    .to_string(),
                )
            },
        )?;
        let response = if omit_findings {
            json!({"issues":["Missing restriction"]})
        } else {
            json!({"issues":["Missing restriction"],"findings":{}})
        };
        historical_named_receipt(
            root,
            &historical_request.0,
            &historical_request.1,
            &response,
        )?;
        let disputed = plan(&pair, &w, root)?;
        assert_eq!(disputed["negative_ids"], json!([]));
        assert_eq!(disputed["pure_omission"], false);
        assert!(project(&pair, &w, root).is_err());
    }
    Ok(())
}

#[test]
fn historical_numeric_receipt_replays_its_exact_original_request() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let entries = Reading::parse(&sign(), &w)?.entries;
    let (id, claim) = entries.first_key_value().unwrap();
    write(
        root,
        DRAFT,
        &json!({"binding":p["binding"],"author":"openai-codex/gpt-6.3-astra",
        "contributors":["openai-codex/gpt-6.3-astra"],"claims":[claim],"patterns":[],
        "decisions":{"piece:0":{"disposition":{"include":[id]},"evidence":p["pieces"],"rationale":"sign"}}}),
    )?;
    let mut request = String::new();
    let mut schema = String::new();
    let mut response = json!({});
    capture(
        &pair,
        &w,
        root,
        "opus",
        |provider, model, prompt, contract| {
            request = prompt.to_owned();
            schema = contract.to_owned();
            response = json!({"issues":[],"findings":approved_source_findings(prompt)?});
            transport::synthetic(provider, model, &response.to_string())
        },
    )?;
    let mut prompt: Value = serde_json::from_str(&request)?;
    let mut contract: Value = serde_json::from_str(&schema)?;
    let instructions = prompt["instructions"].as_str().unwrap().replace(
        "For each finding, checked is an object with exactly the keys supplied in that item's spans. For each named citation return true only if you verified that specific occurrence in its assigned role and scope; otherwise return false and explain the issue. Do not generate citation numbers.",
        "Cite the numeric indexes of the source spans actually checked for that item (zero based, all roles required).");
    prompt["instructions"] = json!(historical_instructions(&instructions));
    contract["properties"]["issues"] = json!({"type":"array","items":{"type":"string"}});
    for (key, spans) in prompt["spans"].as_object_mut().unwrap() {
        let ordered: Vec<Value> = spans.as_object().unwrap().values().cloned().collect();
        let indexes: Vec<usize> = (0..ordered.len()).collect();
        contract["properties"]["findings"]["properties"][key]["properties"]["checked"] =
            json!({"type":"array","items":{"type":"integer","enum":indexes}});
        response["findings"][key]["checked"] = json!(indexes);
        *spans = json!(ordered);
    }
    let mut start: Value = serde_json::from_slice(&fs::read(root.join("source-model.started"))?)?;
    start["binding"]
        .as_object_mut()
        .unwrap()
        .remove("citations");
    start["binding"]["request"] = json!(digest(&serde_json::to_vec(&(
        prompt.to_string(),
        contract.to_string(),
        transport::review_policy()
    ))?));
    write(root, "source-model.started", &start)?;
    let mut receipt: Value = serde_json::from_slice(&fs::read(root.join("source-model.json"))?)?;
    receipt["start"] = start.clone();
    receipt["message"]["content"][0]["text"] = json!(response.to_string());
    write(root, "source-model.json", &receipt)?;
    let (_, admitted) = project(&pair, &w, root)?;
    assert_eq!(admitted, entries);
    assert!(plan(&pair, &w, root)?.get("negative_ids").is_none());
    response["findings"][id]["supported"] = json!(false);
    receipt["message"]["content"][0]["text"] = json!(response.to_string());
    write(root, "source-model.json", &receipt)?;
    assert_eq!(plan(&pair, &w, root)?["negative_ids"], json!([id]));
    assert!(project(&pair, &w, root).is_err());
    start["binding"]["request"] = json!("changed historical request");
    receipt["start"] = start.clone();
    write(root, "source-model.started", &start)?;
    write(root, "source-model.json", &receipt)?;
    assert!(plan(&pair, &w, root).is_err());
    Ok(())
}

#[test]
fn corrections_cannot_retry_rejected_records_by_changing_unrelated_ids() -> Result<()> {
    use crate::graph::claims::Relation;
    let s = fixture()?;
    let text = "X is a symptom of Y. Z is a symptom of Y. W is a symptom of Y.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.chars().count()],
    )?;
    let unit = s.unit("u")?;
    let mut claims = vec![];
    for sign in ["X", "Z", "W"] {
        let start = text.find(sign).unwrap();
        claims.push(Claim {
            subject: s.anchor(&unit, start + 18..start + 19)?,
            predicate: s.anchor(&unit, start + 2..start + 17)?,
            object: s.anchor(&unit, start..start + 1)?,
            relation: Relation::Sign,
            qualifiers: vec![],
        });
    }
    let ids: Vec<_> = claims
        .iter()
        .map(|c| c.validate(&s))
        .collect::<Result<_>>()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    // Neither correction level may retain a rejected record through an
    // unrelated change. Typed omissions and corrected decisions preserve
    // approved records.
    for second_level in [false, true] {
        for rejection in [
            "unsupported",
            "false_citation",
            "disagreement",
            "decision",
            "pure_omission",
        ] {
            let dir = tempfile::tempdir()?;
            let root = dir.path();
            let p = plan(&pair, &w, root)?;
            let author = "openai-codex/gpt-6.3-astra";
            let mut proposal = json!({"binding":p["binding"],"author":author,"contributors":[author],
                "claims":if second_level {json!([])} else {json!([claims[0],claims[1]])},
                "patterns":[],"decisions":{"piece:0":{"disposition":if second_level {
                    json!("no_relevant_assertion")
                } else {json!({"include":[ids[0],ids[1]]})},
                "evidence":p["pieces"],"rationale":"initial reading"}}});
            write(root, DRAFT, &proposal)?;
            capture(&pair, &w, root, "opus", |provider, model, prompt, _| {
                let mut findings = approved_source_findings(prompt)?;
                if !second_level {
                    match rejection {
                        "unsupported" => findings[&ids[0]]["supported"] = json!(false),
                        "false_citation" => {
                            findings[&ids[0]]["checked"]["/object/0"] = json!(false)
                        }
                        "decision" => findings["decision:piece:0"]["supported"] = json!(false),
                        _ => (),
                    }
                }
                transport::synthetic(
                    provider,
                    model,
                    &json!({"issues":if rejection == "disagreement" && !second_level {
                        json!([{"kind":"disagreement","id":ids[0],"detail":"Misstates a source restriction"}])
                    } else {json!([{"kind":"omission","detail":"Omitted source assertion"}])},
                    "findings":findings}).to_string(),
                )
            })?;
            let first = root.join("correction");
            let mut path = first.clone();
            for level in 0..=usize::from(second_level) {
                let disputed = plan(&pair, &w, root)?;
                fs::create_dir(&path)?;
                write(
                    &path,
                    "resolution.json",
                    &json!({"owner":"editor",
                    "decision":"correct bound findings","rationale":"preserve only supported assertions",
                    "evidence":p["pieces"],"draft_sha256":disputed["draft_sha256"],
                    "receipt_sha256":disputed["disputed_receipt_sha256"]}),
                )?;
                proposal["binding"] = plan(&pair, &w, root)?["binding"].clone();
                proposal["contributors"] = if level == 0 {
                    json!([author, "anthropic/claude-opus-5-6"])
                } else {
                    json!([author, "anthropic/claude-opus-5-6", "zai/glm-5.4"])
                };
                if second_level && level == 0 {
                    proposal["claims"] = json!([claims[0], claims[1]]);
                    proposal["decisions"]["piece:0"]["disposition"] =
                        json!({"include":[ids[0],ids[1]]});
                    write(&path, DRAFT, &proposal)?;
                    capture(&pair, &w, root, "glm", |provider, model, prompt, _| {
                        let mut findings = approved_source_findings(prompt)?;
                        match rejection {
                            "unsupported" => findings[&ids[0]]["supported"] = json!(false),
                            "false_citation" => {
                                findings[&ids[0]]["checked"]["/object/0"] = json!(false)
                            }
                            "decision" => findings["decision:piece:0"]["supported"] = json!(false),
                            _ => (),
                        }
                        transport::synthetic(
                            provider,
                            model,
                            &json!({"issues":if rejection == "disagreement" {
                                json!([{"kind":"disagreement","id":ids[0],"detail":"Misstates a restriction"}])
                            } else {json!([{"kind":"omission","detail":"Another omission"}])},
                            "findings":findings}).to_string(),
                        )
                    })?;
                    path = path.join("correction");
                    continue;
                }
                // An added/changed unrelated record cannot erase the rejection.
                proposal["claims"] = if rejection == "pure_omission" || rejection == "decision" {
                    json!([claims[0], claims[1], claims[2]])
                } else {
                    json!([claims[0], claims[2]])
                };
                proposal["decisions"]["piece:0"]["disposition"] =
                    if rejection == "pure_omission" || rejection == "decision" {
                        json!({"include":ids})
                    } else {
                        json!({"include":[ids[0],ids[2]]})
                    };
                write(&path, DRAFT, &proposal)?;
                if rejection != "pure_omission" && rejection != "decision" {
                    assert!(plan(&pair, &w, root).is_err());
                    assert!(
                        capture(
                            &pair,
                            &w,
                            root,
                            if second_level { "kimi" } else { "glm" },
                            |_, _, _, _| panic!("agreement retry")
                        )
                        .is_err()
                    );
                    proposal["claims"] = json!([claims[1], claims[2]]);
                    proposal["decisions"]["piece:0"]["disposition"] =
                        json!({"include":[ids[1],ids[2]]});
                    write(&path, DRAFT, &proposal)?;
                } else if second_level && rejection == "pure_omission" {
                    let mut removed = proposal.clone();
                    removed["claims"] = json!([claims[1], claims[2]]);
                    removed["decisions"]["piece:0"]["disposition"] =
                        json!({"include":[ids[1],ids[2]]});
                    write(&path, DRAFT, &removed)?;
                    assert!(plan(&pair, &w, root).is_err());
                    write(&path, DRAFT, &proposal)?;
                }
                capture(
                    &pair,
                    &w,
                    root,
                    if second_level { "kimi" } else { "glm" },
                    |provider, model, prompt, _| {
                        transport::synthetic(
                            provider,
                            model,
                            &json!({"issues":[],"findings":approved_source_findings(prompt)?})
                                .to_string(),
                        )
                    },
                )?;
                let (_, admitted) = project(&pair, &w, root)?;
                assert_eq!(
                    admitted.contains_key(&ids[0]),
                    rejection == "pure_omission" || rejection == "decision"
                );
            }
        }
    }
    Ok(())
}

fn historical_instructions(instructions: &str) -> String {
    instructions.replace(
        " Return omissions and substantive disagreements as typed issues. An omission has kind omission and detail; a disagreement has kind disagreement, the exact record or decision id, and detail. Name every disputed existing item, even if its finding is marked supported. Do not rewrite the draft.",
        " Return all omissions and substantive disagreements in issues. Do not rewrite the draft.")
}

// Rebind synthetic historical receipts to the old request bytes, not today's
// response schema. Real retained receipts are never rewritten.
fn historical_named_receipt(
    root: &Path,
    prompt: &str,
    schema: &str,
    response: &Value,
) -> Result<()> {
    let mut prompt: Value = serde_json::from_str(prompt)?;
    prompt["instructions"] = json!(historical_instructions(
        prompt["instructions"].as_str().unwrap()
    ));
    let mut schema: Value = serde_json::from_str(schema)?;
    schema["properties"]["issues"] = json!({"type":"array","items":{"type":"string"}});
    let mut start: Value = serde_json::from_slice(&fs::read(root.join("source-model.started"))?)?;
    start["binding"]["citations"] = json!("named-citations:1");
    start["binding"]["request"] = json!(digest(&serde_json::to_vec(&(
        prompt.to_string(),
        schema.to_string(),
        transport::review_policy()
    ))?));
    let mut receipt: Value = serde_json::from_slice(&fs::read(root.join("source-model.json"))?)?;
    receipt["start"] = start.clone();
    receipt["message"]["content"][0]["text"] = json!(response.to_string());
    write(root, "source-model.started", &start)?;
    write(root, "source-model.json", &receipt)
}

fn begin_correction(pair: &Pair, w: &Window, root: &Path, path: &Path) -> Result<Value> {
    let disputed = plan(pair, w, root)?;
    fs::create_dir(path)?;
    write(
        path,
        "resolution.json",
        &json!({"owner":"editor",
        "decision":"correct the bound source dispute","rationale":"source fidelity",
        "evidence":disputed["pieces"],"draft_sha256":disputed["draft_sha256"],
        "receipt_sha256":disputed["disputed_receipt_sha256"]}),
    )?;
    Ok(plan(pair, w, root)?["binding"].clone())
}

fn synthetic_source_review(
    pair: &Pair,
    w: &Window,
    root: &Path,
    alias: &str,
    issues: Value,
    rejected: Option<&str>,
) -> Result<()> {
    capture(pair, w, root, alias, |provider, model, prompt, _| {
        let mut findings = approved_source_findings(prompt)?;
        if let Some(id) = rejected {
            findings[id]["supported"] = json!(false);
        }
        transport::synthetic(
            provider,
            model,
            &json!({"issues":issues,"findings":findings}).to_string(),
        )
    })
}

#[test]
fn rejected_root_record_cannot_return_in_a_second_level_omission_supplement() -> Result<()> {
    use crate::graph::claims::Relation;
    let s = fixture()?;
    let text = "X is a symptom of Y. Z is a symptom of Y. W is a symptom of Y.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.chars().count()],
    )?;
    let unit = s.unit("u")?;
    let claims: Vec<_> = ["X", "Z", "W"]
        .iter()
        .map(|name| {
            let start = text.find(*name).unwrap();
            Ok(Claim {
                subject: s.anchor(&unit, start + 18..start + 19)?,
                predicate: s.anchor(&unit, start + 2..start + 17)?,
                object: s.anchor(&unit, start..start + 1)?,
                relation: Relation::Sign,
                qualifiers: vec![],
            })
        })
        .collect::<Result<_>>()?;
    let ids: Vec<_> = claims
        .iter()
        .map(|c| c.validate(&s))
        .collect::<Result<_>>()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let author = "openai-codex/gpt-6.1-sol";
    let mut proposal = json!({"binding":p["binding"],"author":author,"contributors":[author],
        "claims":[claims[0],claims[1]],"patterns":[],"decisions":{"piece:0":{
            "disposition":{"include":[ids[0],ids[1]]},"evidence":p["pieces"],"rationale":"source signs"}}});
    write(root, DRAFT, &proposal)?;
    synthetic_source_review(&pair, &w, root, "opus", json!([]), Some(&ids[0]))?;
    let root_receipt: Value = serde_json::from_slice(&fs::read(root.join("source-model.json"))?)?;
    let first = root.join("correction");
    proposal["binding"] = begin_correction(&pair, &w, root, &first)?;
    proposal["contributors"] = json!([author, "anthropic/claude-opus-5-6"]);
    proposal["claims"] = json!([claims[1]]);
    proposal["decisions"]["piece:0"]["disposition"] = json!({"include":[ids[1]]});
    write(&first, DRAFT, &proposal)?;
    synthetic_source_review(
        &pair,
        &w,
        root,
        "glm",
        json!([{"kind":"omission","detail":"Missing W"}]),
        None,
    )?;
    assert_eq!(plan(&pair, &w, root)?["pure_omission"], true);
    let second = first.join("correction");
    proposal["binding"] = begin_correction(&pair, &w, root, &second)?;
    proposal["contributors"] = json!([author, "anthropic/claude-opus-5-6", "zai/glm-5.4"]);
    proposal["claims"] = json!([claims[0], claims[1], claims[2]]);
    proposal["decisions"]["piece:0"]["disposition"] = json!({"include":ids});
    write(&second, DRAFT, &proposal)?;
    assert!(plan(&pair, &w, root).is_err());
    assert!(capture(&pair, &w, root, "kimi", |_, _, _, _| panic!("resurrection")).is_err());
    assert!(!independent::attempted(&second)?);
    proposal["claims"] = json!([claims[1], claims[2]]);
    proposal["decisions"]["piece:0"]["disposition"] = json!({"include":[ids[1],ids[2]]});
    write(&second, DRAFT, &proposal)?;
    synthetic_source_review(&pair, &w, root, "kimi", json!([]), None)?;
    let (proof, records) = project(&pair, &w, root)?;
    assert!(!records.contains_key(&ids[0]));
    assert_eq!(
        proof.audit["correction_of"]["correction_of"]["verification"],
        root_receipt
    );
    Ok(())
}

#[test]
fn legacy_untyped_disagreement_cannot_authorize_an_additive_correction() -> Result<()> {
    use crate::graph::claims::Relation;
    let s = fixture()?;
    let text = "X is a symptom of Y. Z is a symptom of Y.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.len()],
    )?;
    let unit = s.unit("u")?;
    let claims: Vec<_> = ["X", "Z"]
        .iter()
        .map(|name| {
            let start = text.find(*name).unwrap();
            Ok(Claim {
                subject: s.anchor(&unit, start + 18..start + 19)?,
                predicate: s.anchor(&unit, start + 2..start + 17)?,
                object: s.anchor(&unit, start..start + 1)?,
                relation: Relation::Sign,
                qualifiers: vec![],
            })
        })
        .collect::<Result<_>>()?;
    let ids: Vec<_> = claims
        .iter()
        .map(|c| c.validate(&s))
        .collect::<Result<_>>()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let author = "openai-codex/gpt-6.1-sol";
    let mut proposal = json!({"binding":p["binding"],"author":author,"contributors":[author],
        "claims":[claims[0]],"patterns":[],"decisions":{"piece:0":{
            "disposition":{"include":[ids[0]]},"evidence":p["pieces"],"rationale":"source"}}});
    write(root, DRAFT, &proposal)?;
    let mut request = (String::new(), String::new());
    let mut response = json!({});
    capture(
        &pair,
        &w,
        root,
        "opus",
        |provider, model, prompt, schema| {
            request = (prompt.to_owned(), schema.to_owned());
            response = json!({"issues":[],"findings":approved_source_findings(prompt)?});
            transport::synthetic(provider, model, &response.to_string())
        },
    )?;
    historical_named_receipt(root, &request.0, &request.1, &response)?;
    assert!(project(&pair, &w, root)?.1.contains_key(&ids[0]));
    response["issues"] = json!(["The first claim misstates a restriction"]);
    historical_named_receipt(root, &request.0, &request.1, &response)?;
    let disputed = plan(&pair, &w, root)?;
    assert_eq!(disputed["pure_omission"], false);
    assert_eq!(disputed["negative_ids"], json!([]));
    let path = root.join("correction");
    proposal["binding"] = begin_correction(&pair, &w, root, &path)?;
    proposal["contributors"] = json!([author, "anthropic/claude-opus-5-6"]);
    proposal["claims"] = json!([claims[0], claims[1]]);
    proposal["decisions"]["piece:0"]["disposition"] = json!({"include":ids});
    write(&path, DRAFT, &proposal)?;
    assert!(plan(&pair, &w, root).is_err());
    assert!(
        capture(&pair, &w, root, "glm", |_, _, _, _| panic!(
            "untyped issue retry"
        ))
        .is_err()
    );
    proposal["claims"] = json!([claims[1]]);
    proposal["decisions"]["piece:0"]["disposition"] = json!({"include":[ids[1]]});
    write(&path, DRAFT, &proposal)?;
    synthetic_source_review(&pair, &w, root, "glm", json!([]), None)?;
    let (_, admitted) = project(&pair, &w, root)?;
    assert!(!admitted.contains_key(&ids[0]));
    assert!(admitted.contains_key(&ids[1]));
    Ok(())
}

#[test]
fn rejected_decisions_need_visible_changes_not_unrelated_records_or_rationales() -> Result<()> {
    use crate::graph::claims::Relation;
    let s = fixture()?;
    let text = "Unclear. X is a symptom of Y. Z is a symptom of Y.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    let second = text.find('Z').unwrap();
    let pieces = json!([
        {"passage":"p","segment":1,"span":{"scan":1,"start":0,"end":8}},
        {"passage":"p","segment":2,"span":{"scan":1,"start":9,"end":second-1}},
        {"passage":"p","segment":3,"span":{"scan":1,"start":second,"end":text.len()}}
    ]);
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces',json(?))",
        [pieces.to_string()],
    )?;
    let unit = s.unit("u")?;
    let claims: Vec<_> = ["X", "Z"]
        .iter()
        .map(|name| {
            let start = text.find(*name).unwrap();
            Ok(Claim {
                subject: s.anchor(&unit, start + 18..start + 19)?,
                predicate: s.anchor(&unit, start + 2..start + 17)?,
                object: s.anchor(&unit, start..start + 1)?,
                relation: Relation::Sign,
                qualifiers: vec![],
            })
        })
        .collect::<Result<_>>()?;
    let ids: Vec<_> = claims
        .iter()
        .map(|c| c.validate(&s))
        .collect::<Result<_>>()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    for retain_approved_record in [false, true] {
        for typed_disagreement in [false, true] {
            let dir = tempfile::tempdir()?;
            let root = dir.path();
            let p = plan(&pair, &w, root)?;
            let author = "openai-codex/gpt-6.1-sol";
            let mut proposal = json!({"binding":p["binding"],"author":author,"contributors":[author],
                "claims":if retain_approved_record {json!([claims[0]])} else {json!([])},
                "patterns":[],"decisions":{
                "piece:0":{"disposition":"no_relevant_assertion","evidence":[p["pieces"][0]],"rationale":"unclear"},
                "piece:1":{"disposition":if retain_approved_record {json!({"include":[ids[0]]})}
                    else {json!("no_relevant_assertion")},"evidence":[p["pieces"][1]],"rationale":"source"},
                "piece:2":{"disposition":"no_relevant_assertion","evidence":[p["pieces"][2]],"rationale":"source"}}});
            write(root, DRAFT, &proposal)?;
            let issues = if typed_disagreement {
                json!([{"kind":"disagreement","id":"decision:piece:0","detail":"Illegible is not empty"}])
            } else {
                json!([])
            };
            synthetic_source_review(
                &pair,
                &w,
                root,
                "opus",
                issues,
                if typed_disagreement {
                    None
                } else {
                    Some("decision:piece:0")
                },
            )?;
            let path = root.join("correction");
            proposal["binding"] = begin_correction(&pair, &w, root, &path)?;
            proposal["contributors"] = json!([author, "anthropic/claude-opus-5-6"]);
            let faithful = proposal.clone();
            proposal["claims"] = json!([claims[0], claims[1]]);
            proposal["decisions"]["piece:1"]["disposition"] = json!({"include":[ids[0]]});
            proposal["decisions"]["piece:2"]["disposition"] = json!({"include":[ids[1]]});
            for rationale_only in [false, true] {
                if rationale_only {
                    proposal["decisions"]["piece:0"]["rationale"] =
                        json!("changed private rationale");
                }
                write(&path, DRAFT, &proposal)?;
                assert!(plan(&pair, &w, root).is_err());
                assert!(
                    capture(&pair, &w, root, "glm", |_, _, _, _| panic!(
                        "unchanged decision"
                    ))
                    .is_err()
                );
            }
            proposal = faithful;
            proposal["decisions"]["piece:0"]["disposition"] = json!("source_indeterminate");
            write(&path, DRAFT, &proposal)?;
            synthetic_source_review(&pair, &w, root, "glm", json!([]), None)?;
            let (_, admitted) = project(&pair, &w, root)?;
            assert_eq!(admitted.contains_key(&ids[0]), retain_approved_record);
        }
    }
    Ok(())
}

#[test]
fn rejected_decision_meaning_cannot_return_by_reordering_or_duplicating_any_history() -> Result<()>
{
    use crate::graph::claims::Relation;
    let s = fixture()?;
    let text = "X is a symptom of Y. Z is a symptom of Y.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces[0].span.end',?)",
        [text.len()],
    )?;
    let unit = s.unit("u")?;
    let claims: Vec<_> = ["X", "Z"]
        .iter()
        .map(|name| {
            let start = text.find(*name).unwrap();
            Ok(Claim {
                subject: s.anchor(&unit, start + 18..start + 19)?,
                predicate: s.anchor(&unit, start + 2..start + 17)?,
                object: s.anchor(&unit, start..start + 1)?,
                relation: Relation::Sign,
                qualifiers: vec![],
            })
        })
        .collect::<Result<_>>()?;
    let ids: Vec<_> = claims
        .iter()
        .map(|c| c.validate(&s))
        .collect::<Result<_>>()?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let p = plan(&pair, &w, root)?;
    let author = "openai-codex/gpt-6.1-sol";
    let claim = serde_json::to_value(&claims[0])?;
    let histories = [
        json!([p["pieces"][0], claim["object"][0]]),
        json!([p["pieces"][0], claim["subject"][0]]),
    ];
    let mut proposal = json!({"binding":p["binding"],"author":author,"contributors":[author],
        "claims":claims,"patterns":[],"decisions":{"piece:0":{
            "disposition":{"include":ids},"evidence":histories[0],"rationale":"source signs"}}});
    write(root, DRAFT, &proposal)?;
    synthetic_source_review(&pair, &w, root, "opus", json!([]), Some("decision:piece:0"))?;
    let original_draft = fs::read(root.join(DRAFT))?;
    let original_start = fs::read(root.join("source-model.started"))?;
    let original_receipt = fs::read(root.join("source-model.json"))?;
    let first = root.join("correction");
    proposal["binding"] = begin_correction(&pair, &w, root, &first)?;
    proposal["contributors"] = json!([author, "anthropic/claude-opus-5-6"]);

    // The owner route must reject the same model-labelled names as CHECK and
    // HANDOFF; absence from this list is not evidence of a human identity.
    let mut resolution: Value = serde_json::from_slice(&fs::read(first.join("resolution.json"))?)?;
    for owner in [
        "Reviewer GPT-5",
        "Independent Claude Opus",
        "ChatGPT",
        "codex-5",
    ] {
        resolution["owner"] = json!(owner);
        write(&first, "resolution.json", &resolution)?;
        assert!(plan(&pair, &w, root).is_err(), "{owner}");
    }
    resolution["owner"] = json!("editor");
    write(&first, "resolution.json", &resolution)?;

    for (level, path) in [first.clone(), first.join("correction")].iter().enumerate() {
        if level == 1 {
            proposal["binding"] = begin_correction(&pair, &w, root, path)?;
            proposal["contributors"] = json!([author, "anthropic/claude-opus-5-6", "zai/glm-5.4"]);
        }
        for evidence in &histories[..=level] {
            for reorder_ids in [false, true] {
                for evidence_variant in 0..3 {
                    proposal["decisions"]["piece:0"]["disposition"] = if reorder_ids {
                        json!({"include":[ids[1],ids[0]]})
                    } else {
                        json!({"include":ids})
                    };
                    proposal["decisions"]["piece:0"]["evidence"] = match evidence_variant {
                        0 => evidence.clone(),
                        1 => json!([evidence[1], evidence[0]]),
                        _ => json!([evidence[1], evidence[0], evidence[1], evidence[0]]),
                    };
                    proposal["decisions"]["piece:0"]["rationale"] = json!("reworded rationale");
                    write(path, DRAFT, &proposal)?;
                    let error = plan(&pair, &w, root).unwrap_err().to_string();
                    assert!(
                        error.contains("correction must change rejected decision"),
                        "{error}"
                    );
                    assert!(
                        capture(
                            &pair,
                            &w,
                            root,
                            if level == 0 { "glm" } else { "kimi" },
                            |_, _, _, _| panic!("semantic retry")
                        )
                        .is_err()
                    );
                    assert!(!independent::attempted(path)?);
                }
            }
        }
        proposal["decisions"]["piece:0"]["evidence"] = if level == 0 {
            histories[1].clone()
        } else {
            json!([p["pieces"][0]])
        };
        write(path, DRAFT, &proposal)?;
        synthetic_source_review(
            &pair,
            &w,
            root,
            if level == 0 { "glm" } else { "kimi" },
            json!([]),
            if level == 0 {
                Some("decision:piece:0")
            } else {
                None
            },
        )?;
    }
    let (_, admitted) = project(&pair, &w, root)?;
    assert!(ids.iter().all(|id| admitted.contains_key(id)));
    assert_eq!(fs::read(root.join(DRAFT))?, original_draft);
    assert_eq!(fs::read(root.join("source-model.started"))?, original_start);
    assert_eq!(fs::read(root.join("source-model.json"))?, original_receipt);
    Ok(())
}

#[test]
fn untyped_historical_issues_do_not_prove_omission_or_explicit_decision_rejection() -> Result<()> {
    let s = fixture()?;
    let text = "Unclear. X is a symptom of Y.";
    s.db.execute("UPDATE page SET body=?", [text])?;
    let pieces = json!([
        {"passage":"p","segment":1,"span":{"scan":1,"start":0,"end":8}},
        {"passage":"p","segment":2,"span":{"scan":1,"start":9,"end":text.len()}}
    ]);
    s.db.execute(
        "UPDATE evidence SET record=json_set(record,'$.pieces',json(?))",
        [pieces.to_string()],
    )?;
    let units = s.units()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    for missing_decision in [false, true] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let p = plan(&pair, &w, root)?;
        let author = "openai-codex/gpt-6.1-sol";
        let proposal = json!({"binding":p["binding"],"author":author,"contributors":[author],
            "claims":[],"patterns":[],"decisions":{
                "piece:0":{"disposition":"no_relevant_assertion","evidence":[p["pieces"][0]],"rationale":"unclear"},
                "piece:1":{"disposition":"no_relevant_assertion","evidence":[p["pieces"][1]],"rationale":"source"}}});
        write(root, DRAFT, &proposal)?;
        let mut request = (String::new(), String::new());
        let mut response = json!({});
        capture(
            &pair,
            &w,
            root,
            "opus",
            |provider, model, prompt, schema| {
                request = (prompt.to_owned(), schema.to_owned());
                response = json!({"issues":["Missing assertion"],"findings":approved_source_findings(prompt)?});
                if missing_decision {
                    response["findings"]
                        .as_object_mut()
                        .unwrap()
                        .remove("decision:piece:0");
                }
                transport::synthetic(provider, model, &response.to_string())
            },
        )?;
        historical_named_receipt(root, &request.0, &request.1, &response)?;
        let disputed = plan(&pair, &w, root)?;
        assert_eq!(disputed["pure_omission"], false);
        assert_eq!(disputed["negative_ids"], json!([]));
        let path = root.join("correction");
        let mut corrected = proposal;
        corrected["binding"] = begin_correction(&pair, &w, root, &path)?;
        corrected["contributors"] = json!([author, "anthropic/claude-opus-5-6"]);
        let entries = Reading::parse(&sign(), &w)?.entries;
        let (id, claim) = entries.first_key_value().unwrap();
        corrected["claims"] = json!([claim]);
        corrected["decisions"]["piece:1"]["disposition"] = json!({"include":[id]});
        write(&path, DRAFT, &corrected)?;
        synthetic_source_review(&pair, &w, root, "glm", json!([]), None)?;
        assert_eq!(project(&pair, &w, root)?.1, entries);
    }
    Ok(())
}

fn write(dir: &Path, name: &str, value: &Value) -> Result<()> {
    fs::write(dir.join(name), serde_json::to_vec(value)?)?;
    Ok(())
}

#[test]
fn human_source_review_needs_independent_findings_for_every_role_and_piece() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let dir = tempfile::tempdir()?;
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let p = plan(&pair, &w, dir.path())?;
    let entries = Reading::parse(&sign(), &w)?.entries;
    let (id, claim) = entries.first_key_value().unwrap();
    let evidence = s.evidence("u")?;
    let mut proposal = json!({"binding":p["binding"],"author":"Ada","claims":[claim],"patterns":[],"decisions":{"piece:0":{"disposition":{"include":[id]},"rationale":"X is a symptom of Y","evidence":evidence}}});
    let review = || project(&pair, &w, dir.path());
    write(dir.path(), DRAFT, &proposal)?;
    assert!(review().is_err());
    let ready = plan(&pair, &w, dir.path())?;
    let finding = json!({"supported":true,"entailment":"Y has the sign X","qualifications":"No restrictions stated","evidence":evidence});
    let mut check = json!({"draft_sha256":ready["draft_sha256"],"reviewer":"Bea","findings":{(id):finding,"decision:piece:0":finding}});
    for identity in [
        "openrouter/anthropic/claude-sonnet-5",
        "github-copilot/gpt-5",
        "bedrock/anthropic.claude-opus",
        "sonnet-5",
        "haiku-5",
        "grok-4",
        "xai-grok",
        "llama-4",
        "moonshot-k3",
        "reviewer.gpt-5",
        "human/provider",
        "Reviewer GPT-5",
        "Independent Claude Opus",
        "ChatGPT",
        "codex-5",
        "G P T-5",
    ] {
        check["reviewer"] = json!(identity);
        write(dir.path(), CHECK, &check)?;
        assert!(review().is_err(), "{identity}");
    }
    check["reviewer"] = json!("Bea");
    write(dir.path(), CHECK, &check)?;
    let (proof, records) = review()?;
    assert_eq!(records[id]["subject"][0]["quote"], "Y");
    assert_eq!(proof.audit["original"]["status"], "incomplete");
    assert_eq!(proof.audit["human_adjudicated"][id], *claim);
    assert!(
        proof.audit["original"]["verified"]
            .as_object()
            .unwrap()
            .is_empty()
    );
    for (field, value) in [
        ("reviewer", json!(" ADA  ")),
        ("reviewer", json!("kimi-code-global/k3.1-pro")),
        ("reviewer", json!("openai-codex/gpt-6.3-astra")),
        ("reviewer", json!("modal/DeepSeek-V4.1-Flash")),
        ("reviewer", json!("anthropic/claude-sonnet-5")),
        ("reviewer", json!("claude-opus-4-5")),
        ("reviewer", json!("openai-codex/gpt-6.3-astra:high")),
        ("reviewer", json!("  ZAI / GLM-7 : high  ")),
        ("reviewer", json!("modal/DeepSeek-V9")),
        ("reviewer", json!("kimi-code-global/k9.1-pro:high")),
        ("draft_sha256", json!("stale")),
        ("findings", json!({(id):finding})),
    ] {
        let mut bad = check.clone();
        bad[field] = value;
        write(dir.path(), CHECK, &bad)?;
        assert!(review().is_err(), "{field}");
    }
    for (field, value) in [
        ("supported", json!(false)),
        ("evidence", claim["subject"].clone()),
        ("qualifications", json!("")),
    ] {
        let mut bad = check.clone();
        bad["findings"][id][field] = value;
        write(dir.path(), CHECK, &bad)?;
        assert!(review().is_err(), "{field}");
    }
    write(dir.path(), CHECK, &check)?;
    proposal["decisions"]["piece:0"]["rationale"] = json!("different wording");
    write(dir.path(), DRAFT, &proposal)?;
    assert!(review().is_err());
    for bad in [
        json!({}),
        json!({"piece:0":{"disposition":"no_relevant_assertion","evidence":evidence,"rationale":"absent"}}),
    ] {
        proposal["decisions"] = bad;
        write(dir.path(), DRAFT, &proposal)?;
        assert!(plan(&pair, &w, dir.path()).is_err());
    }
    Ok(())
}

#[test]
fn unique_anchor_is_a_suggestion_not_a_repaired_reading() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let ledger = tempfile::tempdir()?;
    let dir = ledger.path().join(digest(b"u"));
    let mut answer = sign();
    let mut wrong = answer["claims"][0].clone();
    wrong["predicate"][0]["occurrence"] = json!(7);
    answer["claims"].as_array_mut().unwrap().push(wrong);
    assert!(super::super::fixture(&s, ledger.path(), 0, &answer, None).is_err());
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let output = plan(&pair, &w, &dir)?;
    let hints = output["anchor_candidates"].as_array().unwrap();
    assert_eq!(hints.len(), 2);
    for hint in hints {
        assert_eq!(hint["path"], "/predicate/0");
        assert_eq!(hint["requested"]["occurrence"], 7);
        assert_eq!(
            hint["evidence"][0]["quote"],
            answer["claims"][0]["predicate"][0]["quote"]
        );
        assert!(
            output["obligations"]
                .as_array()
                .unwrap()
                .contains(&hint["obligation"])
        );
    }
    assert_eq!(output["original"]["readings"][0]["rejected"][0]["index"], 1);
    assert!(project(&pair, &w, &dir).is_err());
    Ok(())
}

#[test]
fn partial_rows_and_deferred_dependencies_cannot_disappear() -> Result<()> {
    let s = fixture()?;
    let units = s.units()?;
    let ledger = tempfile::tempdir()?;
    let dir = ledger.path().join(digest(b"u"));
    let mut answer = sign();
    answer["claims"].as_array_mut().unwrap().push(json!({}));
    answer["patterns"] = json!([{"indices":[0,1]}]);
    assert!(super::super::fixture(&s, ledger.path(), 0, &answer, None).is_err());
    let w = Window::new(&s, &units, 0)?;
    let pair = Pair::new(&w, None)?;
    let p = inventory(&pair, &w, &dir)?;
    for family in ["gpt", "glm"] {
        for item in ["proposal:0", "rejected_row:1", "patterns:0"] {
            assert!(p.obligations.contains(&format!("{family}:{item}")));
        }
    }
    let proposal = json!({"author":"A","binding":p.binding,"claims":[],"patterns":[],"decisions":{"piece:0":{"disposition":"no_relevant_assertion","evidence":p.pieces,"rationale":"not relevant"}}});
    write(&dir, DRAFT, &proposal)?;
    assert!(plan(&pair, &w, &dir).is_err());
    write(&dir, "flags.json", &json!({}))?;
    assert!(inventory(&pair, &w, &dir).is_err());
    Ok(())
}

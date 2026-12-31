//! Opt-in real-book CLI proof. No capture or retained editorial inputs.
use super::*;
use std::process::Command;

#[test]
#[ignore = "requires HB_BOOK and HB_CLI"]
fn source_card_cli() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let unit =
        "home-physician:1892:u:06b42c3c61e9d5c6a2986a913df79deb1f21c809ef9dac1c3ab3f4ebbb0290cf";
    let invoke = |cmd: &str, args: &[&str], ok: bool| -> Result<Value> {
        let out = Command::new(std::env::var_os("HB_CLI").context("HB_CLI")?)
            .arg(cmd)
            .arg(std::env::var_os("HB_BOOK").context("HB_BOOK")?)
            .args(["--unit", unit, "--ledger"])
            .arg(tmp.path())
            .args(args)
            .output()?;
        assert_eq!(
            out.status.success(),
            ok,
            "{cmd} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        if out.stdout.is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let cite = |q: &str, n: u8| json!([{"where":"target","quote":q,"occurrence":n}]);
    let mut answer = sign();
    let claim = &mut answer["claims"][0];
    claim["edge"]["from_condition"] = cite("a fracture of the thigh", 2);
    claim["edge"]["to_sign"] = cite("the position of the foot", 1);
    claim["predicate"] = cite("A characteristic sign of", 1);
    claim["qualifiers"] = json!([{"kind":"characteristic","value":null,"target":"claim","evidence":cite("characteristic",1)}]);
    let mut unsupported = answer.clone();
    unsupported["claims"][0]["qualifiers"] = json!([]);
    let empty = none("no_relevant_assertion");
    let pair = |manifest: &Value, answers: [&Value; 2]| -> Result<()> {
        let dir = Path::new(manifest["directory"].as_str().unwrap());
        fs::create_dir(dir)?;
        let mut hashes = vec![];
        for ((provider, model, family), data) in MODELS.into_iter().zip(answers) {
            let binding = &manifest["bindings"][family];
            store(&dir.join(format!("{family}.started")), binding)?;
            let path = dir.join(format!("{family}.json"));
            store(
                &path,
                &json!({"binding":binding,"message":{"provider":provider,"model":model,"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","name":"yield","arguments":{"data":data}}]}}),
            )?;
            hashes.push(digest(&fs::read(path)?));
        }
        if manifest["batch"].is_string() {
            store(&dir.join("sealed.json"), &hashes)?;
        }
        Ok(())
    };
    let manifest = invoke("readings", &["--bindings"], true)?;
    pair(&manifest, [&answer, &empty])?;
    let card = invoke("adjudicate", &[], true)?;
    assert_eq!(card["context"].as_array().unwrap().len(), 15);
    assert_eq!(card["highlights"][0]["citation"]["span"]["scan"], 883);
    let claim = &card["candidate"][0];
    let evidence: Vec<_> = card["highlights"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| &x["citation"])
        .collect();
    let support = json!({"entailment":"The authors call foot position a sign of the fracture.","qualifications":"Characteristic, not frequency."});
    let decision = |proof: &Value, disposition: Value, arg: &str, ok: bool| -> Result<Value> {
        let file = tmp.path().join("input");
        fs::write(
            &file,
            serde_json::to_vec(
                &json!({"reviewer":"offline control","rationale":"Compare the cited wording on scan 883","evidence":evidence,"proof":proof,"disposition":disposition}),
            )?,
        )?;
        invoke("adjudicate", &[arg, file.to_str().unwrap()], ok)
    };
    let select = json!({"select":{"candidate":card["card"],"support":support}});
    decision(&card["proof"], select, "--decision", true)?;
    let gate = |ok| invoke("readings", &["--require-complete"], ok);
    let selected = gate(true)?;
    assert_eq!(
        selected["human_adjudicated"][card["card"].as_str().unwrap()],
        *claim
    );
    assert_eq!(selected["verified"], json!({}));
    let dir = Path::new(manifest["directory"].as_str().unwrap());
    for (label, initial, reread, final_action) in [
        ("correction", &unsupported, &answer, None),
        ("addition", &empty, &empty, Some("source_indeterminate")),
        ("mismatch", &unsupported, &empty, Some("rejected")),
    ] {
        fs::rename(dir, tmp.path().join(label))?;
        pair(&manifest, [initial, initial])?;
        let addition = label == "addition";
        let shown = if addition {
            gate(true)?
        } else {
            invoke("adjudicate", &[], true)?
        };
        if !addition {
            assert_eq!(shown["reasons"][0]["kind"], "failed_check");
        }
        let proof = &shown[if addition { "addition_proof" } else { "proof" }];
        decision(
            proof,
            json!({"correct":{"claim":claim,"support":support}}),
            if addition { "--addition" } else { "--decision" },
            true,
        )?;
        assert_eq!(gate(false)?["status"], "pending_review");
        let blind = invoke("adjudicate", &[], true)?;
        assert_eq!(
            blind["bindings"]["gpt"]["context"],
            manifest["bindings"]["gpt"]["context"]
        );
        pair(&blind, [&answer, reread])?;
        if let Some(action) = final_action {
            let mismatch = invoke("adjudicate", &[], true)?;
            assert_eq!(mismatch["status"], "blind_mismatch");
            assert_eq!(mismatch["choices"].as_object().unwrap().len(), 2);
            decision(&mismatch["proof"], json!(action), "--decision", true)?;
        }
        let audit = gate(true)?;
        assert_eq!(
            audit["corroborated_corrections"].as_object().unwrap().len(),
            usize::from(final_action.is_none())
        );
        assert_eq!(
            audit["uncertainty"].as_array().unwrap().len(),
            usize::from(addition)
        );
        assert_eq!(audit["verified"], json!({}));
        println!("{label}: {}", audit["status"]);
    }
    Ok(())
}

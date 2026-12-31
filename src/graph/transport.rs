use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::borrow::Cow;
use std::fmt;
use std::io::{BufRead, BufReader, Seek, Write};
use std::process::{Command, Stdio};

// --no-session prevents saving, not automatic recovery or model substitution.
const SETTINGS: &str = r#"
autoResume: false
retry:
  enabled: false
  maxRetries: 0
  modelFallback: false
  usageAwareFallback: false
providers:
  anthropic:
    serverSideFallback: false
contextPromotion:
  enabled: false
compaction:
  enabled: false
  autoContinue: false
features:
  unexpectedStopDetection: "off"
advisor:
  enabled: false
autolearn:
  enabled: false
"#;

pub(super) fn request(provider: &str, model: &str, prompt: &str, schema: &str) -> Result<Value> {
    let dir = tempfile::tempdir().context("creating isolated OMP workspace")?;
    let settings = dir.path().join("reader.yml");
    std::fs::write(&settings, SETTINGS).context("configuring blind OMP reader")?;

    // Anonymous stdin avoids exposing the prompt in argv or blocking on two full pipes.
    let mut input = tempfile::tempfile()?;
    input.write_all(prompt.as_bytes())?;
    input.rewind()?;
    let mut child = Command::new("omp")
        .current_dir(dir.path())
        .args(["-p", "--model", &format!("{provider}/{model}")])
        .args([
            "--thinking",
            "low",
            "--no-tools",
            "--no-session",
            "--no-extensions",
        ])
        .args(["--no-context-files", "--no-skills", "--mode", "json"])
        .args(["--output-schema", schema, "--output-schema-mode", "strict"])
        .arg("--config")
        .arg(settings)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("starting blind OMP reader")?;
    let stdout = child.stdout.take().expect("piped OMP stdout");
    let capture = Capture::read(BufReader::new(stdout));
    let status = child.wait().context("waiting for OMP reader")?;
    capture.finish(provider, model, status.success())
}

// Keep the actual message available to the attempt ledger, never to diagnostics.
struct FailedMessage {
    reason: &'static str,
    message: Value,
}

impl fmt::Display for FailedMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason)
    }
}

impl fmt::Debug for FailedMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

pub(super) fn failed_message(error: &anyhow::Error) -> Option<&Value> {
    error.downcast_ref::<FailedMessage>().map(|e| &e.message)
}

#[derive(Default)]
struct Capture {
    message: Option<Value>,
    multiple: bool,
    fault: Option<&'static str>,
}

impl Capture {
    fn read(mut stream: impl BufRead) -> Self {
        // Updates can contain the entire response so far. Drain them one line at a time.
        let mut capture = Self::default();
        let mut line = Vec::new();
        loop {
            line.clear();
            match stream.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) if line.trim_ascii().is_empty() => continue,
                Ok(_) => (),
                Err(_) => {
                    capture.fault = Some("failed reading OMP event stream");
                    break;
                }
            }
            let Ok(super::unique::Unique(mut event)) = serde_json::from_slice(&line) else {
                capture.fault = Some("invalid OMP JSON event");
                continue;
            };
            match event["type"].as_str() {
                Some("message_end") if event["message"]["role"] == "assistant" => {
                    if capture.message.is_some() {
                        capture.multiple = true;
                    } else {
                        capture.message = Some(event["message"].take());
                    }
                }
                Some("error" | "auto_retry_start" | "auto_retry_end") => {
                    capture.fault = Some("OMP reported an error or retry");
                }
                None => capture.fault = Some("invalid OMP event envelope"),
                _ => (),
            }
        }
        capture
    }

    fn finish(self, provider: &str, model: &str, success: bool) -> Result<Value> {
        if self.multiple {
            bail!("OMP returned multiple assistant completions");
        }
        let fault = self.fault.or((!success).then_some("OMP command failed"));
        let Some(message) = self.message else {
            bail!(fault.unwrap_or("OMP returned no assistant completion"));
        };
        let reason = if let Some(reason) = fault {
            reason
        } else if message["provider"] != provider || message["model"] != model {
            "OMP assistant identity does not match the requested provider and model"
        } else if message["stopReason"] != "toolUse" || !message["errorMessage"].is_null() {
            "OMP provider failed or returned an incomplete response"
        } else if result(&message).is_err() {
            "expected one structured yield result"
        } else {
            return Ok(message);
        };
        Err(anyhow!(FailedMessage { reason, message }))
    }
}

pub(super) fn result(m: &Value) -> Result<Cow<'_, Value>> {
    let mut calls = m["content"]
        .as_array()
        .context("missing response blocks")?
        .iter()
        .filter(|b| b["type"] == "toolCall");
    let call = calls.next().context("missing yield")?;
    let args = &call["arguments"];
    if calls.next().is_some()
        || call["name"] != "yield"
        || !args["error"].is_null()
        || (!args["type"].is_null() && args["type"] != "result")
    {
        bail!("expected a single successful yield")
    }
    // OMP may serialize the structured payload once inside the envelope.
    // Preserve raw bytes for audit; never repair text or choose a completion.
    match &args["data"] {
        data @ Value::Object(_) => Ok(Cow::Borrowed(data)),
        Value::String(text) => {
            let super::unique::Unique(data) =
                serde_json::from_str(text).context("invalid encoded yield")?;
            if !data.is_object() {
                bail!("expected an encoded yield object");
            }
            Ok(Cow::Owned(data))
        }
        _ => bail!("expected a yield object"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn completion() -> Value {
        json!({"type":"message_end", "message":{
            "role":"assistant", "provider":"p", "model":"m", "stopReason":"toolUse",
            "content":[{"type":"toolCall", "name":"yield","arguments":{"data":{"none":true}}}], "timestamp":42
        }})
    }

    #[test]
    fn decode_one_object_without_rewriting_or_repairing_the_envelope() {
        let mut m = completion()["message"].take();
        let encoded = json!(r#"{"none":true}"#);
        m["content"][0]["arguments"]["data"] = encoded.clone();
        assert_eq!(result(&m).unwrap().as_ref(), &json!({"none":true}));
        assert_eq!(m["content"][0]["arguments"]["data"], encoded);
        for invalid in [r#"{"none":true,"none":false}"#, "[]", "{", r#""{}""#] {
            m["content"][0]["arguments"]["data"] = json!(invalid);
            assert!(result(&m).is_err());
        }
    }

    #[test]
    fn only_terminal_assistant_message_is_returned_intact() {
        let end = completion();
        let stream = format!(
            "{}\n{}\n{end}\n{}",
            json!({"type":"message_end", "message":{"role":"user"}}),
            json!({"type":"message_update", "message":end["message"]}),
            json!({"type":"agent_end", "messages":[end["message"]]})
        );
        let actual = Capture::read(stream.as_bytes())
            .finish("p", "m", true)
            .unwrap();
        assert_eq!(actual, end["message"]);
    }

    #[test]
    fn neither_missing_nor_duplicate_completions_can_be_selected() {
        let end = completion();
        for stream in [String::new(), format!("{end}\n{end}")] {
            let err = Capture::read(stream.as_bytes())
                .finish("p", "m", true)
                .unwrap_err();
            assert!(failed_message(&err).is_none());
        }
    }

    #[test]
    fn failed_attempt_retains_actual_message_without_logging_provider_details() {
        let mut end = completion();
        end["message"]["stopReason"] = json!("error");
        end["message"]["errorMessage"] = json!("private provider detail");
        let err = Capture::read(end.to_string().as_bytes())
            .finish("p", "m", true)
            .context("reading")
            .unwrap_err();
        assert_eq!(failed_message(&err), Some(&end["message"]));
        assert!(!format!("{err:#} {err:?} {err:#?}").contains("private provider detail"));
    }

    #[test]
    fn valid_looking_message_cannot_hide_a_failed_run_or_substitution() {
        let end = completion();
        for (provider, model, success, extra) in [
            ("other", "m", true, ""),
            ("p", "other", true, ""),
            ("p", "m", false, ""),
            ("p", "m", true, "truncated"),
            ("p", "m", true, r#"{"type":"auto_retry_start"}"#),
            ("p", "m", true, r#"{"type":"error"}"#),
        ] {
            let stream = format!("{end}\n{extra}");
            let err = Capture::read(stream.as_bytes())
                .finish(provider, model, success)
                .unwrap_err();
            assert_eq!(failed_message(&err), Some(&end["message"]));
        }
    }
}

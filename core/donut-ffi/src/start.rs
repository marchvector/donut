//! Start agents from the phone: `HcHub.templates()` lists hc's templates (`templates.list`),
//! `HcHub.start_agent(..)` runs one with a cwd and first prompt (`terminal.run`). The new
//! terminal reaches the dashboard through the hub's own events (hc announces it as `created`);
//! the app opens it in a tab with `attach_command(address)`. Codec and validation live in
//! `donut_hc::run`.

use std::sync::atomic::Ordering;
use std::time::Duration;

use donut_hc::run::{self, RunSpec};
use serde_json::json;

use crate::hub::{HcHub, LineChannel};
use crate::{on_runtime, DonutError};

/// terminal.run returns once the agent is ready and its first message went in; Claude can take
/// a while to start on a busy host.
const RUN_WAIT: Duration = Duration::from_secs(90);

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct AgentTemplate {
    pub name: String,
    pub description: String,
    pub command: String,
    /// hc can't use it (bad file); shown, not startable.
    pub error: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct AgentTemplates {
    /// By name.
    pub templates: Vec<AgentTemplate>,
    /// Why the list couldn't be read (older hc …); starting plain Claude still works.
    pub problem: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct StartAgentSpec {
    /// A name from `templates()`; None starts plain `claude`.
    pub template: Option<String>,
    /// Absolute folder on the host (from the SFTP picker); None: hc's default.
    pub cwd: Option<String>,
    /// First message (dictated or typed); may be empty.
    pub prompt: String,
    /// Optional unique terminal name (1-32 of a-z 0-9 - _ .).
    pub name: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct StartedAgent {
    /// Open it with `attach_command(address)`.
    pub address: String,
    pub name: Option<String>,
    pub cwd: Option<String>,
    /// Template runs: whether hc delivered the first message (None: there was none).
    pub first_message_sent: Option<bool>,
    pub first_message_reason: Option<String>,
}

fn template_record(t: run::Template) -> AgentTemplate {
    AgentTemplate { name: t.name, description: t.description, command: t.command, error: t.error }
}

fn started_record(s: run::Started) -> StartedAgent {
    StartedAgent {
        address: s.address,
        name: s.name,
        cwd: s.cwd,
        first_message_sent: s.first_message_sent,
        first_message_reason: s.first_message_reason,
    }
}

/// hc error kinds (`name_taken` …) as sentences; other errors pass through.
fn readable(e: DonutError) -> DonutError {
    match e {
        DonutError::Network { detail: message } if !message.is_empty() && message.chars().all(|c| c.is_ascii_lowercase() || c == '_') => {
            DonutError::Network { detail: run::describe_error(&message) }
        }
        other => other,
    }
}

pub(crate) fn templates_from(result: Result<serde_json::Value, DonutError>) -> AgentTemplates {
    match result {
        Ok(r) => AgentTemplates { templates: run::templates(&r).into_iter().map(template_record).collect(), problem: None },
        Err(e) => AgentTemplates { templates: vec![], problem: Some(format!("couldn't list templates: {}", readable(e))) },
    }
}

pub(crate) fn spec_params(spec: &StartAgentSpec) -> Result<serde_json::Value, DonutError> {
    run::run_params(&RunSpec {
        template: spec.template.clone(),
        prompt: spec.prompt.clone(),
        cwd: spec.cwd.clone(),
        name: spec.name.clone(),
    })
    .map_err(|e| DonutError::Network { detail: e.to_string() })
}

#[uniffi::export]
impl HcHub {
    /// hc's templates (re-read on every call). Never fails: a problem comes back beside an
    /// empty list, and plain Claude can still be started.
    pub async fn templates(&self) -> AgentTemplates {
        templates_from(self.hc_request("templates.list", json!({})).await)
    }

    /// Start an agent with `terminal.run`. Validated before anything is sent. Runs on its own
    /// `hc connect` channel so a slow start never holds up Peek or layouts.
    pub async fn start_agent(&self, spec: StartAgentSpec) -> Result<StartedAgent, DonutError> {
        let params = spec_params(&spec)?;
        self.run_terminal(params).await
    }
}

impl HcHub {
    /// `terminal.run` with `params` (already validated) on its own `hc connect` channel; the
    /// Spaces module's New tab uses it too (herdr.rs, #73).
    pub(crate) async fn run_terminal(&self, params: serde_json::Value) -> Result<StartedAgent, DonutError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let session = self.session.clone();
        on_runtime(async move {
            let mut ch = LineChannel::open(&session).await?;
            ch.call(1, "hello", json!({"generation": donut_hc::GENERATION})).await?;
            let result = ch.call_within(id, "terminal.run", params, RUN_WAIT).await.map_err(|e| match e {
                DonutError::Network { detail: message } if message.ends_with("timed out") => DonutError::Network { detail: "hc is still starting it; it will show on the dashboard when it's up".into(),
                },
                other => readable(other),
            })?;
            run::started(&result)
                .map(started_record)
                .ok_or_else(|| DonutError::Network { detail: "hc started something but didn't say where".into() })
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> serde_json::Value {
        let p = format!("{}/../donut-hc/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        v["result"].clone()
    }

    #[test]
    fn templates_from_fixture_and_failure() {
        let ok = templates_from(Ok(fixture("templates.json")));
        assert!(ok.problem.is_none());
        assert_eq!(ok.templates.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["broken", "fixer", "reviewer"]);
        let old = templates_from(Err(DonutError::Network { detail: "method_not_found".into() }));
        assert!(old.templates.is_empty() && old.problem.unwrap().starts_with("couldn't list templates: hc refused"));
    }

    #[test]
    fn spec_is_validated_before_sending() {
        let p = spec_params(&StartAgentSpec { template: Some("reviewer".into()), cwd: Some("/home/fake/acme".into()), prompt: "go".into(), name: None }).unwrap();
        assert_eq!(p["argv"], json!(["reviewer", "go"]));
        let e = spec_params(&StartAgentSpec { cwd: Some("acme".into()), ..Default::default() }).unwrap_err();
        assert!(matches!(e, DonutError::Network { detail: message } if message.contains("absolute")));
    }

    #[test]
    fn hc_kinds_become_sentences() {
        let e = readable(DonutError::Network { detail: "name_taken".into() });
        assert!(matches!(e, DonutError::Network { detail: message } if message.contains("already has that name")));
        let e = readable(DonutError::Network { detail: "hc terminal.run timed out".into() });
        assert!(matches!(e, DonutError::Network { detail: message } if message == "hc terminal.run timed out"));
        let s = started_record(run::started(&fixture("run.json")).unwrap());
        assert_eq!((s.address.as_str(), s.first_message_sent), ("t42", Some(true)));
    }
}

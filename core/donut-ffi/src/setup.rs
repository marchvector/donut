//! Guided host setup (#78) through UniFFI: a setup action's plan (`setup_plan`) and running one of
//! its steps over the host's SSH connection with its output streamed back
//! (`SshSession::run_setup_step`). Plans and output handling live in `donut_modules::setup`.
//!
//! The app never hands Rust a command: it names the action and the step's index, and the step is
//! rebuilt here from the same facts, so only a plan's own commands can run.

use std::sync::Arc;
use std::time::Duration;

use donut_modules::setup as s;
use donut_ssh::PtyEvent;

use crate::modules::{HostFacts, ModuleState, ModuleStatus};
use crate::{on_runtime, DonutError, SshSession};

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupInputKind {
    Site,
    Email,
    /// Hidden as it is typed, and never stored on the phone.
    Secret,
    Url,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SetupInputSpec {
    pub key: String,
    pub label: String,
    pub help: String,
    pub kind: SetupInputKind,
    pub required: bool,
    pub default_value: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SetupStepSpec {
    pub title: String,
    /// Exactly what is sent to the host: show it before running.
    pub command: String,
    /// Uses sudo: confirm a second time.
    pub sudo: bool,
    /// The inputs that go on its stdin (shown as "sent on stdin, not in the command").
    pub stdin_inputs: Vec<String>,
    /// Watch its output for a GitHub device code.
    pub device_code: bool,
    pub timeout_ms: u64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SetupPlan {
    pub action: String,
    pub title: String,
    pub summary: String,
    pub inputs: Vec<SetupInputSpec>,
    pub steps: Vec<SetupStepSpec>,
    /// Why it can't be done from the phone on this host (then there are no steps).
    pub unsupported: Option<String>,
    pub needs_sudo: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SetupInputValue {
    pub key: String,
    pub value: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SetupStepResult {
    /// Exited 0 within its time.
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    /// sudo wanted a password (donut never sends one): run the command in the host's Shell.
    pub sudo_wants_password: bool,
    pub device_code: Option<String>,
    pub truncated: bool,
}

/// What a running step reports. Called on a core thread.
#[uniffi::export(with_foreign)]
pub trait SetupObserver: Send + Sync {
    /// New output lines, cleaned (no escapes, control, bidi or zero-width characters).
    fn on_output(&self, lines: Vec<String>);
    /// gh printed its one-time code: show it, and offer to open `url` (always github.com's).
    fn on_device_code(&self, code: String, url: String);
    /// Polled while the step runs: true stops it (its channel is closed).
    fn is_cancelled(&self) -> bool;
}

fn plan_record(p: &s::SetupPlan) -> SetupPlan {
    SetupPlan {
        action: p.action.clone(),
        title: p.title.clone(),
        summary: p.summary.clone(),
        inputs: p
            .inputs
            .iter()
            .map(|i| SetupInputSpec {
                key: i.key.into(),
                label: i.label.into(),
                help: i.help.into(),
                kind: match i.kind {
                    s::InputKind::Site => SetupInputKind::Site,
                    s::InputKind::Email => SetupInputKind::Email,
                    s::InputKind::Secret => SetupInputKind::Secret,
                    s::InputKind::Url => SetupInputKind::Url,
                },
                required: i.required,
                default_value: i.default.clone(),
            })
            .collect(),
        steps: p
            .steps
            .iter()
            .map(|st| SetupStepSpec {
                title: st.title.clone(),
                command: st.command.clone(),
                sudo: st.sudo,
                stdin_inputs: match &st.stdin {
                    s::Stdin::Inputs(k) => k.iter().map(|k| (*k).into()).collect(),
                    _ => vec![],
                },
                device_code: st.watch == s::Watch::DeviceCode,
                timeout_ms: st.timeout_ms,
            })
            .collect(),
        unsupported: p.unsupported.clone(),
        needs_sudo: p.needs_sudo(),
    }
}

fn core_plan(action: &str, facts: Option<HostFacts>) -> s::SetupPlan {
    let f: Option<donut_modules::HostFacts> = facts.map(Into::into);
    s::plan(action, f.as_ref())
}

/// The plan for a setup action (`ModuleStatus.setup_action`) on a host with these facts. A host
/// with no facts (it never answered the probe: a gate key) gets no steps.
#[uniffi::export]
pub fn setup_plan(action: String, facts: Option<HostFacts>) -> SetupPlan {
    plan_record(&core_plan(&action, facts))
}

/// Check the person's inputs for a plan without running anything: None when they would be taken,
/// else the first bad input's key and why.
#[uniffi::export]
pub fn setup_check_inputs(action: String, facts: Option<HostFacts>, inputs: Vec<SetupInputValue>) -> Option<SetupInputValue> {
    let p = core_plan(&action, facts);
    let given: Vec<(String, String)> = inputs.into_iter().map(|i| (i.key, i.value)).collect();
    s::check_inputs(&p, &given).err().map(|e| SetupInputValue { key: e.key, value: e.why })
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SetupSuggestion {
    pub action: String,
    pub title: String,
    pub reason: String,
    /// The module ids waiting on it (none for the notifier).
    pub modules: Vec<String>,
}

/// What Host setup lists: every setup action the unavailable modules among `statuses` name (once
/// each), then the notifier when it isn't running.
#[uniffi::export]
pub fn setup_suggestions(statuses: Vec<ModuleStatus>, facts: Option<HostFacts>) -> Vec<SetupSuggestion> {
    let f: Option<donut_modules::HostFacts> = facts.map(Into::into);
    let unavailable: Vec<(donut_modules::ModuleId, Option<String>, Option<String>)> = statuses
        .into_iter()
        .filter(|st| st.state == ModuleState::Unavailable)
        .filter_map(|st| Some((donut_modules::ModuleId::parse(&st.id)?, st.hint, st.setup_action)))
        .collect();
    s::suggestions(unavailable.iter().map(|(id, h, a)| (*id, h.as_deref(), a.as_deref())), f.as_ref())
        .into_iter()
        .map(|x| SetupSuggestion { action: x.action, title: x.title.into(), reason: x.reason, modules: x.modules.iter().map(|m| m.as_str().into()).collect() })
        .collect()
}

#[uniffi::export]
impl SshSession {
    /// Run step `step` of `action`'s plan (rebuilt here from `facts`) on this connection: its
    /// inputs on stdin, its output streamed to `observer` line by line, bounded by the step's
    /// timeout. Fails (running nothing) for an unknown step or an input the plan won't take.
    pub async fn run_setup_step(
        &self,
        action: String,
        facts: Option<HostFacts>,
        step: u32,
        inputs: Vec<SetupInputValue>,
        observer: Arc<dyn SetupObserver>,
    ) -> Result<SetupStepResult, DonutError> {
        let p = core_plan(&action, facts);
        let st = p.steps.get(step as usize).cloned().ok_or_else(|| DonutError::Network { detail: "that setup step isn't part of this host's plan".into() })?;
        let given: Vec<(String, String)> = inputs.into_iter().map(|i| (i.key, i.value)).collect();
        let checked = s::check_inputs(&p, &given).map_err(|e| DonutError::Network { detail: format!("{}: {}", e.key, e.why) })?;
        let stdin = s::stdin_bytes(&st, &checked);
        let session = self.inner.clone();
        on_runtime(async move { run(&session, &st, stdin, observer).await }).await
    }
}

/// One step: open the exec channel, send stdin, stream cleaned lines until it ends, times out or
/// is cancelled.
pub(crate) async fn run(
    session: &donut_ssh::Session,
    st: &s::SetupStep,
    stdin: Vec<u8>,
    observer: Arc<dyn SetupObserver>,
) -> Result<SetupStepResult, DonutError> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(st.timeout_ms);
    let pty = tokio::time::timeout_at(deadline, session.open_stream(&st.command))
        .await
        .map_err(|_| DonutError::Network { detail: "the host didn't start the command in time".into() })??;
    if !stdin.is_empty() {
        let _ = pty.write(stdin);
    }
    if st.stdin != s::Stdin::Newline {
        let _ = pty.eof();
    }
    let mut filter = s::OutputFilter::new(st.watch);
    let mut res = SetupStepResult { ok: false, exit_code: None, timed_out: false, cancelled: false, sudo_wants_password: false, device_code: None, truncated: false };
    let mut code_sent = false;
    loop {
        if observer.is_cancelled() {
            res.cancelled = true;
            break;
        }
        let tick = (tokio::time::Instant::now() + Duration::from_millis(250)).min(deadline);
        let ev = match tokio::time::timeout_at(tick, pty.recv()).await {
            Err(_) if tick >= deadline => {
                res.timed_out = true;
                break;
            }
            Err(_) => continue,
            Ok(ev) => ev,
        };
        let lines = match ev {
            PtyEvent::Data(d) => filter.feed(&d),
            PtyEvent::Exit(c) => {
                res.exit_code = Some(c as i32);
                continue;
            }
            PtyEvent::Closed => break,
        };
        if !lines.is_empty() {
            observer.on_output(lines);
        }
        if let (false, Some(code)) = (code_sent, filter.device_code.clone()) {
            code_sent = true;
            observer.on_device_code(code, s::GH_DEVICE_URL.into());
        }
    }
    let rest = filter.finish();
    if !rest.is_empty() {
        observer.on_output(rest);
    }
    if let (false, Some(code)) = (code_sent, filter.device_code.clone()) {
        observer.on_device_code(code, s::GH_DEVICE_URL.into());
    }
    drop(pty); // closes the channel if the host is still going
    res.ok = res.exit_code == Some(0) && !res.timed_out && !res.cancelled;
    res.sudo_wants_password = filter.sudo_wants_password;
    res.device_code = filter.device_code;
    res.truncated = filter.truncated;
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use donut_modules as m;

    fn facts(lines: &str) -> HostFacts {
        m::parse_probe(format!("donut-probe 1\n{lines}\nend\n").as_bytes(), 1).unwrap().into()
    }

    #[test]
    fn plans_through_the_ffi() {
        let p = setup_plan("install-gh".into(), Some(facts("os=Linux\npm=apt-get\ngh=no")));
        assert!(p.needs_sudo && p.unsupported.is_none());
        assert_eq!(p.steps.len(), 1);
        let p = setup_plan("install-gh".into(), None);
        assert!(p.steps.is_empty() && p.unsupported.is_some(), "no facts: a gate key, no setup");
        let p = setup_plan("twg-login".into(), Some(facts("os=Darwin")));
        assert_eq!(p.inputs.iter().map(|i| (i.key.as_str(), i.kind)).collect::<Vec<_>>(), [
            ("site", SetupInputKind::Site),
            ("email", SetupInputKind::Email),
            ("token", SetupInputKind::Secret)
        ]);
        assert_eq!(p.steps[0].stdin_inputs, ["site", "email", "token"]);
        assert!(setup_plan("gh-login".into(), Some(facts("os=Darwin"))).steps[0].device_code);
    }

    #[test]
    fn suggestions_through_the_ffi() {
        let f = facts("os=Darwin\npm=brew\nhc=no\ngit=yes\ngh=yes\ngh_auth=logged-out\ntwg=no\ncswap=no\nnotifier=no");
        let h = crate::HostModules::new(None, None);
        h.set_facts(Some(f.clone()));
        let s = setup_suggestions(h.statuses(), Some(f));
        let acts: Vec<&str> = s.iter().map(|x| x.action.as_str()).collect();
        assert_eq!(acts, ["install-hc", "gh-login", "install-twg", "install-notifier"]);
        assert_eq!(s[1].modules, ["work-github"]);
    }

    #[test]
    fn inputs_are_checked_through_the_ffi() {
        let f = Some(facts("os=Darwin"));
        let v = |k: &str, x: &str| SetupInputValue { key: k.into(), value: x.into() };
        let bad = setup_check_inputs("twg-login".into(), f.clone(), vec![v("site", "example"), v("email", "a@example.com"), v("token", "x y")]).unwrap();
        assert_eq!(bad.key, "token");
        assert_eq!(setup_check_inputs("twg-login".into(), f, vec![v("site", "example"), v("email", "a@example.com"), v("token", "abcdefgh12")]), None);
    }
}

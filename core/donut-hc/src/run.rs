//! Starting agents: `templates.list` (pick a role) and `terminal.run` (start it in a cwd with a
//! first prompt). Sans IO like the rest of the crate: params are built here, validated before they
//! leave the phone, and replies are read defensively (hc is a remote, untrusted peer).
//!
//! Everything goes over JSON-RPC as argv, never a shell line, so nothing here is interpolated.

use serde_json::{json, Map, Value};

/// Templates kept from one `templates.list` reply.
pub const MAX_TEMPLATES: usize = 200;
/// Characters kept of a template's description, command or error.
pub const MAX_TEXT: usize = 300;
/// Bytes of a first prompt.
pub const MAX_PROMPT: usize = 16 * 1024;
/// Bytes of a cwd.
pub const MAX_CWD: usize = 1024;
/// Program started when no template is picked.
pub const DEFAULT_PROGRAM: &str = "claude";
/// Label on terminals started from the phone (hc shows labels; layouts can filter on it).
pub const STARTED_LABEL: (&str, &str) = ("donut.started", "phone");

#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub name: String,
    pub description: String,
    pub command: String,
    /// Set when hc can't use the template file; such templates can't be started.
    pub error: Option<String>,
}

/// Template names as hc lists them: what can be argv[0] without looking like a flag or a path.
pub fn is_template_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !s.starts_with(['-', '.'])
}

/// hc terminal names: 1-32 of a-z 0-9 - _ . (hc's own rule).
pub fn is_terminal_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
}

/// Visible text: no C0/C1 controls, no bidi overrides or zero-width tricks; bounded.
fn visible(s: &str) -> String {
    s.chars()
        .filter(|&c| !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}'))
        .take(MAX_TEXT)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The templates in a `templates.list` result, sorted by name. Entries with an unusable name are
/// dropped; text is cleaned and bounded; at most [`MAX_TEMPLATES`].
pub fn templates(result: &Value) -> Vec<Template> {
    let mut v: Vec<Template> = result
        .get("templates")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|t| {
            let o = t.as_object()?;
            let s = |k: &str| o.get(k).and_then(Value::as_str).map(visible);
            let name = o.get("name").and_then(Value::as_str).filter(|n| is_template_name(n))?.to_owned();
            Some(Template {
                name,
                description: s("description").unwrap_or_default(),
                command: s("command").unwrap_or_default(),
                error: s("error").filter(|e| !e.is_empty()),
            })
        })
        .take(MAX_TEMPLATES)
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v.dedup_by(|a, b| a.name == b.name);
    v
}

/// A cwd to start in: absolute, bounded, no NUL or control characters, no `.`/`..` components.
/// Normalised (no doubled or trailing slashes). None when it can't be trusted.
pub fn normal_cwd(cwd: &str) -> Option<String> {
    if !cwd.starts_with('/') || cwd.len() > MAX_CWD || cwd.chars().any(char::is_control) {
        return None;
    }
    let parts: Vec<&str> = cwd.split('/').filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| *p == "." || *p == "..") {
        return None;
    }
    Some(format!("/{}", parts.join("/")))
}

/// A first prompt as sent: C0/C1 controls other than newline and tab removed, trimmed.
pub fn clean_prompt(p: &str) -> String {
    p.chars().filter(|&c| !c.is_control() || c == '\n' || c == '\t').collect::<String>().trim().to_owned()
}

/// What the phone asks hc to start.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunSpec {
    /// A template from `templates.list`; None starts [`DEFAULT_PROGRAM`].
    pub template: Option<String>,
    pub prompt: String,
    /// None: hc's default (where the core runs).
    pub cwd: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RunError {
    #[error("that isn't a template name")]
    BadTemplate,
    #[error("the folder must be an absolute path without . or ..")]
    BadCwd,
    #[error("names are 1-32 of a-z 0-9 - _ .")]
    BadName,
    #[error("the prompt is longer than 16 KB")]
    PromptTooLong,
}

/// `terminal.run` params for a spec, or why it is refused before anything is sent.
pub fn run_params(spec: &RunSpec) -> Result<Value, RunError> {
    let prompt = clean_prompt(&spec.prompt);
    if prompt.len() > MAX_PROMPT {
        return Err(RunError::PromptTooLong);
    }
    let mut argv: Vec<String> = Vec::new();
    match spec.template.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        // hc sends the template body plus the rest of argv as the first message.
        Some(t) if is_template_name(t) => argv.push(t.to_owned()),
        Some(_) => return Err(RunError::BadTemplate),
        None => {
            argv.push(DEFAULT_PROGRAM.to_owned());
            // claude takes the first prompt as an operand; `--` keeps one starting with `-`
            // from being read as a flag.
            if prompt.starts_with('-') {
                argv.push("--".to_owned());
            }
        }
    }
    if !prompt.is_empty() {
        argv.push(prompt);
    }
    let mut p = Map::new();
    p.insert("argv".into(), json!(argv));
    if let Some(c) = spec.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        p.insert("cwd".into(), json!(normal_cwd(c).ok_or(RunError::BadCwd)?));
    }
    if let Some(n) = spec.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        if !is_terminal_name(n) {
            return Err(RunError::BadName);
        }
        p.insert("name".into(), json!(n));
    }
    p.insert("labels".into(), json!({STARTED_LABEL.0: STARTED_LABEL.1}));
    // Started from the API, not a terminal: nothing to notify, nothing to end with.
    p.insert("no_parent".into(), json!(true));
    Ok(Value::Object(p))
}

/// What `terminal.run` reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Started {
    pub address: String,
    pub name: Option<String>,
    pub cwd: Option<String>,
    /// Template runs: whether the first message went in (None: no first message).
    pub first_message_sent: Option<bool>,
    /// Why it wasn't sent.
    pub first_message_reason: Option<String>,
}

/// Read a `terminal.run` result; None when it doesn't name a usable terminal address.
pub fn started(result: &Value) -> Option<Started> {
    let o = result.as_object()?;
    let address = o.get("address").and_then(Value::as_str).filter(|a| crate::is_address(a))?.to_owned();
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(visible).filter(|s| !s.is_empty());
    let first = o.get("first_message").and_then(Value::as_object);
    Some(Started {
        address,
        name: s("name"),
        cwd: o.get("cwd").and_then(Value::as_str).and_then(normal_cwd),
        first_message_sent: first.and_then(|f| f.get("sent")).and_then(Value::as_bool),
        first_message_reason: first
            .and_then(|f| f.get("reason"))
            .and_then(Value::as_str)
            .map(visible)
            .filter(|s| !s.is_empty()),
    })
}

/// A readable message for a `terminal.run` / `templates.list` error kind.
pub fn describe_error(kind: &str) -> String {
    match kind {
        "name_taken" => "A live terminal already has that name".into(),
        "spawn_failed" => "hc couldn't start the program on the host".into(),
        "unavailable" => "hc is unavailable on the host right now".into(),
        "invalid_template" => "That template can't be used (check its file on the host)".into(),
        "not_found" => "No such template or program on the host".into(),
        "machine_unknown" => "hc doesn't know that machine".into(),
        "config" => "hc's config on the host has a problem".into(),
        "invalid_params" => "hc refused the request (is the folder there?)".into(),
        other => format!("hc refused: {}", visible(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(is_template_name("reviewer") && is_template_name("fix-it_2.v1"));
        assert!(!is_template_name("-p") && !is_template_name(".hidden") && !is_template_name("a b") && !is_template_name("../x"));
        assert!(!is_template_name(&"x".repeat(65)));
        assert!(is_terminal_name("web-fix.2"));
        assert!(!is_terminal_name("Web") && !is_terminal_name("") && !is_terminal_name(&"a".repeat(33)) && !is_terminal_name("a;b"));
    }

    #[test]
    fn default_program_takes_prompt_as_operand() {
        let p = run_params(&RunSpec { prompt: "  fix the login page\n".into(), ..Default::default() }).unwrap();
        assert_eq!(p["argv"], json!(["claude", "fix the login page"]));
        assert_eq!(p["no_parent"], json!(true));
        assert_eq!(p["labels"]["donut.started"], "phone");
        assert!(p.get("cwd").is_none() && p.get("name").is_none());
        let dash = run_params(&RunSpec { prompt: "-p rm everything".into(), ..Default::default() }).unwrap();
        assert_eq!(dash["argv"], json!(["claude", "--", "-p rm everything"]), "a prompt never becomes a flag");
        let none = run_params(&RunSpec::default()).unwrap();
        assert_eq!(none["argv"], json!(["claude"]));
    }

    #[test]
    fn template_cwd_and_name() {
        let spec = RunSpec {
            template: Some("reviewer".into()),
            prompt: "review src/x.rs\u{1b}[2J".into(),
            cwd: Some("/home/me//acme/".into()),
            name: Some("rev-1".into()),
        };
        let p = run_params(&spec).unwrap();
        assert_eq!(p["argv"], json!(["reviewer", "review src/x.rs[2J"]), "escape stripped");
        assert_eq!((p["cwd"].as_str(), p["name"].as_str()), (Some("/home/me/acme"), Some("rev-1")));
    }

    #[test]
    fn refuses_before_sending() {
        let bad = |s: RunSpec| run_params(&s).unwrap_err();
        assert_eq!(bad(RunSpec { template: Some("-rf".into()), ..Default::default() }), RunError::BadTemplate);
        assert_eq!(bad(RunSpec { template: Some("a/b".into()), ..Default::default() }), RunError::BadTemplate);
        for cwd in ["relative", "/a/../etc", "/a/\0b", "/a/\nb"] {
            assert_eq!(bad(RunSpec { cwd: Some(cwd.into()), ..Default::default() }), RunError::BadCwd, "{cwd:?}");
        }
        assert_eq!(bad(RunSpec { cwd: Some(format!("/{}", "a".repeat(MAX_CWD))), ..Default::default() }), RunError::BadCwd);
        assert_eq!(bad(RunSpec { name: Some("Has Space".into()), ..Default::default() }), RunError::BadName);
        assert_eq!(bad(RunSpec { prompt: "x".repeat(MAX_PROMPT + 1), ..Default::default() }), RunError::PromptTooLong);
        // Blank optional fields mean "not given".
        assert!(run_params(&RunSpec { template: Some(" ".into()), cwd: Some("".into()), name: Some(" ".into()), ..Default::default() }).is_ok());
    }

    #[test]
    fn templates_are_cleaned_and_bounded() {
        let mut list: Vec<Value> = (0..300).map(|i| json!({"name": format!("t{i:03}"), "description": "d", "command": "claude"})).collect();
        list.push(json!({"name": "$(id)", "description": "x", "command": "x"}));
        list.push(json!({"name": 7}));
        let t = templates(&json!({"templates": list}));
        assert_eq!(t.len(), MAX_TEMPLATES);
        assert!(t.iter().all(|t| is_template_name(&t.name)));
        let evil = templates(&json!({"templates": [{"name": "a", "description": format!("ok\u{202E}gnp.exe\u{7}{}", "y".repeat(1000)), "command": "c", "error": ""}]}));
        assert!(evil[0].description.starts_with("okgnp.exe") && evil[0].description.chars().count() == MAX_TEXT);
        assert_eq!(evil[0].error, None, "an empty error is no error");
        assert!(templates(&json!({"nope": 1})).is_empty());
    }

    #[test]
    fn started_needs_a_real_address() {
        let ok = started(&json!({"address": "t7", "name": null, "cwd": "/x/y", "first_message": {"sent": false, "reason": "not ready"}})).unwrap();
        assert_eq!((ok.address.as_str(), ok.first_message_sent, ok.first_message_reason.as_deref()), ("t7", Some(false), Some("not ready")));
        assert!(started(&json!({"address": "t1; rm -rf ~"})).is_none());
        assert!(started(&json!({"cwd": "/"})).is_none());
        let bare = started(&json!({"address": "lab-box/t2", "cwd": "../etc"})).unwrap();
        assert_eq!((bare.cwd, bare.first_message_sent), (None, None));
    }

    #[test]
    fn error_kinds_read_well() {
        assert!(describe_error("name_taken").contains("name"));
        assert_eq!(describe_error("weird\u{202E}"), "hc refused: weird");
    }
}

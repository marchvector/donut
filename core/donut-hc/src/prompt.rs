//! Claude Code prompts read off an agent's screen (`terminal.read` text), so the phone can show
//! one-tap answers (issue #8). Sans IO: [`Prompt::parse`] reads a screen, [`Prompt::keys_for`]
//! says which `terminal.keys` answer an option, [`Prompt::fingerprint`] pins what the user saw.
//!
//! Two shapes, both drawn by Claude Code at the foot of its screen (fixtures in
//! `tests/fixtures/prompts/`):
//!
//! **Permission** (port of herdr-mobile GateCore `PermissionDialog`, same fail-closed rules):
//! ```text
//!  Bash command
//!  mkdir probe-dir
//!  Do you want to proceed?
//!  ❯ 1. Yes
//!    2. Yes, and always allow access to /tmp/askprobe from this project
//!    3. No
//!  Esc to cancel · Tab to amend
//! ```
//! - anchored at the bottom: the question is the LAST line whole-matching `Do you want to …?`;
//!   options 1, 2, 3… with no gap (at least two) follow, then only blanks and the `Esc to cancel`
//!   footer. Anything else below: not a prompt;
//! - the body runs up to a known header (`HEADERS`) within `MAX_BODY` lines; a stop line, the cap,
//!   a second question or an option-like line first: not a prompt (the head may be hidden, or
//!   the "dialog" may be text an agent printed).
//! - above that header, up to the dialog's top (a stop line or the top of the screen, within
//!   `MAX_BODY` lines), no second header, question or option-like line: a command or diff that
//!   contains its own `Bash command` line must not become the title and hide the real command.
//!
//! **Question** (AskUserQuestion):
//! ```text
//!  ☐ Cache
//! Which store should back the session cache?
//! ❯ 1. Redis
//!      In-memory, supports TTLs
//!   2. Type something.
//! Enter to select · ↑/↓ to navigate · Esc to cancel
//! ```
//! - the last non-blank line is the `Enter to select` footer; above it, options 1… with no gap,
//!   each with up to `MAX_DETAIL` description lines indented past its number; above option 1 the
//!   question, which ends in `?`. Multi-select lists (`[ ]`) are not answered from the phone.
//!
//! **Keys.** Permission: the one-time `Yes` as option 1 is the digit `1`; every `No…` is `esc`,
//! which cancels in every Claude dialog, so a dialog that changes before hc presses the key can't
//! turn a "No" into another option. Any other option ("Yes, and always allow…", "don't ask again",
//! "allow all edits", "switch to auto mode", a Yes that isn't option 1) is **lasting**: it widens
//! what runs without asking, so it is only sent with an explicit second confirm. Question: the
//! option's digit; free-text options ("Type something.") need the terminal.

use serde_json::json;

/// Lines of screen the parse needs (the body cap plus options and footer).
pub const SCREEN_LINES: u32 = 60;
const MAX_BODY: usize = 40;
const MAX_OPTIONS: u8 = 9;
const MAX_DETAIL: usize = 3;
/// Longest label / line kept (screen text is untrusted; a row is never longer than this anyway).
const MAX_TEXT: usize = 300;

/// The titles Claude Code draws above a permission question. An unknown title is no prompt
/// (answer in the terminal); add one with a recorded fixture.
const HEADERS: &[&str] = &[
    "Bash command",
    "Edit file",
    "Create file",
    "Write file",
    "Read file",
    "Fetch",
    "Web fetch",
    "Web search",
    "Tool use",
    "Use skill",
    "Edit notebook",
    "Network request outside of sandbox",
];
const STOP_PREFIXES: &[&str] = &["│", "╭", "╰", "⏺", "●", "✻", ">"];
const TAB_GLYPHS: &[char] = &['☐', '☒', '☑', '✔', '✓'];
const CHECKBOXES: &[&str] = &["[ ]", "[x]", "[X]", "[✔]", "[✓]", "☐", "☒", "☑"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    Permission,
    Question,
}

impl PromptKind {
    pub fn name(self) -> &'static str {
        match self {
            PromptKind::Permission => "permission",
            PromptKind::Question => "question",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptOption {
    pub n: u8,
    pub label: String,
    /// Question options: the description drawn under the label.
    pub detail: Option<String>,
    /// The `terminal.keys` that choose it; None when it can't be answered from the phone
    /// (free text).
    pub keys: Option<Vec<String>>,
    /// Grants a lasting permission: send only after a second confirm.
    pub lasting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub kind: PromptKind,
    /// Permission: the dialog header (`Bash command`); question: the tab title (`Cache`).
    pub title: Option<String>,
    pub question: String,
    /// Permission: what it asks to run or change (header excluded, separators dropped).
    pub body: Vec<String>,
    pub options: Vec<PromptOption>,
}

/// Why an answer wasn't sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("No prompt on screen; open the terminal")]
    NoPrompt,
    #[error("The prompt changed; look again")]
    Changed,
    #[error("That option isn't on the prompt")]
    NoSuchOption,
    #[error("That option needs the terminal")]
    NeedsTerminal,
    #[error("That option grants a lasting permission; confirm it first")]
    NeedsConfirm,
}

impl Prompt {
    /// The prompt at the foot of `screen`, or None when there isn't one or the parse is unsure.
    /// Either shape; what the app answers goes through [`Prompt::parse_for`], which also checks
    /// the shape against the agent's hc status kind.
    pub fn parse(screen: &str) -> Option<Prompt> {
        let clean = strip_escapes(screen).replace('\r', "");
        let raw: Vec<String> = clean.split('\n').map(visible).collect();
        let lines: Vec<&str> = raw.iter().map(|l| l.trim()).collect();
        parse_permission(&lines).or_else(|| parse_question(&raw, &lines))
    }

    /// The prompt on `screen` only when its shape matches what hc says the agent is blocked on
    /// (`status.kind`): a permission parse needs `permission`, a question parse `question`.
    /// Any other kind (`auth`, unknown, none) is no prompt: a permission-style dialog drawn like a
    /// question list must never be answered as one (its "Yes, and…" options would lose their
    /// second confirm).
    pub fn parse_for(screen: &str, blocked_kind: Option<&str>) -> Option<Prompt> {
        let want = match blocked_kind? {
            "permission" => PromptKind::Permission,
            "question" => PromptKind::Question,
            _ => return None,
        };
        Prompt::parse(screen).filter(|p| p.kind == want)
    }

    /// Keys for option `n`. `confirmed`: the user confirmed a lasting option a second time.
    pub fn keys_for(&self, n: u8, confirmed: bool) -> Result<Vec<String>, Refusal> {
        let o = self.options.iter().find(|o| o.n == n).ok_or(Refusal::NoSuchOption)?;
        let keys = o.keys.clone().ok_or(Refusal::NeedsTerminal)?;
        if o.lasting && !confirmed {
            return Err(Refusal::NeedsConfirm);
        }
        Ok(keys)
    }

    /// A stable id of what the user is answering, bound to the agent's hc turn so the same text
    /// in a later prompt differs. FNV-1a 64 over a canonical JSON form (cursor position excluded).
    pub fn fingerprint(&self, turn: u64) -> String {
        let canon = json!({
            "v": 1, "turn": turn, "kind": self.kind.name(), "title": self.title,
            "question": self.question, "body": self.body,
            "options": self.options.iter().map(|o| (&o.label, &o.detail)).collect::<Vec<_>>(),
        })
        .to_string();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in canon.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        format!("fnv1a64:{h:016x}")
    }
}

/// Check everything again right before sending: the screen now still shows the prompt the user
/// saw (same fingerprint, same turn, a shape matching hc's `blocked_kind`) and the option maps to
/// keys. Returns the keys to press.
pub fn plan_answer(
    screen: &str,
    blocked_kind: Option<&str>,
    turn: u64,
    fingerprint: &str,
    n: u8,
    confirmed: bool,
) -> Result<Vec<String>, Refusal> {
    let p = Prompt::parse_for(screen, blocked_kind).ok_or(Refusal::NoPrompt)?;
    if p.fingerprint(turn) != fingerprint {
        return Err(Refusal::Changed);
    }
    p.keys_for(n, confirmed)
}

/// CSI (`ESC [ … final`) and OSC (`ESC ] … BEL|ST`) sequences and any other ESC pair, removed.
pub fn strip_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('[') => {
                for x in it.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&x) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(x) = it.next() {
                    if x == '\u{07}' {
                        break;
                    }
                    if x == '\u{1b}' {
                        it.next(); // ST is ESC \
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// One line with controls, bidi overrides and zero-width characters dropped, bounded.
fn visible(l: &str) -> String {
    l.chars()
        .filter(|&c| !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}'))
        .take(MAX_TEXT * 2)
        .collect()
}

fn bounded(s: &str) -> String {
    s.chars().take(MAX_TEXT).collect()
}

fn is_permission_question(l: &str) -> bool {
    l.starts_with("Do you want to ") && l.ends_with('?') && l.len() > "Do you want to ?".len()
}

/// (n, label) when `l` (trimmed) is an option line `1. Label` / `❯ 1. Label`.
fn option(l: &str) -> Option<(u8, String)> {
    let l = l.strip_prefix('❯').map(|r| r.trim_start()).unwrap_or(l);
    let (num, rest) = l.split_once('.')?;
    let n: u8 = num.parse().ok().filter(|n| (1..=MAX_OPTIONS).contains(n))?;
    if num.len() != 1 || !rest.starts_with(' ') {
        return None;
    }
    let label = rest.trim();
    (!label.is_empty()).then(|| (n, bounded(label)))
}

fn is_separator(l: &str) -> bool {
    !l.is_empty() && l.chars().all(|c| matches!(c, '╌' | '─' | '━' | '═' | '-' | '_' | ' '))
}

/// Permission keys: one-time Yes (option 1) is `1`, every No is `esc`, anything else is lasting.
fn permission_option(n: u8, label: String) -> PromptOption {
    let no = label == "No" || label.starts_with("No,") || label.starts_with("No ");
    let (keys, lasting) = if n == 1 && label == "Yes" {
        (vec!["1".to_owned()], false)
    } else if no {
        (vec!["esc".to_owned()], false)
    } else {
        (vec![n.to_string()], true)
    };
    PromptOption { n, label, detail: None, keys: Some(keys), lasting }
}

/// Wording that grants something lasting ("Yes, and…", "always", "don't ask again", "auto…",
/// "bypass"). A question option worded like this is treated as lasting too (defence in depth: a
/// permission UI drawn as a list still gets its second confirm).
fn grants(label: &str) -> bool {
    let l = label.to_lowercase().replace('’', "'");
    l.starts_with("yes, and") || ["always", "don't ask again", "auto", "bypass"].iter().any(|w| l.contains(w))
}

fn parse_permission(lines: &[&str]) -> Option<Prompt> {
    let q = lines.iter().rposition(|l| is_permission_question(l))?;
    let mut options = Vec::new();
    let mut i = q + 1;
    while i < lines.len() {
        let l = lines[i];
        if l.is_empty() {
            i += 1;
            continue;
        }
        let Some((n, label)) = option(l) else { break };
        if usize::from(n) != options.len() + 1 {
            return None;
        }
        options.push(permission_option(n, label));
        i += 1;
    }
    if options.len() < 2 || lines[i..].iter().any(|l| !l.is_empty() && !l.starts_with("Esc to cancel")) {
        return None;
    }
    let mut body = Vec::new();
    let mut title = None;
    let mut j = q;
    while j > 0 && q - j < MAX_BODY {
        j -= 1;
        let l = lines[j];
        if STOP_PREFIXES.iter().any(|p| l.starts_with(p)) || is_permission_question(l) || option(l).is_some() {
            return None;
        }
        if HEADERS.contains(&l) {
            title = Some(l.to_owned());
            break;
        }
        let tip_above_question = j == q - 1 && l.starts_with("Tip:");
        if !l.is_empty() && !is_separator(l) && !tip_above_question {
            body.insert(0, bounded(l));
        }
    }
    title.as_ref()?;
    // The header found is the nearest one above the question, but a command or diff can carry a
    // line that reads like a header (`Bash command`), which would hide everything above it (the
    // real command) from `body`. So keep going up to the dialog's top (a stop line or the top of
    // the screen, within MAX_BODY lines) and refuse if another header, a question or an option
    // shows up there: only the outermost header counts, and it must be the only one.
    let mut k = j;
    loop {
        if k == 0 {
            break;
        }
        if j - k >= MAX_BODY {
            return None;
        }
        k -= 1;
        let l = lines[k];
        if STOP_PREFIXES.iter().any(|p| l.starts_with(p)) {
            break;
        }
        if HEADERS.contains(&l) || is_permission_question(l) || option(l).is_some() {
            return None;
        }
    }
    Some(Prompt { kind: PromptKind::Permission, title, question: bounded(lines[q]), body, options })
}

fn parse_question(raw: &[String], lines: &[&str]) -> Option<Prompt> {
    let f = lines.iter().rposition(|l| !l.is_empty())?;
    if !lines[f].starts_with("Enter to select") {
        return None;
    }
    // Option 1 nearest the footer, then everything down to the footer is options + details.
    let first = (0..f).rev().find(|&i| option(lines[i]).is_some_and(|(n, _)| n == 1))?;
    let mut options: Vec<PromptOption> = Vec::new();
    let mut indent = 0usize;
    let mut details: Vec<String> = Vec::new();
    let flush = |options: &mut Vec<PromptOption>, details: &mut Vec<String>| {
        if let Some(o) = options.last_mut() {
            if !details.is_empty() {
                o.detail = Some(bounded(&details.join(" ")));
            }
        }
        details.clear();
    };
    for i in first..f {
        let l = lines[i];
        if l.is_empty() || is_separator(l) {
            continue;
        }
        if let Some((n, label)) = option(l) {
            if usize::from(n) != options.len() + 1 || CHECKBOXES.iter().any(|c| label.starts_with(c)) {
                return None;
            }
            flush(&mut options, &mut details);
            // Column of the digit: details must sit right of it.
            indent = raw[i].chars().take_while(|c| matches!(c, ' ' | '❯')).count();
            let free = label.starts_with("Type something") || label == "Other";
            let keys = (!free).then(|| vec![n.to_string()]);
            let lasting = grants(&label);
            options.push(PromptOption { n, label, detail: None, keys, lasting });
            continue;
        }
        let col = raw[i].chars().take_while(|c| *c == ' ').count();
        if col <= indent || details.len() >= MAX_DETAIL {
            return None;
        }
        details.push(l.to_owned());
    }
    flush(&mut options, &mut details);
    if options.len() < 2 {
        return None;
    }
    let q = (0..first).rev().find(|&i| !lines[i].is_empty())?;
    let question = lines[q];
    if !question.ends_with('?') || option(question).is_some() {
        return None;
    }
    let title = (0..q)
        .rev()
        .find(|&i| !lines[i].is_empty())
        .map(|i| lines[i])
        .and_then(|l| l.strip_prefix(TAB_GLYPHS))
        .map(|t| bounded(t.trim()))
        .filter(|t| !t.is_empty());
    Some(Prompt { kind: PromptKind::Question, title, question: bounded(question), body: vec![], options })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_lines() {
        assert_eq!(option("❯ 1. Yes"), Some((1, "Yes".into())));
        assert_eq!(option("2. No, and tell Claude"), Some((2, "No, and tell Claude".into())));
        assert_eq!(option("10. x"), None);
        assert_eq!(option("1.5 GB free"), None);
        assert_eq!(option("1. "), None);
    }

    #[test]
    fn escapes_are_stripped() {
        assert_eq!(strip_escapes("\u{1b}[1mA\u{1b}[0m \u{1b}]8;;http://x\u{7}B\u{1b}]8;;\u{1b}\\"), "A B");
    }

    #[test]
    fn lasting_needs_confirm() {
        let p = Prompt {
            kind: PromptKind::Permission,
            title: None,
            question: "Do you want to proceed?".into(),
            body: vec![],
            options: vec![permission_option(1, "Yes".into()), permission_option(2, "Yes, and always allow".into())],
        };
        assert_eq!(p.keys_for(1, false), Ok(vec!["1".into()]));
        assert_eq!(p.keys_for(2, false), Err(Refusal::NeedsConfirm));
        assert_eq!(p.keys_for(2, true), Ok(vec!["2".into()]));
        assert_eq!(p.keys_for(3, true), Err(Refusal::NoSuchOption));
    }

    #[test]
    fn grant_wording() {
        for l in ["Yes, and bypass permissions", "Yes, and auto-accept edits", "Always use Redis", "Yes, don’t ask again", "Bypass"] {
            assert!(grants(l), "{l}");
        }
        for l in ["Redis", "Yes", "No, keep planning", "Type something."] {
            assert!(!grants(l), "{l}");
        }
    }
}

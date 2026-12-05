//! Hands-free voice mode (#13): the platform-neutral half. The phones own the microphone
//! (speech-to-text) and the speaker (on-device TTS); this decides what to say and what a heard
//! utterance means.
//!
//! - `VoiceSession::observe` turns transcript polls into the assistant replies that are new since
//!   voice mode started (history already on screen is never read out).
//! - `speakable` turns a markdown reply into text worth hearing: no code blocks, no URLs, no
//!   markup, no control or bidi characters, bounded length.
//! - `VoiceSession::hear` turns an utterance into an action. **Nothing is ever sent unless the
//!   whole utterance is a send word** ("send", "send it"); with confirmation on, a send word only
//!   asks, and a second "yes"/"send" sends. "yes" on its own is otherwise just dictated text.

use std::collections::{HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use crate::{Bubble, BubbleKind};

/// Longest reply read aloud (characters); the rest is on screen.
const MAX_SPOKEN: usize = 1200;
/// Most replies read out from one poll (after a reconnect the backlog could be long).
const MAX_PER_POLL: usize = 3;
/// Remembered reply fingerprints; older ones fall out.
const MAX_SEEN: usize = 2000;
/// Longest draft kept, in characters (a runaway auto-listen can't grow it without bound).
const MAX_DRAFT: usize = 8000;

/// What a heard utterance means.
#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum VoiceCommand {
    /// Ordinary dictation to add to the draft.
    Dictate { text: String },
    /// "send", "send it": send the draft (or ask first, when confirmation is on).
    Send,
    /// "yes", "confirm": only meaningful while a send is waiting for confirmation.
    Yes,
    /// "no", "cancel", "wait": drop a pending send (the draft stays).
    No,
    /// "clear", "scratch that": empty the draft.
    Clear,
    /// "stop", "quiet", "shut up": stop speaking.
    Quiet,
    /// "repeat", "say again": speak the last reply again.
    Repeat,
    /// "read back", "what did I say": speak the draft.
    ReadBack,
    /// "stop listening": leave auto-listen.
    StopListening,
}

/// What the app should do after `hear`.
#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum VoiceAction {
    /// The draft changed (dictation was added, or a pending send was dropped).
    Draft { text: String },
    /// A send is waiting: speak `prompt`, then listen for yes/no.
    Confirm { prompt: String, text: String },
    /// Send `text` now. The draft has been emptied.
    Send { text: String },
    /// The draft was emptied.
    Cleared,
    /// Stop speaking.
    Quiet,
    /// Speak this (a repeat or a read-back).
    Say { text: String },
    /// Turn auto-listen off.
    StopListening,
    /// Nothing to do; `reason` can be spoken or shown.
    NoOp { reason: String },
}

/// Lowercase words of an utterance, punctuation dropped.
fn words(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c.to_ascii_lowercase() } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Classify an utterance. Commands match only when they are the **whole** utterance, so
/// "send the logs to Bob" is dictation, never a send.
#[uniffi::export]
pub fn parse_voice_command(utterance: String) -> VoiceCommand {
    let w = words(&utterance);
    match w.as_str() {
        "send" | "send it" | "send that" | "send this" | "send message" | "send the message" | "okay send" | "ok send"
        | "yes send" | "yes send it" => VoiceCommand::Send,
        "yes" | "yeah" | "yep" | "confirm" | "confirmed" | "do it" | "go ahead" => VoiceCommand::Yes,
        "no" | "nope" | "cancel" | "wait" | "don't send" | "do not send" | "hold on" => VoiceCommand::No,
        "clear" | "clear it" | "clear that" | "scratch that" | "start over" | "delete that" => VoiceCommand::Clear,
        "stop" | "quiet" | "be quiet" | "shut up" | "stop talking" | "skip" => VoiceCommand::Quiet,
        "repeat" | "repeat that" | "say again" | "say that again" | "again" | "what" => VoiceCommand::Repeat,
        "read back" | "read it back" | "read that back" | "what did i say" => VoiceCommand::ReadBack,
        "stop listening" | "push to talk" | "voice off" => VoiceCommand::StopListening,
        _ => VoiceCommand::Dictate { text: clean(&utterance) },
    }
}

/// Characters that never belong in speech or a prompt: C0/C1 controls (except newline/tab),
/// bidi overrides and zero-width characters.
fn invisible(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !invisible(*c)).collect::<String>().trim().to_owned()
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    // Cut at the last sentence end (or space) before the limit so speech doesn't stop mid-word.
    let head: String = s.chars().take(n).collect();
    let cut = head.rfind(['.', '!', '?']).map(|i| i + 1).filter(|&i| i > n / 2).or_else(|| head.rfind(' '));
    format!("{} … The rest is on screen.", head[..cut.unwrap_or(head.len())].trim_end())
}

/// Replace `[label](target)` with `label`.
fn strip_links(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find("](") else { break };
        let Some(end) = after[close + 2..].find(')') else { break };
        out.push_str(&rest[..open]);
        out.push_str(&after[..close]);
        rest = &after[close + 2 + end + 1..];
    }
    out.push_str(rest);
    out
}

fn is_url(w: &str) -> bool {
    let w = w.trim_matches(|c: char| !c.is_alphanumeric());
    w.starts_with("http://") || w.starts_with("https://") || w.starts_with("www.")
}

/// A markdown reply as text to read aloud: fenced code becomes "(code)", tables "(table)", URLs
/// "(link)"; headings, bullets, emphasis and inline-code ticks go; length is bounded.
#[uniffi::export]
pub fn speakable(text: String) -> String {
    let text = clean(&text);
    let mut out: Vec<String> = Vec::new();
    let mut in_fence = false;
    let mut last_placeholder = "";
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            if !in_fence && last_placeholder != "code" {
                out.push("(code)".into());
                last_placeholder = "code";
            }
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if line.starts_with('|') {
            if last_placeholder != "table" {
                out.push("(table)".into());
                last_placeholder = "table";
            }
            continue;
        }
        let mut l = line.trim_start_matches('#').trim_start_matches('>').trim();
        for bullet in ["- ", "* ", "+ "] {
            if let Some(s) = l.strip_prefix(bullet) {
                l = s;
            }
        }
        if l.chars().all(|c| matches!(c, '-' | '*' | '_' | '=')) {
            continue; // rules, or nothing
        }
        let l = strip_links(l).replace(['*', '`'], "").replace("__", "");
        let l: Vec<&str> = l.split_whitespace().map(|w| if is_url(w) { "(link)" } else { w }).collect();
        out.push(l.join(" "));
        last_placeholder = "";
    }
    clip(&out.join("\n"), MAX_SPOKEN)
}

fn fingerprint(b: &Bubble) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.timestamp.hash(&mut h);
    b.text.hash(&mut h);
    h.finish()
}

#[derive(Default)]
struct State {
    primed: bool,
    seen: HashSet<u64>,
    order: VecDeque<u64>,
    draft: String,
    pending: Option<String>,
    last_spoken: Option<String>,
    confirm: bool,
}

impl State {
    fn remember(&mut self, f: u64) -> bool {
        if !self.seen.insert(f) {
            return false;
        }
        self.order.push_back(f);
        if self.order.len() > MAX_SEEN {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }

    fn append(&mut self, text: &str) -> VoiceAction {
        if text.is_empty() {
            return VoiceAction::NoOp { reason: String::new() };
        }
        let sep = if self.draft.is_empty() || self.draft.ends_with([' ', '\n']) { "" } else { " " };
        let next = format!("{}{sep}{text}", self.draft);
        if next.chars().count() > MAX_DRAFT {
            return VoiceAction::NoOp { reason: "The message is too long; send or clear it.".into() };
        }
        self.draft = next;
        VoiceAction::Draft { text: self.draft.clone() }
    }

    fn send(&mut self) -> VoiceAction {
        self.pending = None;
        let text = std::mem::take(&mut self.draft);
        VoiceAction::Send { text }
    }
}

/// One agent's voice conversation: which replies were already spoken, and the draft prompt.
#[derive(uniffi::Object, Default)]
pub struct VoiceSession {
    state: Mutex<State>,
}

#[uniffi::export]
impl VoiceSession {
    /// `confirm`: a send word asks "Send …?" first, and only "yes"/"send" then sends. Use it
    /// with auto-listen, where a stray "send" could be overheard.
    #[uniffi::constructor]
    pub fn new(confirm: bool) -> Self {
        Self { state: Mutex::new(State { confirm, ..State::default() }) }
    }

    pub fn set_confirm(&self, confirm: bool) {
        let mut s = self.state.lock().unwrap();
        s.confirm = confirm;
        if !confirm {
            s.pending = None;
        }
    }

    /// Feed every transcript poll. Returns the new assistant replies to read aloud (speakable
    /// text, oldest first, at most a few). The first poll only marks what is already there.
    pub fn observe(&self, bubbles: Vec<Bubble>) -> Vec<String> {
        let mut s = self.state.lock().unwrap();
        let fresh: Vec<&Bubble> = bubbles
            .iter()
            .filter(|b| b.kind == BubbleKind::Assistant)
            .filter(|b| s.remember(fingerprint(b)))
            .collect();
        if !s.primed {
            s.primed = true;
            return vec![];
        }
        let skip = fresh.len().saturating_sub(MAX_PER_POLL);
        let said: Vec<String> = fresh[skip..].iter().map(|b| speakable(b.text.clone())).filter(|t| !t.is_empty()).collect();
        if let Some(last) = said.last() {
            s.last_spoken = Some(last.clone());
        }
        said
    }

    /// Act on one recognised utterance.
    pub fn hear(&self, utterance: String) -> VoiceAction {
        let mut s = self.state.lock().unwrap();
        let cmd = parse_voice_command(utterance);
        if s.pending.is_some() {
            match cmd {
                VoiceCommand::Yes | VoiceCommand::Send => return s.send(),
                VoiceCommand::No => {
                    s.pending = None;
                    return VoiceAction::Draft { text: s.draft.clone() };
                }
                // Anything else drops the pending send and carries on as usual.
                _ => s.pending = None,
            }
        }
        match cmd {
            VoiceCommand::Dictate { text } => s.append(&text),
            VoiceCommand::Send => {
                if s.draft.trim().is_empty() {
                    VoiceAction::NoOp { reason: "Nothing to send yet.".into() }
                } else if s.confirm {
                    s.pending = Some(s.draft.clone());
                    let prompt = format!("Send: {}? Say yes to send.", clip(&s.draft, 200));
                    VoiceAction::Confirm { prompt, text: s.draft.clone() }
                } else {
                    s.send()
                }
            }
            // Not confirming anything: "yes" is an answer for the agent, so it's dictation.
            VoiceCommand::Yes => s.append("yes"),
            VoiceCommand::No => VoiceAction::NoOp { reason: String::new() },
            VoiceCommand::Clear => {
                s.draft.clear();
                VoiceAction::Cleared
            }
            VoiceCommand::Quiet => VoiceAction::Quiet,
            VoiceCommand::Repeat => match &s.last_spoken {
                Some(t) => VoiceAction::Say { text: t.clone() },
                None => VoiceAction::NoOp { reason: "No reply yet.".into() },
            },
            VoiceCommand::ReadBack => {
                if s.draft.is_empty() {
                    VoiceAction::NoOp { reason: "The message is empty.".into() }
                } else {
                    VoiceAction::Say { text: clip(&s.draft, MAX_SPOKEN) }
                }
            }
            VoiceCommand::StopListening => VoiceAction::StopListening,
        }
    }

    /// Add text to the draft as dictation, without interpreting it as a command.
    pub fn dictate(&self, text: String) -> VoiceAction {
        let mut s = self.state.lock().unwrap();
        s.pending = None;
        s.append(&clean(&text))
    }

    pub fn draft(&self) -> String {
        self.state.lock().unwrap().draft.clone()
    }

    /// The draft as edited by hand (the text field). Drops a pending send.
    pub fn set_draft(&self, text: String) {
        let mut s = self.state.lock().unwrap();
        s.pending = None;
        s.draft = clean(&text).chars().take(MAX_DRAFT).collect();
    }

    /// The send button was tapped: take the draft (None when empty).
    pub fn take_for_send(&self) -> Option<String> {
        let mut s = self.state.lock().unwrap();
        s.pending = None;
        let t = std::mem::take(&mut s.draft);
        (!t.trim().is_empty()).then_some(t)
    }

    /// A send is waiting for "yes".
    pub fn is_confirming(&self) -> bool {
        self.state.lock().unwrap().pending.is_some()
    }

    /// The last reply spoken, for a repeat button.
    pub fn last_spoken(&self) -> Option<String> {
        self.state.lock().unwrap().last_spoken.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(text: &str, ts: &str) -> Bubble {
        Bubble { kind: BubbleKind::Assistant, text: text.into(), timestamp: Some(ts.into()) }
    }
    fn u(text: &str) -> Bubble {
        Bubble { kind: BubbleKind::User, text: text.into(), timestamp: None }
    }

    #[test]
    fn commands_only_match_whole_utterances() {
        assert_eq!(parse_voice_command("Send.".into()), VoiceCommand::Send);
        assert_eq!(parse_voice_command("  send it! ".into()), VoiceCommand::Send);
        assert_eq!(parse_voice_command("Yes".into()), VoiceCommand::Yes);
        assert_eq!(parse_voice_command("Scratch that.".into()), VoiceCommand::Clear);
        assert_eq!(parse_voice_command("Stop listening".into()), VoiceCommand::StopListening);
        assert_eq!(parse_voice_command("What did I say?".into()), VoiceCommand::ReadBack);
        assert_eq!(
            parse_voice_command("Send the logs to Bob".into()),
            VoiceCommand::Dictate { text: "Send the logs to Bob".into() }
        );
        assert_eq!(parse_voice_command("yes send the email".into()), VoiceCommand::Dictate { text: "yes send the email".into() });
        assert_eq!(parse_voice_command("fix it\u{202E}evil".into()), VoiceCommand::Dictate { text: "fix itevil".into() });
    }

    #[test]
    fn first_poll_primes_then_only_new_replies_are_spoken() {
        let v = VoiceSession::new(false);
        assert!(v.observe(vec![u("hi"), a("Old reply.", "1")]).is_empty(), "history isn't read out");
        assert!(v.observe(vec![u("hi"), a("Old reply.", "1")]).is_empty());
        let said = v.observe(vec![
            u("hi"),
            a("Old reply.", "1"),
            Bubble { kind: BubbleKind::Tool, text: "Bash: ls".into(), timestamp: Some("2".into()) },
            a("**New** reply.", "3"),
        ]);
        assert_eq!(said, vec!["New reply."]);
        assert!(v.observe(vec![a("**New** reply.", "3")]).is_empty(), "the tail moving doesn't respeak");
        assert_eq!(v.last_spoken().as_deref(), Some("New reply."));
        // A burst after a reconnect speaks only the newest few.
        let burst: Vec<Bubble> = (0..10).map(|i| a(&format!("r{i}"), &format!("t{i}"))).collect();
        assert_eq!(v.observe(burst), vec!["r7", "r8", "r9"]);
    }

    #[test]
    fn never_sends_without_a_send_word() {
        let v = VoiceSession::new(false);
        for said in ["Run the tests", "yes", "and send the results to me", "okay"] {
            assert!(!matches!(v.hear(said.into()), VoiceAction::Send { .. }), "{said}");
        }
        assert_eq!(v.draft(), "Run the tests yes and send the results to me okay");
        assert_eq!(v.hear("send".into()), VoiceAction::Send { text: "Run the tests yes and send the results to me okay".into() });
        assert_eq!(v.draft(), "");
        assert_eq!(v.hear("send".into()), VoiceAction::NoOp { reason: "Nothing to send yet.".into() });
    }

    #[test]
    fn confirmation_flow() {
        let v = VoiceSession::new(true);
        v.hear("Fix the flaky test".into());
        let VoiceAction::Confirm { prompt, text } = v.hear("send".into()) else { panic!() };
        assert_eq!(text, "Fix the flaky test");
        assert!(prompt.contains("Say yes"));
        assert!(v.is_confirming());
        assert_eq!(v.hear("no".into()), VoiceAction::Draft { text: "Fix the flaky test".into() });
        assert!(!v.is_confirming());
        // "yes" without a pending send is dictation.
        assert_eq!(v.hear("yes".into()), VoiceAction::Draft { text: "Fix the flaky test yes".into() });
        v.hear("send".into());
        // Other speech drops the pending send and is dictated.
        assert_eq!(v.hear("and the other one".into()), VoiceAction::Draft { text: "Fix the flaky test yes and the other one".into() });
        assert!(matches!(v.hear("send it".into()), VoiceAction::Confirm { .. }));
        assert_eq!(v.hear("Yes.".into()), VoiceAction::Send { text: "Fix the flaky test yes and the other one".into() });
        // Turning confirm off drops a pending one.
        v.hear("x".into());
        v.hear("send".into());
        v.set_confirm(false);
        assert!(!v.is_confirming());
    }

    #[test]
    fn draft_editing_and_tap_send() {
        let v = VoiceSession::new(true);
        v.hear("hello".into());
        assert_eq!(v.hear("clear".into()), VoiceAction::Cleared);
        assert_eq!(v.take_for_send(), None);
        v.set_draft("typed\u{0007} by hand".into());
        assert_eq!(v.hear("read back".into()), VoiceAction::Say { text: "typed by hand".into() });
        assert_eq!(v.take_for_send().as_deref(), Some("typed by hand"));
        assert_eq!(v.hear("repeat".into()), VoiceAction::NoOp { reason: "No reply yet.".into() });
        let long = "word ".repeat(MAX_DRAFT / 5 + 1);
        assert!(matches!(v.dictate(long), VoiceAction::NoOp { .. }), "draft is bounded");
    }

    #[test]
    fn speakable_strips_markdown() {
        let md = "## Done\n\nI fixed **the race** in `poll()`. See [the PR](https://x.y/1) or https://evil.example/a.\n\n\
                  ```rust\nfn main() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- one\n* two\n---\n> quoted";
        assert_eq!(
            speakable(md.into()),
            "Done\nI fixed the race in poll(). See the PR or (link)\n(code)\n(table)\none\ntwo\nquoted"
        );
        assert_eq!(speakable("\u{202E}hi\u{1b}[31m".into()), "hi[31m");
        let long = "This is a sentence. ".repeat(200);
        let s = speakable(long);
        assert!(s.ends_with("The rest is on screen."));
        assert!(s.chars().count() < MAX_SPOKEN + 40);
        assert!(s.starts_with("This is a sentence."));
    }
}

//! Focus mode (one pinned agent), sans IO: quick replies (`terminal.send`), one-tap answers to a
//! blocked agent's menu (`terminal.keys` with the option's digit), and finding a pinned agent again
//! after a relaunch. Screen text and hc data are untrusted: everything here is bounded and
//! cleaned, and nothing reaches a shell (requests go as JSON-RPC params).

use serde_json::{json, Value};

use crate::{is_address, HcTerminal};

/// Largest quick reply, in bytes (a long prompt fits; a pasted file doesn't).
pub const MAX_REPLY_BYTES: usize = 8 * 1024;
/// Screen lines read to look for a blocked agent's options.
pub const CHOICE_LINES: u32 = 40;
/// Options are answered with one digit, so at most nine.
pub const MAX_CHOICES: usize = 9;
const MAX_LABEL: usize = 120;
/// Lines (descriptions, wrapped text) allowed between two numbered options of one menu.
const MAX_GAP: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReplyError {
    #[error("nothing to send")]
    Empty,
    #[error("too long to send (at most {MAX_REPLY_BYTES} bytes)")]
    TooLong,
    #[error("bad terminal address")]
    BadAddress,
    #[error("not a key donut sends")]
    BadKey,
}

fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// A reply as typed or dictated, made safe to paste: CRLF/CR become newlines, tabs become spaces,
/// every other control (ESC sequences included), bidi override and zero-width character is
/// dropped, and the ends are trimmed. Empty or over `MAX_REPLY_BYTES` is refused.
pub fn clean_reply(text: &str) -> Result<String, ReplyError> {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned: String = unified
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if printable(c) => Some(c),
            _ => None,
        })
        .collect();
    let t = cleaned.trim();
    if t.is_empty() {
        return Err(ReplyError::Empty);
    }
    if t.len() > MAX_REPLY_BYTES {
        return Err(ReplyError::TooLong);
    }
    Ok(t.to_owned())
}

/// `terminal.send` params: paste `text` and press Enter. hc refuses a blocked program unless
/// `force` (which may answer its dialog), so the app asks before forcing.
pub fn send_params(address: &str, text: &str, force: bool) -> Result<Value, ReplyError> {
    if !is_address(address) {
        return Err(ReplyError::BadAddress);
    }
    Ok(json!({"terminal": address, "text": clean_reply(text)?, "force": force}))
}

/// Keys the quick-reply bar may press: a menu digit, y/n, and a few named keys. Anything else
/// (ctrl+d, alt chords, arbitrary letters) is refused.
pub fn is_quick_key(key: &str) -> bool {
    matches!(key, "enter" | "esc" | "tab" | "up" | "down" | "ctrl+c" | "y" | "n")
        || (key.len() == 1 && key.as_bytes()[0].is_ascii_digit() && key != "0")
}

/// `terminal.keys` params for one quick key.
pub fn keys_params(address: &str, key: &str) -> Result<Value, ReplyError> {
    if !is_address(address) {
        return Err(ReplyError::BadAddress);
    }
    if !is_quick_key(key) {
        return Err(ReplyError::BadKey);
    }
    Ok(json!({"terminal": address, "keys": [key]}))
}

/// One option of a blocked agent's menu (Claude Code's permission prompt or question).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The digit that picks it ("1"-"9").
    pub key: String,
    pub label: String,
    /// The menu's cursor is on it.
    pub selected: bool,
}

/// `(digit, label, selected)` when the line is a numbered option: `❯ 1. Yes`, `  2) No`, inside
/// a `│ … │` box or not.
fn option_line(line: &str) -> Option<(u8, String, bool)> {
    let t = line.trim().trim_matches(|c: char| matches!(c, '│' | '┃' | '|' | '║')).trim();
    let (selected, rest) = match t.chars().next()? {
        '❯' | '>' | '›' | '▸' | '▶' | '→' => (true, t[t.chars().next()?.len_utf8()..].trim_start()),
        _ => (false, t),
    };
    let mut cs = rest.chars();
    let d = cs.next()?;
    let sep = cs.next()?;
    if !('1'..='9').contains(&d) || !matches!(sep, '.' | ')') || !cs.next()?.is_whitespace() {
        return None;
    }
    let label: String = rest[2..].trim().chars().filter(|&c| printable(c)).take(MAX_LABEL).collect();
    let label = label.trim().to_owned();
    (!label.is_empty()).then_some((d as u8 - b'0', label, selected))
}

/// The menu a blocked agent shows at the bottom of its screen: the lowest run of options numbered
/// 1, 2, 3… (two or more, at most `MAX_CHOICES`), descriptions allowed between them. A numbered
/// list in ordinary output above it doesn't count, and neither does one that skips a number.
pub fn parse_choices(screen: &str) -> Vec<Choice> {
    let lines: Vec<&str> = screen.lines().collect();
    let lines = &lines[lines.len().saturating_sub(CHOICE_LINES as usize)..];
    let mut best: Vec<Choice> = Vec::new();
    let mut run: Vec<Choice> = Vec::new();
    let mut gap = 0;
    let finish = |run: &mut Vec<Choice>, best: &mut Vec<Choice>| {
        if run.len() >= 2 {
            *best = std::mem::take(run);
        }
        run.clear();
    };
    for line in lines {
        match option_line(line) {
            Some((n, label, selected)) => {
                if n == 1 {
                    finish(&mut run, &mut best);
                    run.push(Choice { key: "1".into(), label, selected });
                } else if !run.is_empty() && n as usize == run.len() + 1 && gap <= MAX_GAP {
                    run.push(Choice { key: n.to_string(), label, selected });
                } else {
                    finish(&mut run, &mut best);
                }
                gap = 0;
            }
            None => {
                gap += 1;
                if gap > MAX_GAP {
                    finish(&mut run, &mut best);
                }
            }
        }
    }
    finish(&mut run, &mut best);
    best.truncate(MAX_CHOICES);
    // At most one cursor: a `>` that starts an ordinary line can look like one.
    if best.iter().filter(|c| c.selected).count() > 1 {
        best.iter_mut().for_each(|c| c.selected = false);
    }
    best
}

/// Words for an hc error kind from `terminal.send` / `terminal.keys`.
pub fn send_error(kind: &str) -> String {
    match kind {
        "blocked" => "It's waiting on you: answer its question, or send anyway.".into(),
        "finished" => "That terminal has ended.".into(),
        "not_found" => "That terminal is gone.".into(),
        "machine_unknown" | "unavailable" => "Its machine isn't reachable right now.".into(),
        "status_mismatch" => "Its status just changed; try again.".into(),
        "cancelled" => "The send was cancelled.".into(),
        "invalid_params" => "hc refused the message.".into(),
        other => format!("hc refused: {}", other.chars().filter(|&c| printable(c)).take(80).collect::<String>()),
    }
}

/// The terminal a pin (`address` + the `name` it had when pinned) points at now. hc renumbers
/// terminals from `t1` when it restarts, so a live terminal at the pinned address may be a
/// different agent: the address counts only while its name still matches. Otherwise the one live
/// agent with the pinned name wins (hc restarted and renumbered); when no live agent has the name,
/// the address in whatever state it's in (live: the agent was renamed, and the app then stores the
/// new name; else shown as ended); else none. Never a live terminal that may be someone else.
pub fn resolve_pin<'a>(terminals: impl IntoIterator<Item = &'a HcTerminal>, address: &str, name: &str) -> Option<&'a HcTerminal> {
    let all: Vec<&HcTerminal> = terminals.into_iter().collect();
    let same = all.iter().copied().find(|t| t.address == address);
    if let Some(t) = same.filter(|t| t.state == "live" && t.display_name() == name) {
        return Some(t);
    }
    let named: Vec<&HcTerminal> = all.iter().copied().filter(|t| t.state == "live" && t.is_agent() && t.display_name() == name).collect();
    match named.as_slice() {
        [one] => Some(one),
        // Nobody live has the name: the agent at the address was renamed (or it ended).
        [] => same,
        // Several live agents share the name: can't tell which. A live address with another name
        // is someone else's (never typed into); an ended one is shown as ended.
        _ => same.filter(|t| t.state != "live"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERMISSION: &str = "\
⏺ Bash(cargo test --workspace)
╭──────────────────────────────────────────────╮
│ Bash command                                 │
│                                              │
│   cargo test --workspace                     │
│   Run the tests                              │
│                                              │
│ Do you want to proceed?                      │
│ ❯ 1. Yes                                     │
│   2. Yes, and don't ask again for cargo test │
│   3. No, and tell Claude what to do (esc)    │
╰──────────────────────────────────────────────╯
";

    const QUESTION: &str = "\
Steps:
1. Build it
2. Ship it

☐ Colour

Which colour should the button be?

❯ 1. Red
     Warm and loud
  2. Blue
     Calm
  3. Type something.

Enter to select · ↑/↓ to navigate · Esc to cancel
";

    #[test]
    fn permission_prompt_in_a_box() {
        let c = parse_choices(PERMISSION);
        assert_eq!(c.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        assert_eq!(c[0], Choice { key: "1".into(), label: "Yes".into(), selected: true });
        assert_eq!(c[1].label, "Yes, and don't ask again for cargo test");
        assert_eq!(c[2].label, "No, and tell Claude what to do (esc)");
        assert!(!c[1].selected && !c[2].selected);
    }

    #[test]
    fn question_takes_the_lowest_menu_not_output_above() {
        let c = parse_choices(QUESTION);
        assert_eq!(c.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Red", "Blue", "Type something."]);
        assert!(c[0].selected);
    }

    #[test]
    fn no_menu_no_choices() {
        assert!(parse_choices("").is_empty());
        assert!(parse_choices("just output\n> \n").is_empty());
        assert!(parse_choices("1. only one option\n").is_empty(), "one option is not a menu");
        assert!(parse_choices("1. a\n3. skipped two\n").is_empty());
        assert!(parse_choices("2. starts at two\n3. b\n").is_empty());
        assert!(parse_choices("10. ten\n11. eleven\n").is_empty(), "single digits only");
        assert!(parse_choices("1.no space\n2.x\n").is_empty());
    }

    #[test]
    fn options_too_far_apart_are_two_menus() {
        let mut s = String::from("1. a\n");
        s.push_str(&"filler\n".repeat(MAX_GAP + 1));
        s.push_str("2. b\n");
        assert!(parse_choices(&s).is_empty());
    }

    #[test]
    fn hostile_labels_are_cleaned_and_bounded() {
        let long = "x".repeat(500);
        let s = format!("❯ 1. \u{202E}evil\u{200B}\x1b[31m\n  2. {long}\n");
        let c = parse_choices(&s);
        assert_eq!(c[0].label, "evil[31m");
        assert_eq!(c[1].label.chars().count(), MAX_LABEL);
        // Only the last 40 lines count, and at most nine options.
        let many: String = (1..=9).map(|i| format!("{i}. o{i}\n")).collect();
        assert_eq!(parse_choices(&many).len(), 9);
        let buried = format!("1. a\n2. b\n{}", "line\n".repeat(CHOICE_LINES as usize));
        assert!(parse_choices(&buried).is_empty());
    }

    #[test]
    fn two_cursors_means_no_cursor() {
        let c = parse_choices("> 1. a\n> 2. b\n");
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|c| !c.selected));
    }

    #[test]
    fn replies_are_cleaned() {
        assert_eq!(clean_reply("  hi\r\nthere\t!\x1b[2J\x07 ").unwrap(), "hi\nthere ![2J");
        assert_eq!(clean_reply("\u{202E}abc\u{200B}").unwrap(), "abc");
        assert_eq!(clean_reply(" \n\t"), Err(ReplyError::Empty));
        assert_eq!(clean_reply("\x1b\x00"), Err(ReplyError::Empty));
        assert_eq!(clean_reply(&"a".repeat(MAX_REPLY_BYTES)).unwrap().len(), MAX_REPLY_BYTES);
        assert_eq!(clean_reply(&"a".repeat(MAX_REPLY_BYTES + 1)), Err(ReplyError::TooLong));
    }

    #[test]
    fn send_and_keys_params() {
        assert_eq!(
            send_params("lab/t3", "go on\r", false).unwrap(),
            json!({"terminal": "lab/t3", "text": "go on", "force": false})
        );
        assert_eq!(send_params("t1; rm -rf ~", "x", false), Err(ReplyError::BadAddress));
        assert_eq!(send_params("t1", "", true), Err(ReplyError::Empty));
        assert_eq!(keys_params("t1", "2").unwrap(), json!({"terminal": "t1", "keys": ["2"]}));
        for k in ["enter", "esc", "ctrl+c", "y", "9"] {
            assert!(keys_params("t1", k).is_ok(), "{k}");
        }
        for k in ["0", "ctrl+d", "alt+x", "a", "12", "", "enter enter"] {
            assert_eq!(keys_params("t1", k), Err(ReplyError::BadKey), "{k}");
        }
        assert_eq!(keys_params("$(id)", "1"), Err(ReplyError::BadAddress));
    }

    #[test]
    fn error_words() {
        assert!(send_error("blocked").contains("send anyway"));
        assert_eq!(send_error("finished"), "That terminal has ended.");
        assert_eq!(send_error("weird\u{1b}kind"), "hc refused: weirdkind");
    }

    fn term(v: Value) -> HcTerminal {
        HcTerminal::from_value(&v).unwrap()
    }

    #[test]
    fn pins_follow_the_agent() {
        let agent = |a: &str, name: &str, state: &str| {
            term(json!({"address": a, "name": name, "state": state, "status": {"app": "claude", "state": "working"}}))
        };
        let ts = [agent("t1", "vpe", "live"), agent("t2", "web", "finished"), agent("t7", "web", "live")];
        assert_eq!(resolve_pin(&ts, "t1", "vpe").unwrap().address, "t1", "same address, live");
        assert_eq!(resolve_pin(&ts, "t1", "renamed").unwrap().address, "t1", "renamed, nobody has the old name: keep the address");
        assert_eq!(resolve_pin(&ts, "t2", "web").unwrap().address, "t7", "ended: the live agent with its name");
        assert_eq!(resolve_pin(&ts, "t9", "web").unwrap().address, "t7", "gone: found by name");
        assert!(resolve_pin(&ts, "t9", "nobody").is_none());
        let twins = [agent("t2", "web", "finished"), agent("t7", "web", "live"), agent("t8", "web", "live")];
        assert_eq!(resolve_pin(&twins, "t2", "web").unwrap().address, "t2", "ambiguous name: keep the ended one");
        assert!(resolve_pin(&twins, "t3", "web").is_none(), "ambiguous name, no address: nothing");
    }

    #[test]
    fn pins_survive_hc_renumbering() {
        let agent = |a: &str, name: &str| term(json!({"address": a, "name": name, "state": "live", "status": {"app": "claude", "state": "idle"}}));
        // Pinned t1 = vpe; hc restarted and renumbered: t1 is now web, vpe is t4.
        let after = [agent("t1", "web"), agent("t2", "api"), agent("t4", "vpe")];
        assert_eq!(resolve_pin(&after, "t1", "vpe").unwrap().address, "t4", "a reused address loses to the name");
        // Two live agents named vpe: can't tell which, and t1 is someone else: nothing (never a guess).
        let twins = [agent("t1", "web"), agent("t4", "vpe"), agent("t5", "vpe")];
        assert!(resolve_pin(&twins, "t1", "vpe").is_none());
        // A non-agent shell with the name doesn't capture the pin.
        let shell = term(json!({"address": "t6", "name": "vpe", "state": "live"}));
        let mixed = [agent("t1", "web"), shell];
        assert_eq!(resolve_pin(&mixed, "t1", "vpe").unwrap().address, "t1");
    }
}

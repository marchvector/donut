//! Claude Code transcript → chat bubbles. Reads the tail of
//! `~/.claude/projects/<encoded cwd>/<session>.jsonl` (append-only JSONL) and keeps what a person
//! would want on a phone: their prompts, Claude's replies, and one-line tool calls.

use serde_json::Value;

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum BubbleKind {
    User,
    Assistant,
    /// A tool call, summarised to one line ("Bash: cargo test").
    Tool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct Bubble {
    pub kind: BubbleKind,
    pub text: String,
    /// ISO-8601 from the transcript, when present.
    pub timestamp: Option<String>,
}

/// Claude's project folder name for a working directory.
pub fn project_dir(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect()
}

/// Transcript path relative to the login directory, or None for an unsafe session id.
/// Where an hc terminal's Claude transcript is (its `claude.session` and `claude.cwd` labels, or
/// its cwd), or None when hc doesn't know it or the labels can't name a file (an agent row then
/// offers no Chat or Changes).
pub fn transcript_path_of(t: &donut_hc::HcTerminal) -> Option<String> {
    let cwd = t.labels.get("claude.cwd").or(t.cwd.as_ref())?;
    transcript_path(cwd, t.labels.get("claude.session")?)
}

pub fn transcript_path(cwd: &str, session: &str) -> Option<String> {
    let ok = !session.is_empty() && session.len() <= 64 && session.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    ok.then(|| format!(".claude/projects/{}/{session}.jsonl", project_dir(cwd)))
}

const MAX_TOOL_LINE: usize = 120;
const MAX_TEXT: usize = 4000;

/// Transcript text is untrusted (an agent quotes whatever it read): keep newlines and tabs, drop
/// escapes, bidi overrides and zero-width characters, then bound it.
fn clip(s: &str, n: usize) -> String {
    let s: String = s.chars().filter(|&c| c == '\n' || c == '\t' || donut_hc::printable(c)).collect();
    let s = s.trim();
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        s.chars().take(n).collect::<String>() + "…"
    }
}

fn tool_line(name: &str, input: &Value) -> String {
    let pick = ["description", "command", "file_path", "pattern", "url", "prompt", "query", "path"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str));
    let first = pick.map(|p| p.lines().next().unwrap_or("").to_owned()).unwrap_or_default();
    clip(&if first.is_empty() { name.to_owned() } else { format!("{name}: {first}") }, MAX_TOOL_LINE)
}

/// Parse JSONL bytes (possibly starting mid-line when `truncated`) into at most `limit` bubbles,
/// newest last.
pub fn parse(bytes: &[u8], truncated: bool, limit: usize) -> Vec<Bubble> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.lines();
    if truncated {
        lines.next(); // partial first line
    }
    let mut out = Vec::new();
    for line in lines {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) || v.get("isMeta").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let ts = v.get("timestamp").and_then(Value::as_str).map(str::to_owned);
        let content = v.get("message").and_then(|m| m.get("content"));
        match v.get("type").and_then(Value::as_str) {
            Some("user") => match content {
                Some(Value::String(s)) if !s.trim().is_empty() && !s.starts_with('<') => {
                    out.push(Bubble { kind: BubbleKind::User, text: clip(s, MAX_TEXT), timestamp: ts })
                }
                Some(Value::Array(blocks)) => {
                    let t: Vec<&str> = blocks
                        .iter()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .filter(|s| !s.starts_with('<'))
                        .collect();
                    if !t.is_empty() {
                        out.push(Bubble { kind: BubbleKind::User, text: clip(&t.join("\n"), MAX_TEXT), timestamp: ts });
                    }
                }
                _ => {}
            },
            Some("assistant") => {
                for b in content.and_then(Value::as_array).into_iter().flatten() {
                    match b.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(t) = b.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                                out.push(Bubble { kind: BubbleKind::Assistant, text: clip(t, MAX_TEXT), timestamp: ts.clone() });
                            }
                        }
                        Some("tool_use") => {
                            let name = b.get("name").and_then(Value::as_str).unwrap_or("tool");
                            out.push(Bubble { kind: BubbleKind::Tool, text: tool_line(name, b.get("input").unwrap_or(&Value::Null)), timestamp: ts.clone() });
                        }
                        _ => {} // thinking is not shown
                    }
                }
            }
            _ => {}
        }
    }
    let skip = out.len().saturating_sub(limit);
    out.drain(..skip);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = concat!(
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"partial line from before the tail",
        "\n{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Fix the flaky test\"},\"timestamp\":\"2026-12-02T10:00:00Z\"}",
        "\n{\"type\":\"user\",\"isMeta\":true,\"message\":{\"content\":\"hook noise\"}}",
        "\n{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"thinking\",\"thinking\":\"hmm\"},{\"type\":\"text\",\"text\":\"Looking at it.\"},{\"type\":\"tool_use\",\"name\":\"Bash\",\"input\":{\"command\":\"cargo test -q\\nsecond line\",\"description\":\"Run the tests\"}}]}}",
        "\n{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"content\":\"ok\"}]}}",
        "\n{\"type\":\"assistant\",\"isSidechain\":true,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"subagent chatter\"}]}}",
        "\n{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Fixed: it was a race.\"}]}}",
        "\n{\"type\":\"user\",\"message\":{\"content\":\"<command-name>/clear</command-name>\"}}",
        "\n"
    );

    #[test]
    fn keeps_prompts_replies_and_tool_lines() {
        let b = parse(SAMPLE.as_bytes(), true, 50);
        let got: Vec<(BubbleKind, &str)> = b.iter().map(|x| (x.kind.clone(), x.text.as_str())).collect();
        assert_eq!(got, vec![
            (BubbleKind::User, "Fix the flaky test"),
            (BubbleKind::Assistant, "Looking at it."),
            (BubbleKind::Tool, "Bash: Run the tests"),
            (BubbleKind::Assistant, "Fixed: it was a race."),
        ]);
        assert_eq!(b[0].timestamp.as_deref(), Some("2026-12-02T10:00:00Z"));
        assert_eq!(parse(SAMPLE.as_bytes(), true, 2).len(), 2, "limit keeps the newest");
    }

    #[test]
    fn paths() {
        assert_eq!(project_dir("/Users/t/projects/tyevco/donut"), "-Users-t-projects-tyevco-donut");
        assert_eq!(project_dir("/private/tmp/claude-501/x.y"), "-private-tmp-claude-501-x-y");
        assert!(transcript_path("/a", "../../etc/passwd").is_none());
        assert_eq!(transcript_path("/a", "249f07c9-fdf6").unwrap(), ".claude/projects/-a/249f07c9-fdf6.jsonl");
    }

    /// Opt-in: DONUT_LIVE_TRANSCRIPT=<jsonl path> parses a real transcript tail (read-only).
    #[test]
    fn live_transcript_tail() {
        let Ok(p) = std::env::var("DONUT_LIVE_TRANSCRIPT") else { return };
        let bytes = std::fs::read(p).unwrap();
        let start = bytes.len().saturating_sub(256 * 1024);
        let b = parse(&bytes[start..], start > 0, 30);
        println!("live: {} bubbles", b.len());
        for x in b.iter().rev().take(6).rev() {
            println!("  {:?}: {}", x.kind, x.text.chars().take(70).collect::<String>().replace('\n', " "));
        }
        assert!(!b.is_empty());
    }
}

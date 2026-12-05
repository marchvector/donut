//! Files an agent edited, from its Claude Code transcript: every `Edit`, `MultiEdit`, `Write`
//! and `NotebookEdit` tool call names a file. The transcript is untrusted (anything the agent
//! read can end up in it), so paths are bounded and normalised before they are shown or used.

use std::collections::BTreeMap;

use serde_json::Value;

/// Most files listed (the most recently edited win).
pub const MAX_FILES: usize = 500;
/// Longest path accepted from a transcript.
const MAX_PATH: usize = 1024;

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct EditedFile {
    /// Absolute, normalised path on the host.
    pub path: String,
    /// `path` relative to the agent's cwd when it is inside it, else `path`.
    pub display: String,
    /// Tool calls that touched it (a MultiEdit counts each of its edits).
    pub edits: u32,
    /// The tool of the latest call: Edit, MultiEdit, Write or NotebookEdit.
    pub last_tool: String,
    /// ISO-8601 of the latest call, when the transcript has it.
    pub last_edit: Option<String>,
    /// Under the agent's cwd.
    pub in_cwd: bool,
}

/// A transcript path made absolute and normal: no NUL or control characters, no `.`/`..`, no
/// empty or trailing components. Relative paths are taken against `cwd`. None when unsafe.
pub fn normal_path(path: &str, cwd: Option<&str>) -> Option<String> {
    if path.is_empty() || path.len() > MAX_PATH || path.chars().any(char::is_control) {
        return None;
    }
    let joined = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{}/{path}", cwd.filter(|c| c.starts_with('/'))?)
    };
    let parts: Vec<&str> = joined.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() || parts.iter().any(|p| *p == "." || *p == "..") || joined.len() > MAX_PATH {
        return None;
    }
    Some(format!("/{}", parts.join("/")))
}

fn under(path: &str, dir: &str) -> Option<String> {
    let dir = dir.trim_end_matches('/');
    path.strip_prefix(dir).and_then(|r| r.strip_prefix('/')).filter(|r| !r.is_empty()).map(str::to_owned)
}

/// The (tool, path, count) of a tool_use block that edits a file.
fn edit_of(block: &Value) -> Option<(&str, &str, u32)> {
    let name = block.get("name").and_then(Value::as_str)?;
    let input = block.get("input")?;
    let (key, n) = match name {
        "Edit" | "Write" => ("file_path", 1),
        "MultiEdit" => ("file_path", input.get("edits").and_then(Value::as_array).map_or(1, |e| e.len().max(1) as u32)),
        "NotebookEdit" => ("notebook_path", 1),
        _ => return None,
    };
    Some((name, input.get(key).and_then(Value::as_str)?, n))
}

/// Edited files in transcript JSONL bytes (possibly starting mid-line when `truncated`), most
/// recently edited first. `cwd` is the agent's working directory (makes paths relative).
pub fn edited_files(bytes: &[u8], truncated: bool, cwd: Option<&str>) -> Vec<EditedFile> {
    let cwd = cwd.and_then(|c| normal_path(c, None));
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.lines();
    if truncated {
        lines.next(); // partial first line
    }
    // path → (file, order of its latest edit)
    let mut seen: BTreeMap<String, (EditedFile, usize)> = BTreeMap::new();
    let mut order = 0usize;
    for line in lines {
        // Only assistant lines carry tool calls; skip the JSON parse for everything else.
        if !line.contains("\"tool_use\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let ts = v.get("timestamp").and_then(Value::as_str).map(|t| t.chars().take(64).collect::<String>());
        let blocks = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array);
        for b in blocks.into_iter().flatten() {
            if b.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let Some((tool, raw, n)) = edit_of(b) else { continue };
            let Some(path) = normal_path(raw, cwd.as_deref()) else { continue };
            order += 1;
            let rel = cwd.as_deref().and_then(|c| under(&path, c));
            let e = seen.entry(path.clone()).or_insert_with(|| {
                (
                    EditedFile {
                        display: rel.clone().unwrap_or_else(|| path.clone()),
                        in_cwd: rel.is_some(),
                        path,
                        edits: 0,
                        last_tool: String::new(),
                        last_edit: None,
                    },
                    0,
                )
            });
            e.0.edits = e.0.edits.saturating_add(n);
            e.0.last_tool = tool.to_owned();
            if ts.is_some() {
                e.0.last_edit = ts.clone();
            }
            e.1 = order;
        }
    }
    let mut files: Vec<(EditedFile, usize)> = seen.into_values().collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files.truncate(MAX_FILES);
    files.into_iter().map(|(f, _)| f).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/edits.jsonl")).unwrap()
    }

    #[test]
    fn lists_edited_files_newest_first() {
        let f = edited_files(&fixture(), true, Some("/Users/t/src/app"));
        let got: Vec<(&str, u32, &str, bool)> = f.iter().map(|e| (e.display.as_str(), e.edits, e.last_tool.as_str(), e.in_cwd)).collect();
        assert_eq!(got, vec![
            ("src/main.rs", 3, "MultiEdit", true),
            ("notes/plan.ipynb", 1, "NotebookEdit", true),
            ("/etc/hosts.local", 1, "Write", false),
            ("rel/x.rs", 1, "Edit", true),
            ("README.md", 1, "Write", true),
        ]);
        assert_eq!(f[0].path, "/Users/t/src/app/src/main.rs");
        assert_eq!(f[0].last_edit.as_deref(), Some("2026-12-02T10:05:00Z"));
    }

    #[test]
    fn refuses_hostile_paths() {
        // Sidechain edits still changed files, Read calls and bad paths don't count.
        let f = edited_files(&fixture(), true, Some("/Users/t/src/app"));
        assert!(f.iter().all(|e| !e.path.contains("..") && !e.path.contains('\n')));
        assert!(f.iter().all(|e| !e.path.ends_with("secret.txt")), "a Read is not an edit");
        assert_eq!(normal_path("rel/x.rs", Some("/a/b")).as_deref(), Some("/a/b/rel/x.rs"));
        assert_eq!(normal_path("rel/x.rs", None), None);
        assert_eq!(normal_path("/a/../etc/passwd", None), None);
        assert_eq!(normal_path("/a/b\u{7}", None), None);
        assert_eq!(normal_path("//a//b/", None).as_deref(), Some("/a/b"));
        assert_eq!(normal_path("/", None), None);
        assert_eq!(normal_path(&format!("/{}", "x".repeat(2000)), None), None);
    }

    #[test]
    fn no_cwd_shows_absolute_paths() {
        let f = edited_files(&fixture(), true, None);
        assert!(f.iter().all(|e| e.display.starts_with('/') && !e.in_cwd));
        assert_eq!(f.len(), 4, "relative paths need a cwd");
    }

    #[test]
    fn caps_the_list() {
        let mut s = String::new();
        for i in 0..(MAX_FILES + 20) {
            s.push_str(&format!(
                "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"name\":\"Edit\",\"input\":{{\"file_path\":\"/r/f{i}.rs\"}}}}]}}}}\n"
            ));
        }
        let f = edited_files(s.as_bytes(), false, Some("/r"));
        assert_eq!(f.len(), MAX_FILES);
        assert_eq!(f[0].display, format!("f{}.rs", MAX_FILES + 19), "newest kept");
    }
}

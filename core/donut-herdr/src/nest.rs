//! `~/.herdr-nest.json`: nest-side's space nesting, kept on each machine (`{"spaces": {child:
//! parent}, "represent": {space: tab}}`, that machine's own ids). The phone only reads it: a
//! space nested under another is drawn under it, and a space with a chosen tab is drawn from that
//! tab's folder and branch.
//!
//! Read with [`NEST_COMMAND`] (a constant: nothing is interpolated) over SSH, or as its argv
//! through hc `machine.exec` on another machine; bounded; parsed strictly.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::doc::is_id;

/// Bytes of the file read (a larger one is cut and then fails to parse: no nesting).
pub const MAX_NEST_BYTES: usize = 64 * 1024;
/// Entries kept per map.
pub const MAX_NEST_ENTRIES: usize = 512;

/// The script that prints the file (or nothing). No single quote inside: it is run as
/// `sh -c '<script>'`.
pub const NEST_SCRIPT: &str = r#"f="$HOME/.herdr-nest.json"; if [ -f "$f" ]; then head -c 65537 "$f"; fi; true"#;

/// The SSH exec command for the host itself.
pub const NEST_COMMAND: &str = concat!("sh -c '", r#"f="$HOME/.herdr-nest.json"; if [ -f "$f" ]; then head -c 65537 "$f"; fi; true"#, "'");

/// One machine's nesting, in that machine's own (bare) ids.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NestFile {
    /// child space → parent space.
    pub spaces: BTreeMap<String, String>,
    /// space → the tab its row is drawn from.
    pub represent: BTreeMap<String, String>,
}

/// What the file says, or None when there is none or it can't be trusted (too big, not JSON).
pub fn parse_nest(bytes: &[u8]) -> Option<NestFile> {
    if bytes.is_empty() || bytes.len() > MAX_NEST_BYTES {
        return None;
    }
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let o = v.as_object()?;
    let map = |k: &str| -> BTreeMap<String, String> {
        o.get(k)
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(a, b)| Some((a.clone(), b.as_str()?.to_owned())))
                    .filter(|(a, b)| is_id(a) && is_id(b) && a != b)
                    .take(MAX_NEST_ENTRIES)
                    .collect()
            })
            .unwrap_or_default()
    };
    Some(NestFile { spaces: map("spaces"), represent: map("represent") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nest_side_files() {
        let f = parse_nest(br#"{"spaces": {"sp2": "sp1", "sp3": "sp3", "../x": "sp1"}, "represent": {"sp1": "tb4", "sp2": 7}}"#).unwrap();
        assert_eq!(f.spaces.into_iter().collect::<Vec<_>>(), [("sp2".to_string(), "sp1".to_string())]);
        assert_eq!(f.represent.len(), 1);
        assert_eq!(parse_nest(b""), None);
        assert_eq!(parse_nest(b"not json"), None);
        assert_eq!(parse_nest(&vec![b' '; MAX_NEST_BYTES + 1]), None);
        assert_eq!(parse_nest(b"[]"), None);
    }

    #[test]
    fn the_command_is_constant_and_single_quoted() {
        assert!(!NEST_SCRIPT.contains('\''));
        assert_eq!(NEST_COMMAND, format!("sh -c '{NEST_SCRIPT}'"));
    }

    #[test]
    fn the_script_runs_under_sh() {
        let home = std::env::temp_dir().join(format!("donut-nest-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let run = || std::process::Command::new("sh").arg("-c").arg(NEST_SCRIPT).env("HOME", &home).output().unwrap().stdout;
        assert!(run().is_empty(), "no file: nothing");
        std::fs::write(home.join(".herdr-nest.json"), r#"{"spaces": {"b": "a"}}"#).unwrap();
        assert_eq!(parse_nest(&run()).unwrap().spaces.get("b").map(String::as_str), Some("a"));
        let _ = std::fs::remove_dir_all(&home);
    }
}

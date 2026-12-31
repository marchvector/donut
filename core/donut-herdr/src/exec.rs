//! hc `machine.exec`: run an argv on another machine (no shell line, so nothing is interpolated)
//! and read its base64 output, bounded.

use serde_json::{json, Value};

use crate::doc::is_machine;

/// `machine.exec` params for `argv` on `machine`; None for a machine name that can't be trusted.
pub fn machine_exec_params(argv: &[String], machine: &str) -> Option<Value> {
    is_machine(machine).then(|| json!({"argv": argv, "on": machine}))
}

/// What a `machine.exec` result says it wrote to stdout, at most `cap` bytes; None when it isn't
/// one (or ran out of time with nothing to show).
pub fn exec_stdout(result: &Value, cap: usize) -> Option<Vec<u8>> {
    let s = result.get("stdout")?.as_str().filter(|s| s.is_ascii())?;
    // Decode only what the cap can hold (4 characters → 3 bytes).
    let keep = (cap / 3 + 1) * 4;
    let mut out = decode(&s[..s.len().min(keep)])?;
    out.truncate(cap);
    Some(out)
}

/// Standard base64 (padding optional). None on anything else.
pub fn decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    }
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let body = bytes.strip_suffix(b"==").or_else(|| bytes.strip_suffix(b"=")).unwrap_or(&bytes);
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    for chunk in body.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        match chunk.len() {
            4 => out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8]),
            3 => out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8]),
            2 => out.push((n >> 16) as u8),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_base64() {
        assert_eq!(decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode("aGVsbG8").unwrap(), b"hello");
        assert_eq!(decode("aGk=").unwrap(), b"hi");
        assert_eq!(decode("").unwrap(), b"");
        assert_eq!(decode("a$=="), None);
        assert_eq!(decode("a"), None);
    }

    #[test]
    fn reads_exec_results_bounded() {
        let r = json!({"stdout": "aGVsbG8gd29ybGQ=", "stderr": "", "truncated": false, "timed_out": false, "ms": 3});
        assert_eq!(exec_stdout(&r, 1024).unwrap(), b"hello world");
        assert_eq!(exec_stdout(&r, 5).unwrap(), b"hello");
        assert_eq!(exec_stdout(&json!({"stdout": 5}), 10), None);
        assert_eq!(exec_stdout(&json!({"stdout": "aGVsbG8é"}), 3), None, "not base64: no panic either");
        assert!(machine_exec_params(&["sh".into()], "lab").is_some());
        assert!(machine_exec_params(&["sh".into()], "-x").is_none());
        assert!(machine_exec_params(&["sh".into()], "a/b").is_none());
    }
}

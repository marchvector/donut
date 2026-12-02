//! Enrolment QR payload v1, shared with herdr-mobile (`docs/ENROLMENT-QR.md` there), so the
//! existing `herdr-mobile-enrol` tool on the Mac works unchanged. Strict: any unknown field,
//! wrong type or rule break refuses the whole code; nothing connects until the user confirms.

use serde_json::{Map, Value};

#[derive(uniffi::Record, Debug, Clone, PartialEq)]
pub struct Enrolment {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub home: String,
    pub pin: String,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum EnrolError {
    #[error("not an enrolment code: {reason}")]
    Invalid { reason: String },
    #[error("this code is newer than the app (v{version}); update donut")]
    TooNew { version: i64 },
}

fn bad(reason: impl Into<String>) -> EnrolError {
    EnrolError::Invalid { reason: reason.into() }
}

fn string(obj: &Map<String, Value>, key: &str) -> Result<String, EnrolError> {
    obj.get(key).and_then(Value::as_str).map(str::to_owned).ok_or_else(|| bad(format!("{key} missing or not text")))
}

/// Parse the QR text. Pure: no network, no side effects.
#[uniffi::export]
pub fn parse_enrolment(text: String) -> Result<Enrolment, EnrolError> {
    if text.len() > 1024 {
        return Err(bad("longer than 1024 bytes"));
    }
    let v: Value = serde_json::from_str(&text).map_err(|_| bad("not JSON"))?;
    let obj = v.as_object().ok_or_else(|| bad("not an object"))?;
    for k in obj.keys() {
        if !["kind", "v", "host", "port", "user", "home", "pin"].contains(&k.as_str()) {
            return Err(bad(format!("unknown field {k}")));
        }
    }
    if obj.get("kind").and_then(Value::as_str) != Some("herdr-mobile-enrol") {
        return Err(bad("kind"));
    }
    let version = obj.get("v").and_then(Value::as_i64).filter(|_| obj["v"].is_i64()).ok_or_else(|| bad("v"))?;
    if version > 1 {
        return Err(EnrolError::TooNew { version });
    }
    if version != 1 {
        return Err(bad("v"));
    }

    let host = string(obj, "host")?.to_lowercase();
    let host_ok = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['-', '.'])
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    if !host_ok {
        return Err(bad("host"));
    }

    let port = match obj.get("port") {
        None => 22,
        Some(p) => match p.as_u64() {
            Some(n @ 1..=65535) if p.is_u64() => n as u16,
            _ => return Err(bad("port")),
        },
    };

    let user = string(obj, "user")?;
    let user_ok = !user.is_empty()
        && user.len() <= 64
        && !user.starts_with('-')
        && user.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !user_ok {
        return Err(bad("user"));
    }

    let mut home = string(obj, "home")?;
    let home_ok = home.starts_with('/')
        && !home.split('/').any(|c| matches!(c, "~" | "." | ".."))
        && !home.contains('~');
    if !home_ok {
        return Err(bad("home"));
    }
    while home.len() > 1 && home.ends_with('/') {
        home.pop();
    }

    let pin = string(obj, "pin")?;
    let b64 = pin.strip_prefix("SHA256:").ok_or_else(|| bad("pin"))?;
    if b64.len() != 43 || !b64.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/') {
        return Err(bad("pin"));
    }

    Ok(Enrolment { host, port, user, home, pin })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{"kind":"herdr-mobile-enrol","v":1,"host":"Mac.tail1234.ts.net","port":22,"user":"tyler","home":"/Users/tyler/","pin":"SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"}"#;

    #[test]
    fn parses_doc_example() {
        let e = parse_enrolment(GOOD.into()).unwrap();
        assert_eq!(e.host, "mac.tail1234.ts.net");
        assert_eq!(e.home, "/Users/tyler");
        assert_eq!(e.port, 22);
    }

    #[test]
    fn refusals() {
        let cases = [
            GOOD.replace(r#""port":22,"#, r#""port":22.5,"#),
            GOOD.replace(r#""v":1"#, r#""v":true"#),
            GOOD.replace(r#""user":"tyler""#, r#""user":"-x""#),
            GOOD.replace("/Users/tyler/", "/Users/../root"),
            GOOD.replace("SHA256:47", "MD5:47"),
            GOOD.replace(r#""kind""#, r#""extra":1,"kind""#),
            "https://evil.example".to_string(),
        ];
        for c in cases {
            assert!(matches!(parse_enrolment(c.clone()), Err(EnrolError::Invalid { .. })), "{c}");
        }
        assert!(matches!(parse_enrolment(GOOD.replace(r#""v":1"#, r#""v":2"#)), Err(EnrolError::TooNew { version: 2 })));
    }

    #[test]
    fn port_defaults() {
        let e = parse_enrolment(GOOD.replace(r#""port":22,"#, "")).unwrap();
        assert_eq!(e.port, 22);
    }
}

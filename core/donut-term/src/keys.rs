//! Key encoding for the key bar and hardware keyboards (xterm conventions).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Modifiers {
    /// xterm modifier parameter (1 + bitmask), or None when no modifier applies.
    fn param(self) -> Option<u8> {
        let m = (self.shift as u8) | ((self.alt as u8) << 1) | ((self.ctrl as u8) << 2);
        (m != 0).then_some(m + 1)
    }
}

/// Bytes to send for a key press. `app_cursor` is DECCKM (from `Terminal::input_mode`).
pub fn encode_key(key: Key, mods: Modifiers, app_cursor: bool) -> Vec<u8> {
    let mut out = Vec::new();
    match key {
        Key::Char(c) => {
            if mods.ctrl {
                if let Some(b) = ctrl_byte(c) {
                    if mods.alt {
                        out.push(0x1b);
                    }
                    out.push(b);
                    return out;
                }
            }
            if mods.alt {
                out.push(0x1b);
            }
            let c = if mods.shift { c.to_uppercase().next().unwrap_or(c) } else { c };
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        Key::Enter => alt_prefixed(&mut out, mods, b"\r"),
        Key::Tab if mods.shift => out.extend_from_slice(b"\x1b[Z"),
        Key::Tab => alt_prefixed(&mut out, mods, b"\t"),
        Key::Backspace if mods.ctrl => alt_prefixed(&mut out, mods, b"\x08"),
        Key::Backspace => alt_prefixed(&mut out, mods, b"\x7f"),
        Key::Escape => alt_prefixed(&mut out, mods, b"\x1b"),
        Key::Up => cursor(&mut out, b'A', mods, app_cursor),
        Key::Down => cursor(&mut out, b'B', mods, app_cursor),
        Key::Right => cursor(&mut out, b'C', mods, app_cursor),
        Key::Left => cursor(&mut out, b'D', mods, app_cursor),
        Key::Home => cursor(&mut out, b'H', mods, app_cursor),
        Key::End => cursor(&mut out, b'F', mods, app_cursor),
        Key::Insert => tilde(&mut out, 2, mods),
        Key::Delete => tilde(&mut out, 3, mods),
        Key::PageUp => tilde(&mut out, 5, mods),
        Key::PageDown => tilde(&mut out, 6, mods),
        Key::F(n @ 1..=4) => match mods.param() {
            None => out.extend_from_slice(&[0x1b, b'O', b'P' + n - 1]),
            Some(m) => out.extend_from_slice(format!("\x1b[1;{m}{}", (b'P' + n - 1) as char).as_bytes()),
        },
        Key::F(n) => {
            let code = match n {
                5 => 15,
                6 => 17,
                7 => 18,
                8 => 19,
                9 => 20,
                10 => 21,
                11 => 23,
                12 => 24,
                _ => return out,
            };
            tilde(&mut out, code, mods);
        }
    }
    out
}

fn ctrl_byte(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        'A'..='Z' => Some(c as u8 - b'A' + 1),
        '@' | ' ' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

fn alt_prefixed(out: &mut Vec<u8>, mods: Modifiers, bytes: &[u8]) {
    if mods.alt {
        out.push(0x1b);
    }
    out.extend_from_slice(bytes);
}

fn cursor(out: &mut Vec<u8>, letter: u8, mods: Modifiers, app_cursor: bool) {
    match mods.param() {
        Some(m) => out.extend_from_slice(format!("\x1b[1;{m}{}", letter as char).as_bytes()),
        None if app_cursor => out.extend_from_slice(&[0x1b, b'O', letter]),
        None => out.extend_from_slice(&[0x1b, b'[', letter]),
    }
}

fn tilde(out: &mut Vec<u8>, code: u8, mods: Modifiers) {
    match mods.param() {
        Some(m) => out.extend_from_slice(format!("\x1b[{code};{m}~").as_bytes()),
        None => out.extend_from_slice(format!("\x1b[{code}~").as_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NONE: Modifiers = Modifiers { ctrl: false, alt: false, shift: false };
    const CTRL: Modifiers = Modifiers { ctrl: true, alt: false, shift: false };

    #[test]
    fn ctrl_letters() {
        assert_eq!(encode_key(Key::Char('c'), CTRL, false), vec![3]);
        assert_eq!(encode_key(Key::Char('\\'), CTRL, false), vec![0x1c]);
    }

    #[test]
    fn arrows_follow_decckm() {
        assert_eq!(encode_key(Key::Up, NONE, false), b"\x1b[A");
        assert_eq!(encode_key(Key::Up, NONE, true), b"\x1bOA");
        assert_eq!(encode_key(Key::Left, CTRL, true), b"\x1b[1;5D");
    }

    #[test]
    fn misc() {
        assert_eq!(encode_key(Key::Char('x'), Modifiers { alt: true, ..NONE }, false), b"\x1bx");
        assert_eq!(encode_key(Key::Tab, Modifiers { shift: true, ..NONE }, false), b"\x1b[Z");
        assert_eq!(encode_key(Key::F(1), NONE, false), b"\x1bOP");
        assert_eq!(encode_key(Key::F(5), NONE, false), b"\x1b[15~");
        assert_eq!(encode_key(Key::Delete, NONE, false), b"\x1b[3~");
        assert_eq!(encode_key(Key::Backspace, NONE, false), b"\x7f");
    }
}

//! Color resolution: alacritty's Named/Indexed/Spec colors to concrete RGB.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

/// Default 16 ANSI colors (xterm-ish, tuned for dark backgrounds).
pub const ANSI: [Rgb; 16] = [
    rgb(0x1d, 0x1f, 0x21), rgb(0xcc, 0x66, 0x66), rgb(0xb5, 0xbd, 0x68), rgb(0xf0, 0xc6, 0x74),
    rgb(0x81, 0xa2, 0xbe), rgb(0xb2, 0x94, 0xbb), rgb(0x8a, 0xbe, 0xb7), rgb(0xc5, 0xc8, 0xc6),
    rgb(0x66, 0x66, 0x66), rgb(0xd5, 0x4e, 0x53), rgb(0xb9, 0xca, 0x4a), rgb(0xe7, 0xc5, 0x47),
    rgb(0x7a, 0xa6, 0xda), rgb(0xc3, 0x97, 0xd8), rgb(0x70, 0xc0, 0xb1), rgb(0xea, 0xea, 0xea),
];

pub const FOREGROUND: Rgb = rgb(0xd8, 0xd8, 0xd8);
pub const BACKGROUND: Rgb = rgb(0x12, 0x12, 0x14);

/// xterm 256-color table entry.
fn indexed(i: u8) -> Rgb {
    match i {
        0..=15 => ANSI[i as usize],
        16..=231 => {
            let i = i - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            rgb(step(i / 36), step((i / 6) % 6), step(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            rgb(v, v, v)
        }
    }
}

fn named(n: NamedColor) -> Rgb {
    use NamedColor::*;
    match n {
        Foreground | BrightForeground => FOREGROUND,
        Background => BACKGROUND,
        Cursor => FOREGROUND,
        DimForeground => rgb(0x9a, 0x9a, 0x9a),
        DimBlack | DimRed | DimGreen | DimYellow | DimBlue | DimMagenta | DimCyan | DimWhite => {
            let base = ANSI[(n as usize) - (DimBlack as usize)];
            rgb(base.r * 2 / 3, base.g * 2 / 3, base.b * 2 / 3)
        }
        other => ANSI.get(other as usize).copied().unwrap_or(FOREGROUND),
    }
}

/// Resolve a cell color, honouring OSC 4/10/11 overrides the remote set.
pub fn resolve(color: Color, overrides: &Colors, _is_fg: bool) -> Rgb {
    let idx = match color {
        Color::Spec(c) => return rgb(c.r, c.g, c.b),
        Color::Indexed(i) => i as usize,
        Color::Named(n) => n as usize,
    };
    if let Some(c) = overrides[idx] {
        return rgb(c.r, c.g, c.b);
    }
    match color {
        Color::Indexed(i) => indexed(i),
        Color::Named(n) => named(n),
        Color::Spec(_) => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube_and_gray() {
        assert_eq!(indexed(16), rgb(0, 0, 0));
        assert_eq!(indexed(231), rgb(255, 255, 255));
        assert_eq!(indexed(232), rgb(8, 8, 8));
        assert_eq!(indexed(255), rgb(238, 238, 238));
    }
}

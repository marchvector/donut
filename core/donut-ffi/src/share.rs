//! The Android share target (#36): names for images another app shares, uploaded over SFTP into
//! a temp folder on the host and referenced by path in the message to the agent. The name comes
//! from the sharing app (a content provider's display name), so it is untrusted: it becomes one
//! plain path component that can't climb out of the folder, hide as a dotfile, carry controls or
//! bidi overrides into the agent's prompt, or grow without bound.

/// Characters kept of a shared file's name (index and extension included).
pub const SHARE_NAME_MAX: usize = 64;
/// Characters kept of an extension.
const EXT_MAX: usize = 8;

/// The extension an image MIME type implies, when the name has none.
fn ext_for(mime: Option<&str>) -> &'static str {
    match mime.map(|m| m.trim().to_ascii_lowercase()).as_deref() {
        Some("image/png") => "png",
        Some("image/jpeg") | Some("image/jpg") => "jpg",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        Some("image/heic") => "heic",
        Some("image/heif") => "heif",
        Some("image/bmp") => "bmp",
        _ => "bin",
    }
}

/// Only ASCII letters, digits, `.`, `-` and `_` survive; anything else becomes `_`, runs of `_`
/// collapse, and dots and underscores at either end go (no dotfiles, no `..`).
fn plain(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let k = if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' };
        if k == '_' && out.ends_with('_') {
            continue;
        }
        out.push(k);
    }
    out.trim_matches(['.', '_']).to_owned()
}

/// A safe file name for the `index`th (1-based) shared image: `<index>-<name>.<ext>`. The index
/// keeps two images that share a name (every camera's `IMG_0001.jpg`) apart in one folder.
#[uniffi::export]
pub fn share_file_name(name: Option<String>, mime: Option<String>, index: u32) -> String {
    // The last path component only: a provider may hand over "../../.ssh/authorized_keys".
    let raw = name.as_deref().unwrap_or("");
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    // Split before cleaning, so a stem that cleans away ("名前.png") keeps its extension; a
    // leading dot (".bashrc") is a name, not an extension.
    let (stem, ext) = match last.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !plain(e).is_empty() => (plain(s), plain(e)),
        _ => (plain(last), String::new()),
    };
    let ext: String = if ext.is_empty() {
        ext_for(mime.as_deref()).to_owned()
    } else {
        ext.to_ascii_lowercase().chars().take(EXT_MAX).collect()
    };
    let prefix = format!("{index}-");
    let room = SHARE_NAME_MAX.saturating_sub(prefix.len() + 1 + ext.len());
    let stem: String = stem.chars().take(room).collect();
    let stem = stem.trim_end_matches(['.', '_', '-']);
    let stem = if stem.is_empty() { "image" } else { stem };
    format!("{prefix}{stem}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(name: &str, mime: &str, i: u32) -> String {
        share_file_name(Some(name.into()), Some(mime.into()), i)
    }

    #[test]
    fn plain_names_keep_their_name_behind_an_index() {
        assert_eq!(n("IMG_0001.JPG", "image/jpeg", 1), "1-IMG_0001.jpg");
        assert_eq!(n("IMG_0001.JPG", "image/jpeg", 2), "2-IMG_0001.jpg");
        assert_eq!(n("screen shot (2).png", "image/png", 3), "3-screen_shot_2.png");
    }

    #[test]
    fn no_name_or_no_extension_takes_the_mime_type() {
        assert_eq!(share_file_name(None, Some("image/png".into()), 1), "1-image.png");
        assert_eq!(share_file_name(None, None, 4), "4-image.bin");
        assert_eq!(n("photo", "image/webp", 1), "1-photo.webp");
        assert_eq!(n("", "IMAGE/JPEG", 2), "2-image.jpg");
    }

    #[test]
    fn hostile_names_stay_one_plain_component() {
        for (name, want) in [
            ("../../.ssh/authorized_keys", "1-authorized_keys.png"),
            ("..\\..\\evil.png", "1-evil.png"),
            ("..", "1-image.png"),
            (".bashrc", "1-bashrc.png"),
            ("/etc/passwd", "1-passwd.png"),
            ("a\u{202e}gnp.exe", "1-a_gnp.exe"),
            ("x\u{1b}[31mred\n.png", "1-x_31mred.png"),
            ("$(rm -rf ~).png", "1-rm_-rf.png"),
            ("名前.png", "1-image.png"),
            ("photo.\u{0}", "1-photo.png"),
        ] {
            let got = n(name, "image/png", 1);
            assert_eq!(got, want, "{name:?}");
            assert!(!got.contains('/') && !got.contains('\\') && !got.starts_with('.'), "{got}");
            assert!(got.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)), "{got}");
        }
    }

    #[test]
    fn long_names_and_extensions_are_capped() {
        let got = n(&format!("{}.png", "a".repeat(10_000)), "image/png", 12);
        assert_eq!(got.len(), SHARE_NAME_MAX);
        assert!(got.starts_with("12-a") && got.ends_with(".png"), "{got}");
        assert_eq!(n(&format!("x.{}", "p".repeat(500)), "image/png", 1), "1-x.pppppppp");
        let got = n(&"\u{200b}".repeat(100_000), "image/gif", u32::MAX);
        assert_eq!(got, format!("{}-image.gif", u32::MAX));
        assert!(got.len() <= SHARE_NAME_MAX);
    }
}

//! A small, line-at-a-time lexer for colouring diff lines: comments, strings, numbers and
//! keywords for the languages agents usually touch. It never fails and never looks across lines
//! (a diff shows fragments), so a block comment opened on an earlier line is not known.

/// Characters of one line that are lexed; the rest is plain text.
const MAX_LEX: usize = 1000;

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxKind {
    Plain,
    Keyword,
    Str,
    Comment,
    Number,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SyntaxSpan {
    pub text: String,
    pub kind: SyntaxKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lang {
    line_comment: &'static [&'static str],
    block_comment: bool,
    backtick: bool,
    /// `'` starts a char literal / lifetime, not a string (Rust).
    single_quote_string: bool,
    keywords: &'static [&'static str],
}

const RUST: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "false", "fn", "for", "if",
    "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static",
    "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
];
const SWIFT: &[&str] = &[
    "actor", "as", "async", "await", "break", "case", "catch", "class", "continue", "default", "defer", "do", "else",
    "enum", "extension", "false", "for", "func", "guard", "if", "import", "in", "init", "is", "let", "nil", "private",
    "protocol", "public", "return", "self", "static", "struct", "switch", "throw", "throws", "true", "try", "var",
    "where", "while",
];
const KOTLIN: &[&str] = &[
    "as", "break", "class", "companion", "continue", "data", "do", "else", "enum", "false", "for", "fun", "if",
    "import", "in", "interface", "is", "null", "object", "override", "package", "private", "return", "sealed",
    "suspend", "this", "throw", "true", "try", "val", "var", "when", "while",
];
const JS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "delete", "else", "export",
    "extends", "false", "for", "from", "function", "if", "import", "in", "instanceof", "interface", "let", "new",
    "null", "return", "switch", "this", "throw", "true", "try", "type", "typeof", "undefined", "var", "while",
];
const GO: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "false", "for", "func", "go", "if",
    "import", "interface", "map", "nil", "package", "range", "return", "select", "struct", "switch", "true", "type",
    "var",
];
const C: &[&str] = &[
    "auto", "bool", "break", "case", "char", "class", "const", "continue", "default", "do", "double", "else", "enum",
    "extern", "false", "float", "for", "if", "include", "int", "long", "namespace", "new", "nullptr", "private",
    "public", "return", "short", "signed", "sizeof", "static", "struct", "switch", "template", "true", "typedef",
    "union", "unsigned", "void", "while", "abstract", "extends", "final", "implements", "import", "package", "this",
    "throw", "throws", "try", "catch", "null",
];
const PYTHON: &[&str] = &[
    "and", "as", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "False",
    "finally", "for", "from", "if", "import", "in", "is", "lambda", "None", "not", "or", "pass", "raise", "return",
    "True", "try", "while", "with", "yield", "self",
];
const SHELL: &[&str] = &[
    "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if", "in", "local", "return",
    "then", "until", "while",
];
const RUBY: &[&str] = &[
    "begin", "class", "def", "do", "else", "elsif", "end", "ensure", "false", "if", "module", "nil", "require",
    "rescue", "return", "self", "true", "unless", "until", "while", "yield",
];
const DATA: &[&str] = &["true", "false", "null", "yes", "no"];

const fn lang(line_comment: &'static [&'static str], block_comment: bool, backtick: bool, sq: bool, keywords: &'static [&'static str]) -> Lang {
    Lang { line_comment, block_comment, backtick, single_quote_string: sq, keywords }
}

/// The language of a file by its extension (or name), None for plain text.
pub fn lang_for(path: &str) -> Option<Lang> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    Some(match (name, ext.as_str()) {
        (_, "rs") => lang(&["//"], true, false, false, RUST),
        (_, "swift") => lang(&["//"], true, false, true, SWIFT),
        (_, "kt" | "kts" | "gradle") => lang(&["//"], true, false, true, KOTLIN),
        (_, "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs") => lang(&["//"], true, true, true, JS),
        (_, "go") => lang(&["//"], true, true, true, GO),
        (_, "c" | "h" | "cc" | "cpp" | "hpp" | "m" | "mm" | "java" | "cs") => lang(&["//"], true, false, true, C),
        (_, "py") => lang(&["#"], false, false, true, PYTHON),
        (_, "sh" | "bash" | "zsh") | ("Makefile" | "Dockerfile", _) => lang(&["#"], false, true, true, SHELL),
        (_, "rb") => lang(&["#"], false, true, true, RUBY),
        (_, "toml" | "yaml" | "yml") => lang(&["#"], false, false, true, DATA),
        (_, "json") => lang(&[], false, false, false, DATA),
        (_, "sql") => lang(&["--"], true, false, true, &[]),
        _ => return None,
    })
}

fn push(out: &mut Vec<SyntaxSpan>, text: &str, kind: SyntaxKind) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.kind == kind => last.text.push_str(text),
        _ => out.push(SyntaxSpan { text: text.to_owned(), kind }),
    }
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Spans covering `line` exactly (concatenated they give it back).
pub fn highlight(line: &str, lang: Option<Lang>) -> Vec<SyntaxSpan> {
    let mut out = Vec::new();
    let Some(lang) = lang else {
        push(&mut out, line, SyntaxKind::Plain);
        return out;
    };
    let cut = line.char_indices().nth(MAX_LEX).map_or(line.len(), |(i, _)| i);
    let (s, rest) = line.split_at(cut);
    let mut i = 0;
    while i < s.len() {
        let tail = &s[i..];
        let c = tail.chars().next().unwrap();
        if lang.line_comment.iter().any(|m| tail.starts_with(m)) {
            push(&mut out, tail, SyntaxKind::Comment);
            break;
        }
        if lang.block_comment && tail.starts_with("/*") {
            let end = tail[2..].find("*/").map_or(tail.len(), |e| e + 4);
            push(&mut out, &tail[..end], SyntaxKind::Comment);
            i += end;
            continue;
        }
        let quote = c == '"' || (c == '\'' && lang.single_quote_string) || (c == '`' && lang.backtick);
        if quote {
            let mut end = tail.len();
            let mut esc = false;
            for (j, d) in tail.char_indices().skip(1) {
                if esc {
                    esc = false;
                } else if d == '\\' {
                    esc = true;
                } else if d == c {
                    end = j + d.len_utf8();
                    break;
                }
            }
            push(&mut out, &tail[..end], SyntaxKind::Str);
            i += end;
            continue;
        }
        if is_ident(c) {
            let end = tail.find(|d: char| !is_ident(d)).unwrap_or(tail.len());
            let word = &tail[..end];
            let kind = if c.is_ascii_digit() {
                SyntaxKind::Number
            } else if lang.keywords.contains(&word) {
                SyntaxKind::Keyword
            } else {
                SyntaxKind::Plain
            };
            push(&mut out, word, kind);
            i += end;
            continue;
        }
        push(&mut out, &tail[..c.len_utf8()], SyntaxKind::Plain);
        i += c.len_utf8();
    }
    push(&mut out, rest, SyntaxKind::Plain);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use SyntaxKind::*;

    fn kinds(line: &str, path: &str) -> Vec<(String, SyntaxKind)> {
        highlight(line, lang_for(path)).into_iter().map(|s| (s.text, s.kind)).collect()
    }

    #[test]
    fn rust_line() {
        let got = kinds("let x = \"a\\\"b\" + 42; // done", "src/main.rs");
        assert_eq!(got, vec![
            ("let".into(), Keyword),
            (" x = ".into(), Plain),
            ("\"a\\\"b\"".into(), Str),
            (" + ".into(), Plain),
            ("42".into(), Number),
            ("; ".into(), Plain),
            ("// done".into(), Comment),
        ]);
        // A lifetime is not a string in Rust.
        assert!(kinds("fn f<'a>(x: &'a str)", "a.rs").iter().all(|(_, k)| *k != Str));
    }

    #[test]
    fn hash_comments_and_unknown_files() {
        assert_eq!(kinds("x = 1 # note", "a.py").last().unwrap(), &("# note".into(), Comment));
        assert_eq!(kinds("if x { } # y", "notes.txt"), vec![("if x { } # y".into(), Plain)]);
        assert_eq!(kinds("a /* b */ c", "x.kt")[1], ("/* b */".into(), Comment));
        assert_eq!(kinds("\"unterminated", "x.json"), vec![("\"unterminated".into(), Str)]);
    }

    #[test]
    fn spans_cover_the_line() {
        for line in ["", "naïve 'ü' // é", "`tpl ${x}` /* open", &"x".repeat(5000)] {
            for p in ["a.ts", "a.rs", "a.sh", "a"] {
                let joined: String = highlight(line, lang_for(p)).into_iter().map(|s| s.text).collect();
                assert_eq!(joined, line);
            }
        }
    }
}

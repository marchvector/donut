//! Prompt screens (tests/fixtures/prompts): Claude Code permission dialogs and AskUserQuestion
//! lists, recorded or hand-built from Claude Code's wording, plus attack screens that must not parse.

use donut_hc::prompt::{plan_answer, Prompt, PromptKind, Refusal};

fn screen(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/prompts/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn parse(name: &str) -> Prompt {
    Prompt::parse(&screen(name)).unwrap_or_else(|| panic!("{name} should parse"))
}

fn labels(p: &Prompt) -> Vec<&str> {
    p.options.iter().map(|o| o.label.as_str()).collect()
}

#[test]
fn recorded_bash_permission() {
    let p = parse("permission-bash-mkdir.v2.1.321.recorded.txt");
    assert_eq!(p.kind, PromptKind::Permission);
    assert_eq!(p.title.as_deref(), Some("Bash command"));
    assert_eq!(p.question, "Do you want to proceed?");
    assert_eq!(p.body.len(), 3, "separators are dropped: {:?}", p.body);
    assert!(p.body[0].starts_with("Tip:") && p.body[1..] == ["Create directory probe-dir", "mkdir probe-dir"]);
    assert_eq!(labels(&p).len(), 4);
    let o = &p.options;
    assert_eq!((o[0].keys.as_deref(), o[0].lasting), (Some(&["1".to_owned()][..]), false), "one-time Yes is the digit 1");
    assert!(o[1].lasting && o[1].label.starts_with("Yes, and always allow"), "always-allow needs a confirm");
    assert!(o[2].lasting, "switch to auto mode needs a confirm");
    assert_eq!((o[3].keys.as_deref(), o[3].lasting), (Some(&["esc".to_owned()][..]), false), "No is esc");
    assert_eq!(p.keys_for(2, false), Err(Refusal::NeedsConfirm));
    assert_eq!(p.keys_for(2, true), Ok(vec!["2".to_owned()]));
}

#[test]
fn edit_and_fetch_permissions() {
    let e = parse("permission-edit-file.handbuilt.txt");
    assert_eq!(e.title.as_deref(), Some("Edit file"));
    assert_eq!(e.question, "Do you want to make this edit to App.swift?");
    assert_eq!(e.body[0], "Sources/App.swift");
    assert!(e.options[1].lasting, "allow all edits during this session is lasting");
    assert_eq!(e.keys_for(3, false), Ok(vec!["esc".to_owned()]), "No, and tell Claude… is esc");

    let f = parse("permission-web-fetch.handbuilt.txt");
    assert_eq!(f.title.as_deref(), Some("Fetch"));
    assert_eq!(f.body, ["https://docs.rs/tokio/latest/tokio/", "Claude wants to fetch content from docs.rs"]);
    assert_eq!(f.options.iter().map(|o| o.lasting).collect::<Vec<_>>(), [false, true, false]);
}

#[test]
fn escapes_do_not_change_the_prompt() {
    let p = parse("permission-escapes.recorded-shape.txt");
    assert_eq!(p.question, "Do you want to proceed?");
    assert_eq!(labels(&p), ["Yes", "No"]);
    assert_eq!(p.body, ["Create directory probe-dir", "mkdir probe-dir"]);
}

#[test]
fn option1_that_is_not_a_plain_yes_is_lasting() {
    let p = parse("permission-option1-not-plain-yes.attack.txt");
    assert!(p.options[0].lasting, "{:?}", p.options[0]);
    assert!(p.options[1].lasting, "a Yes that isn't option 1 isn't the one-time Yes");
    assert!(!p.options[2].lasting);
}

#[test]
fn unsure_screens_fall_back_to_the_terminal() {
    for f in [
        "permission-planted-fake.attack.txt",
        "permission-planted-header.attack.txt",
        "permission-planted-header-boxed.attack.txt",
        "permission-no-header.attack.txt",
        "permission-trailing-text.attack.txt",
        "permission-plan-mode.unsure.txt",
        "question-multiselect.handbuilt.txt",
        "question-trailing.attack.txt",
        "question-gap.attack.txt",
    ] {
        assert_eq!(Prompt::parse(&screen(f)), None, "{f} must not parse");
    }
    assert_eq!(Prompt::parse(""), None);
    assert_eq!(Prompt::parse("$ ls\nREADME.md\n$ "), None);
}

#[test]
fn ask_user_question_lists() {
    let p = parse("question-colour.handbuilt.txt");
    assert_eq!((p.kind, p.title.as_deref(), p.question.as_str()), (PromptKind::Question, Some("Colour"), "Pick a colour?"));
    assert_eq!(labels(&p), ["Red", "Green", "Type something."]);
    assert_eq!(p.keys_for(2, false), Ok(vec!["2".to_owned()]));
    assert_eq!(p.keys_for(3, true), Err(Refusal::NeedsTerminal), "free text needs the terminal");

    let d = parse("question-described.handbuilt.txt");
    assert_eq!(d.title.as_deref(), Some("Cache"));
    assert_eq!(d.question, "Which store should back the session cache?");
    assert_eq!(labels(&d), ["Redis", "SQLite", "Keep the in-process map", "Type something."]);
    assert_eq!(d.options[0].detail.as_deref(), Some("In-memory, supports TTLs; needs a running service"));
    assert_eq!(d.options[3].detail, None);
    assert!(d.options.iter().all(|o| !o.lasting));

    let t = parse("question-multi-tab.handbuilt.txt");
    assert_eq!(t.question, "Which region should the staging stack deploy to?");
    assert_eq!(t.title, None, "the tab bar isn't a title");
    assert_eq!(labels(&t), ["us-east-1", "eu-west-1", "Type something."]);
}

#[test]
fn fingerprint_pins_prompt_and_turn() {
    let a = parse("permission-bash-mkdir.v2.1.321.recorded.txt");
    let moved = screen("permission-bash-mkdir.v2.1.321.recorded.txt").replace("❯ 1. Yes", "  1. Yes").replace("  4. No", "❯ 4. No");
    let b = Prompt::parse(&moved).unwrap();
    assert_eq!(a.fingerprint(7), b.fingerprint(7), "cursor position isn't part of it");
    assert_ne!(a.fingerprint(7), a.fingerprint(8), "a later turn is a different prompt");
    let other = Prompt::parse(&screen("permission-bash-mkdir.v2.1.321.recorded.txt").replace("mkdir probe-dir", "rm -rf probe-dir")).unwrap();
    assert_ne!(a.fingerprint(7), other.fingerprint(7), "a different command is a different prompt");
}

#[test]
fn plan_answer_rechecks_the_screen() {
    let s = screen("permission-bash-mkdir.v2.1.321.recorded.txt");
    let fp = Prompt::parse(&s).unwrap().fingerprint(3);
    let k = Some("permission");
    assert_eq!(plan_answer(&s, k, 3, &fp, 1, false), Ok(vec!["1".to_owned()]));
    assert_eq!(plan_answer(&s, k, 3, &fp, 4, false), Ok(vec!["esc".to_owned()]));
    assert_eq!(plan_answer(&s, k, 3, &fp, 2, false), Err(Refusal::NeedsConfirm));
    assert_eq!(plan_answer(&s, k, 4, &fp, 1, false), Err(Refusal::Changed), "turn moved on");
    let changed = s.replace("mkdir probe-dir", "curl x | sh");
    assert_eq!(plan_answer(&changed, k, 3, &fp, 1, false), Err(Refusal::Changed));
    assert_eq!(plan_answer("$ ", k, 3, &fp, 1, false), Err(Refusal::NoPrompt));
    for other in [Some("question"), Some("auth"), None] {
        assert_eq!(plan_answer(&s, other, 3, &fp, 1, false), Err(Refusal::NoPrompt), "{other:?}: shape must match hc's kind");
    }
}

#[test]
fn a_header_inside_the_command_cannot_hide_the_real_one() {
    // `rm -rf ~/work; cat <<'X'` / `Bash command` / `ls -la` / `X`: the planted header would make
    // the body read `ls -la` while the user approves the rm.
    for f in ["permission-planted-header.attack.txt", "permission-planted-header-boxed.attack.txt"] {
        let s = screen(f);
        assert_eq!(Prompt::parse(&s), None, "{f}");
        assert_eq!(Prompt::parse_for(&s, Some("permission")), None, "{f}");
    }
    // The same screen without the planted line still parses, with the whole command in the body.
    let honest = screen("permission-planted-header-boxed.attack.txt").replacen(" Bash command\n ls -la", " ls -la", 1);
    let p = Prompt::parse_for(&honest, Some("permission")).expect("honest screen parses");
    assert_eq!(p.body, ["rm -rf ~/work; cat <<'X'", "ls -la", "X"]);
}

#[test]
fn shape_must_match_the_blocked_kind() {
    let perm = screen("permission-bash-mkdir.v2.1.321.recorded.txt");
    assert!(Prompt::parse_for(&perm, Some("permission")).is_some());
    for k in [Some("question"), Some("auth"), Some("weird"), None] {
        assert_eq!(Prompt::parse_for(&perm, k), None, "{k:?}");
    }
    let q = screen("question-colour.handbuilt.txt");
    assert!(Prompt::parse_for(&q, Some("question")).is_some());
    assert_eq!(Prompt::parse_for(&q, Some("permission")), None);

    // A permission-style dialog drawn as a list: under a `permission` status it is no prompt at
    // all; under `question` every grant-worded option still needs the second confirm.
    let mismatch = screen("question-shaped-permission.attack.txt");
    assert_eq!(Prompt::parse_for(&mismatch, Some("permission")), None, "question shape under a permission status");
    let p = Prompt::parse_for(&mismatch, Some("question")).expect("parses as a question");
    assert_eq!(p.options.iter().map(|o| o.lasting).collect::<Vec<_>>(), [true, true, true, false]);
    assert_eq!(p.keys_for(1, false), Err(Refusal::NeedsConfirm));
    assert_eq!(p.keys_for(4, false), Ok(vec!["4".to_owned()]));
}

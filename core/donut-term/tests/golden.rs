//! Golden replays (issue #21): real sessions recorded on a pty (tools/golden-record/record.py)
//! replayed into donut-term; the screen at every checkpoint (text + style runs + cursor, modes,
//! title, replies) must match the committed `tests/golden/<name>.golden`.
//!
//! A rendering change shows up as a diff here. If the change is intended, regenerate with
//! `scripts/golden-update.sh` and review the `.golden` diff like code.

mod common;

use common::{golden_dir, recordings, replay, Feed};

const MIN_SESSIONS: usize = 10;

fn update() -> bool {
    std::env::var_os("DONUT_GOLDEN_UPDATE").is_some_and(|v| v == "1")
}

#[test]
fn replays_match_goldens() {
    let recs = recordings();
    assert!(recs.len() >= MIN_SESSIONS, "only {} recordings in tests/golden", recs.len());
    let mut failures = Vec::new();
    for rec in &recs {
        let got = replay(rec, Feed::AsRecorded);
        let path = golden_dir().join(format!("{}.golden", rec.name));
        if update() {
            std::fs::write(&path, &got).unwrap();
            continue;
        }
        let want = std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!("{} has no golden; run scripts/golden-update.sh", rec.name)
        });
        if got != want {
            failures.push(first_difference(&rec.name, &want, &got));
        }
    }
    assert!(
        failures.is_empty(),
        "{} golden(s) differ (if intended: scripts/golden-update.sh, then review the diff)\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// The first differing line with a little context, enough to see what moved.
fn first_difference(name: &str, want: &str, got: &str) -> String {
    let (w, g): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    let i = (0..w.len().max(g.len())).find(|&i| w.get(i) != g.get(i)).unwrap_or(0);
    // The section header above the difference says which checkpoint broke.
    let section = w[..i.min(w.len())].iter().rev().find(|l| l.starts_with("## ")).copied().unwrap_or("");
    let ctx = |v: &[&str]| v[i.saturating_sub(2).min(v.len())..(i + 3).min(v.len())].join("\n    ");
    format!("{name}.golden line {} ({section}):\n  golden:\n    {}\n  replay:\n    {}", i + 1, ctx(&w), ctx(&g))
}

#[test]
fn every_golden_has_a_recording() {
    let recs: Vec<String> = recordings().into_iter().map(|r| r.name).collect();
    for e in std::fs::read_dir(golden_dir()).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "golden") {
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            assert!(recs.contains(&stem), "{stem}.golden has no {stem}.rec");
        }
    }
}

/// The parser keeps state across `feed` calls: how the bytes were split (TCP segments, mosh
/// frames, one byte at a time) must never change the screen.
#[test]
fn screen_does_not_depend_on_how_bytes_arrive() {
    for rec in recordings() {
        let whole = replay(&rec, Feed::AsRecorded);
        for n in [1, 3, 4093] {
            let got = replay(&rec, Feed::Chunks(n));
            assert!(got == whole, "feeding in {n}-byte chunks changes the screen: {}", first_difference(&rec.name, &whole, &got));
        }
    }
}

/// Recordings are sanitised at record time; check again so a hand-edited or re-recorded
/// file can't leak a home path into the repo.
#[test]
fn recordings_carry_no_personal_paths() {
    for rec in recordings() {
        let bytes: Vec<u8> = rec
            .events
            .iter()
            .flat_map(|e| if let common::Event::Output(b) = e { b.clone() } else { Vec::new() })
            .collect();
        for bad in ["/Users/", "/home/", "/var/folders/", "/private/var/"] {
            assert!(
                !bytes.windows(bad.len()).any(|w| w == bad.as_bytes()),
                "{}.rec mentions {bad}",
                rec.name
            );
        }
    }
}

/// End to end from bytes to one-tap answers: the screen donut-term rebuilds from a Claude Code-
/// style session must read back as the same prompt through donut-hc's parser (issue #8), and
/// stop reading as one once it is answered.
#[test]
fn replayed_prompts_parse_as_prompts() {
    use donut_hc::prompt::{Prompt, PromptKind};
    let text = |t: &donut_term::Terminal| t.text().join("\n");

    let rec = common::recording("claude-permission");
    for mark in ["permission", "option-2"] {
        let p = Prompt::parse(&text(&common::at_mark(&rec, mark))).unwrap_or_else(|| panic!("{mark}: no prompt"));
        assert_eq!(p.kind, PromptKind::Permission);
        assert_eq!(p.title.as_deref(), Some("Bash command"));
        assert_eq!(p.question, "Do you want to proceed?");
        assert_eq!(p.body, ["rm -rf build && cargo build", "Remove the build directory and rebuild"]);
        let labels: Vec<&str> = p.options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels[0], "Yes", "{mark}");
        assert_eq!(labels.len(), 3, "{mark}: {labels:?}");
        assert!(p.options[1].lasting && !p.options[0].lasting);
    }
    assert_eq!(Prompt::parse(&text(&common::at_mark(&rec, "answered"))), None);

    let rec = common::recording("claude-question");
    for mark in ["question", "resized"] {
        let p = Prompt::parse(&text(&common::at_mark(&rec, mark))).unwrap_or_else(|| panic!("{mark}: no question"));
        assert_eq!(p.kind, PromptKind::Question);
        assert_eq!(p.question, "Which transport should the session use?");
        let labels: Vec<&str> = p.options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels, ["mosh", "ssh", "Type something."], "{mark}");
        assert_eq!(p.options[0].detail.as_deref(), Some("Survives roaming and sleep"));
    }
    assert_eq!(Prompt::parse(&text(&common::at_mark(&rec, "answered"))), None);
}

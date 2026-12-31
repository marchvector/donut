# Testing

donut's end-to-end tests run the real app, or the real Rust core, against simulated hosts. One
dev server, `tools/testsshd`, plays a host. A **scenario** says what that host holds, **flags**
make it misbehave, `fleet.sh` runs several hosts at once, and `tools/udp-chaos` sits in mosh's UDP
path. Everything binds to loopback only. None of it is shipped.

| Piece | What it is | Issue |
|---|---|---|
| `tools/testsshd` | SSH server: fake `hc`, an SFTP sandbox (`/usr/libexec/sftp-server`), a real `mosh-server`, loopback `direct-tcpip` | – |
| `tools/testsshd/scenarios/*.json` | what a host holds: terminals, a timeline, docs, files, git repos; hc version skew, restarts and scale | #17 #22 |
| testsshd flags + `tools/testsshd/fleet.sh` | many hosts, each with one fault | #18 |
| network flags + `NetworkUITests` | IPv6-only, captive portal, slow handshake; DNS failure and an unreachable address need no server | #24 |
| `tools/udp-chaos` | UDP relay that loses, reorders, delays, blacks out, replays, corrupts and rebinds | #19 |
| `scripts/ios-ui-tests.sh` | XCUITests (`ios/DonutUITests`) per scenario, optionally with a fleet | #17 #18 |
| `scripts/android-ui-tests.sh` | the same flows on an Android emulator (`android/app/src/androidTest`, Compose UI testing), per scenario, optionally with a fleet. See [Android UI tests](#android-ui-tests) | #29 |
| `notifier/tests/dry_run.rs` | `donut-notifier --dry-run` against a scenario timeline: the exact pushes | #26 |
| `notifier/tests/fcm.rs` | the FCM HTTP v1 sender against a fake Google (OAuth token endpoint + FCM): the service-account JWT, token cache and refresh, per-env projects, only UNREGISTERED prunes | #31 |
| `scripts/swift-state-tests.sh` | the app's stored state on macOS: hosts saved by every earlier version (`ios/StateTests/fixtures`), push taps for deleted hosts, a missing or corrupted Keychain key | #26 |
| lifecycle + accessibility UI tests | background → resume, kill → relaunch, memory warning, rotation, iPhone SE / iPad, accessibility audit, VoiceOver, largest text, right to left | #23 |
| screenshot goldens | every screen × scenario × light/dark × small/large text, diffed with a tolerance | #27 |
| `scripts/soak.sh`, `scripts/ios-monkey.sh`, `scripts/fuzz.sh` | nightly: overnight soak, UI monkey, fuzzing. See [Nightly](#nightly) | #28 |

```sh
cargo test --workspace                       # includes the scenario, server-flag, hub (#22), chaos and notifier timeline tests
scripts/swift-state-tests.sh                 # host-store migration, push routing, Keychain recovery (real Keychain, scratch item)
scripts/ios-ui-tests.sh                      # UI tests on the default scenario
DONUT_SCENARIOS="default empty needs-you big-org" scripts/ios-ui-tests.sh   # a matrix
scripts/ios-ui-tests.sh --scenario live --fleet --only testSomething
scripts/ios-ui-tests.sh --sizes                                         # also on an iPhone SE and an iPad
scripts/ios-ui-tests.sh --snapshots                                     # screenshots vs goldens
scripts/update-goldens.sh                                               # re-record the goldens
cargo run -p donut-testsshd -- --scenario big-org --port 2222             # by hand
```

## Run everything

Every suite, from fast to slow. Each line exits non-zero on a failure. Rust lines need
`export PATH="$(brew --prefix rustup)/bin:$HOME/.cargo/bin:$PATH"`; the UI lines need a booted
iPhone simulator, `mosh-server` and `xcodegen`.

| Suite | Command | Time |
|---|---|---|
| Rust: core, testsshd scenarios and flags, udp-chaos against real mosh-server, golden replays, notifier dry-run, fuzz corpus replay + proptest | `cargo test --workspace` | ~3 min |
| Lints (must be 0 warnings) | `cargo clippy --workspace --tests` | ~1 min |
| The core through Swift on the Mac (FFI, mosh, hub, drop recovery, snapshot diff) | `scripts/swift-smoke.sh` | ~1 min |
| Stored state on the Mac (#26) | `scripts/swift-state-tests.sh` | <1 min |
| App and UI tests type-check | `scripts/ios-typecheck.sh` | ~1 min |
| UI, `default` scenario with the standard fleet (lifecycle, accessibility, network, push, features) | `scripts/ios-ui-tests.sh UDID --fleet` | ~25 min |
| UI, every other scenario (each runs only its `testIn<Scenario>…` tests and screenshots) | `DONUT_SCENARIOS="empty big-org needs-you live multi-host#alpha multi-host#beta multi-host#gamma hostile repos older-hc newer-hc future-hc restart removed scale soak chaos-lossy chaos-blackout modules#full modules#bare modules#locked modules#hostile modules#partial herdr-plus account#ready account#none account#hostile account#switch-fails account#broken changes work#ready work#relocked work#hostile setup#linux setup#mac setup#fail" scripts/ios-ui-tests.sh UDID` | ~25 min |
| UI on the small and large ends (iPhone SE, iPad; the script creates them when missing and shuts down only what it booted) | `scripts/ios-ui-tests.sh UDID --sizes` | ~60 min |
| Screenshot goldens (6 scenarios × 8 screens × 4 variants) | `DONUT_SCENARIOS="default empty big-org needs-you hostile multi-host#gamma" scripts/ios-ui-tests.sh UDID --snapshots` (compare), `scripts/update-goldens.sh UDID` (record) | ~60 min |
| Android UI, every scenario with the fleet (needs a booted emulator; `ANDROID_NDK_HOME` for the core; `soak` runs its 60 s CI-short mode) | `DONUT_SCENARIOS="default empty needs-you big-org live multi-host#alpha multi-host#beta multi-host#gamma hostile repos older-hc newer-hc future-hc restart removed scale soak chaos-lossy chaos-blackout modules#full modules#bare modules#locked modules#hostile modules#partial herdr-plus account#ready account#none account#hostile account#switch-fails account#broken changes work#ready work#relocked work#hostile setup#linux setup#mac setup#fail" scripts/android-ui-tests.sh --serial emulator-5554 --fleet` | ~25 min |
| Android screenshot goldens (6 scenarios × 8 screens × 4 variants) | `scripts/android-ui-tests.sh --serial emulator-5554 --snapshots` (compare), `scripts/android-update-goldens.sh --serial emulator-5554` (record) | ~60 min |
| Android snapshot diff and other JVM unit tests (no device) | `(cd android && ./gradlew testDebugUnitTest)` | <1 min |
| Nightly, short mode | `scripts/soak.sh --core --smoke`, `scripts/ios-ui-tests.sh UDID --nightly --only testNightlyBackgroundTenMinutes` (`TEST_RUNNER_DONUT_NIGHTLY_BACKGROUND_SECONDS=60` shortens it), `scripts/ios-monkey.sh UDID --minutes 2`, `scripts/android-monkey.sh --minutes 2`, `scripts/fuzz.sh --seconds 30` | ~15 min |
| Nightly, full | `.github/workflows/nightly.yml`: 8 h soak (`scripts/soak.sh --ios --hours 8`), 10 min monkey, 10 min fuzz per target | hours |

`ci.yml` runs the Rust, Swift and type-check lines plus the 3-minute soak smoke on every push.
The UI lines run locally (one simulator at a time) and in `nightly.yml`.

What counts as a pass (2026-12-03):

- The mosh-backed Rust tests (udp-chaos `real_mosh.rs`, testsshd `server.rs` / `hub.rs`, donut-ffi
  `chaos_tests.rs`) **fail** when `mosh-server` is missing. `DONUT_ALLOW_NO_MOSH=1` skips them on a
  machine that can't install mosh. `ci.yml` installs mosh before `cargo test`.
- `ios-ui-tests.sh` fails a scenario where no test ran ("** TEST SUCCEEDED **" is also what an
  all-skipped run prints). It also fails one that skipped a test asked for by name (`--only`,
  `--snapshots`) or a `testNightly…` under `--nightly`. `android-ui-tests.sh` fails a scenario
  where no test ran, a skipped default-scenario test under `--fleet` (that is the skip
  `requireFleet` gives when the manifest lacks a server), and a skipped screenshot test under
  `--snapshots` / `--record-goldens` (a device with no goldens).
- Every scenario has a test of its own on iOS and on Android. `testIn<Scenario>` maps
  `multi-host#alpha` to `MultiHostAlpha`.
- Every `expect` key of a scenario is checked by `tests/scenarios.rs`; an unknown key fails.
  `tests/server.rs` also plays the shipped `live`, `restart`, `future-hc` and `default` timelines on the
  running testsshd and checks their `gaps_at_ms` / `blocked_at_ms` / `restart_at_ms`.
- Screenshot comparison fails when masks hide more than 25 % of the screen or everything. A screen
  that can't be reached and has no golden fails, unless it is in `snapshotExpectedAbsent` (gamma's
  Kanban and Wall).
- The terminal goldens (`core/donut-term/tests/golden`) are column-faithful. A gap or overlap
  between runs shows as `⟦gap N⟧` / `⟦overlap N⟧`. Each checkpoint also records the scrollback: its
  length, plus its oldest 3 and newest 8 lines.

Known gaps (2026-12-03, Xcode beta / iOS 27.0 simulators):

- No UI test closes an iPad window and then checks that its sessions, hub feeds and SFTP end
  (`SceneLifetime`). XCUITest has no way to close one scene of an app. The iPad tests cover ⌘T,
  ⌘W, ⌘1-9, the ⌘K palette and a second window with its own sessions and lock cover.
- The key bar (the keyboard's fixed-height input accessory) stops growing at the largest standard
  Dynamic Type size (xxxLarge) and shrinks a label that still doesn't fit; it scrolls sideways.
  Before 2026-12-05 its labels outgrew the keys at AX1-AX5 and overlapped. Android's key bar
  grows with the font scale (it isn't height-capped) and scrolls.

- The iPhone SE and the iPad Pro 13-inch pass the whole `default` suite with the fleet (the iPad
  runs it in its split view). `ios-ui-tests.sh` uninstalls any other build that claims `donut://`
  (a stale `dev.donut.app` used to take the deep-link tests' links) and keeps the software keyboard
  from minimising to its accessory bar.
- No goldens for the iPhone SE or iPad yet; the screenshot tests skip a device with no folder.

## testsshd

```
donut-testsshd [PORT] [--port N] [--scenario NAME|PATH[#host]] [--sandbox DIR]
               [--host-key PATH|generate] [--reject-keys] [--no-hc] [--no-mosh]
               [--drop-after SECONDS] [--mosh-chaos PROFILE[:k=v,...]] [--chaos-seed N]
               [--timeline-speed X]
               [--bind 127.0.0.1|::1] [--handshake-delay SECONDS] [--captive http|http-close|garbage]
```

On start it prints `scenario <name> sandbox <dir>`, then `flags …` if any are set, then
`listening 127.0.0.1:<port>` (`listening [::1]:<port>` with `--bind ::1`), then `pin SHA256:…`. The `pin` line comes last and means it is ready.
`--port 0` picks a free port. Every flag also works as `--flag=value`.

| Flag | Effect |
|---|---|
| `--scenario` | a built-in name (`tools/testsshd/scenarios/<name>.json`) or a path to a `.json` file. `name#host` picks one host of a multi-host scenario. The default is `default` |
| `--sandbox DIR` | the SFTP root. The default is `$TMPDIR/donut-testsshd-files` for `default` and `$TMPDIR/donut-testsshd-<scenario>` for the rest, so each scenario has its own |
| `--host-key generate` | a new ed25519 host key on every start, so a new fingerprint |
| `--host-key PATH` | the key kept at PATH. It is created on first use and has the same fingerprint on every later start |
| `--reject-keys` | every public key is refused (`AuthRejected`) |
| `--no-hc` | `hc connect` fails as a missing command does: `sh: hc: command not found` on stderr, exit 127 |
| `--no-mosh` | `mosh-server new` fails the same way, so the app falls back to SSH |
| `--drop-after S` | every TCP connection is cut S seconds after it was accepted, with no SSH goodbye. Mosh sessions keep running |
| `--mosh-chaos P` | the mosh bootstrap returns a udp-chaos relay's port instead of `mosh-server`'s. See [Chaos](#mosh-chaos-udp-chaos) |
| `--chaos-seed N` | the relay's seed (default 1) |
| `--timeline-speed X` | timelines run X times faster (`at_ms / X`). Rust tests use it to keep long UI-test timelines short |
| `--bind ::1` | listen on `::1` only, and start `mosh-server` there: an IPv6-only host. Only loopback addresses are accepted |
| `--handshake-delay S` | every connection waits S seconds before the server sends its SSH version line: a slow handshake |
| `--captive H` | no SSH at all: a captive portal. `http` answers a 302 to a sign-in page and keeps the connection open, `http-close` closes after it, `garbage` sends binary bytes with no newline and keeps it open |
| `--demo` | not for tests: the locked-down App Review demo host (`tools/testsshd/DEMO.md`). One user, only the app's own commands, SFTP confined to the sandbox, forwards only to `--demo-forward`, connection limits and timeouts (`--demo-limit`); the only mode that may `--bind` beyond loopback |

What it serves:

- **hc** (`hc connect`). It answers `hello` (by the scenario's `generations`) and
  `events.subscribe`. That returns a snapshot of the
  scenario table, then plays its timeline on this connection. It also answers `terminal.read` with
  the scenario screen behind a `fake screen of <address>` line (`not_found` for a terminal that
  isn't in the table, as hc does once it is removed), and `terminal.send` and
  `terminal.keys`, which are logged and never typed. A blocked terminal refuses an unforced
  `terminal.send`, as hc does. It answers `doc.get`, `templates.list` and `terminal.run`, which
  starts nothing and announces a `created` event. Any other method is refused.
- **git lookups** (`donut_layout::GIT_ROOTS_COMMAND`). Real `git` answers for dirs inside the
  sandbox. The scenario's `git` map answers for every other dir.
- **diffs**. The exact command `donut_ffi::diff_command` builds for a file of a scenario repo is
  run for real. Any other exec is echoed (`exec: …`) and never run.
- **mosh**. Real `mosh-server new -i 127.0.0.1` runs the scenario's shell in the sandbox. The
  client's requested command is ignored, except the app's own `hc attach <address>` (below).
  The servers have no idle timeout (mosh counts "idle" from the client's last typed state, so a
  tab nobody types into would die however well it heartbeats); testsshd stops the ones it
  started when it gets SIGTERM or Ctrl-C (`mosh-server pid N` lines in its log).
- **`hc attach <address>`**, exactly as `donut_hc::attach_command` builds it, over an SSH PTY or
  as the mosh command (#22). For a live terminal it attaches: the SSH one prints
  `[hc] attached to <address>` and echoes; under mosh the scenario's shell runs. When the timeline
  then removes or finishes the terminal, the attach prints `[hc] <address> was removed` (or
  `has finished`) and ends with exit status 1. A finished terminal gets
  `[hc] <address> has finished; nothing to attach`, a removed or unknown one
  `[hc] no terminal <address> (not_found)`. What is live is shared by every connection (the
  dashboard's connection plays the timeline; the terminal has its own) and reset whenever a
  connection subscribes.
- **the capability probe** (`donut_modules::PROBE_COMMAND`, #71): answered from the scenario's
  `capabilities` in the real script's line format (`tools/testsshd/src/fakes/probe.rs`), never run.
- **cswap** (the Account module's accounts script and `cswap switch <n>`, #74): answered from the
  scenario's `cswap` in the real script's `@@` sections, with a made-up process tree that puts each
  session's Claude under its hc terminal (`tools/testsshd/src/fakes/cswap.rs`), never run. A switch
  changes the default for the rest of the server's life. Without `cswap` the host has none (unless
  `capabilities.cswap`, which lists no accounts).
- **the worktree command** (`donut_ffi::worktree_command()`, #75: the Files and Changes modules'
  git status, diffs and commits): the real script under `/bin/sh` with the app's stdin, against
  the scenario's real repos (`tools/testsshd/src/fakes/worktree.rs`). Only folders inside the
  sandbox run (resolved, never in `.git`); others answer as gone. git reads no user or system
  config and commits as a fixed test identity.
- **gh** (`donut_modules::github::GH_COMMAND`, #76): the GitHub module's fixed command. testsshd
  reads its stdin (the GraphQL request) to the end and answers from the scenario's `work.github`
  fixtures in the real script's frame (`tools/testsshd/src/fakes/github.rs`): a search keeps the
  nodes of its kind that are open, involve you (`mine`) or sit in its `repo:` words, and hold its
  other words in their title; a PR query adds the node's `detail`. gh's state follows
  `capabilities.gh` (missing, signed out, a locked keychain), or `work.github.state` when gh should
  have changed since the probe.
- **twg** (`donut_modules::jira::TWG_COMMAND`, #77): the Jira module's fixed command. testsshd
  reads its stdin (twg's argv, a line each) and answers from `work.jira` in the real script's frame
  (`tools/testsshd/src/fakes/jira.rs`): a query keeps what its JQL's scope allows (`mine`,
  `sprint`, `project in (…)`, never a done one) and its `text ~ "…"`, a page at a time; `get`
  returns one issue. Anything that isn't one of the app's reads is refused. twg's state follows
  `capabilities.twg`, or `work.jira.state`; `upgrade` reports a version below its minimum.
- **guided host setup** (#78): each step of the app's setup plans (`donut_modules::setup::plan`,
  rebuilt from what the fake probe says) is answered by `tools/testsshd/src/fakes/setup.rs` as the
  scenario's `setup` asks, streaming a few lines the way apt, gh or launchd would (gh's device code
  inside bold escapes, a bidi override in an error). Nothing is run. A step with inputs waits for
  its stdin to end and fails like the real script when a line is missing; stdin is never echoed
  (an exec channel has no pty). A setup whose last step
  succeeds changes what later probes on that testsshd report (gh installed, then signed in; twg
  signed in; the notifier running), so the app's re-check sees it.
- **SFTP** of the sandbox, and `ssh -L` to `localhost` / `127.0.0.1` only.

Fakes of host programs live one file each in `tools/testsshd/src/fakes/` and are answered with
one line in `main.rs`'s `exec_request`, so slices adding a fake don't collide. A fake for a command
that reads stdin first (the Work CLIs) is one line in `fakes/mod.rs`'s `stdin_fake` instead: it
gets the scenario and the stdin (capped at 1 MiB) once the app sends EOF.

## Scenarios

A scenario is one JSON object. Loading is strict. Unknown keys are refused, and so are bad
addresses, events for terminals that don't exist yet, timeline steps out of order, paths that
escape the sandbox, unknown generators and over-cap sizes. The error names the JSON path
(`needs-you.hc.timeline[3].terminal: "t2" isn't a terminal of this scenario (yet)`).
`tools/testsshd/tests/scenarios.rs` loads every shipped scenario and runs the app's own parsers
and evaluators over it.

```jsonc
{
  "description": "what this host is for (required by the tests)",
  "fresh": true,                 // wipe the sandbox first (default true; only ever a dir testsshd made)
  "hc": {                        // absent or null: no hc on this host (like --no-hc)
    "seq": 100,                  // seq of the first snapshot
    "terminals": [ /* terminal */ ],
    "machines": null,            // passed through in the snapshot when set
    "timeline": [ /* step */ ],
    "docs": { "donut.layouts": { "version": 1, "layouts": [] }, "claude.sessions": "…" },
    "templates": { "templates": [ { "name": "fixer", "description": "", "command": "claude" } ] },
    "refuse_send_when_blocked": true,
    "screen_header": true,       // terminal.read starts with "fake screen of <address>" (false: the screen alone)
    "endless_line": { "after": "templates.list", "bytes": 268435456 },  // hostile: no newline, ever
    "generations": [1],          // what hello speaks; another is refused with unsupported_generation…
    "refuse_generation": true,   // …or, when false, answered with the newest one (an hc that predates the parameter)
    "hello": { "version": "0.3.0", "features": [] }   // extra hello result fields
  },
  "files": [                     // into the sandbox, relative paths only; exactly one of text/json/symlink
    { "path": "config/app.json", "json": { } },
    { "path": "notes.txt", "text": "hi\n", "keep": true },        // keep: don't overwrite an edited file
    { "path": ".claude/projects/-x/abc.jsonl", "symlink": "/dev/zero" },
    { "path": "bin/run.sh", "text": "#!/bin/sh\n", "mode": "0751" }  // mode: octal, set on every start
  ],
  "repos": [                     // real git repos, rebuilt on every start
    { "path": "repos/alpha", "branch": "main",
      "commits": [ { "message": "init", "files": { "a.txt": "1\n", "gone.txt": null } } ],
      "worktree": { "a.txt": "2\n", "new.txt": "untracked\n", "old.txt": null } }
  ],
  "git": { "/home/fake/acme": "main" },   // fake git roots outside the sandbox: dir prefix → branch
  "mosh": { "shell": "printf 'donut mosh ok\\n'; stty -echo; cat", "resize_flood": 4194304 },
  "capabilities": {              // the fake capability probe (#71); every key optional
    "os": "Darwin", "package_manager": "brew",
    "hc": true, "hc_version": "hc 0.1.23", "hc_methods": ["doc.get", "machine.exec"], "hc_events_docs": true,
    "herdr_app_doc": true,       // default: hc.docs has "herdr-app" (and hc_methods has doc.get)
    "git": true,                 // default true; hc defaults to the scenario having hc
    "gh": "ok",                  // ok | missing (default) | logged-out | locked (its keychain is locked)
    "twg": "logged-out",         // ok | missing (default) | logged-out
    "cswap": true, "claude": true, "notifier": "running",   // running | installed | missing (default)
    "cut_after": "git",          // stop after this key's line with no `end` (a probe that timed out)
    "raw": "${HEADER}\\nos=…"     // answer exactly this instead (hostile output; stands alone)
  },
  "cswap": {                     // the fake cswap for the Account module (#74, fakes/cswap.rs)
    "active": 2,                 // the default login
    "accounts": [{"number": 2, "alias": "main", "usage": {"fiveHour": {"pct": 78}}}],  // as `cswap list --json` prints them
    "sessions": [{"terminal": "t1", "name": "fix"}, {"terminal": "t2", "pinned": 1}],  // Claude in hc terminals; pinned = cswap run
    "switch_error": "…",         // `cswap switch` fails with this; else a switch sticks for the server's life
    "raw": "${HEADER}\\n@@LIST…"  // answer the accounts script with exactly this (stands alone)
  },
  "work": {                      // the fake Work CLIs' fixtures (#76, #77); fictional repos and projects only
    "github": {
      "prs": [ { "number": 12, "title": "…", "state": "OPEN", "repository": {"nameWithOwner": "acme-labs/rocket"},
                 "mine": true, "detail": { "body": "…", "latestReviews": {"nodes": []} } } ],  // GitHub's GraphQL shape
      "issues": [ ],
      "state": "locked",         // what gh does now, when it differs from capabilities.gh
      "raw": "not json"          // answer every request with this stdout
    },
    "jira": {
      "issues": [ { "key": "ROCK-12", "url": "https://acme.example.net/browse/ROCK-12", "mine": true, "sprint": true,
                    "fields": { "summary": "…", "status": { "name": "In Progress", "statusCategory": { "key": "indeterminate" } } } } ],
      "page_size": 2,            // at most this many a page (paging)
      "noise": "Last login: …",  // what a login shell prints before the JSON
      "state": "logged-out", "upgrade": true, "raw": "…"
    }
  },
  "setup": {                     // how the fake guided setup's steps end (#78); default ok for every action
    "install-gh": "sudo-password", // ok | fail (the last step fails) | sudo-password (sudo wants one; donut never sends it)
    "gh-login": "expired",         // …| expired (gh-login only: the code is shown, then expires)
                                   // …| hostile (escapes, bidi, look-alike codes, an evil URL, a flood past the cap)
    "twg-login": "fail", "start-notifier": "fail"   // also install-git, install-notifier
  },
  "expect": { },                 // facts the tests check, see below
  "hosts": { "alpha": { "hc": { } } }      // multi-host: each host's keys replace the top-level ones
}
```

**Terminals** are hc terminal objects. Anything hc sends passes through unchanged. testsshd fills
in what is missing (`state: live`, `labels: {}`, `cwd: /home/fake`, `cols`, `rows`, `turn`, …)
and adds three shorthands, which it strips before serving:

| Shorthand | Becomes |
|---|---|
| `"status": "working"` | `{"state": "working", "app": "claude"}` (an object passes through, e.g. with `kind`) |
| `"agent": true` | a `foreground` running `claude` |
| `"screen_text": "…"` | what `terminal.read` returns for it |

**Timeline steps** run `at_ms` after the connection's first `events.subscribe`. They are
per SSH connection, so a new connection starts the timeline again. A new `hc connect` on the
same connection (a re-subscribe after a gap) gets a snapshot of where the timeline has got to,
and the timeline keeps playing to it, as with a real hc.

| Step | Meaning |
|---|---|
| `{"at_ms": 2000, "terminal": "t1", "status": "blocked", "kind": "question", "msg": "Pick one"}` | a `status` event (shorthand) |
| `{"at_ms": 2000, "terminal": "t1", "type": "title", "data": {"title": "x"}}` | any hc event type: `status turn title labels finished lost restarted size keep removed doc` |
| `{"at_ms": 6000, "type": "created", "data": { /* terminal */ }}` | a new terminal; later steps may name it |
| `"screen_text": "…"` on any event | what `terminal.read` returns from then on |
| `"drop": true` on any event | **a missed-event gap**: the server applies the event and uses a seq for it, but never sends it. The client's next event shows a seq jump, so it must re-subscribe |
| `{"at_ms": 11000, "heartbeat": true}` | a heartbeat with the current seq. It reveals a gap left at the end |
| `"note": "…"` | a comment |
| `"future": true` on an event | allows a `type` today's hc doesn't have (a newer hc's event) |
| `{"at_ms": 600, "raw": {"jsonrpc": "2.0", "method": "omens", "params": {}}}` | a line sent exactly as given (no seq used) |
| `{"at_ms": 6100, "hc_restart": {"seq": 1, "renumber": {"t1": "t2", "t2": "t1"}}}` | hc restarts: every `hc connect` channel of the connection ends (exit 1), the new core numbers events from `seq`, and `renumber` moves terminals to new addresses (later steps use the new ones). The terminals keep running |

**Directives** can appear anywhere a value goes. They are expanded at load time:

| Directive | Value |
|---|---|
| `{"$file": "rel/path"}` | that file's text, relative to the scenario file (e.g. a prompt fixture) |
| `{"$json_file": "rel/path"}` | that file parsed as JSON |
| `{"$gen": "repeat", "text": "ab", "times": 1000}` | a long string (64 MiB cap) |
| `{"$gen": "now_ms", "offset_ms": -60000}` | epoch ms at load time |
| `{"$gen": "fleet", "terminals": 1000, "agents": 200, "blocked": 20}` | terminals `t1`… named `agent-0001`…: the first `agents` are Claude agents (the first `blocked` of them blocked on a question), the rest plain shells |
| `{"$gen": "churn", "agents": 200, "events": 600, "start_ms": 3000, "every_ms": 50}` | timeline steps: status events across `t1`…`t<agents>` (working, idle, blocked in turn) |
| `"${SANDBOX}"` in any string | the sandbox's absolute, canonical path (`/private/var/…` on macOS) |

**`expect`** is free-form. `tests/scenarios.rs` checks these keys when they are present:
`agents` (live agents), `blocked`, `hc` (bool), `one_tap` / `no_one_tap` (addresses whose screen
`Prompt::parse_for` must or must not answer), `lasting` (address → option that needs a second
confirm), `user_layouts` (a count, or `"refused"`), `repos` (path → branch, through the
real `GIT_ROOTS_COMMAND`), `dirty` (path → uncommitted files, each diffed with the app's own diff
command), `blocked_at_ms` (time → blocked addresses on the server) and `gaps_at_ms` (when a
client notices missed events) and `modules` (#71: `ready` / `unavailable` / `checking` module ids,
`setup` id → action and `os`, from the fake probe through `donut_modules` with default settings)
and `herdr` (#72: `spaces` names, `agents` and `need_you` counts and agent `groups` titles, built
by `donut_herdr` from the scenario's doc, terminals, git and nest file with default settings).
`accounts` (#74) is what the app's parser reads from the fake cswap: `{"cswap": false}`, or `active`,
`accounts` (numbers in order), `sessions` (terminal → account) and `pinned` (terminals).
`worktree` (#75: repo path → `branch`, `files` path → M/A/D/U, `added`, `removed`, through the
fake worktree command and the app's own parser).
UI tests may read the same facts.

**`herdr`** (#72 #73, `src/fakes/herdr.rs`) is the herdr-app side of the fake hc; the host's own
`herdr-app` doc stays in `hc.docs`. `machines` (name → that machine's `herdr-app` doc, listed by
`machine.list` and read with `doc.get {on}`), `git` (folder, or `machine:/folder`, →
`{repo, branch, ahead, behind}`, answered for the app's exact git command over SSH and
`machine.exec`), `nest` (`""` or a machine → `~/.herdr-nest.json`) and `adopt` (default true: a
`terminal.run` with `herdr.space` / `herdr.tab` labels is added to the doc as a new tab, with a
`doc` event to docs subscribers, as herdr-app does). `terminal.label` merges labels (an empty
value removes one) and sends a `labels` event. Nothing else runs on a fake machine.

### Shipped scenarios

| Name | What it holds |
|---|---|
| `default` | the historical fixture host: acme-eng-lead turns blocked on a question 300 ms after subscribe, rory (lab-box/t9) is blocked on a Bash permission, one transcript and editable files. `fresh: false`. The existing 15 UI tests use it |
| `empty` | hc with nothing running and an empty sandbox |
| `big-org` | a crowded host: 58 local agents labelled `team.member` / `team.company` plus 2 remote agents (60 agents, 7 blocked), 4 custom layouts (one groups by `label:team.company`). The name is historical: its herdr-teams org went with the company view (#70) |
| `needs-you` | every prompt kind: Bash, edit and fetch permissions, each with an "always allow" option. Also a described question, a multi-select, a multi-tab question, plan mode (unsure: no one-tap), auth (expired login), a blocked agent with no kind, and a remote permission |
| `live` | builder goes working → blocked → working → done. reviewer's blocked event is dropped (gap at 4 s). scout is created and removed. A final dropped event is revealed by a heartbeat |
| `multi-host` | `#alpha` (3 agents), `#beta` (2 agents, one blocked on a permission), `#gamma` (no hc) |
| `hostile` | a 1 MiB title, bidi and zero-width names, ANSI in names, 64 KiB labels (`claude.session` / `claude.cwd` on t3: no Chat or Changes offered, reads refused at once), a shell-injection cwd, OSC 52 in screen text and in the mosh banner, planted and mis-shaped prompts, a malformed `donut.layouts`, a transcript symlinked to `/dev/zero`, a newline in a filename, an endless hc line after `templates.list`, a resize hook that answers with an xterm resize request plus 4 MiB, a transcript whose reply carries fake Approve links (t9), a mosh title naming another machine, and `swap/link.txt` (a symlink the UI tests re-point mid-edit; `swap/repoint.txt`, a link to `secret.txt`, is what the Android test moves over it), and `swap/far/link.txt` with `swap/far/repoint.txt`, the same swap to a ~500-character target named with a right-to-left override and a zero-width space (the refusal must show that host path cleaned and bounded). `tests/hostile.rs` drives the app's core through it (#20); the `testInHostile…` UI tests check the same from the screen (#25) |
| `soak` | 7 live agents + Shell = 8 tabs; every mosh session streams `soak NNNNNN HH:MM:SS` every 100 ms and still echoes typing. For `scripts/soak.sh` |
| `repos` | real repos: alpha (main, edits, a deletion, an untracked file), beta (`feature/login`), gamma (clean), plus agents in them and one outside |
| `older-hc` | #22: hc speaks generation 0 and answers donut's hello with it. donut refuses it with a clear message |
| `newer-hc` | #22: hc speaks only generation 2 and refuses donut's hello with `unsupported_generation` |
| `future-hc` | #22: a newer hc that still speaks 1: unknown fields in hello, terminals, statuses and events, unknown status words, blocked kind and terminal state, a string `turn`, `future` event types and an unknown notification. Nothing may resubscribe (`gaps_at_ms: []`) |
| `restart` | #22: two gaps, then hc restarts at 6.1 s (seq back to 1, builder and reviewer swap addresses), a lost shell comes back with `restarted`, builder blocks at 6.7 s |
| `removed` | #22: doomed (t1) removed at 12 s, wrapped-up (t6) finished at 14 s, finished-job (t5) finished already; for fake `hc attach` and Peek of gone terminals |
| `scale` | #22: 1,000 terminals, 200 agents (20 blocked), and 600 status events at 20 a second from 3 s |
| `modules` | #71: hosts for the modules and the capability probe. `#full`: hc with a herdr-app layout, gh and twg signed in, cswap, claude, the notifier: every module ready. `#bare`: no hc, no git, nothing but SFTP. `#locked`: a Mac whose keychain is locked (gh can't read its login), twg logged out, no herdr-app layout yet. `#hostile`: the probe answers with escapes, bidi overrides, a NUL, junk values and a line after `end`. `#partial`: the probe times out after git. `tests/modules.rs` probes each through the app's core; `ModulesUITests` (both apps) check the Modules screen |
| `herdr-plus` | #72 #73: a herdr-app host laid out like main-plus: spaces api (a split server tab, a tests tab), web and docs (nested under web by the nest file), machine lab with a gpu space; helpers via hc's `parent`, an agent nested by `nest.parent`, a pinned agent, git on api. `tests/herdr.rs` drives the app's `HerdrFeed` (pins, a New tab adopted live); `HerdrPlus…UITests` (both apps) check Spaces, Agents, Tabs and Panes |
| `herdr-broken` | #72: everything the herdr feed reads is broken: a host doc with no spaces list, a machine doc that is a string, a hostile machine doc, a machine listed but unreachable (`herdr.away`), a nest file that isn't JSON. `tests/herdr.rs` checks the feed reports the problem, keeps the usable parts cleaned and the agents list working (Rust only, no UI tests) |
| `account` | #74: hosts for the Account module. `#ready`: cswap with three accounts (the default #2 near its limits, #1 with room, #3 needing a new sign-in, shown from its last good reading), a Claude session on the default in t1 and one pinned to #1 in t2. `#none`: hc but no cswap: the module is unavailable. `#hostile`: the accounts script answers with escapes, bidi overrides, forged sections and junk numbers. `#switch-fails`: as ready, but `cswap switch` fails. `tests/account.rs` reads and switches each through the app's core; `AccountUITests` (both apps) check the card, the accounts and Make default |
| `changes` | #75: the Files and Changes modules. A herdr-app layout: space `app` on a real repo `work/app` (main; an edited `src/app.py`, a deleted `old.txt`, an untracked `notes/new.md`) with the focused agent in `work/app/src`, space `fresh` on `work/fresh` (branch spike; an edit, an untracked file, and `long.txt` edited at lines 3 and 28 so its diff has two hunks), space `notes` on a plain folder. Commits really commit (the sandbox is fresh on every start). `tests/worktree.rs` runs `HostGit` and `working_folders` over SSH; `FilesChangesUITests` (both apps; `testInChangesDiffDrawsEveryHunk` needs both of long.txt's hunks to draw, and fails on iOS with the hunk-blind line ids) |
| `work` | #76, #77: hosts for the Work modules, with fictional repos (`acme-labs/rocket`, `acme-labs/fuel`) and Jira projects (ROCK, FUEL). `#ready`: gh signed in, PRs (approved with failing checks, a draft, changes requested) and issues; twg signed in, issues across statuses two to a page behind login-shell noise; two agents to send to. `#relocked`: the probe saw gh and twg signed in, but gh's keychain has locked and twg has signed out since, so each list says what to do. `#locked`: the probe saw the locked keychain, so GitHub is greyed with Unlock. `#hostile`: GitHub and Jira fixtures with escapes, bidi overrides, `javascript:` links, a bad repo, a bad key and huge text. `#empty`: gh signed in, nothing open, no hc. `tests/work.rs` drives the app's core through each; `WorkUITests` (both apps) check the screens |
| `store` | #55: store screenshots. Quillfern, a fictional notes app: 11 agents (6 working, 2 idle, 1 done, 3 blocked with one-tap answers: a Bash and an edit permission, each with a lasting option, and a date-format question), a plain shell, six chat transcripts, three custom layouts (`App board`, `Platform`, `Waiting on me`), fake git branches per project under `/home/dev`, notes in the sandbox and a real `quillfern-web` repo with an uncommitted edit and a new test file Also cswap (two accounts) and gh (two pull requests, an issue) fixtures, so Account and GitHub are ready; no herdr-app layout, which would turn Agents into herdr's list |

The mosh `resize_flood` hook is a `WINCH` trap. A shell only runs traps between commands, so a
scenario that uses it must keep `cat` in the background and `wait` on it, as `hostile` does.

## Many hosts: fleet.sh

```sh
tools/testsshd/fleet.sh [--manifest FILE] [NAME[:FLAG,FLAG,...] ...]
```

It starts one testsshd per spec, each on a free port with its own sandbox, and prints a JSON
manifest. It stays running until it is killed, then stops only the servers it started. Flags take
the `--flag=value` form. There are also two pseudo-flags: `closed` (no server, just a port that
nothing listens on) and `pin-of=OTHER` (the manifest's `pin` is OTHER's, while `presented` is the
key this server really shows). With no specs it starts the standard set from #18:

| Name | Spec | Covers |
|---|---|---|
| good | – | add, confirm the fingerprint, connect |
| second | `--host-key=generate` | several hosts, tabs across hosts, Fleet |
| keychanged | `--host-key=generate,pin-of=good` | a key mismatch blocks the connect |
| rejectkeys | `--reject-keys` | authorized_keys guidance |
| nohc | `--no-hc` | "No herdr" state; the shell still works |
| nomosh | `--no-mosh` | the SSH fallback notice |
| unreachable | `closed` | a clear error; the other hosts are unaffected |
| flaky | `--drop-after=20` | reconnect; mosh rides it out |
| ipv6 | `--bind=::1` | an IPv6-only host; mosh follows the address SSH reached |
| captive | `--captive=http` | "answered, but not with SSH … sign in" |
| slowssh | `--handshake-delay=30` | "SSH didn't finish within 20 s" (the default handshake budget) |

```json
[{"name": "good", "port": 61020, "pin": "SHA256:…", "presented": "SHA256:…", "flags": []},
 {"name": "keychanged", "port": 61022, "pin": "SHA256:<good's>", "presented": "SHA256:<new>", "flags": ["--host-key=generate", "pin-of=good"]},
 {"name": "unreachable", "port": 61026, "pin": null, "presented": null, "flags": ["closed"]}]
```

To give each host its own content, add `--scenario=multi-host#alpha` and so on.

## Network conditions (#24)

`donut_ssh::Session::connect` bounds every stage with `Timeouts` (defaults: DNS 10 s, TCP connect
10 s shared over all of a name's addresses, SSH handshake and login 20 s) and names what went
wrong. The message is the error's text, which the app shows as is. Nothing a server sends is put
in a message.

| Case | How it is tested | The user sees |
|---|---|---|
| IPv6-only host | `--bind ::1`, by `::1` and by `localhost` | it connects; mosh's UDP goes to the address SSH reached |
| DNS failure | `donut-test.invalid` | "can't find … the name doesn't resolve" |
| Tailscale down | `192.0.2.1` (TEST-NET-1, never routed) | "no answer from … after 10 s … (such as Tailscale)" or "can't reach … no route" |
| Captive portal | `--captive http`, `http-close`, `garbage` | "answered, but not with SSH: it looks like a web page …" |
| 30 s handshake | `--handshake-delay 30` (and `2`, which still connects) | "accepted the connection, but SSH didn't finish within 20 s" |

`core/donut-ssh/tests/network.rs` covers the cases with no server, and
`tools/testsshd/tests/network.rs` covers the rest against the real binary (it drives mosh through
`donut_ffi`, as the app does). `ios/DonutUITests/NetworkUITests.swift` checks the messages in the
app. Run it with `scripts/ios-ui-tests.sh --fleet`. Without a fleet, the tests that need a server
skip.

## Mosh chaos: udp-chaos

`tools/udp-chaos` is a library and a binary. Every decision comes from a seeded PRNG for each
direction, so the same seed and the same packets give the same result. `Engine` is the pure core,
with no sockets and no clock. `Relay` runs it on sockets.

```sh
udp-chaos --upstream 127.0.0.1:60001 [--listen 127.0.0.1:0] --profile lossy:rate=0.3 --seed 7
```

```rust
let relay = udp_chaos::Relay::start("127.0.0.1:0".parse()?, mosh_server_addr, Profile::parse("blackout:for=9000")?, 1).await?;
MoshClient::connect(relay.addr(), &key, 80, 24).await?;   // relay.stats(), relay.source_ports()
```

| Profile | Settings (defaults) | Does |
|---|---|---|
| `clean` | – | forwards everything |
| `lossy` | `rate` / `up` / `down` (0.3) | drops each packet with that probability |
| `reorder-dup` | `reorder` (0.3), `dup` (0.2), `hold` ms (50) | holds a packet until the next one has gone (swap), and sends some twice |
| `latency` | `min`, `max` ms (300, 800) | a uniform delay for each packet; packets may overtake each other |
| `blackout` | `after`, `for`, `every` ms (3000, 10000, 0 = once) | drops everything in the window |
| `replay` | blackout's settings plus `interval` ms (200) | a blackout that re-sends captured server→client packets to the client every interval (authentic but stale) |
| `corrupt` | `rate` / `up` / `down` (0.1), `bits` (3) | flips 1..=bits random bits in some packets |
| `nat-rebind` | `every` ms (5000) | client→server traffic moves to a new source port; replies to the old port are lost |

`tools/udp-chaos/tests/real_mosh.rs` runs donut-mosh against a real `mosh-server` through each
profile. The remote program echoes lines (and prints 200 rows for `burst`); each test keeps a
local model of what it wrote, and the screen mosh delivers must *converge* to it (text and cursor)
and stay there, which catches lost, repeated or garbled keystrokes and diffs applied to the wrong
state.

| Profile | Test asserts |
|---|---|
| clean | baseline: converges, nothing dropped |
| lossy (`up=0.5,down=0.2`) | one-key-per-state typing and a burst arrive; screen converges |
| reorder-dup (`0.5`, `0.5`) | duplicated and swapped packets both ways; no keystroke repeats |
| latency (300-800 ms) | the server's echo ack confirms typing (>= 600 ms later), never ahead of its echo; no false no-contact |
| blackout (10 s) | no contact raised ~6.5 s into the silence, cleared only after the window, then typing (also typed in the dark) arrives |
| replay | the same, while old authentic packets are replayed every 100 ms: no-contact is neither delayed nor cleared by them |
| corrupt (`rate=0.3`) | corrupted both ways; the session converges. `up=0,down=1`: every server packet rejected: blank screen, no echo ack, no contact |
| nat-rebind (1 s) | after each rebind, the echo comes back within 4 s (the server followed; the client's own 12 s auto-roam can't be it) |

`core/donut-ffi/src/chaos_tests.rs` drives the app's own mosh session (emulator, local echo
prediction, `on_connection`) the same way: under latency typed keys are drawn at once and then
confirmed by the server, and the no-contact callback survives replays and clears afterwards.

## UI tests

`scripts/ios-ui-tests.sh [udid] [--scenario NAME]... [--fleet [SPEC...]] [--only TEST]... [--device NAME]... [--sizes] [--nightly] [--snapshots] [--record-goldens]`
builds once (`build-for-testing`). Then, for each scenario, it starts its own testsshd and runs
`test-without-building` with these settings:

| Runner env (`TEST_RUNNER_` prefix stripped) | Value |
|---|---|
| `DONUT_SCENARIO` | the scenario's name |
| `DONUT_TEST_PORT`, `DONUT_TEST_PIN` | that scenario's testsshd |
| `DONUT_TEST_MANIFEST` | the fleet manifest JSON (empty without `--fleet`) |
| `DONUT_TEST_SANDBOX` | that testsshd's SFTP root on this Mac; a simulator test may change it directly (the symlink swap) |
| `DONUT_TEST_DROP_PORT`, `_PIN`, `_AFTER` | a `default` testsshd with `--drop-after DONUT_DROP_AFTER` (20 s), started on every run |
| `DONUT_NIGHTLY` | `1` with `--nightly` |
| `DONUT_SNAPSHOT_MODE`, `DONUT_GOLDENS_DIR`, `DONUT_SNAPSHOT_OUT` | `compare` or `record`, `ios/DonutUITests/Goldens`, `ios/build/snapshots` |

Debug builds also take two app-side switches the UI tests set: `DONUT_TEST_LOCK=1` (locked at
launch, opened only by tapping Unlock: no Face ID) and `DONUT_QR_PASTE=1` (the enrolment scan
sheet takes QR text in a field instead of the camera, then parses and confirms it as usual).

`DONUT_UI_LOGS=DIR` keeps the run's full xcodebuild and testsshd logs (they are deleted
otherwise). A multi-host scenario runs one host at a time: `--scenario multi-host#alpha`.

`DONUT_SCENARIOS` (space- or comma-separated), `DONUT_FLEET=1` and `DONUT_FLEET_SPECS` do the same
from the environment. A test named `testIn<Scenario>…` (CamelCase, so `testInNeedsYou…` →
`needs-you`) runs only against that scenario. Every other test is a `default` test and is skipped
on other scenarios (`DonutUITests.runsInThisScenario`). `fleetServer("nohc")` reads one entry of
the manifest.

`--device NAME` (or `DONUT_DEVICES`, comma-separated) runs every scenario on that simulator too:
an available one whose name starts with NAME, or a new one of that device type. `--sizes` is
`--device "iPhone SE" --device "iPad Pro 13-inch"`. The script boots only the simulators that
weren't booted, shuts those down again, and fixes their status bar at 9:41 for the run.

A scenario named `chaos-PROFILE` serves `default` with `--mosh-chaos`, so the app's mosh traffic
runs through udp-chaos: `chaos-lossy` is `lossy:rate=0.3`, `chaos-blackout` is
`blackout:after=8000,for=10000`, and any other profile name runs with its defaults.
`ChaosUITests.swift` has `testInChaosLossy…` (every line typed arrives once) and
`testInChaosBlackout…` (the "No contact" banner appears, clears, and typing resumes):
`scripts/ios-ui-tests.sh --scenario chaos-lossy --scenario chaos-blackout`.

## Android UI tests

`scripts/android-ui-tests.sh [--serial SERIAL] [--scenario NAME]... [--fleet [SPEC...]] [--only TEST]... [--snapshots | --record-goldens] [--no-build]`
(#29) is the Android twin of `ios-ui-tests.sh`. It builds the core and bindings
(`scripts/build-android.sh`, skipped with `--no-build`), testsshd and both APKs, starts a web
server on a free port and, for each scenario, its own testsshd with its own sandbox under a temp
dir (never the iOS runs' `$TMPDIR/donut-testsshd-*`, so the two can run side by side), then runs
`gradlew connectedDebugAndroidTest` on that device. It stops only what it started and prints one
line per test that ran (another scenario's tests are skipped and left out).

The emulator reaches this Mac's loopback as `10.0.2.2`, so the servers bind `127.0.0.1` as for
iOS. The tests get instrumentation arguments: `donutScenario`, `donutHost` (`10.0.2.2`),
`donutPort`, `donutPin`, `donutSandbox` (the scenario's sandbox, canonical, which is also the SFTP
home), `donutHttpPort` and, with `--fleet`, `donutManifest` (the fleet manifest, base64). With
`--snapshots` / `--record-goldens`, `donutSnapshotMode` (`compare` / `record`); from
`DONUT_SOAK_SECONDS` / `DONUT_SOAK_SEED`, `donutSoakSeconds` / `donutSoakSeed`. A multi-host
scenario runs one host at a time (`--scenario multi-host#alpha`). `chaos-PROFILE`
pseudo-scenarios (`chaos-lossy`, `chaos-blackout`) serve the default scenario with its mosh
traffic through a udp-chaos relay, as `ios-ui-tests.sh` does. `--only` takes a class
(`MultiServerUITests`), `Class#method` or a bare method name.
`DONUT_UI_LOGS=DIR` keeps the Gradle and testsshd logs and each scenario's result XML (numbered,
so a scenario can repeat: `DONUT_SCENARIOS="removed removed removed"` hunts a flake);
`DONUT_STACKS=1` logs every thread's stack to logcat (`DONUTSTACK`) when a wait times out.

| Class | What |
|---|---|
| `DonutUITests` | dashboard / Needs you, mosh shell typing, compose Send and Insert (`stty -echo; cat` shows a line only once Enter reaches it), files edit-save-reopen, chat bubbles, two tabs, a port forward fetched through the phone's port |
| `ChatUITests` | the full-screen chat (#32): from a Needs-you row (transcript, tool line, one-tap answers in its bottom bar), only agents with a transcript offer it, its terminal button and back to the chat, a chat route (`ChatRoute`, the notification-tap intent) cold and into the running app, and routes that go nowhere (unknown or unpinned host, malformed address, extras without the action). `ChatMarkdownTests`: inline Markdown keeps a link's label only, never a URL or link annotation |
| `FeatureUITests` | Kanban and Wall layouts, Focus layout answers, one-tap answers (a lasting permission asks again; Cancel sends nothing, Yes sends), Fleet, start an agent |
| `ScenarioUITests` | `testInEmpty…`, `testInNeedsYou…`, `testInBigOrg…` |
| `ScenarioTimelineUITests` | `testInLive…` (builder blocked → working → done, reviewer's dropped block and done land after the re-subscribes, the scout comes and goes), `testInRepos…` (By repo shows the real branches; alpha-agent's Changes and git's diff of app.py), `testInMultiHostAlpha…` / `Beta…` / `Gamma…` (each host's own agents and files; gamma has no hc and its shell and Files still work), `testInOlderHc…` / `NewerHc…` (the skew says what to update, the shell works), `testInFutureHc…` (unknown data never blanks the list or resubscribes) |
| `SoakUITests` | `testInSoakEightStreamingTabs`: seven agents plus the Shell as eight mosh tabs, each streaming; for `donutSoakSeconds` (60 s by default, the CI-short mode; `DONUT_SOAK_SECONDS=28800` overnight) it switches tabs by a seeded PRNG, checks every tab stays open, the visible stream keeps rising and typing echoes |
| `HostileUITests` | `testInHostile…`: OSC 52 doesn't reach the clipboard, a remote title never replaces the host's name, agent names without bidi or control characters, fake Approve links in a transcript are inert (peek and full-screen chat), a /dev/zero transcript is refused in the chat and a 64 KiB session label offers none, and a symlink re-pointed during an edit makes Save fail with "now points to", writing neither file nor replacing the link (the test re-points it over its own SFTP connection under `donutSandbox`, by moving the scenario's ready-made `swap/repoint.txt` over `swap/link.txt`); and that refusal shows the new target cleaned (no bidi, zero-width or control characters) and bounded when `swap/far/link.txt` is re-pointed at a ~500-character hostile path |
| `AccessibilityUITests` | Google's Accessibility Test Framework (the checks behind Espresso's `AccessibilityChecks`) over the window's accessibility tree with a screenshot for contrast, on hosts, dashboard, terminal + key bar and Files; fails on every ERROR except the terminal grid's text contrast and size (the host's colours, as on iOS). TalkBack: keys say words, Ctrl / Alt say Off / Next key / Locked, an agent row says it's blocked, an answer says what it sends. Font scale 2.0: the audit and the whole flow |
| `SnapshotUITests` | `--snapshots` / `--record-goldens` only: 8 screens × 6 scenarios × dark/light × font scale 0.85/2.0 against `android/app/src/androidTest/assets/goldens/<device>/` (its README has names, tolerance and masks; `SnapshotDiff.kt` is unit-tested by `testDebugUnitTest`) |
| `MultiServerUITests` | `--fleet`: add / trust / rename / delete a host (saved across launches), a changed host key blocked on the host screen and in the shell, a refused key says what to do, no hc, no mosh (SSH fallback), unreachable, the Fleet view over four hosts |
| `SkewUITests` | `testInRestart…` (the dashboard comes back after hc restarts and renumbers; Peek follows builder to t2), `testInRemoved…` (a terminal removed while open ends with hc's note; a peek or full-screen chat of a removed agent says it is gone), `testInScale…` (1,000 terminals fill within 15 s; scrolling, Layouts (re-rendered on every agent change) and opening an agent stay within budget under churn) |
| `ChaosUITests` | `testInChaosLossy…` (30 % loss: every line arrives once), `testInChaosBlackout…` (the no-contact banner appears, clears, and what was typed in the dark arrives once) |
| `LifecycleUITests` | background past the `--fleet` `flaky` server's cut (mosh is the same session and the hc feed reconnects; plain SSH offers Reconnect), finish and relaunch connects afresh, a recreate (any configuration change the manifest doesn't claim) keeps the open terminal and its session, rotation sends the PTY a wider window change, memory pressure (`am send-trim-memory … RUNNING_CRITICAL`, its arrival proven by the DEBUG `TestHooks.trimMemoryCalls` probe) keeps both tabs, the screen and the feed |
| `DeepLinkUITests` | `donut://` links (#30): parseRoute accepts every iOS route and refuses an unknown or unpinned host, a lenient UUID, another scheme or authority and any address that isn't shell-safe; each route opens its screen against testsshd (host, shell, agent terminal on exactly the linked address, files, forwards, focus, the full-screen chat; the old `…/company` link opens the host); a link sent the way another app sends it (an implicit VIEW from its own task, no NEW_TASK) reaches the running MainActivity and starts no second one (singleTask); a launch link Recents replays after Back (FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) opens and connects nothing; a refused link opens and connects nothing; a link at launch, or to the running app, while locked waits behind the lock and opens after Unlock, and survives a recreate without opening twice |
| `PushUITests` | push (#31): a donut-notifier data message posted by `Push.show` and tapped through its own PendingIntent opens the agent's chat (from the host list and over an open host); taps for a deleted host or a bad address open nothing; lock-screen text cleaned and bounded; on connect the phone is in the host's devices.json (android, debug, this host's id as route), and a rotated token replaces the old one |
| `TabletUITests` | #33, the display resized with `wm size` (put back after each test): two panes at medium width (hosts beside the host; its agents beside the terminal, and one tapped there opens in its place), fold / unfold keeps the same activity and session, Ctrl+Shift+T / W / 1-9 / [, Ctrl+Tab switch and close sessions while plain Ctrl+W stays the terminal's, the Ctrl+Shift+K palette ranks (`paletteRank`), opens with Enter and closes with Escape, an open Port forwards keeps its live tunnel across fold / unfold / a shell opening beside it, and no shortcut acts on a session hidden under Files. The tests use Ctrl+Shift chords: Android 16+ (API 37 here) keeps Meta+digit and Meta+K for the system, so they never reach the app. `wm size` on the phone AVD gives the tablet shapes; no tablet AVD is needed |
| `FocusUITests` | slice 35, herdr-plus only (phone): a pane picked in Spaces (t3) puts Account's card on t3's pinned account #1 and Files in its folder, a space picked (web) moves Changes to its folder, an agent tapped in Agents (t1) moves Files and puts the card on the default account; it closes the api tab list again, as the other herdr-plus tests expect. The iOS twin is `FocusUITests.swift`. Both fail with `HerdrController.syncFocus` not handing the focus on |
| `SidePanelUITests` | slice 36, herdr-plus only, `wm size` 1280x800 dp: Files' `side_panel` turned off in Modules → Files takes its toolbar button away (`shell.side.files`) and the menu opens Files instead (`shell.menu.files`); it turns the setting back on. The iOS twin is `IPadPortraitUITests.testInHerdrPlusSidePanelOffOpensFilesFromTheMenuOnIPad` (iPad only; Files opens in a sheet). Both fail with `status.rs` ignoring `side_panel` |
| `TabletPortraitUITests` | slice 34, herdr-plus only, `wm size` 800x1280 dp then 1280x800: in portrait an open host has no hosts pane beside it and Work opens as a bottom sheet (`shell.work.sheet`, never `shell.column.right`); in landscape Work is a column again. The iOS twin is `IPadPortraitUITests` (`testInHerdrPlusWorkOpensAsSheetInPortraitOnIPad`, iPad only: `scripts/ios-ui-tests.sh <iPad udid> --scenario herdr-plus`) |
| `EnrolmentUITests` | enrolment QR through the DEBUG text entry (`DONUT_QR_PASTE=1`; the Play services scanner can't be fed by a test), same parse and confirmation as a scan: the host's real code is shown (pin included), Cancel saves nothing, Save then opens the live dashboard with no Trust prompt; a malformed pin, a newer version (asks to update) and garbage (URL, not JSON, extra field, bad host/home/port/user, over 1 KiB) are refused with nothing saved; a well-formed wrong pin is refused on the host screen and in the shell (#34) |
| `SensitiveCopyUITests` | the key bar's copy (the whole screen, as iOS) and a copy from the file editor's selection put a clip marked `ClipDescription.EXTRA_IS_SENSITIVE` (#35) |
| `DocumentsUITests` | the Documents provider (#37): one root per saved pinned host (none for an unpinned one or a removed one), read through DocumentsContract, a save that is atomic (no temp file left) and keeps `run.sh`'s 0751, `rw` keeping the rest of a file, a save through `link.txt` refused once the host re-points the link (`rw` and `wt`; the new target `secret.txt` untouched), create (a taken name gets ` (1)`) / rename (never onto an existing file) / delete, 8 MiB read and write limits (nothing half-saved), escaped control and bidi names, forged ids and names refused, nothing while locked (no roots, no listing, an open file stops reading) or past the 60 s background grace, and a real ACTION_OPEN_DOCUMENT / ACTION_CREATE_DOCUMENT round trip through the system picker (which hides what sits under a dot folder until its overflow menu's "Show hidden files" is on: the test turns it on, as a person would). Each result is checked on the host over a separate SFTP connection; the files are the default scenario's `.config/donut-documents/` |
| `NetworkUITests` | a name that doesn't resolve, an unrouted address (names Tailscale), `--fleet` captive portal ("sign in"), a 30 s handshake (times out at 20 s); each with a clear message in time |
| `ShareUITests` | the share target (#36) launched with real `ACTION_SEND` intents: text lands in compose and sends, a blocked agent asks "Send anyway?" first (and nothing is sent until it is confirmed; acme-eng-lead turns blocked 300 ms in, so every send to it goes through that question), a MediaStore PNG uploads over SFTP to `~/.cache/donut-share/<stamp>/` and its bytes read back from testsshd match, a `file://` URI to donut's own prefs is refused, nothing shows behind the app lock (`DONUT_TEST_LOCKED`). `SharePayloadTests` (no server): text cut at 8 KiB on a character boundary, at most 10 images, own providers and `file://` refused, bounded reads |

The tests launch `MainActivity` with DEBUG-only intent extras (`TestHooks.kt`; a release build
ignores them): `DONUT_SEED_HOSTS` (start from exactly these hosts), `DONUT_NO_LOCK=1`,
`DONUT_TEST_CLEAR_FOCUS=1`, `DONUT_TEST_MANUAL_LOCK=1` (start locked; only the Unlock button
unlocks, with no biometric prompt, so a test can see what waits behind the lock), `DONUT_QR_PASTE=1` (Scan QR opens a text field instead of the scanner), `DONUT_ALLOW_SCREENSHOTS=1` (no `FLAG_SECURE`, for a debug run that
wants screenshots; release always sets it), `DONUT_NO_PUSH=1` (no notification-permission prompt
in a Firebase build) and `DONUT_TEST_FCM_TOKEN` (a stand-in FCM token, so a build without
Firebase still registers with hosts). Key UI has `testTag`s named like the iOS identifiers
(`keybar.compose`, `compose.send`, `editor.save`, `answer-<address>-<n>`, `wall-card-<address>`,
`fleet-needs-you-count`, `host.edit:<name>`, `agent.chat:<address>`, `chat.screen`, `chat.terminal`, `chat.error` …). The terminal's text is `TerminalGridView`'s
content description. A wait clicks Wait on the system's own "isn't responding" dialog, which a
loaded emulator sometimes shows over the app.

Status (2026-12-03): merged into `slice-13-ipad-android` beside the iOS suites. All 47 tests pass
in the ten scenarios above with the fleet, twice in a row, including a run side by side with the
iPhone matrix.

2026-12-04 (`android/tests`, #29): every scenario now has Android tests (`ScenarioTimelineUITests`,
`SoakUITests`), plus the symlink swap, memory pressure, accessibility, screenshot goldens and the
adb monkey (`scripts/android-monkey.sh`, under Nightly). App fixes they drove: the
editor's save follows iOS (`realPath` at open, `writeOpened` at save, a "Save failed" dialog: a
plain `write` replaced a re-pointed link with a file, and a failed save showed nothing), and the
key bar says words to TalkBack and the sticky modifiers' state.

Known gaps (2026-12-04, API 37 emulator): the IPv6 fleet server (the emulator's NAT maps only
IPv4 loopback); real FCM delivery (needs the Firebase project, to-do #2920: `PushUITests` start
at the data message); scanning a real QR code with the camera (`EnrolmentUITests` enter the code
as text); right to left; the symlink swap can't give secret.txt notes.txt's mtime over SFTP, so
the test takes Overwrite if the editor sees a change. Lifecycle tests stop the activity
(`ActivityScenario.moveToState`) rather than kill the process, which runs the tests too.
Two waits are tight on a loaded Mac (load around 10, 2-core emulator): multi-host#beta's
"Needs you" (15 s) and big-org's wall cards settling while recording goldens (20 s). Each failed
once in the 2026-12-04 run and passed on its own rerun.

On a laptop, keep it to one emulator (`-cores 2 -memory 2048`) and one scenario per invocation,
each behind `scripts/loadguard.sh 10 30` (waits until load1 < 10 and at least 30% memory free);
`android/gradle.properties` caps Gradle at 4 workers and 2 GB, and `RUST_TEST_THREADS=4` keeps
`cargo test` from running a server per core.

## Golden terminal replays

`core/donut-term/tests/golden/` holds real sessions recorded on a pty on a Mac: vim (edit, split,
resize), top, tmux (splits, resize, zoom, detach), `git log --graph`, less, a shell printing
unicode stress (emoji, CJK, combining, ZWJ, RTL, bidi controls) and every SGR style, alt-screen
switching (1049, 47, 1047, tput), `seq` flooding while the pty is resized 42 times, and a Claude
Code-like TUI (`tools/golden-record/fake_claude.py`) through its permission dialog and question
list. Each `<name>.rec` is the byte stream plus resize and checkpoint records; `<name>.golden`
is the screen at every checkpoint (text, style runs, cursor, modes, title, replies).

| Test | Checks |
|---|---|
| `tests/golden.rs` | replays match the goldens; the screen is identical when bytes arrive 1, 3 or 4093 at a time; the replayed Claude screens parse as prompts through `donut-hc` |
| `tests/stress.rs` | wide/zero-width cells land where expected, tabs and bidi controls never reach a renderer, alt-screen round trip restores screen and history, resize during a flood keeps every snapshot drawable |
| `tests/budget.rs` | `cat` of 100 MB at or above `DONUT_TERM_MIN_MBPS` (30) with peak heap under `DONUT_TERM_MAX_PEAK_MB` (32), not growing with input; the two budget tests take turns so neither counts the other's heap |

When a rendering change is intended, regenerate and review the `.golden` diff:

```sh
scripts/golden-update.sh                # replay recordings, rewrite goldens
scripts/golden-update.sh --record tmux  # re-record sessions on this Mac first (vim, tmux, git, less, top)
```

Recording runs with an empty environment and a throwaway HOME. It replaces the login and host
names with same-length placeholders, and it refuses to write a stream that mentions a home or
temp path.

## Push and stored state (#26)

`notifier/tests/dry_run.rs` runs the real `donut-notifier --dry-run` with `HOME` pointing at a
scratch dir whose `.local/bin/hc` is `ssh` over one multiplexed OpenSSH connection to testsshd,
so a re-subscribe after a gap reaches the same fake hc. It checks every push payload (title,
body, badge, address) of `notifier/tests/fixtures/push-timeline.json` (already blocked at start,
the quiet period, badges) and of `live` (gap recovery).

`notifier/tests/fcm.rs` (#31) runs the FCM sender against one local HTTP server playing both the
service account's `token_uri` and `fcm.googleapis.com`: the RS256 assertion verifies with the test
key's public half (and a flipped bit doesn't), the access token is cached and replaced once on a
401, a device's `env` picks its Firebase project, and of UNREGISTERED, INVALID_ARGUMENT,
SENDER_ID_MISMATCH, a bare 404 and 503 only UNREGISTERED removes the phone from devices.json
(a malformed token is never sent and never removed). `fixtures/fcm-test-key.pem` is a throwaway
key made for the test.

`ios/StateTests/fixtures/hosts-<commit>.json` are the bytes HostStore saved at each commit that
changed `Host`'s saved format, made by compiling that commit's own `Host`
(`ios/StateTests/make-host-fixtures.sh`). When the format changes, add the commit there and a
check in `ios/StateTests/main.swift`. The UI half (`PushStateUITests.swift`) taps pushes with
`--push-tap` and damages the key with `DONUT_TEST_KEYCHAIN=corrupt|missing` (DEBUG builds only).

## Lifecycle and accessibility (#23)

`LifecycleUITests.swift` and `AccessibilityUITests.swift`, all `default`-scenario tests.

| Test | What it proves |
|---|---|
| `testBackgroundResumeMoshSurvivesAndHubReconnects` | home, background past the drop server's cut, back: the mosh screen is the same session, typing still echoes, and the hc feed reconnects (Peek reads a screen through it) |
| `testBackgroundResumeSshOffersReconnect` | a plain SSH shell can't survive the cut: it offers Reconnect, which gives a new shell |
| `testNightlyBackgroundTenMinutes` | the honest ten minutes against the normal server. Skipped unless `--nightly` (`.github/workflows/nightly.yml`) |
| `testKillAndRelaunchConnectsFresh` | killed with a shell and hub open, the relaunch connects afresh |
| `testKillWhileBackgroundedRestoresFocusPin` | a pinned agent's focus view comes back after the system kills the app |
| `testMemoryWarningKeepsSessions` | a memory warning (posted by the debug-only `com.marchvector.donut.debug.memory-warning` Darwin notification, `DebugHooks`) keeps both tabs, the screen and the feed |
| `testRotationResizesTerminal`, `testRotationSendsWindowSizeToHost` | landscape resizes the grid, and an SSH PTY hears a wider window change |
| `testOnSmallPhoneEverythingFits`, `testOnIPadSplitViewKeepsHostsBesideDetail` | run on an SE / iPad only (`--sizes`) |
| `testAccessibilityAudit` | `performAccessibilityAudit` on hosts, dashboard, terminal + key bar and Files, on a settled screen scrolled to the top. Every check but the two Dynamic Type ones, which `testLargestDynamicType` runs at the real size. Exceptions: the terminal grid's text size, contrast and clipping (pinch zoom, remote colours); "text clipped" on a List row title (the audit flags every `Label` row, which wraps on screen); and Dynamic Type issues the audit can't name an element for, which are attached to the result with a screenshot instead of failing |
| `testVoiceOverKeyBar`, `testVoiceOverDashboard` | keys say words, sticky modifiers say Off / Next key / Locked, a row says it's blocked |
| `testLargestDynamicType` | `AccessibilityXXXL`: the clipping and Dynamic Type audit on every screen above, and the whole flow still works |
| `testRightToLeftLocale` | Arabic, right to left: the chrome mirrors, names and terminal text don't |

The short background tests stand in for "ten minutes" with the drop server: what a long
background really does is kill the TCP connections, and `--drop-after` does that in 20 seconds.
`DONUT_TEST_BACKGROUND_SECONDS` overrides the time away (default: the drop time + 10).
`scripts/swift-smoke.sh` checks the same contract on the Mac against a `--drop-after 2` server.

## Screenshot goldens (#27)

`SnapshotUITests.swift`: one `testSnapshot<Screen>` per main screen. Each runs in the six
`DonutUITests.snapshotScenarios` (default, empty, big-org, needs-you, hostile, multi-host#gamma:
every kind of screen content in about an hour, where every scenario took five) and relaunches the app four times (light/dark × `XS`/`AccessibilityXXXL` text). The
goldens live in `ios/DonutUITests/Goldens/<device>-iOS-<version>/`. See its README for names,
tolerance and masks. `SnapshotDiff.swift` does the comparison, and `scripts/snapshot-diff-check.sh`
tests it on the Mac (`swift-smoke.sh` runs that too). A failed screen leaves golden / actual / diff
PNGs and `ios/build/snapshots/report.html`. `scripts/update-goldens.sh` re-records.

## Store screenshots (#56)

`scripts/store-screenshots.sh [ios|android|all]` shoots the App Store and Play Store screenshots.
It uses the `testStore…` tests (`ios/DonutUITests/StoreScreenshots.swift`,
`StoreScreenshotsUITests.kt`) against the `store` scenario, in light and dark, on the iPhone 6.9"
and iPad 13" simulators and on an Android phone, 7" tablet and 10" tablet, one device at a time.
`scripts/store-frame.py` turns the shots into the exact store sizes, with captions from
`store/screenshots/captions.json`. Its builds use `-j4` / `--max-workers=4`; `STORE_JOBS=2` makes
them lighter. See [STORE-SCREENSHOTS.md](STORE-SCREENSHOTS.md).

## Nightly

`.github/workflows/nightly.yml` (07:00 UTC, or by hand with inputs) runs the slow suites. All of
them work locally too.

### Soak

```sh
scripts/soak.sh --ios [UDID] --hours 8 --chaos lossy:rate=0.1   # the app, in a booted simulator
scripts/soak.sh --core --hours 8                                 # no simulator: the Rust core
scripts/soak.sh --core --smoke                                   # 3 min (ci.yml)
```

Both modes serve the `soak` scenario's streaming shell through udp-chaos and sample the process
under test every `--interval` seconds (`ps`; `top` for idle wakeups on macOS). `--ios` runs the
XCUITest `testInSoakEightStreamingTabs` (testsshd gets `--mosh-chaos` through
`DONUT_TESTSSHD_FLAGS`): it opens the eight tabs and, until `DONUT_SOAK_SECONDS`, switches to a
seeded random tab every 30 s, checks its stream still rises, types into it now and then, and checks
that the app is still running. The app process is `Donut.app/Donut` inside that simulator's
device folder. `--core` runs `tools/soak` (`donut-soak`): N real `mosh-server`s, each behind its own
relay, driven by the app's own `MoshClient` and `donut-term` terminal. It fails when a tab stops
streaming, closes, or doesn't echo typing within `--stall` seconds.

The report goes to `--out` (default `target/soak/<mode>-<time>/`): `samples.csv`
(`time,elapsed_s,pid,rss_kb,cpu_pct,cpu_time_s,idle_wakeups,threads`), `report.md` (start, warm,
end and max RSS, growth, mean CPU, idle wakeups, threads, crashes) and `memory.svg`.
`scripts/soak-report.py` fails the run when the runner failed, the process's pid changed or
vanished mid-run (a crash), or the median RSS of the last tenth exceeds that of the 10-20 % window by
more than `--max-growth-mb` (64 core, 150 ios).

### UI monkey

```sh
scripts/ios-monkey.sh [UDID] --minutes 10 [--seed N]
```

`testMonkey` (skipped unless `DONUT_MONKEY_SECONDS` is set) opens the default host, then taps,
swipes, presses random buttons, types (Unicode, ESC, newlines), goes back and rotates, all from a
SplitMix64 seeded by `DONUT_MONKEY_SEED`. When a link leaves the app it activates it again. If the
app stops running, the test fails with the seed and the last actions, and attaches the trace.

```sh
scripts/android-monkey.sh [--serial SERIAL] --minutes 10 [--seed N] [--throttle MS]
```

The Android twin runs `adb shell monkey` in the debug app (`-p com.marchvector.donut`, no system keys)
against its own `default` testsshd, after launching the app on that one host with the DEBUG
extras (no lock). It fails on a crash or ANR the monkey reports, a crash in the crash buffer, or a
run that didn't inject every event, and prints the seed to replay. The monkey output, the crash
buffer and logcat go to `target/monkey/<time>/`. Not in `nightly.yml` yet (the hosted macOS
runners have no emulator job).

### Fuzzing

Every parser of untrusted input has a driver in `tools/fuzz` (`donut-fuzz`). After parsing, the
driver checks what callers rely on, not only that the parser didn't panic:

| Target | Input | Checks beyond "no panic" |
|---|---|---|
| `layout_spec` | `donut.layouts` doc | ids valid and unique, `group_by` wire round-trip, `parse_value` agrees, every spec evaluates within `MAX_GROUPS`/`MAX_ITEMS` and shows only matching terminals |
| `prompt` | `terminal.read` screen | never answers for kinds other than permission or question, keys are only the option's digit or `esc`, a permission grant other than plain Yes is lasting, `plan_answer` round-trips the fingerprint and refuses another turn, Focus choices are numbered 1..n with at most one cursor, no control characters survive |
| `transcript` | Claude JSONL tail | at most `limit` bubbles, none empty, text bounded |
| `mosh_frames` | sealed datagram, instruction, host message, fragment stream, `MOSH CONNECT` | instruction encode/decode round-trip, resize bounds, reassembly cap |
| `hc_lines` | `hc connect` lines | table seq rules, templates and `terminal.run` results cleaned and bounded, blocked agents first |
| `enrol_qr` | QR text | every field rule, re-encoding parses to the same enrolment |
| `git_roots` | `GIT_ROOTS_COMMAND` output | indexes in range and unique, roots clean and absolute |

```sh
scripts/fuzz.sh                      # each target 60 s (cargo +nightly fuzz; debug assertions on)
scripts/fuzz.sh --seconds 600 --keep prompt   # longer, and keep the new corpus entries
cargo test -p donut-fuzz             # stable: replay fuzz/corpus + proptest mutations of it
PROPTEST_CASES=50000 cargo test -p donut-fuzz --release
DONUT_WRITE_SEEDS=1 cargo test -p donut-fuzz --test corpus     # regenerate the seeds
```

`fuzz/corpus/<target>/` holds the committed seeds, built from the scenarios, the hc and prompt
fixtures, `docs/LAYOUTS.md` and hand-built mosh datagrams (`tools/fuzz/tests/seeds`). Reproducers
land in `fuzz/artifacts/<target>/`. Once a reproducer is fixed, add it to the corpus so stable
`cargo test` replays it from then on. Without nightly, `scripts/fuzz.sh` falls back to the stable
replay and proptest.

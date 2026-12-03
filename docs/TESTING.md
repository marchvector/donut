# Testing

donut's end-to-end tests run the real app, or the real Rust core, against simulated hosts. One
dev server, `tools/testsshd`, plays a host. A **scenario** says what that host holds, **flags**
make it misbehave, `fleet.sh` runs several hosts at once, and `tools/udp-chaos` sits in mosh's UDP
path. Everything binds to loopback only. None of it is shipped.

| Piece | What it is | Issue |
|---|---|---|
| `tools/testsshd` | SSH server: fake `hc`, an SFTP sandbox (`/usr/libexec/sftp-server`), a real `mosh-server`, loopback `direct-tcpip` | – |
| `tools/testsshd/scenarios/*.json` | what a host holds: terminals, a timeline, docs, files, git repos | #17 |
| testsshd flags + `tools/testsshd/fleet.sh` | many hosts, each with one fault | #18 |
| `tools/udp-chaos` | UDP relay that loses, reorders, delays, blacks out, replays, corrupts and rebinds | #19 |
| `scripts/ios-ui-tests.sh` | XCUITests (`ios/DonutUITests`) per scenario, optionally with a fleet | #17 #18 |
| `scripts/soak.sh`, `scripts/ios-monkey.sh`, `scripts/fuzz.sh` | nightly: overnight soak, UI monkey, fuzzing. See [Nightly](#nightly) | #28 |

```sh
cargo test --workspace                       # includes the scenario, server-flag and chaos tests
scripts/ios-ui-tests.sh                      # UI tests on the default scenario
DONUT_SCENARIOS="default empty needs-you big-org" scripts/ios-ui-tests.sh   # a matrix
scripts/ios-ui-tests.sh --scenario live --fleet --only testSomething
cargo run -p donut-testsshd -- --scenario big-org --port 2222             # by hand
```

## testsshd

```
donut-testsshd [PORT] [--port N] [--scenario NAME|PATH[#host]] [--sandbox DIR]
               [--host-key PATH|generate] [--reject-keys] [--no-hc] [--no-mosh]
               [--drop-after SECONDS] [--mosh-chaos PROFILE[:k=v,...]] [--chaos-seed N]
```

On start it prints `scenario <name> sandbox <dir>`, then `flags …` if any are set, then
`listening 127.0.0.1:<port>`, then `pin SHA256:…`. The `pin` line comes last and means it is ready.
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

What it serves:

- **hc** (`hc connect`). It answers `hello` and `events.subscribe`. That returns a snapshot of the
  scenario table, then plays its timeline on this connection. It also answers `terminal.read` with
  the scenario screen behind a `fake screen of <address>` line, and `terminal.send` and
  `terminal.keys`, which are logged and never typed. A blocked terminal refuses an unforced
  `terminal.send`, as hc does. It answers `doc.get`, `templates.list` and `terminal.run`, which
  starts nothing and announces a `created` event. Any other method is refused.
- **git lookups** (`donut_layout::GIT_ROOTS_COMMAND`). Real `git` answers for dirs inside the
  sandbox. The scenario's `git` map answers for every other dir.
- **diffs**. The exact command `donut_ffi::diff_command` builds for a file of a scenario repo is
  run for real. Any other exec is echoed (`exec: …`) and never run.
- **mosh**. Real `mosh-server new -i 127.0.0.1` runs the scenario's shell in the sandbox. The
  client's requested command is ignored.
- **SFTP** of the sandbox, and `ssh -L` to `localhost` / `127.0.0.1` only.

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
    "endless_line": { "after": "templates.list", "bytes": 268435456 }  // hostile: no newline, ever
  },
  "files": [                     // into the sandbox, relative paths only; exactly one of text/json/symlink
    { "path": ".config/herdr-app/teams/teams.json", "json": { } },
    { "path": "notes.txt", "text": "hi\n", "keep": true },        // keep: don't overwrite an edited file
    { "path": ".claude/projects/-x/abc.jsonl", "symlink": "/dev/zero" }
  ],
  "repos": [                     // real git repos, rebuilt on every start
    { "path": "repos/alpha", "branch": "main",
      "commits": [ { "message": "init", "files": { "a.txt": "1\n", "gone.txt": null } } ],
      "worktree": { "a.txt": "2\n", "new.txt": "untracked\n", "old.txt": null } }
  ],
  "git": { "/home/fake/acme": "main" },   // fake git roots outside the sandbox: dir prefix → branch
  "mosh": { "shell": "printf 'donut mosh ok\\n'; stty -echo; cat", "resize_flood": 4194304 },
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
per-connection, so a reconnect starts the timeline again.

| Step | Meaning |
|---|---|
| `{"at_ms": 2000, "terminal": "t1", "status": "blocked", "kind": "question", "msg": "Pick one"}` | a `status` event (shorthand) |
| `{"at_ms": 2000, "terminal": "t1", "type": "title", "data": {"title": "x"}}` | any hc event type: `status turn title labels finished lost restarted size keep removed doc` |
| `{"at_ms": 6000, "type": "created", "data": { /* terminal */ }}` | a new terminal; later steps may name it |
| `"screen_text": "…"` on any event | what `terminal.read` returns from then on |
| `"drop": true` on any event | **a missed-event gap**: the server applies the event and uses a seq for it, but never sends it. The client's next event shows a seq jump, so it must re-subscribe |
| `{"at_ms": 11000, "heartbeat": true}` | a heartbeat with the current seq. It reveals a gap left at the end |
| `"note": "…"` | a comment |

**Directives** can appear anywhere a value goes. They are expanded at load time:

| Directive | Value |
|---|---|
| `{"$file": "rel/path"}` | that file's text, relative to the scenario file (e.g. a prompt fixture) |
| `{"$json_file": "rel/path"}` | that file parsed as JSON |
| `{"$gen": "repeat", "text": "ab", "times": 1000}` | a long string (64 MiB cap) |
| `{"$gen": "now_ms", "offset_ms": -60000}` | epoch ms at load time |
| `{"$gen": "spend", "members": {"m-ceo": 1500}}` | a herdr-teams `spend.json` with that many tokens a day yesterday, today and tomorrow (UTC), so any phone's "today" has some |
| `{"$gen": "deep-org", "depth": 20000}` | a `teams.json` that is a single chain this deep |
| `"${SANDBOX}"` in any string | the sandbox's absolute, canonical path (`/private/var/…` on macOS) |

**`expect`** is free-form. `tests/scenarios.rs` checks these keys when they are present:
`agents` (live agents), `blocked`, `hc` (bool), `one_tap` / `no_one_tap` (addresses whose screen
`Prompt::parse_for` must or must not answer), `lasting` (address → option that needs a second
confirm), `user_layouts` (a count, or `"refused"`), `teams` / `spend` (whether donut-org parses
them), `members`, `companies`, `max_depth`, `teams_depth`, `repos` (path → branch, through the
real `GIT_ROOTS_COMMAND`), `dirty` (path → uncommitted files, each diffed with the app's own diff
command), `blocked_at_ms` (time → blocked addresses on the server) and `gaps_at_ms` (when a
client notices missed events). UI tests may read the same facts.

### Shipped scenarios

| Name | What it holds |
|---|---|
| `default` | the historical fixture host: acme-eng-lead turns blocked on a question 300 ms after subscribe, rory (lab-box/t9) is blocked on a Bash permission, there is teams.json, a spend.json around today, one transcript and editable files. `fresh: false`. The existing 15 UI tests use it |
| `empty` | hc with nothing running and an empty sandbox |
| `big-org` | 3 companies, 21 teams up to 6 deep, 58 members with live terminals plus 2 remote agents (60 agents, 7 blocked), spend for everyone, 4 custom layouts |
| `needs-you` | every prompt kind: Bash, edit and fetch permissions, each with an "always allow" option. Also a described question, a multi-select, a multi-tab question, plan mode (unsure: no one-tap), auth (expired login), a blocked agent with no kind, and a remote permission |
| `live` | builder goes working → blocked → working → done. reviewer's blocked event is dropped (gap at 4 s). scout is created and removed. A final dropped event is revealed by a heartbeat |
| `multi-host` | `#alpha` (3 agents), `#beta` (2 agents, its own org), `#gamma` (no hc) |
| `hostile` | a 1 MiB title, bidi and zero-width names, ANSI in names, a 64 KiB label, a shell-injection cwd, OSC 52 in screen text and in the mosh banner, planted and mis-shaped prompts, a malformed `donut.layouts`, an 8 MiB `claude.sessions`, a 20 000-deep org, a malformed spend.json, a transcript symlinked to `/dev/zero`, a newline in a filename, an endless hc line after `templates.list`, and a resize hook that answers with an xterm resize request plus 4 MiB |
| `soak` | 7 live agents + Shell = 8 tabs; every mosh session streams `soak NNNNNN HH:MM:SS` every 100 ms and still echoes typing. For `scripts/soak.sh` |
| `repos` | real repos: alpha (main, edits, a deletion, an untracked file), beta (`feature/login`), gamma (clean), plus agents in them and one outside |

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

```json
[{"name": "good", "port": 61020, "pin": "SHA256:…", "presented": "SHA256:…", "flags": []},
 {"name": "keychanged", "port": 61022, "pin": "SHA256:<good's>", "presented": "SHA256:<new>", "flags": ["--host-key=generate", "pin-of=good"]},
 {"name": "unreachable", "port": 61026, "pin": null, "presented": null, "flags": ["closed"]}]
```

To give each host its own content, add `--scenario=multi-host#alpha` and so on.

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
| `corrupt` | `rate` (0.1), `bits` (3) | flips 1..=bits random bits in some packets |
| `nat-rebind` | `every` ms (5000) | client→server traffic moves to a new source port; replies to the old port are lost |

`tools/udp-chaos/tests/real_mosh.rs` runs donut-mosh against a real `mosh-server` through each
profile. Typing arrives over loss, keystrokes never repeat under duplication, the session
survives corruption, the server follows a rebind, latency still delivers, and a blackout reports
no contact even while stale packets are replayed, then recovers.

## UI tests

`scripts/ios-ui-tests.sh [udid] [--scenario NAME]... [--fleet [SPEC...]] [--only TEST]...`
builds once (`build-for-testing`). Then, for each scenario, it starts its own testsshd and runs
`test-without-building` with these settings:

| Runner env (`TEST_RUNNER_` prefix stripped) | Value |
|---|---|
| `DONUT_SCENARIO` | the scenario's name |
| `DONUT_TEST_PORT`, `DONUT_TEST_PIN` | that scenario's testsshd |
| `DONUT_TEST_MANIFEST` | the fleet manifest JSON (empty without `--fleet`) |

`DONUT_SCENARIOS` (space- or comma-separated), `DONUT_FLEET=1` and `DONUT_FLEET_SPECS` do the same
from the environment. A test named `testIn<Scenario>…` (CamelCase, so `testInNeedsYou…` →
`needs-you`) runs only against that scenario. Every other test is a `default` test and is skipped
on other scenarios (`DonutUITests.runsInThisScenario`). `fleetServer("nohc")` reads one entry of
the manifest.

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

### Fuzzing

Every parser of untrusted input has a driver in `tools/fuzz` (`donut-fuzz`). After parsing, the
driver checks what callers rely on, not only that the parser didn't panic:

| Target | Input | Checks beyond "no panic" |
|---|---|---|
| `layout_spec` | `donut.layouts` doc | ids valid and unique, `group_by` wire round-trip, `parse_value` agrees, every spec evaluates within `MAX_GROUPS`/`MAX_ITEMS` and shows only matching terminals |
| `prompt` | `terminal.read` screen | never answers for kinds other than permission or question, keys are only the option's digit or `esc`, a permission grant other than plain Yes is lasting, `plan_answer` round-trips the fingerprint and refuses another turn, Focus choices are numbered 1..n with at most one cursor, no control characters survive |
| `transcript` | Claude JSONL tail | at most `limit` bubbles, none empty, text bounded |
| `teams_spend` | `teams.json` NUL `spend.json` | ancestors and subtrees terminate without repeats (cycles), every org query, token sums, day arithmetic at any clock |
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

`fuzz/corpus/<target>/` holds the committed seeds, built from the scenarios, the hc, org and prompt
fixtures, `docs/LAYOUTS.md` and hand-built mosh datagrams (`tools/fuzz/tests/seeds`). Reproducers
land in `fuzz/artifacts/<target>/`. Once a reproducer is fixed, add it to the corpus so stable
`cargo test` replays it from then on. Without nightly, `scripts/fuzz.sh` falls back to the stable
replay and proptest.

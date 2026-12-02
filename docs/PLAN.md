# donut: cross-platform herdr terminal app (iOS + Android)

## Context
herdr-mobile (`~/projects/tyevco/herdr-mobile-land`, most advanced branch) is a read-mostly SwiftUI dashboard
over `hc-gate`. It shows the Company view, Needs you, Sessions, transcript bubbles and gated answers, but it has
**no real terminal**: no PTY, no mosh, and only reads screen text. Tyler wants a new app, **donut**, that is a real
terminal client like Moshi or ShellFish, connects to herdr-core (`hc` v0.1.23, a Rust binary with no source here)
and brings over herdr-mobile's best features. It must run on iOS and Android.

Decisions made: **a shared Rust core with native UIs** (SwiftUI and Compose). v1 includes **mosh, agent push, Files/SFTP,
and voice plus a key bar**.

## Key findings that shape the design
- `hc` has real interactive I/O (`terminal.attach` with keys/resize/credit frames), but **only in framed mode, and
  the frame byte layout is undocumented**. herdr-mobile's S8 is blocked on the same thing.
  → **v1 terminal = SSH/mosh PTY running `hc attach <t>`** (works today; Ctrl+\ detaches, `hc` alone = picker).
  Native framed attach is a later slice, gated on getting the spec from the herdr-core author.
- `hc connect` is line JSON-RPC over an SSH exec channel. donut uses it for the **dashboard** (`terminal.list`,
  `events.subscribe` with status `blocked/permission|question`, `terminal.read`, `doc.get`). The codec
  and models are ported from `Packages/HerdrKit/Sources/{JSONCore,HcKit}`, and the
  `Tests/HcKitTests/Fixtures/hc-schema-0.1.21.json` fixture is reused.
- `hc-gate` refuses shells and PTYs by design. donut therefore uses **two keys per host**: a full-shell key
  (terminal, mosh, SFTP) and, optionally, the existing gate read/act key lines for the dashboard. The gate is not modified.

## Architecture
```
donut/
  core/            Rust workspace (UniFFI → Swift + Kotlin bindings)
    donut-ssh      russh client: host-key pin, PTY, exec, port fwd, keep-alive
    donut-mosh     mosh client (SSP over UDP, AES-128-OCB, protobuf); bootstrap via `mosh-server new` over SSH
    donut-sftp     russh-sftp wrapper for file providers
    donut-term     alacritty_terminal grid/VT parser + snapshot API for native renderers
    donut-hc       hc JSON-RPC codec/models/event sequencer (port of HcKit), HubLink reconnect logic
    donut-ffi      UniFFI surface: Session, Terminal, HcHub, Sftp, KeyStore callbacks
  ios/             SwiftUI app + File Provider ext + Notification Service ext (XcodeGen like herdr-mobile/App)
  android/         Compose app + DocumentsProvider + FCM service
  notifier/        Mac/Linux daemon: hc events.subscribe → push relay (blocked agents)
  relay/           tiny push relay (Cloudflare Worker): device token registry → APNs / FCM
```
- **Keys**: generated and stored on the device (Secure Enclave or Android StrongBox, P-256). Signing goes from the core to the native side
  through a callback, so private keys never enter Rust. Host-key pinning and the enrolment QR follow the format in
  herdr-mobile `docs/ENROLMENT-QR.md`, so the existing `herdr-mobile-enrol` works.
- **Rendering**: the core owns the VT state, and the native side draws the grid (iOS uses Core Text/Metal, Android uses Canvas). This keeps
  behaviour identical on both platforms.
- **Mosh licensing**: upstream mosh is GPLv3, which is a problem for the App Store. Write a **clean-room Rust SSP client** from the
  protocol, not an FFI wrapper around the C++ code. This is the largest technical risk, so it gets its own spike slice.

## Slices (stacked PRs, each on its predecessor; one collapse PR to main at the end)
| # | Slice | Done when |
|---|---|---|
| 0 | Repo scaffold: `git init`, Rust workspace, UniFFI, XcodeGen iOS shell, Gradle Android shell, CI (cargo test + both builds) | hello-from-Rust on both sims |
| 1 | `donut-ssh` + `donut-term` + native terminal view, key bar (esc/ctrl/tab/arrows/sticky mods), host list, key gen, host-key pin, QR enrolment | interactive shell on a Mac over Tailscale on both platforms |
| 2 | **Mosh spike → `donut-mosh`**: SSP, roaming, local echo prediction, resume after sleep | session survives Wi-Fi↔cell + 10 min background |
| 3 | `donut-hc` dashboard: Sessions list + status, Needs you (blocked agents), tap → opens mosh/SSH PTY running `hc attach <id>`; read-only Peek via `terminal.read` | tap blocked agent → in its terminal in <2 s |
| 4 | Port herdr-mobile niceties: Company view (OrgKit rules over `teams.json`), transcript bubbles, Face ID/biometric lock | parity checklist vs herdr-mobile tabs |
| 5 | Files: `donut-sftp` + iOS File Provider ext + Android DocumentsProvider; open/edit/save round-trip | edit a remote file from Files app / Android picker |
| 6 | Push: `notifier` daemon (launchd/systemd), `relay` worker, APNs + FCM, payload = counts + fixed text (no screen content), deep link to the agent | phone buzzes when an agent goes `blocked` |
| 7 | Voice dictation into the terminal (native speech APIs → paste), snippets, gestures (scroll, select, paste) | dictate a prompt into Claude |
| 8 | (blocked on frame spec) native framed `terminal.attach` instead of `hc attach` via PTY | — |

## Reuse
- Wire format and models: `herdr-mobile-land/Packages/HerdrKit/Sources/HcKit/{RPC,HcClient,EventSequencer}.swift`, `JSONCore` (key order matters)
- Org rules: `OrgKit` + `tools/golden.mjs` parity file (reuse it as the test oracle for the Rust/native port)
- Enrolment: `EnrolCore` / `herdr-mobile-enrol` as-is; server install pattern: `gate/install.sh`
- herdr-mobile `docs/DESIGN.md` §6 (UX) and §6.7 (push design) as the spec for slices 4 and 6

## Verification
- `cargo test` per crate. hc codec tests replay the recorded schema fixture and event fixtures, and mosh tests use a loopback
  `mosh-server`.
- E2E: a CI job starts sshd plus `mosh-server` in a container, and the core connects, runs a PTY, resizes and roams (UDP rebind).
- Device: both simulators run against Tyler's Mac over Tailscale, with `hc attach` into a live Claude session. Push is tested by forcing a
  `blocked` state (a permission prompt) and checking that the notification and its deep link arrive.
- Execution: since **ultracode** is on, slices 0–1 run first in one session (they set the shape). Slices 2, 5 and 6 can then
  fan out as parallel worktree agents, each against its own stacked branch.

## Needs Tyler (to file as to-dos at execution)
- Apple developer account, for APNs, the File Provider entitlement and TestFlight. Firebase project for FCM.
- Ask the herdr-core author for the framed-mode frame layout (unblocks slice 8, and herdr-mobile S8 too).
- A GitHub repo for donut.

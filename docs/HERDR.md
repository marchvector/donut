# herdr-app on the phone: Spaces, Agents, Tabs and Panes

The four herdr modules (#72 #73) mirror herdr-app's main-plus layout (nest-side's spaces and
agents, sheet-tabs and sheet-pane) from the host's hc. The shared logic is
`core/donut-herdr` (pure, no I/O); `core/donut-ffi/src/herdr.rs` runs it on the host's hc
connection as a `HerdrFeed` (`HcHub.herdr(observer)`); each app has one `HerdrController` per
host (iOS `Modules/Spaces/HerdrController.swift`, Android `modules/spaces/HerdrController.kt`).

## Rules

- **The layout is read-only from the phone.** No `doc.set`; tabs are never renamed, moved, closed
  or split. Selecting a space, tab or pane, folding, colours and zoom are phone-local (saved on the
  device per host, `herdr.local.<host id>`, never sent anywhere).
- **Two writes, both through hc:** a pin (`terminal.label`, `herdr.pinned=1`, removed with an
  empty value; herdr-app reads the same label) and a new tab (`terminal.run` with
  `herdr.space=<space>` and `herdr.tab=<new tb… id>` labels, `on` for another machine; herdr-app
  adopts it into the layout, and until then the phone shows it as a pending tab).
- **Host output is untrusted.** Docs, labels, git and the nest file are parsed strictly with
  caps (spaces, tabs, panes, depth, name and folder lengths, output bytes); ids must look like
  ids; control and bidi characters are stripped from every name shown; nothing remote is put in a
  shell string (git runs a fixed script with the folders as argv; over SSH each is single-quoted).

## Where the data comes from

| What | How |
|---|---|
| The host's layout | `doc.get {name: "herdr-app"}`, again on each `doc` event of a docs-only `events.subscribe {docs: ["herdr-app"]}` (polled every 15 s if that isn't available) |
| Other machines' layouts | `machine.list` (connected ones), `doc.get {name, on}` every 60 s; their ids carry a `machine/` prefix |
| Terminals, status, labels, `parent` | the hub's terminal table (hc's events) |
| Joining terminals to tabs | the doc's leaves (`content.terminal`); a terminal labelled `herdr.space` / `herdr.tab` that isn't in the doc yet shows as a pending tab |
| Helpers | hc's `parent` (a terminal an agent started), and `nest.parent` labels (`<address>` or `<address>@<created_ms>`) for nesting by hand; status rolls up to the parent |
| Git (repo, branch, ahead/behind) | `donut_herdr::git` script: over SSH for the host, `machine.exec` (argv) for others; cached 30 s |
| Nested spaces | `~/.herdr-nest.json` (`spaces: {child: parent}`, `represent`), read-only, 64 KiB cap |

## Tabs and Panes (#73)

Tabs: the selected space's strip (number, label, needs-you / done mark; past six tabs an
overflow menu), a space picker, New tab (the machine's shell) and New agent (Claude with a
prompt) into this space, and a pane switcher for a split tab when `split_panes` is on. Panes:
`single` shows one pane at a time with a switcher and a swipe, `split` stacks every pane of the
tab; each has a header (name, folder, status, zoom) over a peek of its screen (`terminal.read`,
capped, control and bidi characters dropped). Zoom opens the pane's terminal full screen.

## Settings (docs/MODULES.md)

`space_tabs` (click / always / off), `space_marks` (color / letter), `split_panes` (on / off),
`sort` (priority: needs you > done > working > idle, then the latest change; or grouped by
space), `helpers` (show / folded; a helper that needs you can't be folded away), `layout`
(split / single).

## Tests

- `cargo test -p donut-herdr`: doc parsing (live shape, remote prefix, hostile, caps), git and nest
  parsing (including the real script under `sh` and a real repo), prefs, the view (joins, tab
  lists, priority and space sorting, helpers and roll-up, manual nesting, folding, selection).
- `tools/testsshd` scenario `herdr-plus` and `src/fakes/herdr.rs`; `tests/herdr.rs` runs the app's
  `HerdrFeed` against it (spaces, git over SSH and `machine.exec`, nest file, agents, a pin round
  trip, a New tab adopted live), and against `herdr-broken` (a bad host doc, string, hostile and
  unreachable machine docs, a nest file that isn't JSON: reported, the rest still shown).
- UI: `HerdrPlus…` tests in both apps (`DONUT_SCENARIOS=herdr-plus`).

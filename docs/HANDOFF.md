# Handoff (2026-12-31)

State: stacked draft PRs #38 (slice-1) … #60 (slice-18-push-relay) on marchvector/donut, each on
its parent branch; main = the scaffold. Review as a chain, then collapse into one PR to main.
slice-15 store listings + screenshots (#57), slice-16 bundle id com.marchvector.donut (#58),
slice-17 store decisions (#59), slice-18 hosted push relay (#60).

## The modules stack (slices 25–33, local only)

donut is now a modular herdr remote modelled on herdr-app's `main-plus`
([MODULES.md](MODULES.md), [HERDR.md](HERDR.md)). One linear chain on top of
`slice-24-store-decisions-2`; nothing is pushed and no PR is open yet:

| Branch | Issue | What |
|---|---|---|
| `slice-25-remove-company` | #70 | the company / org view removed everywhere |
| `slice-26-modules` | #71 | registry, per-host settings, capability probe, the shells, Settings → Modules |
| `slice-27-spaces-agents` | #72 | Spaces and Agents from the herdr-app doc (`core/donut-herdr`) |
| `slice-28-tabs-panes` | #73 | Tabs and Panes |
| `slice-29-account` | #74 | Account (cswap) |
| `slice-30-files-changes` | #75 | Files and Changes on the working folder |
| `slice-31-work-github` | #76 | GitHub (gh GraphQL on the host) |
| `slice-32-work-jira` | #77 | Jira (twg on the host, read-only) |
| `slice-33-guided-setup` | #78 | Host setup from the phone |
| `slice-34-ipad-portrait` | – | iPad / tablet portrait: Work in a sheet, the host list steps aside |
| `slice-35-pane-focus` | – | a picked pane or agent is the focus for Files, Changes and Account |
| `slice-36-verify-and-store` | – | the compiled-only checks run on devices; store copy for the modular remote; goldens and store shots re-recorded |

Every new UI test passed on an iPhone 17 simulator and an Android API 37 emulator in the
integration run, except the items below. What's left:

- **Flaky:** iOS `testComposeSendsText`, Android `testInReposChangesKeepsAgentEdits` (each passed
  on rerun). The fake hc accepts only one events subscriber.
- **Unset:** `DEFAULT_RELAY_URL`, `DEFAULT_NOTIFIER_SOURCE`; no twg profile setting.
- **Store shots** show a host without a herdr-app layout. Adding one would turn Agents into herdr's
  list and hide Needs you, Kanban and Wall. Choosing a new shot list is the owner's call
  (`store/README.md`).

## slice-36-verify-and-store (2026-12-31)

What earlier slices only compiled, run on devices; the store copy; goldens and store shots.

- Run on devices: `testInModulesBareSpacesSaysWhyAndOffersSetUp` (both apps), the `side_panel`
  setting (new `SidePanelUITests` on a 1280x800 tablet display and its iPad twin
  `testInHerdrPlusSidePanelOffOpensFilesFromTheMenuOnIPad`), the iOS diff-hunk fix (new
  `testInChangesDiffDrawsEveryHunk`, both apps), and `setup#linux` / `#mac` / `#fail` on iOS.
- Fixed: iOS's module hint (`ModuleAvailability`) put its identifier on the warning icon, so
  VoiceOver and the test read "Warning" instead of why; it is now one element labelled with the
  hint.
- testsshd `changes`: `work/fresh` gains `long.txt`, edited at lines 3 and 28, so its diff has two
  hunks (`tests/worktree.rs` counts 3 files there).
- `scripts/store-screenshots.sh` takes `STORE_JOBS` (default 4) for its cargo and Gradle jobs.
- Store copy (`store/listing/*`, `review-notes.md`, `store/README.md`): the modular herdr remote,
  no company view; the iOS subtitle is now "herdr remote over SSH and mosh", so keywords drop
  `remote`.
- Mutation checks: with the old hunk-blind line ids the iOS hunk test fails; with `status.rs`
  ignoring `side_panel` Android `SidePanelUITests` fails.
- testsshd `store`: cswap (two accounts) and gh (two PRs, an issue) fixtures, so Account and
  GitHub are ready in the store shots and on the demo host. The store tests pick the phone's
  Agents tab first.
- Goldens re-recorded (`--clean`): iOS iPhone 17 Pro 172 (6 scenarios × 8 screens all passed),
  Android API 37 184. Store shots reshot on both platforms; `07-company.png` deleted.
- Run: iPhone 17 Pro changes 5/5, modules#bare 2/2, setup#linux 3/3, #mac 1/1, #fail 1/1,
  herdr-plus 5/5; iPad Pro 11 herdr-plus 6/6; Android API 37 changes 11, modules#bare 8,
  herdr-plus 13, all passed.

## slice-35-pane-focus (2026-12-31)

Picking a pane or an agent is the focus for Files, Changes and Account. Spec in
[MODULES.md](MODULES.md#the-shells) (Focus).

- Core (`donut-herdr`): `Prefs` gains `focus` (the agent picked) and `follow` (anything picked);
  every `select_*` sets `follow`, `focus_agent(address, space, tab, pane)` focuses an agent and
  selects where it lives, `prune` drops a focused agent that ended. `View.focused` is the picked
  agent while it is there, else the selected pane's terminal, else none.
  `donut-ffi`: `HerdrView.focused` and `HerdrPrefs.focusAgent(agent:)`.
- Apps: `HerdrController.syncFocus()` (both) hands `focused` to `WorkingFolder` and
  `AccountController` after every pick and feed change. Agents rows call `focusAgent`; a Panes
  header tap selects its pane (split layout had only zoom). Android gains
  `HerdrController.forgetAll()` for tests.
- testsshd: herdr-plus gains `cswap` (accounts #1 and #2; t1's session on the default, t3's pinned
  to #1) and `expect.accounts`, so Account is ready there.
- Tests: `focus_follows_the_picked_pane_or_agent` (core), `a_picked_pane_or_agent_is_the_focus_…`
  (testsshd over SSH: `focus_folder` and `claude_account_card` on the view's focus),
  `FocusUITests` on both apps. Mutation checks: with `View.focused` forced to none both Rust tests
  fail; with `focus_agent` not setting the focus the core test fails; with `syncFocus` not handing
  it on both UI tests fail.
- Run: iPhone 17 Pro herdr-plus 5/5; Android API 37 herdr-plus 12/12 (incl. the JVM tests the
  runner picks up).

## slice-34-ipad-portrait (2026-12-31)

The owner's call: on an iPad in portrait the Work panel opens in a sheet and never overlays the
centre column; landscape keeps three columns. Spec in [MODULES.md](MODULES.md#the-shells).

- Core: `donut_modules::{work_placement, hosts_beside_host}`, exported as
  `shellWorkPlacement(width:height:)` (a sheet when the shell is taller than wide or under 700
  points/dp) and `shellHostsBesideHost(width:height:)` (false in portrait).
- iOS: `WideShell` shows Work as an inspector column or, in portrait, a sheet from the toolbar's
  Work button (`shell.work.sheet`); turning to landscape puts an open sheet back in its column.
  `HostsScreen` drives the split view's column visibility: in portrait the host list shows while
  no host is open and collapses once one is (it covered the left column before).
- iOS fixes found on the iPad: the shell's column identifiers replaced every identifier inside
  them (`tabs.new`, `tabs.panes` read as `shell.column.center`), so the columns now `contain`
  their children; the tab strip's cell was a fixed 120 pt, which pushed its header (space picker,
  New) out of reach, and now takes the height it needs. `testInHerdrPlusTabStripAndPaneSwitcher`
  taps the Panes segment only where there is one (a phone).
- Android: in portrait `TwoPanes` gives an open host's modules the whole width (no hosts pane;
  Back returns to it), and `WideHostShell` opens Work in a `ModalBottomSheet`
  (`shell.work.sheet`) instead of a column.
- Tests: `testInHerdrPlusWorkOpensAsSheetInPortraitOnIPad` (iOS, iPad only) and
  `TabletPortraitUITests` (Android, `wm size` 800x1280 then 1280x800); each fails with the
  placement forced to a column. `cargo test -p donut-modules work_is_a_sheet…`.
- Run: herdr-plus on an iPad Pro 11" (M5) in portrait: 5/5 (all 4 herdr-plus tests failed before;
  the handoff said 3). Android API 37 emulator, herdr-plus: 11/11.

## slice-33-guided-setup (#78, 2026-12-30)

Host setup runs the probe's setup actions from the phone; the spec is in
[MODULES.md](MODULES.md#guided-host-setup-78).

- Core:
  - `donut_modules::setup` holds the plans, input checks, suggestions and the output filter;
  - `donut-ffi/src/setup.rs` adds `setupPlan`, `setupCheckInputs`, `setupSuggestions` and
    `SshSession.runSetupStep` with a `SetupObserver`.
  - Actions: install gh / git, gh device-code login, the Jira login (`~/.config/donut/jira.env`,
    mode 600), and installing or starting the notifier (launchd / systemd user unit, relay mode).
  - The probe now counts `jira.env` as a twg login.
- testsshd: `fakes/setup.rs` answers every step (scenario field `setup`: ok, fail, sudo-password,
  expired, hostile) and checks a step's stdin. A finished setup changes later probes. The new
  `setup` scenario has `#linux`, `#mac`, `#fail` and `#locked` (keychain locked, hostile output;
  Rust tests only).
- Apps: `Modules/Setup/` (iOS) and `modules/setup/` (Android) hold the list, the flow (exact
  commands, a confirm, a second confirm for sudo, streamed output, the device code, the result,
  the re-check) and `SetupRun`. `ModulesController.session` exposes the hub's SSH connection.
- **Not run (no devices):** `SetupUITests` on both apps only type-check and compile.
- **Open:**
  - set `DEFAULT_RELAY_URL` once the relay is deployed, and `DEFAULT_NOTIFIER_SOURCE` once the
    notifier is published.
- The Jira module's `TWG_COMMAND` reads `jira.env` as data (the three `TWG_` keys, never
  sourced), so a login made here reaches twg.

## slice-32-work-jira (#77, 2026-12-30)

The Jira module, on top of slice 31. It is read-only. The spec is in [MODULES.md](MODULES.md#the-work-modules).

- Core:
  - `donut_modules::jira` holds the fixed `TWG_COMMAND`. It takes argv on stdin and runs twg in
    the login shell, with a `~/.local/bin` fallback.
  - The mod's argv allow-list (`is_read_argv`: only `jira workitem query` and `get`).
  - The views' JQL, and search by key, JQL or text.
  - Strict parsing of twg's answers, and its problems (missing, signed out, needs an upgrade).
  - Status groups in working order, and the agent line.
  - The Jira `scope` setting gains `all`; there is a new `projects` list setting (project keys).
  - `donut-ffi/src/work_jira.rs` adds `SshSession.jiraIssues`. It pages to 100 and groups the
    issues.
- testsshd: `fakes/jira.rs` answers `TWG_COMMAND` from `work.jira` fixtures. It pages, filters by
  the JQL's scope, prints login-shell noise, and refuses anything that isn't a read. The `work`
  scenario's `#ready`, `#relocked` and `#hostile` hosts gained Jira. `tests/work.rs` covers it end
  to end.
- Apps: the Jira module (`Modules/WorkJira/`, `modules/workjira/`). It has Mine, Sprint and All,
  search, folding status groups, open, and Send to agent. It reuses slice 31's Work pieces.
- Shared files touched, beyond slice 31's: the registry (the Jira settings and the project-key list
  item), `fakes/mod.rs` and `fakes/work.rs` (one line each), and `donut-ffi/src/lib.rs`.
- Not done: a twg profile setting. The core takes a profile and checks it, but no setting feeds
  one yet, so twg's default profile is used.
- **Not run (no devices):** the Jira `WorkUITests` on both apps only type-check and compile.

## slice-31-work-github (#76, 2026-12-30)

The GitHub module, from herdr-app's github mod. The spec is in [MODULES.md](MODULES.md#the-work-modules).

- Core:
  - `donut_modules::{work, github}` hold the fixed `GH_COMMAND` (`gh api graphql --input -`, with
    the request on stdin), the frame parser and the cleaning, the search strings (Mine, Watched,
    text, a repo, `repo#12`), strict parsing of PRs, issues and a PR's details, and the agent lines.
  - A new **list** setting kind: GitHub's `watch` (repos).
  - `donut-ffi/src/work.rs`: `SshSession.githubSearch` and `githubPr`. Setup trouble comes back as
    `WorkProblem` (missing, signed out, keychain locked, no repos, failed).
- testsshd:
  - `fakes/github.rs` answers `GH_COMMAND` from a scenario's new `work.github` fixtures. It reads
    stdin through the new `fakes::stdin_fake` hook.
  - The new `work` scenario has `#ready`, `#relocked`, `#locked`, `#hostile` and `#empty`.
  - `tests/work.rs` runs the app's core over SSH against it.
- Apps: the GitHub module (`Modules/WorkGithub/` on iOS, `modules/workgithub/` on Android) and
  the shared Work pieces (`Modules/Work/`, `modules/work/`): Send to agent, problem views, colours.
  Settings → Modules edits list settings.
- Shared files touched: the registry, settings, the FFI `SettingKind`, each app's
  `ModulesController` (a `session` accessor) and `ModulesScreen` (the list field), testsshd's
  `main.rs` (the stdin-fake hook), `scenario.rs` (the `work` field) and `fakes/mod.rs`. In
  `ModulesUITests`, the default host's Work check now looks for `work.unavailable.work-github`.
- **Not run (no devices):** `WorkUITests` on both apps only type-check and compile.

## slice-30-files-changes (#75, 2026-12-30)

Files and Changes modules, spec in [MODULES.md](MODULES.md#files-and-changes-75).

- Core (`donut-ffi`): `worktree.rs` (`HostGit`: status with numstat, a file's diff, commit; one
  fixed command, everything variable on stdin; strict bounded parsing; `worktreeMark`) and
  `folders.rs` (`HcHub.workingFolders()` from the table and the herdr-app doc, `focusFolder`).
- Apps: both modules replace their placeholders. iOS keeps per-host `WorkingFolder` and
  `WorktreeController`; `FilesController.git()` and Android `HubController.openGit()` hand out
  `HostGit`. `DiffView` (iOS) and `DiffScreen` (Android) take any loader now.
- testsshd: `fakes/worktree.rs` runs the real script against sandbox repos only; the new `changes`
  scenario and `expect.worktree`.
- **Not run (no devices in this slice):** `FilesChangesUITests` on both apps only compile.
  Focus is not wired yet (see the stack's What's left above): nothing sets
  `WorkingFolder.focused`, so the modules follow the first space's agent.

## slice-29-account (#74, 2026-12-30)

The Account module, from herdr-app's cswap mod; the spec is in [MODULES.md](MODULES.md#account-74).

- Core: `donut_modules::account` has the fixed accounts script (`cswap list --json`, the process
  tree, hc's terminal pids and the Claude session records), its strict parser, the card decision
  and `cswap switch <n>`. `donut-ffi` exports `SshSession.claudeAccounts()`,
  `switchClaudeAccount(number:)`, `claudeAccountCard(...)` and `claudeAccountsPollMs()`.
- Apps: `Modules/Account/` (iOS) and `modules/account/` (Android) replace the placeholder: the
  card (session|local), the accounts with every limit, and Make default behind a confirm. Polled
  every minute while visible. `ModulesController.session` (both apps) exposes the host's SSH
  connection to modules.
- testsshd: `fakes/cswap.rs` and the `account` scenario (`#ready`, `#none`, `#hostile`, `#broken`,
  `#switch-fails`); `expect.accounts` is checked for every scenario; `tests/account.rs` runs the
  real FFI over SSH.
- **Not run (no devices):** `AccountUITests` on both apps only type-check and compile.
- Not done: other herdr machines' accounts (`machine.exec {on}`); nothing sets the focused
  terminal yet except tapping a session in the accounts list (the Panes slice should set
  `AccountController.focused`).

## slice-28-tabs-panes (#73, 2026-12-30)

Tabs and Panes (herdr-app's sheet-tabs and sheet-pane); the spec is in
[HERDR.md](HERDR.md#tabs-and-panes-73).

- Core: `donut-herdr` builds the selected space's tab strip and its panes from the split tree;
  `HerdrFeed` adds the pane peek (`terminal.read`, capped and cleaned) and `newTab` (the
  machine's shell, or Claude with a prompt) through `terminal.run` with the space's
  `herdr.space` / `herdr.tab` labels. Selection and zoom are phone-local prefs.
- Apps: `Modules/Tabs/`, `Modules/Panes/` (Android `modules/tabs/`, `modules/panes/`): the strip
  (overflow past six), a space picker, New tab / New agent, a pane switcher when `split_panes` is
  on; Panes one at a time (switcher, swipe) or stacked per `layout`, zoom opens the terminal.
  Both show the module's hint and Set up when the host can't show them.
- Fixed on device: Android's swipe read the first panes, not the current ones; iOS reopened a
  zoomed terminal on relaunch.
- Nothing renames, moves, closes or splits a tab.

## slice-27-spaces-agents (#72, 2026-12-30)

Spaces and Agents from herdr-app's layout (nest-side); the spec is [HERDR.md](HERDR.md).

- Core: the new `core/donut-herdr` crate (sans IO) parses the `herdr-app` doc (spaces, tabs, the
  split tree; other machines' docs with `machine/` ids), joins hc's terminals by `herdr.space` /
  `herdr.tab`, builds helper trees from hc's `parent` and `nest.parent` with status roll-up,
  sorts by priority or space, reads git info and `~/.herdr-nest.json` (read-only, capped, argv
  only) and keeps the phone-local prefs (colours, folds, selection). donut-hc parses `parent`.
  `donut-ffi/src/herdr.rs` runs it as `HcHub.herdr(observer)` → `HerdrFeed` with a docs-only
  subscription (polled when that goes silent), pins through `terminal.label` and starts labelled
  tabs with `terminal.run`. No `doc.set` anywhere.
- testsshd: `fakes/herdr.rs`, the `herdr-plus` and `herdr-broken` scenarios, `expect.herdr`, and
  `tests/herdr.rs` driving the feed end to end.
- Apps: `Modules/Spaces/` (`HerdrController`, `SpacesModule`) and `Modules/Agents/` (Android
  `modules/spaces/`, `modules/agents/`). Agents is the herdr list when the probe saw a herdr-app
  doc, else the older host screen. The four herdr modules show the module's hint and Set up
  when the host can't show them (`HerdrNotice(…, ctx)`).
- Fixed on device: blank Agents rows (ids repeated across groups), a pin that showed only after
  leaving the screen, and a module setting that showed only after reopening Settings.

## slice-26-modules (#71, 2026-12-30)

The foundation every later slice plugs into; the full spec is [MODULES.md](MODULES.md).

- Core: the new `core/donut-modules` crate has:
  - the registry: spaces, agents, tabs, panes, account, files, changes, work-github, work-jira and
    setup, with their settings mirroring main-plus and the capabilities each needs;
  - per-host settings JSON that migrates from nothing;
  - the capability probe: one fixed, bounded script, a strict parser and facts cached with a
    timestamp;
  - availability: on and capabilities met, with the hint and the setup action id;
  - the shell plan.
  `donut-ffi` exports `HostModules`, `moduleRegistry()` and `SshSession.probeHost()`.
- testsshd: `fakes/probe.rs` answers the probe from a scenario's new `capabilities` field (gh
  `locked`, `cut_after`, `raw`, …). The new `modules` scenario has `#full`, `#bare`, `#locked`,
  `#hostile` and `#partial`, and `expect.modules` is checked for every scenario.
- Apps: a host opens in the modules shell.
  - Phone: a bottom bar with Spaces · Agents · Work · More.
  - iPad / large Android: main-plus's three columns.
  - Settings → Modules has switches, settings, greyed modules with hints, Set up, drag to reorder,
    the probe's facts and Check again.
  - Every module is a placeholder in its own file. Agents is the old host screen, so everything
    stays reachable.
  - Host records gained `modules` and `facts`, both optional.
- **Not run (no devices in this slice):** the new UI tests (`ModulesUITests` on both apps) only
  type-check and compile. Every existing host-screen golden now has the bottom bar or the columns.
  The dashboard screenshot goldens (iOS and Android) and the store shots need re-recording before
  `--snapshots` passes.

## slice-25-remove-company (#70, 2026-12-30)

donut is becoming a modular herdr remote app modelled on herdr-app's `main-plus` layout; the
company / org view is not part of it, so this slice removes it everywhere:

- Core: the `donut-org` crate, `HcHub.org()` / `HcHub.spend()` and their records, the `teams`
  built-in layout and `group_by: team` (a user layout asking for it is now refused as an unknown
  `group_by`; `label:<key>` grouping still works on herdr-teams labels such as `team.company`).
- Apps: iOS `Company/` (CompanyScreen, SpendScreen, CompanyRoot), Android `CompanyScreen.kt` /
  `SpendScreen.kt`, the host screen's Company and Spend rows, the `company` route (an old
  `donut://host/<id>/company` link now opens the host on both), the iOS palette entry.
- Tests: the teams.json / spend.json files, the `spend` and `deep-org` generators and the
  `teams` / `spend` / `members` / `companies` / `max_depth` / `teams_depth` expect keys; the
  `teams_spend` fuzz target and corpus; company and spend UI tests, snapshot tests and their 80
  goldens; the store `07-company` shot. Tests that only used Company as "some other screen" now
  use Files, Forwards or Layouts.
- Kept: every layout (Kanban, Wall, Repo, Fleet, Focus and user layouts; none needed the org),
  the `big-org` scenario under its old name (60 agents and its label layouts feed the
  dashboard, Kanban and Wall goldens) and its `team.*` hc labels.
- Store: copy no longer mentions the company view; the committed screenshots were not reshot,
  see `store/README.md` for the stale ones.

## Where things are
- slice-11-features: issues #2-#8, #11-#13, #15, #16.
- slice-12-testing: testing issues #17-#28 (scenarios, fleet mocks, udp-chaos, golden replays, skew,
  hostile, network, push/state, lifecycle/visual, nightly).
- slice-13-ipad-android: the iPad / iPhone SE fixes, terminal goldens that follow the grid down to
  the key bar, and the `android-tests` branch merged in (#29: the first Android build, 47 Compose UI
  tests against testsshd, 7 Android app bugs fixed, one of them in the shared mosh core).

Verified on this branch after the merge (2026-12-03):

| Suite | Result |
|---|---|
| `cargo test --workspace`, `cargo clippy --workspace --tests` | green, 0 warnings |
| `swift-smoke.sh`, `swift-state-tests.sh`, `ios-typecheck.sh` | green |
| iPhone 17 Pro, `default` | 45 passed, 45 skipped (the earlier `default` + `--fleet` run: 54 passed, testAccessibilityAudit failed once under load and passed on rerun) |
| iPhone 17 Pro, the other 18 shipped scenarios (incl. chaos-lossy / chaos-blackout) | all passed (66 tests) |
| iPhone SE and iPad Pro 13, `default` + `--fleet` | 39/39 each (screenshot tests skip: no goldens for them) |
| Android emulator (API 37), 10 scenarios + `--fleet` | 47/47, twice |

The one failure the merge run found was the test fixture, not an app: testsshd keyed its generated
spend.json in UTC days while the apps sum local days, so after 16:00 PST the Spend screenshot showed
half the 7-day total. Fixed in testsshd with a test; no golden re-recorded.

Test-quality pass (2026-12-03, after the merge): 36 review findings addressed in 9a85024, 54629a1,
954a884 and later. What changed: tests that passed without running now fail, mosh tests fail without
mosh-server, every scenario `expect` key is checked, goldens carry columns and scrollback, iOS gained
scenario, fleet, hostile and iPad UI tests, and the runners fail a run where no test ran. App bugs
fixed along the way: an iOS host couldn't be deleted, a newline in a file name hid the rest of it on
iOS, and an agent with an unusable session label was offered Chat. Open items are in docs/TESTING.md
under known gaps.

## slice-14-android-parity (2026-12-04)

Merged one at a time (`--no-ff`, each branch's fix tip): android/deeplinks (#30), android/push
(#31), android/chat (#32), android/tablet (#33), android/qr-clip (#34 #35), android/share (#36),
android/documents (#37), android/tests (#29). How the overlaps were resolved:

- One full-screen chat (#32's `ChatScreen`) serves an agent row, a push's tap, `ChatRoute` and a
  `donut://…/chat/<address>` link (the link opened a peek sheet before; iOS opens ChatView).
  `ChatRoute.from` takes push's tap action too; `Push.target` is `ChatRoute.target`.
- Navigation lives in #33's `WindowModel`: links (`openLink`), chats (`openChat`, `chat`,
  `chatTap`) and a link's host screen (`hostEntry`) included, so they survive a fold or recreate.
  The chat is movable content; in two panes it sits beside the host's agents.
- MainActivity stays `singleTask` (#30) with the tablet's `configChanges`, and no longer calls
  `setIntent` in `onNewIntent` (a tap or link is taken once; the test runner tracked the activity
  by its intent and lost it).
- AppLock keeps both test hooks: `MANUAL_LOCK` (#30) and `TEST_LOCKED` (#36); `DocumentsGate`
  follows every lock change (#37).

App bugs the emulator runs found and fixed (03a90e8, 4732b35): the keyboard stayed up after
leaving the terminal (it covered Files and swallowed its first Back); a resize crashed measuring a
negative-width pane (two panes are now decided by the layout's own constraints); the session chips
vanished in any landscape window with the keyboard up (now only in a short one); one-tap answers
were 42 dp touch targets (now 48); the share sheet couldn't reach Send over the keyboard (it
scrolls now); a removed agent's chat waited for its next refresh to say so; in a light system
theme the status bar's clock and battery were dark on donut's dark background (both activities now
ask for light system-bar icons, `SystemBarStyle.dark`).

Resource limits for local runs: `android/gradle.properties` caps Gradle at 4 workers and 2 GB, and
`scripts/loadguard.sh [max-load] [min-free-%]` blocks until the Mac is quiet enough for the next
heavy step (run one emulator scenario per invocation behind it).

Verified on this branch (2026-12-04):

| Suite | Result |
|---|---|
| `cargo test --workspace`, `cargo clippy --workspace --tests` | green, 0 warnings |
| `swift-smoke.sh`, `ios-typecheck.sh` | green |
| iPhone 17 Pro, `default` + `--fleet` | 54 passed, 1 failed under load (testAccessibilityAudit waiting on Spend, with the emulator recording goldens beside it); passed on its own rerun |
| Android emulator (API 37), all 19 scenarios + `--fleet` | run 1 (before the last fixes) found the bugs above; run 2: every scenario green (default + fleet 108, empty 8, hostile 14, removed 9, the rest 7 each); multi-host#beta failed once under load (its agents not listed within 15 s) and passed on its own rerun |
| Android screenshot goldens | re-recorded after the status-bar fix (224, light ones looked at), then `--snapshots` 60/60 green across the six snapshot scenarios; big-org's wall timed out once while recording (cards still loading) and recorded on a rerun |

## Next, in order
1. Review the two test-acceptance changes in dfee8f4 (contrast findings overridden when the
   screenshot's own pixels measure at least 4.5:1, and the notifier change) before landing.
2. Android: real FCM delivery waits on the Firebase project (#2920); still missing are the IPv6
   fleet server and right-to-left. Meta chords (Meta+1, Meta+K) never reach the app on Android 16+,
   so hardware-keyboard users there get Ctrl+Shift only.
3. Goldens for the iPhone SE and iPad (the screenshot tests skip devices with no folder).
4. Native hc attach (slice 8) still waits on the frame-layout spec (#2919).
5. Collapse the stack into one PR against main once push access lands (#2921).

Blocked on the user: #2921 (push access), #2963 (Apple migration), #2919 (hc frame spec).

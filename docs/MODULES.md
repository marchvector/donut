# Modules

donut is a modular herdr remote, modelled on herdr-app's `main-plus` layout. Every part of a
host's screen is a **module** a person can turn on or off and configure, per host. A module only
works when the host has what it needs. A **capability probe** finds that out on every connect. A
module that can't work is shown greyed with a hint, and with a Set up action where one exists
(#71).

```
registry (core) ──┐
per-host settings ├─► HostModules ──► statuses (Off / Ready / Unavailable / Checking, hint, setup)
probe facts ──────┘                └─► shell plan (phone tabs, wide columns)
```

All of the decisions live in Rust (`core/donut-modules`, exported by `core/donut-ffi/src/modules.rs`).
Both apps render what the core hands them, so a module behaves the same on iOS and Android.

## Modules

| id | Title | Needs | Phone | Wide | Settings (main-plus option) |
|---|---|---|---|---|---|
| `spaces` | Spaces | hc, `doc.get`, a `herdr-app` doc | Spaces | left | `space_tabs` click\|always\|off (click), `space_marks` color\|letter (color) |
| `agents` | Agents | hc | Agents | left | `sort` priority\|space (priority), `helpers` show\|folded (show) |
| `tabs` | Tabs | as spaces | Spaces | centre | `split_panes` switch (on) |
| `panes` | Panes | as spaces | Spaces | centre | `layout` split\|single (split) |
| `account` | Account | cswap | More | left | `account_card` session\|local (session). main-plus's `off` is the module's own switch |
| `files` | Files | nothing (SFTP) | More | side | `hidden` (off), `side_panel` (on) |
| `changes` | Changes | git | More | side | `side_panel` (on) |
| `work-github` | GitHub | gh, `gh auth status` ok | Work | right | `show` both\|prs\|issues (both), `watch` the watched repos (none). main-plus's `github_panel` is the module's switch |
| `work-jira` | Jira | twg, a twg login | Work | right | `scope` mine\|sprint\|all (mine): the view it opens on, `projects` the Sprint view's project keys (none: every open sprint) |
| `setup` | Host setup | nothing | More | menu | none |

Every module is on by default. The ids are stable: they are stored on phones and used in tests.
The order is the person's (drag in Settings → Modules). It orders each phone tab, the More list and
each column.

## The shells

- **Phone**: a bottom bar with Spaces · Agents · Work · More. A tab shows only while it holds a
  module that is on. More is always there: it holds Files, Changes, Account and Host setup, the
  host's own tools (Shell, the old host screen, Port forwards), and Settings → Modules. A tab with
  several modules gets a segmented switch at the top (Spaces · Tabs · Panes, GitHub · Jira). A tab
  whose modules are all unavailable is greyed but still opens, so it can say why. A host opens on
  Agents.
- **iPad / large Android** (iOS regular width; Android `isWide`): main-plus's three columns:
  - the left sidebar: spaces, agents and the account card;
  - the centre: the tab strip and the pane, with Files or Changes opened beside it from the toolbar
    (a module whose `side_panel` is off opens as a sheet from the menu instead; the core's shell
    plan moves it from `side` to `menu`, so both apps follow);
  - the right: the Work panel, a column in landscape (an inspector on iOS). **In portrait** it
    opens in a sheet from the toolbar's Work button instead (a bottom sheet on Android), so it
    never covers or squeezes the centre column. The core decides (`shellWorkPlacement(width,
    height)`: a sheet when the shell is taller than wide or under 700 points/dp wide), so both
    apps agree.
  The menu holds Host setup, any side module with `side_panel` off, and Modules….
  In portrait the app's own host list steps aside once a host is open (`shellHostsBesideHost`):
  the iPad's host sidebar collapses (its button brings it back), and Android shows the host's
  modules full width instead of beside the hosts pane (Back returns to the list). Landscape keeps
  both.
- **Agents** is nest-side's agents list when the host has a herdr-app layout (#72,
  [HERDR.md](HERDR.md)); without one it is the older host screen, so Needs you, start agent,
  layouts, focus, chat, shell, files and forwards stay reachable. Either way the list ends with
  Host tools (the older screen), and More has it too. Hosts, terminal, files, focus, palette, push
  and lock are untouched.
- **Spaces, Agents, Tabs and Panes say why** when the host can't show them: the module's hint
  and its Set up action replace the "Connecting to hc…" line (`HerdrNotice` with the module's
  context).

Layout structure is read-only from the phone. Selecting, focusing and zooming are phone-local.

**Focus** (slice 35). Picking a pane (Panes' header or switcher, Tabs' pane switcher, a pane row in
Spaces), a tab or space, or an agent in Agents makes it the **focused terminal**. The core decides
which terminal that is (`HerdrView.focused`): the agent picked in Agents while it is there
(`HerdrPrefs.focusAgent(agent)` also selects its space, tab and pane, so Tabs and Panes follow),
else the selected pane's terminal; nothing before the first pick. `HerdrController.syncFocus()`
(both apps) hands it to Files and Changes (`WorkingFolder`) and Account (`AccountController`) when
it changes. A folder picked in Files or a session tapped in Account's list holds until the next
pick. The pick is saved with the other phone-local choices (`focus`, `follow`), and a focused agent
that ends falls back to the selected pane.
Starting an agent (`terminal.run` with `herdr.space` / `herdr.tab` labels) is allowed. Renaming,
moving, closing or splitting a tab, and `doc.set`, are not.

## Spaces, Agents, Tabs and Panes (#72 #73)

nest-side's spaces and agents and herdr-app's sheet-tabs and sheet-pane, from the host's
`herdr-app` doc and hc's terminals. The full spec (data sources, the read-only rule, the two
writes: a `herdr.pinned` label and a labelled `terminal.run`) is [HERDR.md](HERDR.md). Their
settings: `space_tabs` and `space_marks` (Spaces), `sort` and `helpers` (Agents), `split_panes`
(Tabs; also lists a split tab's panes under it in Spaces), `layout` (Panes). Selection, folds,
colours and zoom are phone-local.

## Account (#74)

The account card from herdr-app's cswap mod. `SshSession.claudeAccounts()` runs one fixed script
(`donut_modules::account::ACCOUNTS_COMMAND`, 45 s, 2 MiB) printing `@@`-marked sections:

| Section | What |
|---|---|
| `@@LIST` / `@@NOCSWAP` | `cswap list --json` (256 KiB), or no cswap on PATH |
| `@@PS` | `ps -A -o pid= -o ppid=`: the process tree |
| `@@TERMS` | hc's `terminal.list` over `hc connect`: each terminal's shell pid and foreground pid |
| `@@REC default` / `@@REC pinned <n>` | one Claude Code session record (16 KiB, at most 400): `~/.claude/sessions/*.json`, or one under a `cswap run <n>` profile. The script classifies the folder itself, so the profile path (which names an email) never leaves the host |
| `@@END` | the end (anything missing after a cut-short answer stays unknown) |

A live record (its pid is in the tree) is walked up to 40 parents to a terminal's pid, which gives
the hc address. A session uses the default login, or account n when pinned. The parser keeps only
the first `LIST`, `PS` and `TERMS` (they come before the records, so a record can't forge them),
reads the JSON strictly (account numbers 1–99999, once each; percents clamped; RFC 3339 times or
nothing), and cleans and caps every string. `usage` falls back to `lastGoodUsage`
(`usageIsLastGood`) when a reading failed.

- **Card** (`claudeAccountCard(accounts, mode, focused)`): `account_card = session` shows the
  focused terminal's session account (title "This session", and "pinned by cswap run · default is
  #n" when it differs); otherwise, or with nothing focused, the host's default login. The focus is
  phone-local: `AccountController.focused` (both apps), set by picking a pane or agent (Focus, under the shells) or by tapping a session in the accounts
  list. main-plus's `off` is the module's switch.
- **Accounts**: every account's 5-hour, 7-day and per-model limits, resets ("4h 24m"), pace (used
  up, runs out in…, ahead of pace, will last) with steady use's tick, plan and its problems, the
  sign-in's expiry and the sessions on it. A phone shows the card and the accounts on the page; a
  column opens them in a sheet from the card.
- **Make default** asks first, then runs `cswap switch <n> --json` (a `u32`, never host text;
  60 s), and reads the accounts again. Its status comes back as the last `@@EXIT <code>` line; a
  failure shows cswap's JSON `error` or its last line.
- **Polling**: `AccountController.of(host)` reads on appear and every 60 s
  (`claudeAccountsPollMs()`) while a card is on screen, and stops when none is.
- The host only: other herdr machines' accounts (`machine.exec {on}`) are not read yet.

## Per-host settings

The apps keep `HostModules.settingsJson()` in the host's saved record: iOS `Host.modules`,
Android `Host.modules`, in the existing per-host store. Only what the person chose is stored.
That way a later default reaches everyone who never touched the setting, and a module added later
shows up with its own default:

```json
{"version": 1, "order": ["agents", "spaces"], "modules": {"spaces": {"enabled": false, "settings": {"space_tabs": "always"}}}}
```

A host saved before modules has none, which reads as the defaults (migration from nothing).
Reading is forgiving about shape and strict about content:

- garbage, a non-object or anything over 64 KiB reads as the defaults;
- unknown module ids, unknown keys and values a setting doesn't take are dropped;
- a newer version's blob is read for the fields this version knows.

A **list** setting (`SettingKind.list`: GitHub's watched repos, Jira's sprint projects) is one
string of names separated by commas. The core splits it on commas, spaces and newlines, checks every
item (`owner/name` for a repo, `ABC` for a project key, stored upper-case), drops duplicates and stores it joined with `", "`. A list with one bad item is refused
whole, so the field keeps the person's text, marked, until it's fixed. `workList(value)` splits it
for the apps.

## The capability probe

`SshSession.probeHost()` runs one fixed script (`donut_modules::PROBE_COMMAND`) on the host's SSH
connection: the hub's connection, right after it connects, so a host without hc is probed too.
It is bounded: a 20 s timeout and 64 KiB of output. Facts it didn't reach stay **unknown**, which
is not the same as missing. The script prints `key=value` lines between `donut-probe 1` and `end`:

| Key | Values | How |
|---|---|---|
| `os`, `pm` | `uname -s`; brew, apt, dnf, yum, pacman, apk, none | first package manager found |
| `hc`, `hc_version`, `hc_methods`, `hc_events_docs` | yes/no, `hc --version`, method names, yes/no | `hc schema` (methods with a dot; `docs` is events.subscribe's) |
| `herdr_app_doc` | yes/no | `doc.get {name: "herdr-app"}` over `hc connect`, only `"value": {` is looked at |
| `git`, `cswap`, `claude` | yes/no | on PATH (claude also `~/.claude/local/claude`) |
| `notifier` | running, installed, no | `pgrep -x donut-notifier`, then PATH |
| `keychain` | locked, unlocked (macOS only) | `security show-keychain-info` |
| `gh`, `gh_auth` | yes/no; ok, logged-out, locked | `gh auth status`; `locked` when it fails and the keychain is locked, or its error names a locked keychain or an unreachable secret service |
| `twg`, `twg_auth` | yes/no; ok, logged-out | in a login shell (`$SHELL -lc`): `twg auth profile list -o json` lists a profile |

PATH is hc's usual homes plus whatever the login shell's PATH adds. Every CLI gets `</dev/null`.
The slow, network-bound checks (gh, twg) come last, so a probe cut short still reports the rest.

**Security.** The command is a constant, and nothing is ever interpolated into it. It is
`sh -c '<script>'` with no single quote inside (a test checks this). The script prints only
enumerated words plus three short strings, never a CLI's raw output, so no token, account or path
leaves the host. The output is still untrusted. `parse_probe`:

- skips anything before the header;
- caps bytes, lines and line length;
- strips terminal escapes (CSI, OSC), control, bidi and zero-width characters;
- accepts only known keys with known values (versions from a small character set, method names
  `area.verb`);
- keeps the first value of a key;
- drops facts a missing tool can't have.

Cached facts read back from the store are cleaned again.

**Caching.** The apps keep `factsJson()` in the host's record (`Host.facts`) with its timestamp.
A host shows its cached facts at once. `probeDue(now)` is true:

- with no facts;
- after 15 minutes;
- after a probe that was cut short;
- after the clock went back.

While connected, the apps check every 5 minutes and re-probe in the background when it is due.
Settings → Modules also has Check again.

**Availability.** `status.available` is true when the module is on and every capability it needs
is met. A module gates its live data on it. The first unmet capability gives the hint and the setup
action:

| Setup action | When |
|---|---|
| `install-hc` | no hc |
| `update-hc` | hc lacks `doc.get`, `machine.exec` or events docs |
| `install-git` | no git |
| `install-gh` | no gh |
| `gh-login` | gh is not signed in |
| `unlock-keychain` | gh's login is in a locked keychain |
| `install-twg` | no twg |
| `twg-login` | twg is not signed in |
| `install-claude` | no Claude Code |
| `install-notifier` | no notifier |
| `start-notifier` | the notifier is installed but not running |

There is no action for a missing herdr-app doc or for cswap. Set up opens Host setup on that
action (below).

## Guided host setup (#78)

Host setup (the `setup` module, and every Set up button) runs the setup actions from the phone.
Plans live in Rust (`donut_modules::setup`), so both apps run the same commands:

| Action | What runs on the host | Inputs |
|---|---|---|
| `install-gh`, `install-git` | the probe's package manager: `brew install`; or `sudo -n` with apt-get (update, then install), dnf, yum, pacman (`github-cli`) or apk (`github-cli`) | none |
| `gh-login` | `gh auth login --hostname github.com --git-protocol https --web` (device code; `GH_BROWSER=true`, so nothing opens on the host) | none |
| `twg-login` (Jira) | writes `~/.config/donut/jira.env` (`TWG_SITE`, `TWG_USER`, `TWG_TOKEN`) under umask 077, mode 600, swapped in whole | site, email, API token |
| `install-notifier` | `cargo install --locked --root ~/.local --git <source> donut-notifier`, then the next two steps | notifier source (https git URL), relay URL |
| `start-notifier` | relay mode's `~/.config/donut/notifier.toml` (an existing one, relay or direct, is kept), then a launchd agent (macOS, notifier/launchd's plist) or a systemd user unit (Linux), started and checked | relay URL (optional when a config exists) |

Every other action (`install-hc`, `update-hc`, `unlock-keychain`, `install-twg`,
`install-claude`) says what to do by hand. The Jira module reads `jira.env` before it runs twg:
as data, never sourced, taking only the `TWG_SITE`, `TWG_USER` and `TWG_TOKEN` lines into twg's
environment. The probe counts the file as a twg login.

The flow:

1. Host setup lists each action the unavailable modules name once, with the modules waiting on it,
   and then the notifier when it isn't running (`setupSuggestions`).
2. The flow shows every step's **exact command** (what is sent, word for word) and its inputs.
   The token is a secure field.
3. Run checks the inputs in the core, then asks to confirm, showing the commands again.
4. A plan with sudo asks a **second** time. sudo is only ever `sudo -n`. donut never asks for a
   password or sends one. If sudo wants a password, the step fails, says so, and offers to copy the
   command for the host's Shell.
5. Steps run in order over the hub's SSH connection, and the run stops at the first one that
   fails. Output streams in line by line. A device code is shown big, with Copy and Open GitHub,
   which always opens `https://github.com/login/device`.
6. Secret inputs are cleared when the run ends or the screen closes. Nothing is stored.
7. The host is checked again, and the result says what is next.

Setup is only offered on a **full-shell key**: a gate key (hc-gate) refuses `sh -c`, so its host
never answers the probe, and with no facts a plan has no steps, only the explanation.

**Security.**

- Every command is a constant, or a constant chosen by an enumerated fact (the package manager,
  the OS). Each is `sh -c '<script>'` with no single quote inside, and every one passes `sh -n`
  (tests check both).
- The app never sends a command. It names the action and a step index, and Rust rebuilds the step
  from the same facts.
- Inputs are validated strictly and never put into a command. They go on the step's stdin, one line
  each, and are read with `read -r`:
  - site: a hostname, `example` → `example.atlassian.net`;
  - email: a small character set;
  - token: `[A-Za-z0-9-_=+/.]`, at least 8 characters;
  - URLs: `https://host[:port][/path]` with no query, quotes or `$`.
- Output is untrusted:
  - it is capped at 256 KiB a step and 1000 characters a line;
  - terminal escapes, control, bidi and zero-width characters are stripped;
  - a device code must be exactly `XXXX-XXXX` (capitals and digits) on a line about a code.
- Each step has its own timeout (30 s for a config, 15 min for an install or the device code,
  30 min for a cargo build) and can be stopped.

**API** (Swift names): `setupPlan(action:facts:) -> SetupPlan { action, title, summary, inputs,
steps: [SetupStepSpec { title, command, sudo, stdinInputs, deviceCode, timeoutMs }], unsupported,
needsSudo }`, `setupCheckInputs(action:facts:inputs:) -> SetupInputValue?` (the bad key and why),
`setupSuggestions(statuses:facts:)`, `SshSession.runSetupStep(action:facts:step:inputs:observer:)
async throws -> SetupStepResult { ok, exitCode, timedOut, cancelled, sudoWantsPassword, deviceCode,
truncated }`, and `SetupObserver { onOutput(lines:), onDeviceCode(code:url:), isCancelled() }`.
`DEFAULT_RELAY_URL` and `DEFAULT_NOTIFIER_SOURCE` in `setup.rs` prefill the notifier's inputs once
the relay is deployed and the notifier published. Both are unset today.

## The Work modules

GitHub (#76) is herdr-app's github mod (`main.js`, `gh.js`) on a phone. It shows:

- Mine (open, `involves:@me`) or Watched (open, in the `watch` repos);
- PRs or issues, per `show`;
- a search box: text is searched for in the watched repos, a repo name (`owner/repo` or a watched
  repo's name) lists its open ones, and `repo#12`, `owner/repo#12` or `#12` (one watched repo)
  opens a PR (or an issue's page);
- PR rows with the state (open, draft, merged, closed, approved, changes requested, review
  required), checks, the branch, +/−, the author and the age;
- a PR's details: reviews, requested reviewers, labels, the description, checks, Open in browser;
- **Send to agent** on every row and on the details: pick a running agent, add a prompt, and
  the row's line (`PR owner/repo#12 by ada: title (approved, checks failing) - https://…`, built
  in the core) and the prompt are typed into it with hc `terminal.send`. The last agent used is
  remembered per host.

It polls like the mod: every 15 s it reloads a list older than three minutes. A refresh that fails
keeps the list showing, with a warning.

**How it runs on the host.** The data comes from the host's own `gh` login, so the token never
leaves the host. `SshSession.githubSearch(request)` and `githubPr(repo, number)` each run one fixed
command, `donut_modules::github::GH_COMMAND`. It is `sh -c '<script>'` with no single quote inside,
like the probe, and runs `gh api graphql --input -`. The request (query and variables, built with
serde_json in the core) goes on the channel's **stdin**, so no repo name or search text is ever part
of a command line. The script answers with a small frame (`donut_modules::work`):

```
donut-work 1
exit=<code>
keychain=locked|unlocked|      (macOS, checked only when gh failed)
err=<stderr on one line, 2 KiB>
--
<stdout, 4 MiB>
```

So stdout and stderr can't mix on the one SSH channel. The client gives up after 30 s or 4 MiB.
Everything in the frame is untrusted, and the parse is strict:

- only known shapes are read;
- every string is cleaned (escapes, control, bidi and zero-width characters) and capped;
- links must be `https://`;
- repo names must be `owner/name`;
- label colours must be six hex digits;
- the description is plain text, at most 16 KiB.

**Problems** come back in the result as `WorkProblem`, not as errors:

| Problem | When | The module says |
|---|---|---|
| `missing` | exit 127 | install gh |
| `loggedOut` | gh asks for `gh auth login`, HTTP 401 | `gh auth login` on the host |
| `keychainLocked` | gh failed and the macOS login keychain is locked, or its error names a locked keychain or secret service | `security unlock-keychain` on the host |
| `noRepos` | Watched with nothing watched | choose repos in Settings → Modules |
| `failed(detail)` | anything else (GraphQL errors, a missing PR, a timeout) | the cleaned message |

The keychain check matters: over SSH a locked login keychain makes gh look signed out, so without it
the module would tell you to sign in again. The probe catches this at connect. The module catches
it when the keychain locks after the probe.

Jira (#77) is the same mod's Jira tool (`jira.js`, `jira-panel.js`), read-only. It shows:

- Mine (`assignee = currentUser()`), Sprint (`sprint in openSprints()`, limited to the `projects`
  keys when there are any) or All, never a done issue, opening on the `scope` setting's view;
- issues grouped by status in working order (To Do, In Progress, Blocked, In Review, QA, …;
  unknown statuses slot in by category), each group folding;
- a search box: a key (`ABC-123`) opens that issue, JQL (`=`, `~`, `order by`, `in (…)`) is ANDed
  in, other text becomes `text ~ "…"` with quotes and backslashes escaped;
- rows with the type, key, age, priority, summary, the assignee (outside Mine) and the parent;
  a tap opens the issue's page and ➤ sends it to an agent
  (`Jira ABC-123 (Bug, In Progress, High): summary - https://…`).

It shows at most 100 issues and says so when there are more. `SshSession.jiraIssues(request)`
pages through twg until then.

**How it runs on the host.** twg finds its saved login only in a login shell. The fixed command,
`donut_modules::jira::TWG_COMMAND`, reads twg's argv from **stdin**, one argument per line and at
most 32. It then has the login shell exec twg with them as positional arguments: `"$0" "$@"` for
sh, bash and zsh, `$argv` for fish. If that finds no twg, it tries `~/.local/bin/twg`. The argv is
never joined into a string.

Every argv is built in the core and checked by `jira::is_read_argv`, the mod's allow-list:

- globals first, each once, with `-o json` and `--output-summary none` required;
- then `jira workitem query` (`--jql`, `--fields`, `-n`, `--after`) or `jira workitem get KEY`
  (`--fields`), and nothing else;
- an argument with a newline never runs.

The answer comes back in the same frame, and the parse is strict:

- login-shell lines before the JSON are skipped;
- only valid keys are kept, and fields are cleaned and capped;
- links must be https;
- the next-page cursor must look like a cursor.

Its problems: `missing`, `loggedOut` (an `AUTH…` error or 401), `upgrade` (twg reports a version
below its minimum) and `failed`.

## API

**Rust** (`donut_modules`): `ModuleId` (`as_str`, `parse`, `spec`), `REGISTRY`, `ModuleSpec`,
`SettingSpec`, `Capability` (`met`, `missing`), `PhoneTab`, `Column`, `HostSettings`
(`from_json`, `to_json`, `enabled`, `set_enabled`, `value`, `set_value`, `move_module`, `order`),
`PROBE_COMMAND`, `parse_probe`, `HostFacts` (`is_stale`, `to_json`, `from_json`), `status`,
`statuses`, `shell`, `ModuleStatus` (`available`), `ShellPlan`.

**UniFFI** (Swift names; Kotlin is the same in camelCase, enums UPPER_CASE):

- `moduleRegistry() -> [ModuleSpec]`, `moduleSpec(id:)`.
- `ModuleSpec { id, title, summary, defaultEnabled, settings: [SettingSpec], requires, phoneTab, column }`.
- `SettingSpec { key, label, description, kind: .choice/.switch/.list, choices: [SettingChoice], defaultValue }`.
- `SshSession.probeHost() async throws -> HostFacts`.
- `HostFacts { probedAtMs, complete, os, packageManager, hc, hcVersion, hcMethods, hcEventsDocs, herdrAppDoc, git, gh, ghAuth, keychainLocked, twg, twgAuth, cswap, claude, notifier }`.
  Every fact is optional. `AuthState` is `.ok/.loggedOut/.keychainLocked`; `NotifierState` is
  `.running/.installed/.missing`.
- `HostModules(settingsJson:factsJson:)`:
  - status: `statuses()`, `status(id:)`, `isAvailable(id:)`, `shell()`;
  - settings: `setEnabled(id:enabled:)`, `setValue(id:key:value:) -> Bool`, `value(id:key:)`,
    `values(id:)`, `moveModule(id:to:)`, `order()`, `settingsJson()`;
  - facts: `facts()`, `setFacts(facts:)`, `factsJson()`, `probeDue(nowMs:)`.
- `ModuleStatus { id, title, enabled, state: .off/.ready/.unavailable/.checking, available, hint, setupAction, missing }`.
- `ModuleShell { phoneTabs: [ShellTab { tab, title, modules }], defaultTab, left, center, side, right, menu }`.
- GitHub:
  - `SshSession.githubSearch(request: GhSearchRequest { view: .mine/.watched, kind: .pr/.issue, query, watched }) -> GhSearchResult { prs, issues, total, repo, problem }`;
  - `SshSession.githubPr(repo:number:) -> GhPrResult { detail: GhPrDetail?, problem }`;
  - `githubRef(query:watched:) -> GhRef?`, `workList(value:)`, `workAge(thenMs:nowMs:)`.
  - Every `GhPr` / `GhIssue` carries `line`, what Send to agent types.
- Jira: `SshSession.jiraIssues(request: JiraRequest { view: .mine/.sprint/.all, projects, query }) -> JiraResult { groups: [JiraGroup { name, tone, issues }], count, more, problem }`.
  Each `JiraIssue` has `key, url, summary, status, tone, issueType, priority, priorityLevel, assignee, updatedMs, parentKey, parentSummary, line`.

**Apps.** One `ModulesController` per host (iOS `Modules/ModulesController.swift`, held by
`HostConnections.modules(for:store:)`; Android `modules/ModulesController.kt`, made beside the
host's `HubController` in `MainActivity`). The hub's `onConnected` hands it each new SSH
connection to probe.

## Files and Changes (#75)

herdr-app's `files` and `changes` mods on the phone. Both follow **the working folder**: the
focused terminal's live cwd, else the first space's (`HcHub.workingFolders()` lists every distinct
folder of this host's terminals and of the herdr-app doc's spaces, spaces first; `focusFolder`
picks). Focus is phone-local: picking a pane or agent sets it (Focus, above), and a folder picked
from the menu holds until focus moves. With no hc, Files shows the SFTP home.

- **Files**: the folder over SFTP with git marks (A new, M changed, D deleted, U conflict; a folder
  shows what changed inside it, `worktreeMark`). A file opens the existing editor; the full browser
  (upload, rename, delete) is still there. `hidden` hides dotfiles.
- **Changes**: the repository's changed files with line counts, each opening its diff, and a
  commit box: `git add -A` then `git commit`, after a confirmation that says how many files and on
  which branch; the result (hash, or git's own message such as a hook's complaint) is shown.
  Agent edits (the older per-agent transcript view) stays as a second tab when an agent has a
  Claude transcript. Both refresh every 10 s while shown.

**Security.** All of it is one constant command (`worktree_command()`), `sh -c '<script>'`.
The operation, folder, file path and commit message go on **stdin**, so nothing typed or read
from the host is ever parsed by a shell; a folder or path with a newline is refused before it is
sent, and the message is saved to a temporary file for `git commit -F`. Reads run with optional
locks, fsmonitor, external diff and textconv off. Output is capped (status 4 MiB and 5,000 files,
diff 2 MiB, commit 256 KiB) and parsed strictly: NUL-separated records after a header, porcelain
letters from git's alphabet, numeric counts, and a `display` copy of every path with control, bidi
and zero-width characters made visible. Commit messages lose control and bidi characters.

## Adding or building a module

Each module renders from its own file:

| id | iOS | Android |
|---|---|---|
| `spaces` | `ios/Donut/Modules/Spaces/SpacesModule.swift` | `android/.../dev/donut/modules/spaces/SpacesModule.kt` |
| `agents` | `Modules/Agents/AgentsModule.swift` | `modules/agents/AgentsModule.kt` |
| `tabs` | `Modules/Tabs/TabsModule.swift` | `modules/tabs/TabsModule.kt` |
| `panes` | `Modules/Panes/PanesModule.swift` | `modules/panes/PanesModule.kt` |
| `account` | `Modules/Account/AccountModule.swift` | `modules/account/AccountModule.kt` |
| `files` | `Modules/Files/FilesModule.swift` | `modules/files/FilesModule.kt` |
| `changes` | `Modules/Changes/ChangesModule.swift` | `modules/changes/ChangesModule.kt` |
| `work-github` | `Modules/WorkGithub/WorkGithubModule.swift` | `modules/workgithub/WorkGithubModule.kt` |
| `work-jira` | `Modules/WorkJira/WorkJiraModule.swift` | `modules/workjira/WorkJiraModule.kt` |
| `setup` | `Modules/Setup/SetupModule.swift` | `modules/setup/SetupModule.kt` |

Spaces, Agents, Tabs and Panes share one `HerdrController` per host (in the Spaces folder) on
the core's `HerdrFeed`: docs/HERDR.md.

A slice that builds a module replaces its file and adds anything else it needs (a controller, a
core module, a testsshd fake) beside it:

- **Context.** Each module view gets a `ModuleContext`:
  - `host` and `status` (`available`, `hint`, `setupAction`);
  - `modules`, the controller, for settings: `ctx.setting("space_tabs")`;
  - `hub`, the host's `HubController`: the SSH session and hc;
  - `placement`, phone or column;
  - Android also gets `nav` (open a terminal, the files, setup) and `agents` (the old host screen).
- **Data.** A module's data and controller live in its folder. Make the controller from the
  context, keyed by host if it outlives the view; iOS can keep it in `HostConnections` as the hub
  is. Gate network work on `ctx.status.available`.
- **Host CLIs.** Run host CLIs from Rust, as the probe does: a fixed command, input on stdin or
  argv-quoted, never interpolated; a timeout and a size cap; strict parsing.
- **Tests.** Add the module's fake as `tools/testsshd/src/fakes/<name>.rs` (one `pub mod` line in
  `fakes/mod.rs`, one line in `exec_request`) and scenario fields for it. Add UI tests gated to
  their scenario (`testIn<Scenario>…`).
- **A new module.** Add a `REGISTRY` entry (id, title, settings, needs, phone tab, column), one line
  in each app's `ModuleView` switch, and an icon.

## Tests

- `cargo test -p donut-modules` covers the registry, settings migration and hostile blobs, probe
  parsing (full, bare, locked, cut short, hostile, bounded), the cache, statuses and the shell plan.
  It also runs the real script under `sh` with a scratch HOME.
- `cargo test -p donut-ffi modules` covers `HostModules` round-trips through the store, and facts
  handed back by an app being cleaned.
- `tools/testsshd`:
  - `fakes/probe.rs` unit tests;
  - `tests/scenarios.rs` checks `expect.modules` for every scenario;
  - `tests/modules.rs` runs the app's real `probeHost` over SSH against `modules#full`, `#bare`,
    `#locked`, `#hostile`, `#partial` and `default`.
- UI: `ios/DonutUITests/ModulesUITests.swift` and
  `android/app/src/androidTest/java/dev/donut/ModulesUITests.kt`:
  - on the default scenario: the shell and Settings → Modules, a module turned off losing its tab,
    main-plus settings, reorder;
  - `testInModules<Host>…`: one test per modules host.
- The Work modules: `cargo test -p donut-modules` covers the frame, cleaning, links and times
  (`work`), GitHub's search strings, refs, requests, parsing and problems, and runs the real
  `GH_COMMAND` script under `sh` with a fake gh (the request reaches gh's stdin byte for byte).
  Jira's JQL, the argv allow-list (writes, unknown flags, newlines refused), pages, groups and
  problems are covered too, and the real `TWG_COMMAND` runs under `sh` with a fake twg: every
  argument arrives whole, and nothing in it is run.
  `tools/testsshd/tests/work.rs` runs `githubSearch`, `githubPr` and `jiraIssues` over SSH against
  `work#ready`, `#relocked` and `#hostile`. UI: `WorkUITests` on both apps (`testInWork<Host>…`).
- `scripts/swift-state-tests.sh`: older saves have no module settings; settings and facts survive a
  relaunch; an oversized or wrong-typed value is dropped.

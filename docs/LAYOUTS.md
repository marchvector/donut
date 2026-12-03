# Layouts

A layout is a declarative view over the hc terminal table: which terminals to show, how to group
and order them, and what each card shows. One evaluator (`core/donut-layout`) serves iOS and
Android, so a layout looks the same on both. The host screen's **Layouts** link opens a picker
and a generic grouped renderer that draws any layout.

```
hc table ──► filter ──► sort ──► group ──► View { groups: [ { title, items: [...] } ] }
                                   ▲
              Context: cwd → git root (repo), terminal → team (team)
```

## Where layouts come from

| Source | What |
|---|---|
| Built-in | `agents` (default), `kanban`, `wall`, `repo`, `fleet`, `focus`, `teams`, in `core/donut-layout/src/builtin.rs` |
| Your host | the hc doc **`donut.layouts`**, read with `doc.get` every time the picker opens |

Write your own with hc's `doc.set` method on the host (over `hc connect`), giving the doc as
`value` (a JSON string holding the doc is accepted too):

```json
{"jsonrpc": "2.0", "id": 2, "method": "doc.set", "params": {"name": "donut.layouts", "value": {"version": 1, "layouts": []}}}
```

The doc is untrusted input (anything on the host can write it), so it is parsed strictly. **Any
error refuses the whole doc**; the picker then shows the built-ins and says why, naming the field
(`layouts[2].group_by: unknown group_by "cwd"`).

## Doc schema (version 1)

```json
{
  "version": 1,
  "layouts": [
    {
      "id": "acme",
      "name": "Acme work",
      "description": "Everything under ~/acme",
      "style": "list",
      "filter": {
        "agents": true,
        "status": ["blocked", "working"],
        "states": ["live"],
        "labels": {"team.member": "m-vpe"},
        "has_labels": ["claude.session"],
        "cwd_prefix": "/home/me/acme",
        "machine": "local"
      },
      "group_by": "label:team.member",
      "sort": "status",
      "card": "tail",
      "tail_lines": 5,
      "empty_groups": false
    }
  ]
}
```

### Doc

| Field | Type | Rule |
|---|---|---|
| `version` | integer | required; must be `1` |
| `layouts` | array | at most **32** specs; ids unique and not a built-in id |

### Spec

| Field | Default | Values |
|---|---|---|
| `id` | required | 1-48 of `a-z 0-9 . _ -`, starting with a letter or digit |
| `name` | required | 1-64 printable characters |
| `description` | none | 1-200 printable characters |
| `style` | `list` | `list`, `board` (groups as columns), `grid` (cards in a grid), `focus` (one at a time, see [Focus](#focus-one-pinned-agent)). A hint: renderers without that style draw a grouped list |
| `filter` | everything live | see below |
| `group_by` | `none` | `none`, `status`, `label:<key>`, `machine`, `team`, `repo` |
| `sort` | `status` | `status` (blocked first, then most recent), `recent`, `name`, `address` |
| `card` | `status` | `status`, `tail`, `chat`, `metrics` |
| `tail_lines` | `5` | 1-50; lines a `tail` card shows |
| `empty_groups` | `false` | with `group_by: status`, keep the five status groups even when empty (board columns) |

### Filter

Every field that is set must match (AND).

| Field | Matches |
|---|---|
| `agents` | `true`: only agents (hc has a status app, or `claude` is in the foreground); `false`: only non-agents |
| `status` | the status word is in the list: `idle` (no status), `working`, `done`, `blocked`, `error`; a terminal that isn't live has its hc state (`finished`, `lost`). At most 16, each 1-24 of `a-z _ -` |
| `states` | hc terminal state is in the list. Default `["live"]`; add `finished` to see ended terminals |
| `labels` | every label equals the value (at most 16; keys 1-64 printable, no spaces; values at most 256) |
| `has_labels` | every label exists, any value |
| `cwd_prefix` | the cwd is this absolute directory or below it, whole components only (`/src/app` does not match `/src/app2`) |
| `machine` | `local` (this host) or an hc machine name (`lab-box` for `lab-box/t9`) |

### Grouping

| `group_by` | Groups | Order | Catch-all |
|---|---|---|---|
| `none` | one group, `All` | | |
| `status` | the status word | blocked, working, idle, done, error, others, finished/lost | |
| `label:<key>` | the label's value | by title | `No <key>`, last |
| `machine` | hc machine | this host first, then by name | |
| `team` | herdr-teams team of the member in the terminal (read from `teams.json` over SFTP) | by title | `No team`, last |
| `repo` | git root of the cwd (found by looking for `.git` up the tree over SFTP; cached per connection) | by title | `No repo`, last |

If the team org or the repositories can't be read, the view still renders (everything in the
catch-all) and carries a `problem` the app shows.

### Cards

| `card` | Shows |
|---|---|
| `status` | status dot, state, blocked kind and message |
| `tail` | the last `tail_lines` lines of the screen (`HcHub.read_screen`) |
| `chat` | the latest transcript bubbles (`HcHub.transcript`) when hc knows the Claude session, else the status |
| `metrics` | turn count, time since the status changed, state |

## Limits

| Limit | Value |
|---|---|
| Doc size | 64 KiB of JSON (checked before parsing, and again on an already-decoded value) |
| Nesting | 6 levels (a full doc needs 5); serde's own limit stops deeper input before any recursion problem |
| Unknown fields | refused at every level (a typo is an error, not a silent no-op) |
| Strings | no control, bidi-override or zero-width characters |
| Items per view | 500, after sorting (`truncated` is set and `total` keeps the full count) |
| Groups per view | 100; the rest share an `Other` group |
| hc text in views | names, titles, messages: printable characters only, at most 200 |
| Repo lookups | 256 `stat`s per render, 32 levels up, cwds with `..` or `.` refused |

## API

Rust (`donut-layout`, sans IO):

```rust
let user = donut_layout::user_layouts(&doc_value)?;          // strict parse
let spec = donut_layout::find("acme", &user).unwrap();        // built-ins first
let cwds = donut_layout::cwds(spec, table.terminals.values()); // resolve these for `repo`
let view = donut_layout::evaluate_table(spec, &table, &Context { repos, teams });
```

FFI (`core/donut-ffi/src/layouts.rs`):

| Call | Returns |
|---|---|
| `HcHub.layouts()` | `LayoutCatalog { layouts: [LayoutInfo], problem }`, re-reading `donut.layouts` |
| `HcHub.render(layout_id)` | `LayoutView { style, card, tail_lines, groups: [LayoutGroup { key, title, items: [LayoutItem] }], total, truncated, problem }` |

Views follow hub events: the app calls `render` again on `HubObserver.on_agents_changed`.

## Focus (one pinned agent)

`style: focus` draws a layout's agents one at a time, swiped like pages, each full screen: status,
its chat bubbles (or its screen when hc doesn't know the Claude session), one-tap answers while
it's blocked, and a quick-reply bar (snippets, dictation, Esc / Enter / Ctrl+C). The built-in
`focus` layout shows only blocked agents.

**Pin** any agent (its row's menu or swipe on iOS, the Pin button on Android, or the focus header)
to keep it on the host screen as **Focus · name**. One agent is pinned at a time; the pin is saved
on the phone, so the app reopens its focus view after a relaunch (`donut://host/<uuid>/focus` opens
it too). If hc restarted and renumbered terminals, the pin follows the one live agent with the
same name.

| Call | Does |
|---|---|
| `HcHub.pinned(address, name)` | the pinned agent now (address while live, else the one live agent with that name, else the ended terminal) |
| `HcHub.send_reply(address, text, force)` | hc `terminal.send`: paste and press Enter. A blocked agent refuses unless `force` (the app asks first) |
| `HcHub.choices(address)` | the numbered menu a blocked agent shows (Claude Code's permission prompt or question), read from its screen |
| `HcHub.answer(address, key, label)` | press the option's digit, only if that option still reads `label` (a newer question is never answered by a stale tap) |
| `HcHub.press_key(address, key)` | one of `esc`, `enter`, `tab`, `up`, `down`, `ctrl+c`, `y`, `n`, `1`-`9` |

Replies are cleaned before they go (controls and escape sequences dropped, CR/LF normalised, at
most 8 KiB); menus are parsed from the last 40 screen lines only while hc says the agent is
blocked, at most nine options with printable labels of at most 120 characters. The logic is
`donut_hc::focus` (sans IO, tested); `core/donut-ffi/src/focus.rs` does the requests.

## Examples

Blocked and working agents on the lab box, as a board:

```json
{"version": 1, "layouts": [
  {"id": "lab", "name": "Lab box", "style": "board",
   "filter": {"agents": true, "machine": "lab-box", "status": ["blocked", "working"]},
   "group_by": "status"}
]}
```

Every terminal of one project, by who sits in it, with the screen tail:

```json
{"version": 1, "layouts": [
  {"id": "web", "name": "Web app", "filter": {"cwd_prefix": "/Users/me/src/web", "states": ["live", "finished"]},
   "group_by": "label:team.member", "card": "tail", "tail_lines": 8, "sort": "name"}
]}
```

Agents with a transcript, newest first:

```json
{"version": 1, "layouts": [
  {"id": "chats", "name": "Conversations", "filter": {"has_labels": ["claude.session"]}, "sort": "recent", "card": "chat"}
]}
```

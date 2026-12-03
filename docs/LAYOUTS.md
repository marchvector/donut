# Layouts

A layout is a declarative view over the hc terminal table: which terminals to show, how to group
and order them, and what each card shows. One evaluator (`core/donut-layout`) serves iOS and
Android, so a layout looks the same on both. The host screen's **Layouts** link opens a picker
and a generic grouped renderer that draws any layout.

```
hc table ──► filter ──► sort ──► group ──► View { groups: [ { title, items: [...] } ] }
                                   ▲
              Context: cwd → git root + branch (repo), terminal → team (team)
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
| `style` | `list` | `list`, `board` (groups as columns), `grid` (cards in a grid), `focus` (one at a time). A hint: renderers without that style draw a grouped list |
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
| `repo` | git root of the cwd, on this host (see [Repo lookups](#repo-lookups)) | by title | `Other`, last: not in a repo, a remote terminal, or not resolved yet |

If the team org or the repositories can't be read, the view still renders (everything in the
catch-all) and carries a `problem` the app shows.

### Cards

| `card` | Shows |
|---|---|
| `status` | status dot, state, blocked kind and message |
| `tail` | the last `tail_lines` lines of the screen (`HcHub.read_screen`) |
| `chat` | the latest transcript bubbles (`HcHub.transcript`) when hc knows the Claude session, else the status |
| `metrics` | turn count, time since the status changed, state |

### Repo lookups

`repo` layouts resolve each local terminal's cwd on the host with **one exec per render** of a
fixed command (`donut_layout::GIT_ROOTS_COMMAND`): the cwds go to its stdin one per line, and the
script only uses each as `git -C "$d"`, so no path is ever interpolated into a shell string. Per
cwd it prints the work tree's top level (`git rev-parse --show-toplevel`) and the branch
(`git symbolic-ref --short HEAD`, or the short hash when detached), which every card in the view
then shows. Git runs with optional locks and prompts off, so it never writes or waits.

Results are cached per cwd for the hub (60 s, so a branch switch shows up within a minute);
only unknown or stale cwds are asked. Output is untrusted: a root must be a clean absolute path
other than `/`, a branch printable and at most 255 characters, and lines that don't fit
`<index>\t<root>\t<branch>` are ignored. Remote terminals (`lab-box/t9`) are not looked up (their
cwd is on another machine) and group under `Other`. Without git on the host the view carries the
problem "git isn't installed on this host".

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
| Repo lookups | one exec per render, at most 256 cwds, 1 MiB of output, 10 s; cwds with `..`, `.` or control characters refused; 1024 cwds cached |

## API

Rust (`donut-layout`, sans IO):

```rust
let user = donut_layout::user_layouts(&doc_value)?;          // strict parse
let spec = donut_layout::find("acme", &user).unwrap();        // built-ins first
let cwds = donut_layout::cwds(spec, table.terminals.values()); // local cwds to resolve for `repo`
// run GIT_ROOTS_COMMAND on the host with git_roots_input(&dirs) on stdin, then:
let facts = donut_layout::parse_git_roots(&dirs, &stdout);     // (index, Option<RepoFact { root, branch }>)
let view = donut_layout::evaluate_table(spec, &table, &Context { repos, branches, teams });
```

FFI (`core/donut-ffi/src/layouts.rs`):

| Call | Returns |
|---|---|
| `HcHub.layouts()` | `LayoutCatalog { layouts: [LayoutInfo], problem }`, re-reading `donut.layouts` |
| `HcHub.render(layout_id)` | `LayoutView { style, card, tail_lines, groups: [LayoutGroup { key, title, items: [LayoutItem] }], total, truncated, problem }`; `LayoutItem.branch` is set for repo layouts |

Views follow hub events: the app calls `render` again on `HubObserver.on_agents_changed`.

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

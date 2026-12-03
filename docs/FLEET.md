# Fleet

The **Fleet** view (hosts list → *Fleet: all hosts* on iOS, *Fleet* on Android) shows the agents
of every saved host on one screen: one combined **Needs you** section on top, then a section per
host with the rest of its agents. Every card names the host it runs on.

```
saved hosts ──► one HcHub per host, connected in parallel ──► fleet_view(hosts) ──► FleetView
                (connecting / live / unreachable)               (no IO, never waits)
```

## Connections

- Each host keeps its own SSH + `hc connect` hub (iOS shares them with the host screens through
  `HostConnections`, so opening a host from the fleet reuses its connection). All pinned hosts
  start at once; each finishes or fails on its own.
- A host that is still connecting shows *Connecting…*; one that refused, timed out, has no hc or
  needs its key confirmed shows why, with **Retry** (pull to refresh retries them all). Neither
  holds up the hosts that answered.
- **Only hosts whose key is already pinned connect.** The fleet never starts a first connection;
  open the host once to confirm its key.
- iOS keeps every host's connection while the fleet is in the navigation stack and closes them
  when you leave it.

## Core

`donut_layout::fleet` (sans IO) builds the view from what each host has now, using the `agents`
built-in's filter and blocked-first sort:

| Field | What |
|---|---|
| `needs_you` | blocked agents of every live host, most recently blocked first (at most 500) |
| `needs_you_total` | the combined count, before the cap |
| `hosts` | one section per host in the app's order: state, problem, its share of Needs you, its other agents (at most 200, `truncated`/`total`) |
| `live` / `connecting` / `unreachable` | host counts |
| `dropped` | hosts left out: a bad or repeated id, or more than 64 |

FFI: `fleet_view(hosts: [FleetHostInput { id, label, state, problem, hub }]) -> FleetView`
(`core/donut-ffi/src/fleet.rs`). It only reads each live hub's current table, so the app calls
it on every render; a `Live` host without a hub counts as connecting.

Host data is untrusted: terminal addresses that fail `donut_hc::is_address` never become cards,
host ids must be 1-64 of `A-Z a-z 0-9 - _`, and labels and problems are stripped of control,
bidi and zero-width characters and bounded (64 / 200).

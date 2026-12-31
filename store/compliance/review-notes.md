# App Review notes (draft)

Draft text for App Store Connect → App Review Information → Notes, and the matching Play Console
"App access" instructions. The demo host is built (option A below, `tools/testsshd/DEMO.md`) but
not deployed: every `TODO` (address, port, fingerprint) is filled in once it runs.

## The problem a reviewer hits

donut has no account and no server of its own. It connects only to SSH servers the user runs, and
it signs in **only with a key generated on the phone** (no passwords, see
`core/donut-ssh/src/lib.rs`, `authenticate_publickey_with`). A reviewer has no server, and a
normal server would refuse the reviewer's new key until it is added to `authorized_keys`.

So review needs a **demo host** that (a) is reachable from the internet, (b) accepts any public
key for one locked-down demo user, and (c) runs herdr (or a stand-in) with sample agents.

## The demo host (option A, built)

`donut-testsshd --demo` in a container (`tools/testsshd/Dockerfile`, `compose.demo.yaml`; deploy
steps in `tools/testsshd/DEMO.md`). It serves the fictional "Quillfern" data of the `store`
scenario (the store screenshots' data, #55) over real SSH, mosh and SFTP to user `demo` with any
key, and nothing else: only the app's own commands run (the fake `hc`, git lookups, diffs, mosh),
the terminal is a banner and `cat`, SFTP is confined to a 64 MB sandbox (no `..`, absolute paths,
links or `.git`), no port forwards, connection / channel / mosh caps, login, idle and session
timeouts, a read-only non-root container without capabilities, reset nightly.

The options weighed:

| Option | How | Trade-offs |
|---|---|---|
| **A. Locked-down testsshd in a container (chosen)** | `--demo` mode (above) | Real SSH, mosh and SFTP, so the reviewer sees the real app. Needs a small VPS kept up for every review. |
| B. Real OpenSSH with a confined user | `AuthorizedKeysCommand` accepting any key, a fake `hc` on the PATH | Every OpenSSH feature has to be turned off by hand; a real shell is one mistake away. |
| C. In-app demo mode | A "Try a demo host" entry with a fake host in-process | No server, works offline. Needs app code; reviewers sometimes question demo-only data. |

Keep the host up for the whole review window and for later updates.

### Steps for the publisher before submitting

1. Deploy it (`tools/testsshd/DEMO.md`, "Deploy"): a VPS, TCP 22 and UDP 60001-60008 open.
2. Fill in below: the address (`TODO demo.example.org`), the port (`TODO 22`) and the
   fingerprint from `docker compose … logs demo` (`TODO SHA256:...`).
3. Walk the steps below on a release build from a phone that has never seen the host.

## Notes text (paste into App Store Connect once the TODOs are filled)

> donut is a remote for herdr, the agent workspace, on the user's own servers: the host's herdr
> layout as modules (spaces, tabs, panes, agents, files, changes, GitHub, Jira, the Claude
> account) chosen per host, plus an SSH and mosh terminal. It has no account; the only server of
> ours it uses is the push relay below.
>
> To test it we run a demo server with sample data (a fictional team's agents):
>
> 1. Open donut and allow Face ID or use the passcode when asked ("Lock with Face ID" can be turned
>    off in the app's settings on the host list).
> 2. Tap **+**, then **Add by hand**. Name: `Demo`. Address: `TODO demo.example.org`. Port: `TODO 22`.
>    User: `demo`. Save.
> 3. Tap the host. When donut shows the server's key fingerprint, compare it with
>    `TODO SHA256:...` and tap **Trust and connect**. The demo server accepts the key the app
>    generated (any key, for user `demo` only), so there is no password.
> 4. The host opens on **Agents** (a bar at the bottom on iPhone: Spaces · Agents · Work · More; three
>    columns on iPad). It lists the agents: **Needs you** shows three blocked agents; tap an answer
>    button to answer one. Tap an agent for its chat, or **Shell** for a terminal.
> 5. **Work** shows sample GitHub pull requests, and **More** (the toolbar on iPad) the other
>    modules: Files, Changes, Account and **Modules**, which turns modules on and off. The demo
>    host has no herdr-app layout and no Jira login, so Spaces, Tabs, Panes and Jira show a line
>    saying what the host lacks; that is expected.
> 6. **Files** browses and edits files in the demo user's home folder. **Layouts** (in Agents)
>    shows Kanban, Wall and the other views.
>
> The demo server is a sandbox: its terminal shows sample output and echoes what you type, but
> runs no commands, and it is reset every night. If the network blocks UDP, turn off **Use mosh**
> for the host (the app then uses plain SSH).
>
> Optional permissions: the camera (scanning a host's enrolment QR code), the microphone and
> speech recognition (dictation, recognised on the device only), notifications (alerts when an agent is blocked; they come from
> the donut notifier on the user's own server, which sends through our push relay with a fixed
> "An agent needs you" text and no terminal contents). TODO: run the notifier in relay mode on
> the demo host if push should fire during review.
>
> Encryption: SSH and mosh encryption protects the user's own data in transit; see the export
> compliance answers.
>
> Contact: TODO (name/email in App Store Connect's contact fields, not here).

Before pasting, walk through these steps on a release build and fix the button names to match
the app exactly. They are written from the code, not from a run.

Push relay, if asked: the app sends its push token only to the user's own server. The notifier
there registers it with a relay the publisher runs, which forwards a fixed notification to APNs
or FCM and stores only the token mapping (`docs/PUSH.md`, `relay/README.md`).

## Google Play: App access

Play Console → App content → App access: choose "All or some functionality is restricted", and
give the same demo host, user and steps as above. No username/password: say the server accepts
any key and give the host-key fingerprint.

## Screenshots note

Release Android builds set `FLAG_SECURE` (`MainActivity.kt`, `ShareActivity.kt`), so screenshots
of a release build come out black. Store screenshots come from the debug test hooks
(`TestHooks.allowScreenshots`) with the `store` scenario; that is what #55 is for.

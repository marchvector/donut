# App Review notes (draft)

Draft text for App Store Connect → App Review Information → Notes, and the matching Play Console
"App access" instructions. The demo host does not exist yet: every `TODO` must be filled in
before submitting.

## The problem a reviewer hits

donut has no account and no server of its own. It connects only to SSH servers the user runs, and
it signs in **only with a key generated on the phone** (no passwords, see
`core/donut-ssh/src/lib.rs`, `authenticate_publickey_with`). A reviewer has no server, and a
normal server would refuse the reviewer's new key until it is added to `authorized_keys`.

So review needs a **demo host** that (a) is reachable from the internet, (b) accepts any public
key for one locked-down demo user, and (c) runs herdr (or a stand-in) with sample agents.

## Proposed demo host (TODO, decision for the user)

| Option | How | Trade-offs |
|---|---|---|
| **A. Throwaway container (suggested)** | A small VM or container running OpenSSH with a `demo` user whose `AuthorizedKeysCommand` accepts any key; `mosh-server` installed; the user's shell confined (no outbound network, read-only image, reset on a timer). A fake `hc` on the PATH serves the fictional "Quillfern" data that `tools/testsshd/scenarios/store.json` already defines for the store screenshots (#55). | Real SSH, mosh and SFTP, so the reviewer sees the real app. Needs hosting and hardening; anyone with the address gets a shell in the sandbox while it is up. |
| B. Expose testsshd | Run `donut-testsshd --scenario store` behind a tunnel. | Not allowed as is: testsshd binds loopback only and says "never ship or expose it" (`tools/testsshd/src/main.rs`). Would need a hardened variant. |
| C. In-app demo mode | A "Try a demo host" entry that runs a fake host in-process with the same scenario data. | No server to run, works offline, safest. Needs code; reviewers sometimes question demo-only data, but the notes can explain it. |

Whichever is chosen, keep the host up for the whole review window and for later updates.

## Notes text (paste into App Store Connect once the TODOs are filled)

> donut is an SSH and mosh terminal for the user's own servers, with a dashboard for herdr
> agents running on them. It has no account and no server of its own.
>
> To test it we run a demo server with sample data (a fictional company's agents):
>
> 1. Open donut and allow Face ID or use the passcode when asked ("Lock with Face ID" can be turned
>    off in the app's settings on the host list).
> 2. Tap **+**, then **Add by hand**. Name: `Demo`. Address: `TODO demo.example.org`. Port: `TODO 22`.
>    User: `demo`. Save.
> 3. Tap the host. When donut shows the server's key fingerprint, compare it with
>    `TODO SHA256:...` and tap **Trust and connect**. The demo server accepts the key the app generated.
> 4. The host screen lists the agents. **Needs you** shows three blocked agents; tap an answer
>    button to answer one. Tap an agent for its chat, or **Shell** for a terminal.
> 5. **Files** browses and edits files in the demo user's home folder. **Layouts** shows Kanban,
>    Wall and the other views. **Company** shows the org chart and token spend.
>
> Optional permissions: the camera (scanning a host's enrolment QR code), the microphone and
> speech recognition (dictation), notifications (alerts when an agent is blocked; they come from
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

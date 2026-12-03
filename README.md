# donut

A terminal app for iOS and Android that connects to herdr-core (`hc`) over SSH or mosh. It has agent dashboards,
push when an agent is blocked, Files/SFTP, and voice plus a key bar.
The plan is in [docs/PLAN.md](docs/PLAN.md).

| Path | What |
|---|---|
| `core/` | Rust workspace. `donut-ffi` is the UniFFI surface; `donut-hc` is the hc JSON-RPC; `donut-term` is the VT state; `donut-layout` evaluates layouts ([docs/LAYOUTS.md](docs/LAYOUTS.md)) |
| `ios/` | SwiftUI app (XcodeGen). Run `scripts/build-ios.sh` first |
| `android/` | Compose app. Run `scripts/build-android.sh` first |

```sh
cargo test --workspace
scripts/build-ios.sh && (cd ios && xcodegen generate && open Donut.xcodeproj)
scripts/build-android.sh && (cd android && gradle assembleDebug)
```

## UI tests

End-to-end tests drive the real app in an iOS simulator (`ios/DonutUITests`): the dashboard,
a mosh shell, compose, files edit/save, company view, agent chat, session tabs and port forwarding,
against `tools/testsshd` (fake hc, SFTP sandbox, real `mosh-server`). Boot an iPhone simulator, then:

```sh
scripts/ios-ui-tests.sh            # first booted iPhone, or pass a simulator UDID
```

Needs `mosh-server` (`brew install mosh`), `xcodegen` and the Rust iOS targets. Without the team
certificate, run with `XCODEBUILD_EXTRA="CODE_SIGN_IDENTITY=- DEVELOPMENT_TEAM= CODE_SIGN_STYLE=Manual"`
(that is what CI does).

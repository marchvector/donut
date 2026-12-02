# donut

A terminal app for iOS and Android that connects to herdr-core (`hc`) over SSH or mosh. It has agent dashboards,
push when an agent is blocked, Files/SFTP, and voice plus a key bar.
The plan is in [docs/PLAN.md](docs/PLAN.md).

| Path | What |
|---|---|
| `core/` | Rust workspace. `donut-ffi` is the UniFFI surface; `donut-hc` is the hc JSON-RPC; `donut-term` is the VT state |
| `ios/` | SwiftUI app (XcodeGen). Run `scripts/build-ios.sh` first |
| `android/` | Compose app. Run `scripts/build-android.sh` first |

```sh
cargo test --workspace
scripts/build-ios.sh && (cd ios && xcodegen generate && open Donut.xcodeproj)
scripts/build-android.sh && (cd android && gradle assembleDebug)
```

import SwiftUI

@main
struct DonutApp: App {
    @UIApplicationDelegateAdaptor(PushDelegate.self) private var push
    @State private var hosts = HostStore()
    @State private var lock = AppLock()
    @State private var sessions = SessionStore()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            ZStack {
                HostsScreen()
                    .environment(hosts)
                    .environment(lock)
                    .environment(sessions)
                // Covers content in the app switcher too, not just when locked.
                if lock.locked || phase != .active && lock.enabled { LockOverlay(lock: lock) }
            }
            .preferredColorScheme(.dark)
            .tint(Theme.accent)
            .onChange(of: phase) { _, p in lock.phaseChanged(p) }
            #if DEBUG
            .task { if ProcessInfo.processInfo.arguments.contains("--no-lock") { lock.enabled = false; await lock.unlock() } }
            #endif
        }
    }
}

enum Theme {
    static let accent = Color(red: 0.95, green: 0.55, blue: 0.75)
    static let dim = Color.secondary
    static let danger = Color.red
    static let mono = Font.system(.body, design: .monospaced)
    static let monoSmall = Font.system(.caption, design: .monospaced)
}

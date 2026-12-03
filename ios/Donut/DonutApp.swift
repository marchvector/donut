import SwiftUI

@main
struct DonutApp: App {
    @UIApplicationDelegateAdaptor(PushDelegate.self) private var push
    @State private var hosts = HostStore()
    @State private var lock = AppLock()
    @State private var sessions = SessionStore()
    @State private var connections = HostConnections()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            ZStack {
                HostsScreen()
                    .environment(hosts)
                    .environment(lock)
                    .environment(sessions)
                    .environment(connections)
            }
            .preferredColorScheme(.dark)
            .tint(Theme.accent)
            .onChange(of: phase) { _, p in lock.phaseChanged(p) }
            #if DEBUG
            .task { let env = ProcessInfo.processInfo
            if env.arguments.contains("--no-lock") || env.environment["DONUT_NO_LOCK"] == "1" { lock.bypass = true; await lock.unlock() } }
            #endif
            .task { lock.start() }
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

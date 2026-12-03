import SwiftUI

@main
struct DonutApp: App {
    @UIApplicationDelegateAdaptor(PushDelegate.self) private var push
    @State private var hosts = HostStore()
    @State private var lock = AppLock()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        // Every window (iPad Stage Manager / Split View) gets its own sessions and navigation.
        WindowGroup(id: DonutWindowID.main) { root(nil) }
            .commands { DonutCommands() }
        // "Open in New Window" on a host; restored with its host after relaunch.
        WindowGroup(id: DonutWindowID.host, for: UUID.self) { $id in root(id) }
    }

    private func root(_ host: UUID?) -> some View {
        ZStack {
            DonutWindow(hosts: hosts, lock: lock, initialHost: host)
                .environment(hosts)
                .environment(lock)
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

enum Theme {
    static let accent = Color(red: 0.95, green: 0.55, blue: 0.75)
    static let dim = Color.secondary
    static let danger = Color.red
    static let mono = Font.system(.body, design: .monospaced)
    static let monoSmall = Font.system(.caption, design: .monospaced)
}

import SwiftUI

@main
struct DonutApp: App {
    @UIApplicationDelegateAdaptor(PushDelegate.self) private var push
    @State private var hosts = HostStore()
    @State private var lock = AppLock()
    @Environment(\.scenePhase) private var phase

    #if DEBUG
    init() { DebugHooks.install() }
    #endif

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
            #if DEBUG
            if ProcessInfo.processInfo.environment["DONUT_TEST_MEMORY_PROBE"] == "1" { MemoryWarningProbe() }
            #endif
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

#if DEBUG
/// UI-test hooks a test runner can reach in a running app without relaunching or routing a link
/// through the system (another installed build may claim `donut://`). Debug builds only; nothing
/// is read from the notification.
enum DebugHooks {
    /// The Darwin notification the UI tests post for a memory warning (#23): a test can't ask the
    /// simulator for one, so the app posts the one UIKit posts.
    static let memoryWarning = "com.marchvector.donut.debug.memory-warning"

    static func install() {
        CFNotificationCenterAddObserver(CFNotificationCenterGetDarwinNotifyCenter(), nil, { _, _, _, _, _ in
            DispatchQueue.main.async {
                NotificationCenter.default.post(name: UIApplication.didReceiveMemoryWarningNotification, object: UIApplication.shared)
            }
        }, memoryWarning as CFString, nil, .deliverImmediately)
    }
}

/// DONUT_TEST_MEMORY_PROBE=1 only: a 1-pt element whose accessibility value is how many memory
/// warnings arrived, so the memory-warning test can prove its warning was delivered before it
/// checks that nothing was lost.
struct MemoryWarningProbe: View {
    @State private var count = 0

    var body: some View {
        Text("memory warnings")
            .font(.system(size: 1))
            .opacity(0.02)
            .frame(width: 1, height: 1)
            .accessibilityIdentifier("debug.memory-warnings")
            .accessibilityValue("\(count)")
            .allowsHitTesting(false)
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification).receive(on: RunLoop.main)) { _ in
                count += 1
            }
    }
}
#endif

enum Theme {
    static let accent = Color(red: 0.95, green: 0.55, blue: 0.75)
    /// A selected sidebar row's fill (white text on it): the accent, darkened for contrast.
    static let selection = Color(red: 0.62, green: 0.16, blue: 0.40)
    static let dim = Color.secondary
    static let danger = Color.red
    static let mono = Font.system(.body, design: .monospaced)
    static let monoSmall = Font.system(.caption, design: .monospaced)
}

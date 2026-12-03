import SwiftUI

/// The root of one window (scene). Each window gets its own `WindowModel`, so its sessions,
/// connections and navigation are its own; a window opened for a host starts on that host.
struct DonutWindow: View {
    @State private var window: WindowModel
    @Environment(\.scenePhase) private var phase
    private let initialHost: UUID?

    init(hosts: HostStore, lock: AppLock, initialHost: UUID? = nil) {
        _window = State(initialValue: WindowModel(hosts: hosts, lock: lock))
        self.initialHost = initialHost
    }

    var body: some View {
        HostsScreen()
            .environment(window)
            .environment(window.sessions)
            .environment(window.connections)
            .focusedSceneValue(\.donutWindow, window)
            // Closing the window ends its sessions, hub feeds and SFTP; nothing else would.
            .background(SceneLifetime { [window] in window.closeAll() })
            .onChange(of: phase, initial: true) { _, p in
                guard p == .active else { return }
                WindowModel.lastActive = window
                window.connections.resume()
            }
            .onAppear {
                // A window that opens while locked gets its own lock cover.
                window.lock.sceneConnected()
                if let id = initialHost, window.path.isEmpty, window.hosts.hosts.contains(where: { $0.id == id }) {
                    window.go([.host(id)])
                }
            }
    }
}

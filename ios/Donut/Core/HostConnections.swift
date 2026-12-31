import Foundation
import Observation

/// Per-host connections (the hc dashboard feed and the SFTP session) shared by every screen of
/// a host. They live while the host is in the navigation path and close when you leave it — not
/// when a child screen is pushed (that used to close them under the chat and editor
/// screens, so a file Save silently did nothing).
@MainActor @Observable
final class HostConnections {
    private var hubs: [UUID: HubController] = [:]
    private var files: [UUID: FilesController] = [:]
    /// Each host's modules (#71). Not observed: the shell asks for one while it draws.
    @ObservationIgnored private var modules: [UUID: ModulesController] = [:]

    func hub(for host: Host, store: HostStore) -> HubController {
        if let h = hubs[host.id] { return h }
        let id = host.id
        let h = HubController(host: host, onPin: { [store] in store.setPin($0, for: id) },
                              onCore: { [store] in store.setCoreId($0, for: id) })
        // Every connection the feed makes is probed for the host's modules (#71).
        h.onConnected = { [weak self, store] ssh in
            MainActor.assumeIsolated { self?.modules(for: host, store: store).connected(ssh) }
        }
        hubs[host.id] = h
        return h
    }

    /// A host's modules: its settings, the probe's facts and what each module can do (#71).
    func modules(for host: Host, store: HostStore) -> ModulesController {
        if let m = modules[host.id] { return m }
        let m = ModulesController(host: host, store: store)
        modules[host.id] = m
        return m
    }

    /// The hub already open for a host (the palette lists its agents), without opening one.
    func existingHub(_ id: UUID) -> HubController? { hubs[id] }

    func files(for host: Host) -> FilesController {
        if let f = files[host.id] { return f }
        let f = FilesController(host: host)
        files[host.id] = f
        return f
    }

    /// Close everything for hosts no longer on screen.
    func retain(_ ids: Set<UUID>) {
        for (id, h) in hubs where !ids.contains(id) {
            hubs[id] = nil
            Task { await h.stop() }
        }
        for (id, f) in files where !ids.contains(id) {
            files[id] = nil
            Task { await f.stop() }
        }
        for (id, m) in modules where !ids.contains(id) {
            modules[id] = nil
            m.stop()
        }
    }

    /// The app is in front again: every hub feed whose SSH connection died reconnects.
    func resume() { hubs.values.forEach { $0.resume() } }

    /// The window closed: stop every hub feed and SFTP session.
    func closeAll() { retain([]) }
}

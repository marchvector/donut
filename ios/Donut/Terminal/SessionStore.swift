import Foundation
import Observation

/// Every open terminal across all hosts. Sessions outlive the screen that opened them, so you can
/// hop between agents and shells without reconnecting; mosh sessions also ride out the app
/// being backgrounded.
@MainActor @Observable
final class SessionStore {
    struct Session: Identifiable {
        let id: String
        let hostId: UUID
        let hostName: String
        let command: String?
        let controller: TerminalController
        @MainActor var label: String {
            let t = controller.title
            if !t.isEmpty { return t }
            if let c = command, c.contains("hc attach") { return c.split(separator: " ").last.map { String($0).trimmingCharacters(in: CharacterSet(charactersIn: "'")) } ?? hostName }
            return hostName
        }
    }

    static let limit = 8
    private(set) var sessions: [Session] = []

    static func key(_ hostId: UUID, _ command: String?) -> String { "\(hostId.uuidString)|\(command ?? "")" }

    /// Numbers `fresh` sessions so a second shell on the same host gets its own key.
    private var serial = 0

    /// The open session for this host + command, or a new one (connecting in the background).
    /// `fresh` always opens a new one (⌘T). Opening past the limit closes the oldest.
    func open(host: Host, command: String?, fresh: Bool = false, onPin: @escaping (String) -> Void) -> Session {
        var key = Self.key(host.id, command)
        if fresh {
            serial += 1
            key += "#\(serial)"
        } else if let s = sessions.first(where: { $0.id == key }) {
            if case .ended = s.controller.phase { Task { await s.controller.connect() } }
            if case .failed = s.controller.phase { Task { await s.controller.connect() } }
            return s
        }
        var h = host
        if let command { h.startCommand = command }
        let s = Session(id: key, hostId: host.id, hostName: host.name, command: command,
                        controller: TerminalController(host: h, onPin: onPin))
        sessions.append(s)
        if sessions.count > Self.limit { close(sessions[0].id) }
        Task { await s.controller.connect() }
        return s
    }

    func session(_ id: String) -> Session? { sessions.first { $0.id == id } }

    func close(_ id: String) {
        guard let i = sessions.firstIndex(where: { $0.id == id }) else { return }
        let c = sessions[i].controller
        sessions.remove(at: i)
        Task { await c.disconnect() }
    }

    /// The window closed: disconnect every session.
    func closeAll() { sessions.map(\.id).forEach(close) }

    /// Network changed or app foregrounded: every mosh session rebinds.
    func networkChanged() { sessions.forEach { $0.controller.networkChanged() } }
}

import SwiftUI
import Observation

/// One window's state (iPad: every Stage Manager window gets its own). A window owns its
/// navigation, its open sessions and its host connections, so two windows never fight over a
/// terminal; the saved hosts and the app lock stay app-wide.
@MainActor @Observable
final class WindowModel {
    let sessions = SessionStore()
    let connections = HostConnections()
    @ObservationIgnored let hosts: HostStore
    @ObservationIgnored let lock: AppLock

    /// The whole navigation: `[.host(id), …]`. On regular width the first element is the
    /// sidebar selection and the rest is the detail column's stack.
    var path: [Route] = []
    /// A link, notification tap or restored window that arrived while locked; applied on unlock.
    private(set) var pending: [Route]?
    var paletteOpen = false
    /// The terminal on screen in this window, if any (⌘1-9, ⌘W and ⌘T act on it in place).
    @ObservationIgnored private var terminal: TerminalHandle?

    /// The window the user last brought forward: a notification tap opens there, not in every
    /// window at once.
    static weak var lastActive: WindowModel?

    init(hosts: HostStore, lock: AppLock) {
        self.hosts = hosts
        self.lock = lock
    }

    private var isLocked: Bool { lock.locked && lock.enabled }

    // MARK: navigation

    /// Navigate now, or after unlock: nothing a link or push asks for opens behind the lock.
    func go(_ r: [Route]) {
        if isLocked { pending = r } else { path = r }
    }

    func applyPending() {
        if !isLocked, let r = pending { pending = nil; path = r }
    }

    /// Sidebar selection (regular width): the host at the root of the path.
    var hostSelection: UUID? {
        get { if case .host(let id) = path.first { id } else { nil } }
        set {
            guard newValue != hostSelection else { return }
            path = newValue.map { [.host($0)] } ?? []
        }
    }

    /// The detail column's stack (regular width): everything after the host.
    var detailPath: [Route] {
        get { hostSelection == nil ? [] : Array(path.dropFirst()) }
        set {
            guard let first = path.first, hostSelection != nil else { return }
            path = [first] + newValue
        }
    }

    /// The host this window is "on": the terminal's, else the selected one, else the only one.
    var currentHostId: UUID? {
        if let id = terminal?.currentId(), let s = sessions.session(id) { return s.hostId }
        if let id = hostSelection { return id }
        return hosts.hosts.count == 1 ? hosts.hosts[0].id : nil
    }

    // MARK: terminal registration

    struct TerminalHandle {
        let token: UUID
        let currentId: () -> String?
        let select: (String) -> Void
        let close: () -> Void
    }

    func attach(_ h: TerminalHandle) { terminal = h }
    func detach(_ token: UUID) { if terminal?.token == token { terminal = nil } }

    // MARK: commands (menu bar, ⌘ overlay, palette)

    /// ⌘T: a new shell on the current host, as its own session (not the existing one).
    func newShell(on hostId: UUID? = nil) {
        guard !isLocked else { return }
        guard let id = hostId ?? currentHostId, let h = hosts.hosts.first(where: { $0.id == id }) else {
            paletteOpen = true
            return
        }
        let s = sessions.open(host: h, command: nil, fresh: true) { [hosts] pin in hosts.setPin(pin, for: id) }
        show(s)
    }

    /// ⌘1-9: the n-th open session (1-based).
    func selectSession(_ n: Int) {
        guard !isLocked, n >= 1, n <= sessions.sessions.count else { return }
        show(sessions.sessions[n - 1])
    }

    /// ⌘⇧] / ⌘⇧[: the next or previous session, wrapping.
    func cycleSession(_ delta: Int) {
        guard !isLocked, !sessions.sessions.isEmpty else { return }
        let all = sessions.sessions
        let at = terminal?.currentId().flatMap { id in all.firstIndex { $0.id == id } }
        let next = at.map { (($0 + delta) % all.count + all.count) % all.count } ?? 0
        show(all[next])
    }

    /// ⌘W: close the session on screen.
    func closeSession() {
        guard !isLocked else { return }
        terminal?.close()
    }

    /// The window's scene went away: end every terminal and host connection it owns, since
    /// nothing else holds them to account (a connecting controller keeps itself alive).
    func closeAll() {
        terminal = nil
        pending = nil
        path = []
        sessions.closeAll()
        connections.closeAll()
        if WindowModel.lastActive === self { WindowModel.lastActive = nil }
    }

    func openPalette() {
        guard !isLocked else { return }
        paletteOpen = true
    }

    /// Bring a session up: in place when a terminal is on screen, else navigate to it.
    func show(_ s: SessionStore.Session) {
        guard !isLocked else { return }
        if let t = terminal { t.select(s.id) } else { path = [.host(s.hostId), .session(s.hostId, id: s.id)] }
    }
}

private struct DonutWindowKey: FocusedValueKey { typealias Value = WindowModel }

extension FocusedValues {
    /// The focused window's model, for the app's menu commands.
    var donutWindow: WindowModel? {
        get { self[DonutWindowKey.self] }
        set { self[DonutWindowKey.self] = newValue }
    }
}

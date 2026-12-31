import Foundation
import Observation

/// One host's modules (#71): the person's choices, the capability probe's facts, and what every
/// module can do with them, all decided in the core (`HostModules`, docs/MODULES.md). Choices and
/// facts are kept in the host's saved record, so they survive relaunch; the facts are probed again
/// in the background once they are 15 minutes old.
@MainActor @Observable
final class ModulesController {
    /// Every module the app knows, in the default order.
    static let registry: [ModuleSpec] = moduleRegistry()
    static func spec(_ id: String) -> ModuleSpec? { registry.first { $0.id == id } }

    let hostId: UUID
    private(set) var statuses: [ModuleStatus] = []
    private(set) var shell: ModuleShell
    private(set) var facts: HostFacts?
    private(set) var probing = false
    /// Why the last probe failed (the cached facts, if any, still apply).
    private(set) var probeProblem: String?
    /// Bumped on every change of the settings book: a setting's new value changes no status, and
    /// Observation skips an equal `statuses`, so views reading `value` watch this.
    private(set) var revision = 0

    @ObservationIgnored private let book: HostModules
    @ObservationIgnored private let store: HostStore
    @ObservationIgnored private weak var ssh: SshSession?
    @ObservationIgnored private var loop: Task<Void, Never>?

    init(host: Host, store: HostStore) {
        hostId = host.id
        self.store = store
        book = HostModules(settingsJson: host.modules, factsJson: host.facts)
        shell = book.shell()
        refresh()
    }

    /// The host's live SSH connection (the hub's), for modules that run host CLIs through the core.
    var session: SshSession? { ssh }

    func status(_ id: String) -> ModuleStatus? { statuses.first { $0.id == id } }
    /// On, and the host has what it needs: gate a module's live data on this.
    func isAvailable(_ id: String) -> Bool { status(id)?.available ?? false }
    func value(_ id: String, _ key: String) -> String {
        _ = revision
        return book.value(id: id, key: key) ?? ""
    }

    func setEnabled(_ id: String, _ on: Bool) {
        book.setEnabled(id: id, enabled: on)
        saveSettings()
    }

    @discardableResult
    func setValue(_ id: String, _ key: String, _ value: String) -> Bool {
        guard book.setValue(id: id, key: key, value: value) else { return false }
        saveSettings()
        return true
    }

    /// A drag in the Modules screen (List's onMove offsets, over `statuses`).
    func move(fromOffsets from: IndexSet, toOffset to: Int) {
        guard let first = from.first, first < statuses.count else { return }
        let id = statuses[first].id
        book.moveModule(id: id, to: UInt32(to > first ? to - 1 : to))
        saveSettings()
    }

    /// A new SSH connection to the host (the hub's): probe now if the facts are due, and keep
    /// checking while it lives.
    func connected(_ ssh: SshSession) {
        self.ssh = ssh
        loop?.cancel()
        loop = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                if self.book.probeDue(nowMs: Self.nowMs) { await self.probe() }
                try? await Task.sleep(for: .seconds(300))
            }
        }
    }

    /// "Check again" in the Modules screen.
    func reprobe() async { await probe() }

    func stop() {
        loop?.cancel()
        loop = nil
        ssh = nil
    }

    private func probe() async {
        guard let ssh, !probing, !ssh.isClosed() else { return }
        probing = true
        defer { probing = false }
        do {
            let f = try await ssh.probeHost()
            book.setFacts(facts: f)
            probeProblem = nil
            store.setFacts(book.factsJson(), for: hostId)
        } catch {
            probeProblem = TerminalController.describe(error)
        }
        refresh()
    }

    private func saveSettings() {
        store.setModules(book.settingsJson(), for: hostId)
        refresh()
    }

    private func refresh() {
        revision += 1
        statuses = book.statuses()
        shell = book.shell()
        facts = book.facts()
    }

    private static var nowMs: UInt64 { UInt64(Date().timeIntervalSince1970 * 1000) }
}

import Foundation
import UIKit
import Observation

/// The herdr dashboard for one host: SSH + HcHub, kept while the host screen is open.
@MainActor @Observable
final class HubController {
    enum Phase: Equatable { case connecting, confirmPin(String), live, noHc(String), failed(String) }

    private(set) var phase: Phase = .connecting
    private(set) var agents: [AgentRow] = []
    private(set) var problem: String?
    private(set) var org: OrgSnapshot?
    private(set) var orgError: String?
    private var orgRefresh: Task<Void, Never>?
    private var ssh: SshSession?
    private(set) var hub: HcHub?
    private var host: Host
    private let onPin: (String) -> Void
    private let onCore: (String) -> Void

    init(host: Host, onPin: @escaping (String) -> Void, onCore: @escaping (String) -> Void = { _ in }) {
        self.host = host
        self.onPin = onPin
        self.onCore = onCore
    }

    var needsYou: [AgentRow] { agents.filter(\.blocked) }
    var others: [AgentRow] { agents.filter { !$0.blocked } }

    private var started = false

    /// Connect once; screens that share this controller call it freely.
    func startIfNeeded() async {
        guard !started else { return }
        await start()
    }

    func start() async {
        started = true
        phase = .connecting
        problem = nil
        do {
            let ssh = try await SshSession.connect(target: host.target, signer: try DeviceKey.loadOrCreate())
            self.ssh = ssh
            do {
                hub = try await ssh.openHub(observer: Obs(self))
                refresh()
                phase = .live
                if let hub {
                    onCore(hub.coreId())
                    if let token = PushDelegate.token {
                        // Best effort: a host without write access to ~/.config just won't push.
                        try? await hub.registerDevice(platform: "ios", token: token, label: UIDevice.current.name,
                                                      env: PushDelegate.environment, route: host.id.uuidString)
                    }
                }
            } catch DonutError.Network(let why) {
                phase = .noHc(why)
            }
        } catch DonutError.HostKeyUnpinned(let fp) {
            phase = .confirmPin(fp)
        } catch {
            phase = .failed(TerminalController.describe(error))
        }
    }

    func trust(_ fp: String) async {
        host.pin = fp
        onPin(fp)
        await start()
    }

    /// The app came back to the foreground: reconnect if the SSH connection under the feed died
    /// while we were away (iOS cuts a suspended app's sockets; a NAT forgets it). Without this
    /// the host screen sat on "SSH connection closed" until you left it and came back.
    func resume() {
        guard started else { return }
        if ssh?.isClosed() == true { Task { await reconnect() } }
    }

    private var reconnecting = false

    /// A fresh SSH connection and hc feed. Not from the background: iOS would freeze it
    /// mid-handshake; `resume()` picks it up on return.
    private func reconnect() async {
        guard started, !reconnecting, UIApplication.shared.applicationState != .background else { return }
        reconnecting = true
        defer { reconnecting = false }
        try? await Task.sleep(for: .milliseconds(500))
        guard started else { return }
        hub?.stop()
        await ssh?.disconnect()
        hub = nil; ssh = nil
        await start()
    }

    func stop() async {
        started = false
        hub?.stop()
        await ssh?.disconnect()
        hub = nil; ssh = nil
    }

    func peek(_ address: String) async -> String {
        guard let hub else { return "" }
        return (try? await hub.readScreen(address: address, lines: 60)) ?? "Couldn't read the screen."
    }

    /// The command a terminal runs to show `address` (nil = hc's own picker).
    func attachCommand(_ address: String?) -> String {
        hub?.attachCommand(address: address) ?? "hc"
    }

    fileprivate func refresh() {
        agents = hub?.agents() ?? []
        // Statuses changed: re-join the org, coalesced so a burst of events costs one read.
        if org != nil, orgRefresh == nil {
            orgRefresh = Task { try? await Task.sleep(for: .seconds(2)); await loadOrg(); orgRefresh = nil }
        }
    }

    func loadOrg() async {
        guard let hub else { return }
        do { org = try await hub.org(); orgError = nil } catch { orgError = TerminalController.describe(error) }
    }
    fileprivate func status(_ p: String?) {
        problem = p
        // The core gives up on a closed SSH connection (it can't make a new one): we do.
        if p != nil, ssh?.isClosed() == true { Task { await reconnect() } }
    }
}

private final class Obs: HubObserver, @unchecked Sendable {
    weak var owner: HubController?
    @MainActor init(_ o: HubController) { owner = o }
    func onAgentsChanged() { DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.refresh() } } }
    func onHubStatus(problem: String?) { DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.status(problem) } } }
}

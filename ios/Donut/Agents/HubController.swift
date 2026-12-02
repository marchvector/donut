import Foundation
import Observation

/// The herdr dashboard for one host: SSH + HcHub, kept while the host screen is open.
@MainActor @Observable
final class HubController {
    enum Phase: Equatable { case connecting, confirmPin(String), live, noHc(String), failed(String) }

    private(set) var phase: Phase = .connecting
    private(set) var agents: [AgentRow] = []
    private(set) var problem: String?
    private var ssh: SshSession?
    private(set) var hub: HcHub?
    private var host: Host
    private let onPin: (String) -> Void

    init(host: Host, onPin: @escaping (String) -> Void) {
        self.host = host
        self.onPin = onPin
    }

    var needsYou: [AgentRow] { agents.filter(\.blocked) }
    var others: [AgentRow] { agents.filter { !$0.blocked } }

    func start() async {
        phase = .connecting
        do {
            let ssh = try await SshSession.connect(target: host.target, signer: try DeviceKey.loadOrCreate())
            self.ssh = ssh
            do {
                hub = try await ssh.openHub(observer: Obs(self))
                refresh()
                phase = .live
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

    func stop() async {
        hub?.close()
        await ssh?.close()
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

    fileprivate func refresh() { agents = hub?.agents() ?? [] }
    fileprivate func status(_ p: String?) { problem = p }
}

private final class Obs: HubObserver, @unchecked Sendable {
    weak var owner: HubController?
    @MainActor init(_ o: HubController) { owner = o }
    func onAgentsChanged() { DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.refresh() } } }
    func onHubStatus(problem: String?) { DispatchQueue.main.async { [weak self] in MainActor.assumeIsolated { self?.owner?.status(problem) } } }
}

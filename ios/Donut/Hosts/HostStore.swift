import Foundation
import Observation

/// A saved server. Nothing here is secret: the pin is a public fingerprint and the private key
/// lives in the Secure Enclave (DeviceKey).
struct Host: Codable, Identifiable, Hashable {
    var id: UUID
    var name: String
    var host: String
    var port: UInt16 = 22
    var user: String
    var home: String?
    var pin: String?
    /// Run instead of the login shell, e.g. `hc` (agent picker) or `hc attach t3`.
    var startCommand: String?
    /// Prefer mosh (roams, survives sleep); falls back to SSH when the host has no mosh-server.
    var useMosh: Bool = true
    /// hc's core id, learned on connect; push notifications name the host by it.
    var coreId: String?
    /// The host's module settings (#71): `HostModules.settingsJson()`. Absent for a host saved
    /// before modules existed, which reads as the defaults.
    var modules: String?
    /// The capability probe's last facts, cached with their time: `HostModules.factsJson()`.
    var facts: String?

    enum CodingKeys: String, CodingKey { case id, name, host, port, user, home, pin, startCommand, useMosh, coreId, modules, facts }

    init(id: UUID = UUID(), name: String, host: String, port: UInt16 = 22, user: String, home: String? = nil,
         pin: String? = nil, startCommand: String? = nil, useMosh: Bool = true) {
        self.id = id; self.name = name; self.host = host; self.port = port; self.user = user
        self.home = home; self.pin = pin; self.startCommand = startCommand; self.useMosh = useMosh
    }

    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(UUID.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        host = try c.decode(String.self, forKey: .host)
        port = try c.decodeIfPresent(UInt16.self, forKey: .port) ?? 22
        user = try c.decode(String.self, forKey: .user)
        home = try c.decodeIfPresent(String.self, forKey: .home)
        pin = try c.decodeIfPresent(String.self, forKey: .pin)
        startCommand = try c.decodeIfPresent(String.self, forKey: .startCommand)
        useMosh = try c.decodeIfPresent(Bool.self, forKey: .useMosh) ?? true
        coreId = try c.decodeIfPresent(String.self, forKey: .coreId)
        modules = try? c.decodeIfPresent(String.self, forKey: .modules)
        facts = try? c.decodeIfPresent(String.self, forKey: .facts)
    }

    var target: HostTarget { HostTarget(host: host, port: port, user: user, hostKeyPin: pin) }
    var subtitle: String { "\(user)@\(host)\(port == 22 ? "" : ":\(port)")" }
}

@Observable
final class HostStore {
    static let key = "donut.hosts.v1"
    var hosts: [Host] = [] { didSet { save() } }
    @ObservationIgnored private let defaults: UserDefaults

    /// `defaults`: where hosts are saved (scripts/swift-state-tests.sh loads every saved format
    /// from a scratch suite).
    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        #if DEBUG
        // UI tests: start from exactly these hosts (JSON array), ignoring what's saved.
        if let seed = ProcessInfo.processInfo.environment["DONUT_SEED_HOSTS"],
           let hosts = try? JSONDecoder().decode([Host].self, from: Data(seed.utf8)) {
            self.hosts = hosts
            return
        }
        #endif
        if let data = defaults.data(forKey: Self.key),
           let saved = try? JSONDecoder().decode([Host].self, from: data) {
            hosts = saved
        }
    }

    func upsert(_ h: Host) {
        if let i = hosts.firstIndex(where: { $0.id == h.id }) { hosts[i] = h } else { hosts.append(h) }
    }

    func remove(at offsets: IndexSet) { hosts.remove(atOffsets: offsets) }

    func remove(id: UUID) { hosts.removeAll { $0.id == id } }

    func setPin(_ pin: String, for id: UUID) {
        guard let i = hosts.firstIndex(where: { $0.id == id }) else { return }
        hosts[i].pin = pin
    }

    /// Remember a host's hc core id (push taps find the host by it). A host can't take an id
    /// another saved host already has.
    func setCoreId(_ core: String, for id: UUID) {
        guard !core.isEmpty, core.count <= 128, let i = hosts.firstIndex(where: { $0.id == id }), hosts[i].coreId != core,
              !hosts.contains(where: { $0.id != id && $0.coreId == core }) else { return }
        hosts[i].coreId = core
    }

    /// Keep a host's module settings (#71). Bounded: a blob past 64 KiB is the core's to refuse.
    func setModules(_ json: String, for id: UUID) {
        guard json.utf8.count <= 64 << 10, let i = hosts.firstIndex(where: { $0.id == id }), hosts[i].modules != json else { return }
        hosts[i].modules = json
    }

    /// Cache a host's probe facts (#71).
    func setFacts(_ json: String?, for id: UUID) {
        guard (json?.utf8.count ?? 0) <= 64 << 10, let i = hosts.firstIndex(where: { $0.id == id }), hosts[i].facts != json else { return }
        hosts[i].facts = json
    }

    private func save() {
        if let data = try? JSONEncoder().encode(hosts) { defaults.set(data, forKey: Self.key) }
    }
}

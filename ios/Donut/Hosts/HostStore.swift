import Foundation
import Observation

/// A saved server. Nothing here is secret: the pin is a public fingerprint and the private key
/// lives in the Secure Enclave (DeviceKey).
struct Host: Codable, Identifiable, Hashable {
    var id = UUID()
    var name: String
    var host: String
    var port: UInt16 = 22
    var user: String
    var home: String?
    var pin: String?
    /// Run instead of the login shell, e.g. `hc` (agent picker) or `hc attach t3`.
    var startCommand: String?

    var target: HostTarget { HostTarget(host: host, port: port, user: user, hostKeyPin: pin) }
    var subtitle: String { "\(user)@\(host)\(port == 22 ? "" : ":\(port)")" }
}

@Observable
final class HostStore {
    private static let key = "donut.hosts.v1"
    var hosts: [Host] = [] { didSet { save() } }

    init() {
        if let data = UserDefaults.standard.data(forKey: Self.key),
           let saved = try? JSONDecoder().decode([Host].self, from: data) {
            hosts = saved
        }
    }

    func upsert(_ h: Host) {
        if let i = hosts.firstIndex(where: { $0.id == h.id }) { hosts[i] = h } else { hosts.append(h) }
    }

    func remove(at offsets: IndexSet) { hosts.remove(atOffsets: offsets) }

    func setPin(_ pin: String, for id: UUID) {
        guard let i = hosts.firstIndex(where: { $0.id == id }) else { return }
        hosts[i].pin = pin
    }

    private func save() {
        if let data = try? JSONEncoder().encode(hosts) { UserDefaults.standard.set(data, forKey: Self.key) }
    }
}

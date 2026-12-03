import Foundation

/// Where a notification tap goes. donut-notifier's payload carries
/// `{"donut": {"route": <the id this app gave the host when it registered>, "address": "t3"}}`.
/// Only a saved host whose key is pinned can be opened, so a tap for a host that was deleted
/// (its notifier still has this phone's token) or never pinned, or one with a malformed agent
/// address, goes nowhere. Foundation only: scripts/swift-state-tests.sh runs it on macOS.
func pushTarget(_ info: [AnyHashable: Any], hosts: [Host]) -> (host: UUID, address: String)? {
    guard let d = info["donut"] as? [String: Any], let route = d["route"] as? String, let id = UUID(uuidString: route),
          let address = d["address"] as? String, isValidAddress(address: address),
          hosts.contains(where: { $0.id == id && $0.pin != nil }) else { return nil }
    return (id, address)
}

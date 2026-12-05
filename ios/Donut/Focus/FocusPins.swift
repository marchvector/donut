import Foundation
import Observation

/// The one pinned agent (focus mode). Saved, so the focus view comes back after a relaunch; the
/// name lets `HcHub.pinned` find the agent again if hc renumbered it.
struct FocusPin: Codable, Equatable {
    var hostId: UUID
    var address: String
    var name: String
}

@MainActor @Observable
final class FocusPins {
    static let shared = FocusPins()
    private static let key = "donut.focus.v1"
    private let defaults: UserDefaults

    private(set) var pin: FocusPin? {
        didSet {
            if let pin, let data = try? JSONEncoder().encode(pin) { defaults.set(data, forKey: Self.key) }
            else { defaults.removeObject(forKey: Self.key) }
        }
    }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        #if DEBUG
        // UI tests start every test unpinned, whatever an earlier test left behind.
        if ProcessInfo.processInfo.environment["DONUT_TEST_CLEAR_FOCUS"] == "1" { defaults.removeObject(forKey: Self.key) }
        #endif
        // Stored data is re-checked: an address that isn't one is dropped, never sent to hc.
        if let data = defaults.data(forKey: Self.key), let p = try? JSONDecoder().decode(FocusPin.self, from: data),
           isValidAddress(address: p.address) {
            pin = p
        }
    }

    func isPinned(host: UUID, address: String) -> Bool { pin?.hostId == host && pin?.address == address }

    /// Pin `address` (replacing any other pin), or unpin it when it's the pinned one.
    func toggle(host: UUID, address: String, name: String) {
        if isPinned(host: host, address: address) { pin = nil; return }
        guard isValidAddress(address: address) else { return }
        pin = FocusPin(hostId: host, address: address, name: String(name.prefix(200)))
    }

    func unpin() { pin = nil }

    @ObservationIgnored private var restored = false
    /// The pin to reopen at launch: once per process, so going back from it stays back.
    func takeLaunchRestore() -> FocusPin? {
        guard !restored else { return nil }
        restored = true
        return pin
    }

    /// The pinned agent came back under another address (hc restarted) or was renamed: follow it,
    /// storing its address and name now so the next lookup matches the right agent.
    func follow(host: UUID, from old: String, to new: String, name: String) {
        let name = String(name.prefix(200))
        guard isPinned(host: host, address: old), old != new || pin?.name != name, isValidAddress(address: new) else { return }
        pin = FocusPin(hostId: host, address: new, name: String(name.prefix(200)))
    }
}

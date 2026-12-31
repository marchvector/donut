// The app's stored state and push routing, run on macOS against the app's own sources (#26):
// hosts saved by every earlier app version load, a push tap for a deleted host goes nowhere, and
// a missing or corrupted Keychain key is replaced with a clear message. Uses the real Keychain
// (a scratch item) and a scratch UserDefaults suite. Run: scripts/swift-state-tests.sh
import Foundation
import SwiftUI // HostStore.remove(atOffsets:) is SwiftUI's, as in the app

var failures = 0
func check(_ ok: Bool, _ what: String) {
    print(ok ? "ok  " : "FAIL", what)
    if !ok { failures += 1 }
}

let fixtures = URL(fileURLWithPath: CommandLine.arguments[1])
let a = UUID(uuidString: "0D5E1A52-7C3B-4E8B-9A11-2B7F3C4D5E6F")!
let b = UUID(uuidString: "9F8E7D6C-5B4A-4392-8170-6F5E4D3C2B1A")!
let pin = "SHA256:Zm9vYmFyYmF6cXV4Zm9vYmFyYmF6cXV4Zm9vYmFyYmE"

func scratchDefaults(_ tag: String) -> (UserDefaults, () -> Void) {
    let suite = "donut.state-tests.\(tag).\(getpid())"
    let d = UserDefaults(suiteName: suite)!
    d.removePersistentDomain(forName: suite)
    return (d, { d.removePersistentDomain(forName: suite) })
}

// MARK: hosts saved by every earlier version (ios/StateTests/make-host-fixtures.sh made them)

/// (fixture, whether that version saved useMosh, whether it saved coreId)
let formats: [(String, Bool, Bool)] = [
    ("hosts-6964a35.json", false, false),
    ("hosts-303857a.json", true, false),
    ("hosts-af0ace1.json", true, true),
]
for (file, savedMosh, savedCore) in formats {
    let (d, cleanup) = scratchDefaults("hosts")
    defer { cleanup() }
    let bytes = try! Data(contentsOf: fixtures.appendingPathComponent(file))
    d.set(bytes, forKey: HostStore.key)
    let store = HostStore(defaults: d)
    check(store.hosts.count == 2, "\(file): both saved hosts load (got \(store.hosts.count))")
    guard store.hosts.count == 2 else { continue }
    let (x, y) = (store.hosts[0], store.hosts[1])
    check(x.id == a && x.name == "studio mac" && x.host == "studio.tail1234.ts.net" && x.port == 22 && x.user == "tyler"
          && x.home == "/Users/tyler" && x.pin == pin && x.startCommand == "hc" && x.useMosh,
          "\(file): every field of a full host survives: \(x)")
    check(x.coreId == (savedCore ? "core-7f3a" : nil), "\(file): coreId \(x.coreId ?? "nil")")
    check(y.id == b && y.name == "pi" && y.host == "10.0.0.7" && y.port == 2222 && y.user == "pi"
          && y.home == nil && y.pin == nil && y.startCommand == nil && y.coreId == nil,
          "\(file): a minimal, unpinned host on another port: \(y)")
    check(y.useMosh == !savedMosh, "\(file): useMosh is \(savedMosh ? "what was saved (off)" : "on by default when never saved")")
    // Any change re-saves in today's format; loading that gives back the same hosts.
    store.setCoreId("core-pi", for: b)
    let again = HostStore(defaults: d).hosts
    check(again.count == 2 && again[0] == x && again[1].coreId == "core-pi" && { var z = again[1]; z.coreId = nil; return z == y }(),
          "\(file): re-saved in today's format and loaded again, nothing lost")
}

do {
    // A newer app's save (downgrade, or a field added later): unknown keys are ignored.
    let (d, cleanup) = scratchDefaults("hosts-future")
    defer { cleanup() }
    var arr = try! JSONSerialization.jsonObject(with: Data(contentsOf: fixtures.appendingPathComponent("hosts-af0ace1.json"))) as! [[String: Any]]
    arr[0]["fromTheFuture"] = ["anything": 1]
    d.set(try! JSONSerialization.data(withJSONObject: arr), forKey: HostStore.key)
    let h = HostStore(defaults: d).hosts
    check(h.count == 2 && h[0].coreId == "core-7f3a", "a save with keys from a later version still loads")
}

do {
    // Modules (#71): a host saved before modules has none (the core reads that as the defaults);
    // its settings and probe facts are kept, survive a relaunch, and a wrong-typed value doesn't
    // lose the host.
    let (d, cleanup) = scratchDefaults("hosts-modules")
    defer { cleanup() }
    d.set(try! Data(contentsOf: fixtures.appendingPathComponent("hosts-af0ace1.json")), forKey: HostStore.key)
    let store = HostStore(defaults: d)
    check(store.hosts.allSatisfy { $0.modules == nil && $0.facts == nil }, "older saves have no module settings or facts")
    let m = HostModules(settingsJson: store.hosts[0].modules, factsJson: store.hosts[0].facts)
    check(m.order().count == moduleRegistry().count && m.probeDue(nowMs: 1), "no settings: every module, defaults, a probe due")
    m.setEnabled(id: "work-jira", enabled: false)
    store.setModules(m.settingsJson(), for: a)
    store.setFacts("{\"probed_at_ms\":5,\"complete\":true,\"git\":true}", for: a)
    store.setModules(String(repeating: "x", count: 70_000), for: b)
    let again = HostStore(defaults: d).hosts
    let back = HostModules(settingsJson: again[0].modules, factsJson: again[0].facts)
    check(back.status(id: "work-jira")?.state == .off && back.facts()?.git == true, "module settings and facts survive a relaunch")
    check(again[1].modules == nil, "an oversized settings blob isn't kept")
    var arr = try! JSONSerialization.jsonObject(with: d.data(forKey: HostStore.key)!) as! [[String: Any]]
    arr[0]["modules"] = 42
    d.set(try! JSONSerialization.data(withJSONObject: arr), forKey: HostStore.key)
    let typed = HostStore(defaults: d).hosts
    check(typed.count == 2 && typed[0].modules == nil && typed[0].facts != nil, "a non-string modules value is dropped, not the host")
}

// MARK: push taps (the notifier's payload: {"donut": {"route": <host id>, "address": …}})

func tap(_ route: Any, _ address: Any) -> [AnyHashable: Any] {
    ["aps": ["alert": ["title": "builder", "body": "builder has a question"], "badge": 1], "donut": ["route": route, "address": address]]
}

do {
    let (d, cleanup) = scratchDefaults("push")
    defer { cleanup() }
    let store = HostStore(defaults: d)
    store.hosts = [Host(id: a, name: "studio", host: "studio", user: "tyler", pin: pin), Host(id: b, name: "pi", host: "pi", user: "pi")]
    let t = pushTarget(tap(a.uuidString, "t3"), hosts: store.hosts)
    check(t?.host == a && t?.address == "t3", "a tap opens the pinned host's agent")
    check(pushTarget(tap(a.uuidString.lowercased(), "lab-box/t9"), hosts: store.hosts)?.address == "lab-box/t9", "a remote agent's address")
    check(pushTarget(tap(UUID().uuidString, "t3"), hosts: store.hosts) == nil, "a tap from a host this phone never saved goes nowhere")
    check(pushTarget(tap(b.uuidString, "t3"), hosts: store.hosts) == nil, "a tap for an unpinned host goes nowhere")
    for bad in ["", "-rf", "t1; rm -rf ~", "t1\nt2", "../t1", String(repeating: "t", count: 300)] {
        check(pushTarget(tap(a.uuidString, bad), hosts: store.hosts) == nil, "a malformed address goes nowhere: \(bad.debugDescription.prefix(40))")
    }
    check(pushTarget(tap("not-a-uuid", "t3"), hosts: store.hosts) == nil, "a route that isn't a host id")
    check(pushTarget(tap(a.uuidString, 3), hosts: store.hosts) == nil, "an address that isn't a string")
    check(pushTarget(["donut": "t3"], hosts: store.hosts) == nil && pushTarget([:], hosts: store.hosts) == nil, "no donut payload")
    // The host is deleted after its notifier sent the push (its devices.json still has us).
    let pending = tap(a.uuidString, "t3")
    store.remove(at: IndexSet(integer: 0))
    check(pushTarget(pending, hosts: store.hosts) == nil, "a tap for a host deleted since the push goes nowhere")
    check(pushTarget(pending, hosts: HostStore(defaults: d).hosts) == nil, "... and still nowhere after a relaunch")
}

// MARK: the device key in the Keychain

do {
    let tag = "dev.donut.state-tests.key.\(getpid())"
    let (d, cleanup) = scratchDefaults("key")
    defer { cleanup(); Keychain.delete(tag) }
    Keychain.delete(tag)
    func load() -> DeviceKey? {
        do { return try DeviceKey.loadOrCreate(tag: tag, comment: "state-test", defaults: d) } catch {
            check(false, "loadOrCreate threw: \(error)")
            return nil
        }
    }
    func signs(_ k: DeviceKey) -> Bool { (try? k.signDer(data: Data("challenge".utf8)))?.isEmpty == false }

    if let k1 = load() {
        check(k1.recovered == nil, "first launch: a new key, and nothing to warn about")
        let k2 = load()
        check(k2?.publicKeyOpenssh() == k1.publicKeyOpenssh() && k2?.recovered == nil, "the next launch loads the same key")

        for (what, junk) in [("junk bytes", Data("not a key".utf8)), ("an empty item", Data()), ("a truncated key", Data(repeating: 7, count: 31))] {
            let before = load()?.publicKeyOpenssh()
            DeviceKey.forgetRecoveryNotice() // so this case's check sees only this case's load
            try? Keychain.write(tag, junk)
            check((try? Keychain.read(tag)) == junk, "\(what) is in the Keychain now")
            guard let k3 = load() else { continue }
            check(k3.recovered == DeviceKey.unreadableNotice, "\(what): replaced, and it says so: \(k3.recovered ?? "nil")")
            check(k3.publicKeyOpenssh() != before && signs(k3), "\(what): a new, working key")
            check(DeviceKey.recoveryNotice == DeviceKey.unreadableNotice, "\(what): the notice is there for the authorized_keys error")
            let k4 = load()
            check(k4?.publicKeyOpenssh() == k3.publicKeyOpenssh() && k4?.recovered == nil, "\(what): the new key was saved and loads quietly")
        }

        let before = load()?.publicKeyOpenssh()
        DeviceKey.forgetRecoveryNotice()
        Keychain.delete(tag)
        if let k5 = load() {
            check(k5.recovered == DeviceKey.missingNotice, "a key that went missing is replaced, and it says so: \(k5.recovered ?? "nil")")
            check(DeviceKey.recoveryNotice == DeviceKey.missingNotice, "missing: the notice is there for the authorized_keys error")
            check(k5.publicKeyOpenssh() != before && signs(k5), "missing: a new, working key")
            check(load()?.recovered == nil, "missing: the new key loads quietly next time")
        }
        // A fresh install (no key was ever made here) is not a recovery.
        Keychain.delete(tag)
        d.removeObject(forKey: "\(tag).made")
        check(load()?.recovered == nil, "a fresh install's first key is not a recovery")
    }
}

print(failures == 0 ? "STATE OK" : "STATE FAIL: \(failures) failed")
exit(failures == 0 ? 0 : 1)

// macOS smoke test of the generated Swift bindings against tools/testsshd.
// Run: scripts/swift-smoke.sh
import Foundation

final class Observer: TerminalObserver, @unchecked Sendable {
    let updates = DispatchSemaphore(value: 0)
    var exited = false
    func onUpdate() { updates.signal() }
    func onTitle(title: String) {}
    func onBell() {}
    func onExit(exitStatus: UInt32?) { exited = true; updates.signal() }
}

func waitFor(_ term: TerminalSession, _ obs: Observer, _ needle: String) {
    let deadline = Date().addingTimeInterval(5)
    while Date() < deadline {
        if term.text().joined(separator: "\n").contains(needle) { return }
        _ = obs.updates.wait(timeout: .now() + 0.2)
    }
    fatalError("never saw \(needle): \(term.text())")
}

let args = CommandLine.arguments
let port = UInt16(args[1])!
let pin = args[2]
let key = DeviceKey.ephemeral()
print(coreVersion())
print("key:", key.publicKeyOpenssh().prefix(40), "...")

let done = DispatchSemaphore(value: 0)
Task {
    do {
        // Unpinned connect must surface the fingerprint, never silently trust.
        do {
            _ = try await SshSession.connect(target: HostTarget(host: "127.0.0.1", port: port, user: "smoke", hostKeyPin: nil), signer: key)
            fatalError("unpinned connect succeeded")
        } catch DonutError.HostKeyUnpinned(let fp) {
            precondition(fp == pin, "fingerprint \(fp) != \(pin)")
            print("unpinned -> fingerprint ok")
        }
        let s = try await SshSession.connect(target: HostTarget(host: "127.0.0.1", port: port, user: "smoke", hostKeyPin: pin), signer: key)
        print("exec:", try await s.exec(command: "uname").trimmingCharacters(in: .whitespacesAndNewlines))
        let obs = Observer()
        let term = try await s.openTerminal(cols: 60, rows: 10, command: nil, observer: obs)
        waitFor(term, obs, "donut testsshd xterm-256color 60x10")
        try term.sendText(text: "hello")
        try term.sendKey(key: .enter, mods: KeyMods(ctrl: false, alt: false, shift: false))
        waitFor(term, obs, "$ hello")
        try term.resize(cols: 40, rows: 8)
        waitFor(term, obs, "[resize 40x8]")
        let snap = term.snapshot()
        precondition(snap.cols == 40 && snap.rows.count == 8)
        let green = snap.rows.flatMap(\.runs).first { $0.text.hasPrefix("donut testsshd") }
        print("styled run:", green.map { "\($0.text.prefix(14)) fg=\($0.fg.r),\($0.fg.g),\($0.fg.b) bold=\($0.bold)" } ?? "scrolled off")
        print(term.text().joined(separator: "\n"))
        await s.close()
        print("SMOKE OK")
    } catch {
        print("SMOKE FAIL:", error)
        exit(1)
    }
    done.signal()
}
done.wait()

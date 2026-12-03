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
    func onConnection(staleSeconds: UInt32?) {}
}

func waitFor(_ term: TerminalSession, _ obs: Observer, _ needle: String) {
    let deadline = Date().addingTimeInterval(5)
    while Date() < deadline {
        if term.text().joined(separator: "\n").contains(needle) { return }
        _ = obs.updates.wait(timeout: .now() + 0.2)
    }
    fatalError("never saw \(needle): \(term.text())")
}

final class HubObs: HubObserver, @unchecked Sendable {
    let changed = DispatchSemaphore(value: 0)
    func onAgentsChanged() { changed.signal() }
    func onHubStatus(problem: String?) { if let problem { print("hub status:", problem) } }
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
        // files leg: sftp subsystem served from testsshd's sandbox.
        let files = try await s.openFiles()
        let home = try await files.home()
        let names = try await files.list(dir: home).map(\.name)
        precondition(names.contains("projects") && names.contains("README.md"), "\(names)")
        let path = pathJoin(dir: home, name: "smoke.txt")
        try await files.write(path: path, data: Data("written by smoke\n".utf8))
        let back = try await files.read(path: path)
        precondition(String(decoding: back, as: UTF8.self) == "written by smoke\n")
        try await files.remove(path: path)
        print("files: \(names.count) entries in \(home), write/read/remove ok")

        // hub leg: fake hc in testsshd replays the list fixture, then t1 turns blocked.
        let hobs = HubObs()
        let hub = try await s.openHub(observer: hobs)
        let deadline0 = Date().addingTimeInterval(5)
        while hub.needsYou() < 2 && Date() < deadline0 { _ = hobs.changed.wait(timeout: .now() + 0.2) }
        let agents = hub.agents()
        precondition(hub.needsYou() == 2, "expected rory + t1 blocked, got \(agents.map { ($0.address, $0.state) })")
        precondition(agents.first?.blocked == true && agents.allSatisfy { $0.address != "t3" })
        let peek = try await hub.readScreen(address: "t1", lines: 20)
        precondition(peek.contains("fake screen of t1"), peek)
        precondition(hub.attachCommand(address: "t1").hasSuffix("exec hc attach t1'"))
        try await hub.registerDevice(platform: "ios", token: "abcd1234", label: "smoke", env: "sandbox", route: "r1")
        try await hub.registerDevice(platform: "ios", token: "beef5678", label: "smoke", env: "sandbox", route: "r1")
        let devs = String(decoding: try await files.read(path: pathJoin(dir: home, name: ".config/donut/devices.json")), as: UTF8.self)
        precondition(devs.contains("beef5678") && !devs.contains("abcd1234"), "re-registering replaces the phone's old token: \(devs)")
        // layouts leg: built-ins plus the user doc the fake hc serves for donut.layouts.
        let cat = await hub.layouts()
        precondition(cat.problem == nil, "layouts doc: \(cat.problem ?? "")")
        precondition(cat.layouts.map(\.id).starts(with: ["agents", "kanban"]) && cat.layouts.contains { $0.id == "acme" && !$0.builtin })
        let byStatus = try await hub.render(layoutId: "agents")
        precondition(byStatus.groups.first?.title == "Blocked" && byStatus.groups.first?.items.count == 2, "\(byStatus.groups.map(\.title))")
        let acme = try await hub.render(layoutId: "acme")
        precondition(acme.card == .tail && acme.tailLines == 3 && acme.groups.flatMap(\.items).map(\.address) == ["t1"], "\(acme)")
        let teams = try await hub.render(layoutId: "teams")
        precondition(teams.problem == nil && teams.groups.contains { $0.title == "acme-eng" }, "\(teams.groups.map(\.title)) \(teams.problem ?? "")")
        let repo = try await hub.render(layoutId: "repo")
        precondition(repo.groups.map(\.title) == ["No repo"], "fake cwds are not repos: \(repo.groups.map(\.title))")
        do { _ = try await hub.render(layoutId: "nope"); fatalError("unknown layout rendered") } catch DonutError.Network {}
        // start leg: templates.list from the fixture, terminal.run announces a created agent.
        let tpl = await hub.templates()
        precondition(tpl.problem == nil && tpl.templates.map(\.name) == ["broken", "fixer", "reviewer"], "\(tpl)")
        let demo = pathJoin(dir: home, name: "projects/demo")
        let started = try await hub.startAgent(spec: StartAgentSpec(template: "reviewer", cwd: demo, prompt: "review main.rs", name: "smoke-rev"))
        precondition(started.firstMessageSent == true && hub.attachCommand(address: started.address).hasSuffix("attach \(started.address)'"))
        let deadline1 = Date().addingTimeInterval(5)
        while !hub.agents().contains(where: { $0.address == started.address }) && Date() < deadline1 { _ = hobs.changed.wait(timeout: .now() + 0.2) }
        precondition(hub.agents().contains { $0.address == started.address && $0.name == "smoke-rev" }, "started agent not on the dashboard")
        do { _ = try await hub.startAgent(spec: StartAgentSpec(template: nil, cwd: nil, prompt: "", name: "smoke-rev")); fatalError("duplicate name started") }
        catch DonutError.Network(let m) { precondition(m.contains("already has that name"), m) }
        do { _ = try await hub.startAgent(spec: StartAgentSpec(template: nil, cwd: "projects", prompt: "", name: nil)); fatalError("relative cwd sent") }
        catch DonutError.Network {}
        print("start: \(tpl.templates.count) templates, started \(started.address) in \(started.cwd ?? "?")")
        hub.close()
        print("hub: \(agents.count) agents, needs-you \(hub.needsYou()), peek ok, \(cat.layouts.count) layouts")

        // mosh leg: testsshd launches a loopback mosh-server; we switch to UDP and type through it.
        let mobs = Observer()
        let mosh = try await s.openMosh(cols: 50, rows: 8, command: "ignored", observer: mobs)
        precondition(mosh.isMosh())
        waitFor(mosh, mobs, "donut mosh ok")
        try mosh.sendText(text: "over-udp\r")
        waitFor(mosh, mobs, "over-udp")
        mosh.roam()
        try mosh.sendText(text: "roamed\r")
        waitFor(mosh, mobs, "roamed")
        try mosh.sendKey(key: .char(c: "d"), mods: KeyMods(ctrl: true, alt: false, shift: false))
        let deadline = Date().addingTimeInterval(5)
        while !mobs.exited && Date() < deadline { _ = mobs.updates.wait(timeout: .now() + 0.2) }
        precondition(mobs.exited, "mosh session did not shut down")
        print("mosh: output, typing, roam, shutdown ok")
        await s.close()
        print("SMOKE OK")
    } catch {
        print("SMOKE FAIL:", error)
        exit(1)
    }
    done.signal()
}
done.wait()

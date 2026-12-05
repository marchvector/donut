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
    /// Asked at each status callback: is the SSH session under the hub closed? (The app's
    /// HubController reconnects on a problem reported with its session closed.)
    var sessionClosed: () -> Bool = { false }
    private let lock = NSLock()
    private var _closedProblems: [String] = []
    var closedProblems: [String] { lock.lock(); defer { lock.unlock() }; return _closedProblems }
    func onAgentsChanged() { changed.signal() }
    func onHubStatus(problem: String?) {
        guard let problem else { return }
        print("hub status:", problem)
        if sessionClosed() { lock.lock(); _closedProblems.append(problem); lock.unlock() }
    }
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
        // focus leg: pin resolves, blocked t1 offers its menu, answers and quick replies go to hc.
        precondition(hub.pinned(address: "t1", name: "whatever")?.address == "t1")
        let picks = try await hub.choices(address: "t1")
        precondition(picks.map(\.label).prefix(2) == ["Redis", "SQLite"] && picks[0].selected, "\(picks)")
        try await hub.answer(address: "t1", key: "2", label: "SQLite")
        do { try await hub.answer(address: "t1", key: "2", label: "Green"); fatalError("stale answer sent") } catch DonutError.Network {}
        do { _ = try await hub.sendReply(address: "t1", text: "go", force: false); fatalError("blocked send went through") }
        catch DonutError.Network(let why) { precondition(why.contains("send anyway"), why) }
        let sent = try await hub.sendReply(address: "t1", text: "go\u{1b}[2J", force: true)
        precondition(sent.turn == 5 && sent.started == true)
        do { try await hub.pressKey(address: "t1", key: "ctrl+d"); fatalError("unsafe key pressed") } catch DonutError.Network {}
        try await hub.pressKey(address: "t1", key: "esc")
        precondition(hub.attachCommand(address: "t1").hasSuffix("exec hc attach t1'"))
        // one-tap answers (#8): t1 shows an AskUserQuestion list, lab-box/t9 a Bash permission.
        guard let q = try await hub.readPrompt(address: "t1") else { fatalError("t1 prompt didn't parse") }
        precondition(q.kind == "question" && q.options.map(\.label).first == "Redis" && q.options.last?.answerable == false, "\(q)")
        try await hub.answerPrompt(address: "t1", fingerprint: q.fingerprint, n: 1, confirmedLasting: false)
        guard let perm = try await hub.readPrompt(address: "lab-box/t9") else { fatalError("t9 prompt didn't parse") }
        precondition(perm.kind == "permission" && perm.options.map(\.lasting) == [false, true, true, false], "\(perm)")
        // Each refusal is the specific one (any error, e.g. a timeout, would not prove no key went out).
        do { try await hub.answerPrompt(address: "lab-box/t9", fingerprint: perm.fingerprint, n: 2, confirmedLasting: false); fatalError("lasting sent unconfirmed") }
        catch DonutError.Network(let why) { precondition(why == "That option grants a lasting permission; confirm it first", why) }
        do { try await hub.answerPrompt(address: "lab-box/t9", fingerprint: "fnv1a64:0", n: 1, confirmedLasting: false); fatalError("stale prompt answered") }
        catch DonutError.Network(let why) { precondition(why == "The prompt changed; look again", why) }
        try await hub.answerPrompt(address: "lab-box/t9", fingerprint: perm.fingerprint, n: 4, confirmedLasting: false)
        let none = try await hub.readPrompt(address: "t3")
        precondition(none == nil, "t3 isn't blocked")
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
        let kanban = try await hub.render(layoutId: "kanban")
        precondition(kanban.style == .board && kanban.groups.map(\.title) == ["Blocked", "Working", "Idle / Done", "Error"]
            && kanban.groups[0].attention && kanban.groups[0].items.count == 2, "\(kanban.groups.map { ($0.title, $0.items.count) })")
        let line = try await hub.screenTail(address: "t3", lines: kanban.tailLines)
        precondition(line == ">", "the last non-blank screen line: \(line)")
        let acme = try await hub.render(layoutId: "acme")
        precondition(acme.card == .tail && acme.tailLines == 3 && acme.groups.flatMap(\.items).map(\.address) == ["t1"], "\(acme)")
        let teams = try await hub.render(layoutId: "teams")
        precondition(teams.problem == nil && teams.groups.contains { $0.title == "acme-eng" }, "\(teams.groups.map(\.title)) \(teams.problem ?? "")")
        let repo = try await hub.render(layoutId: "repo")
        // testsshd's fake git: /home/fake/acme is a repo on main; lab-box/t9 is remote, so Other.
        precondition(repo.problem == nil && repo.groups.map(\.title) == ["acme", "Other"], "repo: \(repo.groups.map(\.title)) \(repo.problem ?? "")")
        precondition(repo.groups[0].items.map(\.address) == ["t1"] && repo.groups[0].items[0].branch == "main", "\(repo.groups[0].items)")
        precondition(repo.groups[1].items.allSatisfy { $0.branch == nil })
        let again = try await hub.render(layoutId: "repo") // served from the per-cwd cache
        precondition(again.groups.map(\.title) == ["acme", "Other"])
        // wall leg (#4): a grid of throttled screen tails.
        let wall = try await hub.render(layoutId: "wall")
        precondition(wall.style == .grid && wall.card == .tail && wall.tailLines == 8, "\(wall)")
        precondition(wallColumns(width: 390) == 2 && wallColumns(width: 700) == 3 && wallColumns(width: 1024) == 4)
        let w1 = try await hub.wallTail(address: "t3", lines: 8)
        precondition(w1.fresh && w1.lines == ["fake screen of t3", ">"], "\(w1)")
        let w2 = try await hub.wallTail(address: "t3", lines: 8)
        precondition(!w2.fresh && w2.lines == w1.lines, "an unchanged card is served from the cache: \(w2)")
        let w3 = try await hub.wallTail(address: "t3", lines: 3)
        precondition(!w3.fresh && (w3.retryAfterMs ?? 0) > 0, "a change inside 2 s is held back: \(w3)")
        do { _ = try await hub.wallTail(address: "-rf", lines: 8); fatalError("bad address read") } catch DonutError.Network {}
        do { _ = try await hub.render(layoutId: "nope"); fatalError("unknown layout rendered") } catch DonutError.Network {}
        // spend leg (#15): testsshd writes a spend.json with tokens around today.
        let spend = try await hub.spend(nowMs: Int64(Date().timeIntervalSince1970 * 1000), utcOffsetMinutes: Int32(TimeZone.current.secondsFromGMT() / 60))
        precondition(spend.found && spend.total.today == 3500, "spend: \(spend.total)")
        precondition(spend.agents.contains { $0.name == "Ada Ceo" && $0.today == 1500 && $0.known }, "\(spend.agents.map { ($0.name, $0.today) })")
        // fleet leg (#6): this hub alongside a host that refuses connections and one still connecting.
        var downWhy = ""
        do { _ = try await SshSession.connect(target: HostTarget(host: "127.0.0.1", port: 1, user: "smoke", hostKeyPin: pin), signer: key) }
        catch { downWhy = "\(error)" }
        let fleet = fleetView(hosts: [
            FleetHostInput(id: "down", label: "Down", state: .unreachable, problem: downWhy, hub: nil),
            FleetHostInput(id: "slow", label: "Slow", state: .connecting, problem: nil, hub: nil),
            FleetHostInput(id: "smoke", label: "Smoke", state: .live, problem: nil, hub: hub),
        ])
        precondition(fleet.needsYouTotal == 2 && fleet.needsYou.allSatisfy { $0.hostLabel == "Smoke" && $0.item.blocked },
                     "\(fleet.needsYou.map { ($0.hostLabel, $0.item.address) })")
        precondition((fleet.live, fleet.connecting, fleet.unreachable) == (1, 1, 1) && fleet.hosts.map(\.label) == ["Down", "Slow", "Smoke"])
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
        hub.stop()
        print("hub: \(agents.count) agents, needs-you \(hub.needsYou()), peek + focus ok, \(cat.layouts.count) layouts")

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
        await s.disconnect()

        // #23 background -> resume: a host whose TCP connections die (testsshd --drop-after). The
        // hub reports a problem while its session reads closed (what HubController keys its
        // reconnect on), a mosh session bootstrapped over that connection lives on, and a new
        // connection gets a working hub.
        if args.count > 4, let dport = UInt16(args[3]) {
            let target = HostTarget(host: "127.0.0.1", port: dport, user: "smoke", hostKeyPin: args[4])
            let ds = try await SshSession.connect(target: target, signer: key)
            let dobs = HubObs()
            dobs.sessionClosed = { ds.isClosed() }
            let dhub = try await ds.openHub(observer: dobs)
            let dmobs = Observer()
            let dmosh = try await ds.openMosh(cols: 60, rows: 10, command: nil, observer: dmobs)
            waitFor(dmosh, dmobs, "donut mosh ok")
            let until = Date().addingTimeInterval(15)
            while dobs.closedProblems.isEmpty && Date() < until { try await Task.sleep(for: .milliseconds(100)) }
            precondition(ds.isClosed(), "the dropped connection doesn't read closed")
            precondition(!dobs.closedProblems.isEmpty, "the hub never reported a problem with its session closed")
            try dmosh.sendText(text: "after-drop\r")
            waitFor(dmosh, dmobs, "after-drop")
            let again = try await SshSession.connect(target: target, signer: key)
            let aobs = HubObs()
            let ahub = try await again.openHub(observer: aobs)
            let deadline1 = Date().addingTimeInterval(5)
            while ahub.needsYou() < 2 && Date() < deadline1 { _ = aobs.changed.wait(timeout: .now() + 0.2) }
            precondition(ahub.needsYou() == 2, "the new hub isn't live")
            let apeek = try await ahub.readScreen(address: "t1", lines: 5)
            precondition(apeek.contains("fake screen of t1"), apeek)
            dhub.stop(); ahub.stop(); dmosh.end()
            await again.disconnect()
            print("drop: hub reports its closed session (\(dobs.closedProblems.first!)), mosh lives on, a new hub works")
        }
        print("SMOKE OK")
    } catch {
        print("SMOKE FAIL:", error)
        exit(1)
    }
    done.signal()
}
done.wait()

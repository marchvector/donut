import UIKit
import XCTest

/// App Store screenshots (#56): the hero screens, each in every appearance asked for, saved as
/// PNG attachments named `store.<appearance>.<NN-name>` (kept even when the test passes) and,
/// when the runner has `STORE_SHOTS_OUT`, also written to `<STORE_SHOTS_OUT>/<appearance>/<NN-name>.png`
/// (the simulator shares the Mac's file system).
///
/// Run with `scripts/store-screenshots.sh ios` (docs/STORE-SCREENSHOTS.md), which serves the
/// `store` testsshd scenario. These tests run only in that scenario, or with
/// `TEST_RUNNER_STORE_SHOTS=1` against any other (DonutUITests.runsInThisScenario).
///
/// | Runner env | Meaning |
/// |---|---|
/// | STORE_APPEARANCES | `light,dark` (default), or one of them |
/// | STORE_CHAT_AGENT | the agent whose chat transcript is shot (default `t1`) |
/// | STORE_HOST_NAME | the saved host's name on screen (default `devbox`) |
/// | STORE_SHOTS_OUT | also write the PNGs here |
///
/// Nothing here compares: what to look for in the shots is the reviewer's call. The host is
/// seeded with a store-friendly name and user (no test names on screen), and every screen is
/// reached through the DEBUG `--open-url` launch argument where a route exists, so a shot does
/// not depend on scrolling.
extension DonutUITests {
    var storeHostName: String { env["STORE_HOST_NAME"].flatMap { $0.isEmpty ? nil : $0 } ?? "devbox" }

    var storeChatAgent: String { env["STORE_CHAT_AGENT"].flatMap { $0.isEmpty ? nil : $0 } ?? "t1" }

    var storeAppearances: [XCUIDevice.Appearance] {
        let names = (env["STORE_APPEARANCES"] ?? "light,dark").lowercased()
            .split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
        let list: [XCUIDevice.Appearance] = names.compactMap { $0 == "light" ? .light : $0 == "dark" ? .dark : nil }
        return list.isEmpty ? [.light, .dark] : list
    }

    func storeAppearanceName(_ a: XCUIDevice.Appearance) -> String { a == .dark ? "dark" : "light" }

    /// The one saved host, under its store name and a generic user (testsshd accepts any user).
    func storeSeed() -> String {
        let port = Int(env["DONUT_TEST_PORT"] ?? "") ?? 0
        let pin = env["DONUT_TEST_PIN"] ?? ""
        return #"[{"id":"\#(hostId)","name":"\#(storeHostName)","host":"127.0.0.1","port":\#(port),"user":"demo","pin":"\#(pin)","useMosh":true}]"#
    }

    /// Relaunch in `appearance` at the standard text size, with the store host, opening
    /// `donut://host/<id>/<route>` (`""`: the host screen; nil: the hosts list).
    func storeLaunch(_ appearance: XCUIDevice.Appearance, route: String? = nil) {
        XCUIDevice.shared.appearance = appearance
        var args = ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryL"]
        if let route { args += ["--open-url", "donut://host/\(hostId)" + (route.isEmpty ? "" : "/\(route)")] }
        relaunch(arguments: args, environment: ["DONUT_SEED_HOSTS": storeSeed()])
    }

    /// The host screen is up (its agents or its shell section), then its first events are in.
    func storeHostUp(timeout: TimeInterval = 20) -> Bool {
        let up = NSPredicate { _, _ in
            ["Needs you", "Agents", "Shell"].contains { self.app.staticTexts[$0].firstMatch.exists }
        }
        guard XCTWaiter().wait(for: [expectation(for: up, evaluatedWith: nil)], timeout: timeout) == .completed else { return false }
        idle(1.5)
        return true
    }

    /// The first one-tap answer button on screen (`answer-<address>-<n>`).
    var storeAnswer: XCUIElement { app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'answer-'")).firstMatch }

    /// Host screen → Layouts → `layout` from the picker, settled.
    func storeOpenLayout(_ layout: String, until ready: String) -> Bool {
        guard storeHostUp() else { return false }
        let find = { self.app.buttons["Layouts"].firstMatch.exists ? self.app.buttons["Layouts"].firstMatch : self.app.staticTexts["Layouts"].firstMatch }
        guard reveal(finding: find, timeout: 30) else { return false }
        find().tap()
        let picker = app.buttons["layout-picker"]
        guard picker.waitForExistence(timeout: 15) else { return false }
        // The catalog loads after the screen appears; the menu is empty until then.
        let item = app.buttons[layout].firstMatch
        for _ in 0..<5 where !item.exists {
            picker.tap()
            if item.waitForExistence(timeout: 2) { break }
            app.tap()
        }
        guard item.exists else { return false }
        item.tap()
        guard any(ready).waitForExistence(timeout: 15) else { return false }
        idle(3) // the wall's cards read their screens
        return true
    }

    /// A screenshot once two in a row are byte-identical (animations done), as PNG in the
    /// screen's own orientation (drawn through UIKit, which applies the image's orientation:
    /// a landscape iPad shot comes out landscape).
    func storeSettledPNG() -> Data? {
        var last: Data?
        var shot = XCUIScreen.main.screenshot()
        for _ in 0..<10 {
            idle(0.6)
            shot = XCUIScreen.main.screenshot()
            let d = shot.pngRepresentation
            if d == last { break }
            last = d
        }
        let image = shot.image
        let format = UIGraphicsImageRendererFormat()
        format.scale = image.scale
        format.opaque = true
        format.preferredRange = .standard
        return UIGraphicsImageRenderer(size: image.size, format: format).image { _ in
            image.draw(in: CGRect(origin: .zero, size: image.size))
        }.pngData()
    }

    /// Shoot `name` in every appearance: `open` relaunches into it (true once it's on screen and
    /// settled). One appearance failing doesn't hide the others.
    func storeShot(_ name: String, orientation: UIDeviceOrientation = .portrait, open: (XCUIDevice.Appearance) -> Bool) {
        let before = XCUIDevice.shared.appearance
        addTeardownBlock {
            XCUIDevice.shared.appearance = before
            XCUIDevice.shared.orientation = .portrait
        }
        continueAfterFailure = true
        XCUIDevice.shared.orientation = orientation
        var problems: [String] = []
        for a in storeAppearances {
            let look = storeAppearanceName(a)
            guard open(a) else { problems.append("\(look): \(name) not reached"); continue }
            guard let png = storeSettledPNG() else { problems.append("\(look): \(name): no screenshot"); continue }
            let attachment = XCTAttachment(data: png, uniformTypeIdentifier: "public.png")
            attachment.name = "store.\(look).\(name)"
            attachment.lifetime = .keepAlways
            add(attachment)
            if let out = env["STORE_SHOTS_OUT"], !out.isEmpty {
                let url = URL(fileURLWithPath: out).appendingPathComponent(look).appendingPathComponent(name + ".png")
                do {
                    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                    try png.write(to: url)
                } catch { problems.append("\(look): \(name): can't write \(url.path): \(error)") }
            }
        }
        XCTAssertTrue(problems.isEmpty, "store screenshots:\n" + problems.joined(separator: "\n"))
    }

    // MARK: the screens (NN- orders them in the listing; keep store/screenshots/captions.json in step)

    /// The dashboard: Needs you, with a one-tap answer on screen.
    @objc func testStore01NeedsYou() {
        storeShot("01-needs-you") { a in
            storeLaunch(a, route: "")
            return storeHostUp() && reveal(storeAnswer, timeout: 20) && { idle(1); return true }()
        }
    }

    /// A live shell over mosh, with the key bar.
    @objc func testStore02Terminal() {
        storeShot("02-terminal") { a in
            storeLaunch(a, route: "shell")
            guard terminal.waitForExistence(timeout: 20) else { return false }
            // The key bar is the keyboard's accessory: the terminal holds the keyboard.
            if !app.buttons["keybar.compose"].waitForExistence(timeout: 3) { terminal.tap() }
            _ = app.buttons["keybar.compose"].waitForExistence(timeout: 5)
            // The keyboard's first-run "slide to type" tip covers it: dismiss it.
            let tip = app.buttons["Continue"].firstMatch
            if tip.waitForExistence(timeout: 2) { tip.tap(); idle(1) }
            guard holds("the shell drew something", timeout: 20, { !self.terminalText().trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) else { return false }
            // Shoot once the screen's text stops changing (the scenario's shell may still be printing).
            var last = ""
            for _ in 0..<10 {
                let now = terminalText()
                if now == last { break }
                last = now
                idle(1)
            }
            return true
        }
    }

    @objc func testStore03Kanban() {
        storeShot("03-kanban") { a in
            storeLaunch(a, route: "")
            return storeOpenLayout("Kanban", until: "layout-board")
        }
    }

    @objc func testStore04Wall() {
        storeShot("04-wall") { a in
            storeLaunch(a, route: "")
            return storeOpenLayout("Wall", until: "wall")
        }
    }

    /// An agent's chat transcript (the `chat/<address>` route).
    @objc func testStore05Chat() {
        storeShot("05-chat") { a in
            storeLaunch(a, route: "chat/\(storeChatAgent)")
            guard any("chat.voice").waitForExistence(timeout: 20) else { return false }
            idle(2.5) // the transcript's first read
            return true
        }
    }

    @objc func testStore06Files() {
        storeShot("06-files") { a in
            storeLaunch(a, route: "files")
            guard app.navigationBars.element(boundBy: 0).waitForExistence(timeout: 20) else { return false }
            idle(1)
            guard labelled("Opening files").waitForNonExistence(timeout: 20) else { return false }
            // Into the repo: the home folder lists testsshd's own bookkeeping files.
            let repo = app.staticTexts["quillfern-web"].firstMatch
            guard repo.waitForExistence(timeout: 10) else { return false }
            repo.tap()
            guard app.staticTexts["package.json"].firstMatch.waitForExistence(timeout: 20) else { return false }
            idle(1.5)
            return true
        }
    }

    @objc func testStore07Company() {
        storeShot("07-company") { a in
            storeLaunch(a, route: "company")
            guard app.navigationBars["Company"].waitForExistence(timeout: 20) else { return false }
            idle(2.5)
            return true
        }
    }

    /// iPad only: landscape, the hosts sidebar beside the host's dashboard.
    @objc func testStore08IPadSplit() throws {
        try XCTSkipUnless(isPad, "iPad only")
        storeShot("08-ipad-split", orientation: .landscapeLeft) { a in
            storeLaunch(a, route: "")
            guard storeHostUp() else { return false }
            guard app.staticTexts[storeHostName].firstMatch.waitForExistence(timeout: 10) else { return false }
            idle(1.5)
            return true
        }
    }
}

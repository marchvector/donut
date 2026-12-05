import XCTest

/// End-to-end: the real app in the simulator against tools/testsshd (fake hc, SFTP sandbox,
/// real mosh-server, loopback port forwards). Run with scripts/ios-ui-tests.sh.
final class DonutUITests: XCTestCase {
    let hostId = "11111111-2222-3333-4444-555555555555"
    var app: XCUIApplication!

    /// The testsshd scenario this run is against (scripts/ios-ui-tests.sh sets it; docs/TESTING.md).
    var scenario: String { ProcessInfo.processInfo.environment["DONUT_SCENARIO"] ?? "default" }

    /// The multi-server manifest (tools/testsshd/fleet.sh) when the run started a fleet:
    /// [{name, port, pin, presented, flags}]. Empty otherwise.
    var manifest: [[String: Any]] {
        guard let s = ProcessInfo.processInfo.environment["DONUT_TEST_MANIFEST"], let d = s.data(using: .utf8),
              let v = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]] else { return [] }
        return v
    }

    /// A fleet server by name: its port and the pin the app should hold for it.
    func fleetServer(_ name: String) -> (port: Int, pin: String?)? {
        guard let e = manifest.first(where: { $0["name"] as? String == name }), let port = e["port"] as? Int else { return nil }
        return (port, e["pin"] as? String)
    }

    /// Which scenario a test belongs to, from its name: `testIn<Scenario>…` (scenario in
    /// CamelCase: testInNeedsYou… → needs-you) runs only against that scenario; every other test
    /// is a `default` test.
    static func camel(_ scenario: String) -> String {
        // multi-host#alpha → MultiHostAlpha: a method name can't hold '#'.
        scenario.split(whereSeparator: { $0 == "-" || $0 == "#" }).map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined()
    }

    /// The scenarios screenshot goldens (#27) are taken in: one of each kind of screen content
    /// (the fixture host, nothing, a big org, every prompt kind, hostile text, a host without hc).
    /// Every scenario would be ~5 hours a run; these six cover the same screens in about one.
    /// Keep scripts/update-goldens.sh's list in step.
    static let snapshotScenarios: Set<String> = ["default", "empty", "big-org", "needs-you", "hostile", "multi-host#gamma"]

    func runsInThisScenario() -> Bool {
        let method = name.split(separator: " ").last.map { String($0.dropLast()) } ?? name
        // Store screenshots (#56, StoreScreenshots.swift): the store scenario, or asked for by
        // TEST_RUNNER_STORE_SHOTS=1 (scripts/store-screenshots.sh) against any other.
        if method.hasPrefix("testStore") {
            return scenario == "store" || ProcessInfo.processInfo.environment["STORE_SHOTS"] == "1"
        }
        if method.hasPrefix("testIn") { return method.hasPrefix("testIn" + Self.camel(scenario)) }
        // Screenshot goldens (#27) are taken on every scenario but `live`, whose timeline moves.
        if method.hasPrefix("testSnapshot") { return Self.snapshotScenarios.contains(scenario) }
        return scenario == "default"
    }

    override func setUpWithError() throws {
        continueAfterFailure = false
        try XCTSkipUnless(runsInThisScenario(), "not a \(scenario) scenario test")
        let env = ProcessInfo.processInfo.environment
        guard let port = env["DONUT_TEST_PORT"], let pin = env["DONUT_TEST_PIN"] else {
            XCTFail("run via scripts/ios-ui-tests.sh (needs DONUT_TEST_PORT / DONUT_TEST_PIN)")
            return
        }
        app = XCUIApplication()
        app.launchEnvironment = ["DONUT_SEED_HOSTS": seed(port: Int(port) ?? 0, pin: pin), "DONUT_NO_LOCK": "1", "DONUT_NO_PUSH": "1",
                                 "DONUT_TEST_CLEAR_FOCUS": "1"]
        app.launch()
    }

    /// The one saved host the app starts with ("testsshd (dev)", so `openHost` finds it).
    func seed(port: Int, pin: String, useMosh: Bool = true) -> String {
        #"[{"id":"\#(hostId)","name":"testsshd (dev)","host":"127.0.0.1","port":\#(port),"user":"tyler","pin":"\#(pin)","useMosh":\#(useMosh)}]"#
    }

    /// Quit and launch again with these launch arguments (`-UIPreferredContentSizeCategoryName …`)
    /// and extra environment (another seed host). The base environment stays.
    func relaunch(arguments: [String] = [], environment extra: [String: String] = [:]) {
        app.terminate()
        app.launchArguments = arguments
        for (k, v) in extra { app.launchEnvironment[k] = v }
        app.launch()
    }

    override func tearDown() { app?.terminate() }

    // MARK: helpers

    func openHost() {
        let row = app.staticTexts["testsshd (dev)"].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        row.tap()
    }

    var terminal: XCUIElement { app.descendants(matching: .any)["terminal"] }

    func terminalText() -> String { (terminal.value as? String) ?? "" }

    /// Wait until the terminal shows `needle`.
    func waitTerminal(_ needle: String, timeout: TimeInterval = 15, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(terminal.waitForExistence(timeout: timeout), "no terminal", file: file, line: line)
        let p = NSPredicate { _, _ in self.terminalText().contains(needle) }
        let ok = XCTWaiter().wait(for: [expectation(for: p, evaluatedWith: nil)], timeout: timeout) == .completed
        XCTAssertTrue(ok, "terminal never showed \"\(needle)\"; had: \(terminalText())", file: file, line: line)
    }

    func tapCell(_ label: String, timeout: TimeInterval = 15, file: StaticString = #filePath, line: UInt = #line) {
        let find = { self.app.buttons[label].firstMatch.exists ? self.app.buttons[label].firstMatch : self.app.staticTexts[label].firstMatch }
        XCTAssertTrue(reveal(finding: find, timeout: timeout), "missing \(label)", file: file, line: line)
        find().tap()
    }

    /// Wait for an element, scrolling the screen's list when it isn't there: a lazy list only
    /// creates the rows on screen, and the host screen's agent sections push Shell and friends
    /// below the fold. Scrolls down up to ten times (far enough for big-org's 60 agents), then
    /// back up, until `timeout`.
    /// The screen's list: on an iPad the detail column's, not the sidebar's (UIKit names that one
    /// "Sidebar"; it comes first and, floating over the detail, can span the whole window).
    var mainList: XCUIElement {
        let lists = app.collectionViews.allElementsBoundByIndex.filter { $0.exists && !$0.frame.isEmpty }
        return lists.last { $0.identifier != "Sidebar" } ?? app.collectionViews.firstMatch
    }

    @discardableResult
    func reveal(finding find: () -> XCUIElement, timeout: TimeInterval = 15) -> Bool {
        if find().waitForExistence(timeout: min(3, timeout)), find().isHittable { return true }
        let end = Date().addingTimeInterval(timeout)
        var swipes = 0
        while Date() < end {
            let el = find()
            if el.exists && el.isHittable { return true }
            let list = mainList
            let target: XCUIElement = list.exists ? list : app!
            if (swipes / 10) % 2 == 0 { target.swipeUp() } else { target.swipeDown() }
            swipes += 1
        }
        let el = find()
        return el.exists && el.isHittable
    }

    @discardableResult
    func reveal(_ el: XCUIElement, timeout: TimeInterval = 15) -> Bool { reveal(finding: { el }, timeout: timeout) }

    func openShell() {
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
    }

    // MARK: tests

    func testDashboardShowsNeedsYou() {
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
        XCTAssertTrue(app.staticTexts["acme-eng-lead"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["rory"].exists)
    }

    func testShellOverMoshTypesAndEchoes() {
        openShell()
        app.typeText("hello\n")
        waitTerminal("hello")
    }

    func testComposeSendsText() {
        openShell()
        app.buttons["keybar.compose"].tap()
        let box = app.textViews["compose.text"]
        XCTAssertTrue(box.waitForExistence(timeout: 5))
        box.tap()
        box.typeText("from compose")
        app.buttons["compose.send"].tap()
        waitTerminal("from compose")
    }

    func testFilesEditAndSave() {
        openHost()
        tapCell("Files")
        tapCell("notes.txt")
        let editor = app.textViews["editor"]
        XCTAssertTrue(editor.waitForExistence(timeout: 10))
        let stamp = "ui-\(Int(Date().timeIntervalSince1970))"
        editor.tap()
        editor.typeText(stamp)
        app.buttons["editor.save"].tap()
        // Saved when Save goes disabled again (text == original).
        let saved = NSPredicate(format: "isEnabled == false")
        XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: saved, evaluatedWith: app.buttons["editor.save"])], timeout: 10), .completed)
        goBack()
        tapCell("notes.txt")
        XCTAssertTrue(app.textViews["editor"].waitForExistence(timeout: 10))
        let reread = NSPredicate { _, _ in ((self.app.textViews["editor"].value as? String) ?? "").contains(stamp) }
        XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: reread, evaluatedWith: nil)], timeout: 10), .completed)
    }

    func testCompanyView() {
        openHost()
        tapCell("Company")
        XCTAssertTrue(app.staticTexts["Acme Robotics"].waitForExistence(timeout: 15))
        tapCell("acme-web")
        XCTAssertTrue(app.staticTexts["Members"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Wim One"].waitForExistence(timeout: 5))
    }

    func testChatBubbles() {
        openHost()
        let row = app.staticTexts["acme-eng-lead"]
        XCTAssertTrue(row.waitForExistence(timeout: 15))
        row.swipeLeft()
        tapCell("Chat", timeout: 5)
        XCTAssertTrue(app.staticTexts["Can you make the login page load faster?"].waitForExistence(timeout: 15))
    }

    func testTabsKeepTwoSessions() {
        openHost()
        tapCell("acme-eng-lead")
        waitTerminal("donut mosh ok")
        goBack()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        let chips = app.buttons.matching(NSPredicate(format: "label CONTAINS ' on testsshd (dev)'"))
        let two = NSPredicate { _, _ in chips.count == 2 }
        XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: two, evaluatedWith: nil)], timeout: 10), .completed,
                       "chips: \(chips.allElementsBoundByIndex.map(\.label))")
    }

    func testPortForward() {
        openHost()
        tapCell("Port forwards")
        let field = app.textFields["forward.port"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap()
        field.typeText("8765")
        app.buttons["Forward"].tap()
        let row = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'localhost:'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 15))
    }
}

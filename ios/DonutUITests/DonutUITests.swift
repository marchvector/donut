import XCTest

/// End-to-end: the real app in the simulator against tools/testsshd (fake hc, SFTP sandbox,
/// real mosh-server, loopback port forwards). Run with scripts/ios-ui-tests.sh.
final class DonutUITests: XCTestCase {
    let hostId = "11111111-2222-3333-4444-555555555555"
    var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        guard let port = env["DONUT_TEST_PORT"], let pin = env["DONUT_TEST_PIN"] else {
            XCTFail("run via scripts/ios-ui-tests.sh (needs DONUT_TEST_PORT / DONUT_TEST_PIN)")
            return
        }
        let seed = #"[{"id":"\#(hostId)","name":"testsshd (dev)","host":"127.0.0.1","port":\#(port),"user":"tyler","pin":"\#(pin)","useMosh":true}]"#
        app = XCUIApplication()
        app.launchEnvironment = ["DONUT_SEED_HOSTS": seed, "DONUT_NO_LOCK": "1", "DONUT_NO_PUSH": "1"]
        app.launch()
    }

    override func tearDown() { app?.terminate() }

    // MARK: helpers

    func openHost() {
        let row = app.staticTexts["testsshd (dev)"]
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

    func tapCell(_ label: String, timeout: TimeInterval = 15) {
        let el = app.buttons[label].firstMatch.exists ? app.buttons[label].firstMatch : app.staticTexts[label].firstMatch
        XCTAssertTrue(el.waitForExistence(timeout: timeout), "missing \(label)")
        el.tap()
    }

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
        app.navigationBars.buttons.element(boundBy: 0).tap()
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
        app.navigationBars.buttons.element(boundBy: 0).tap()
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

import XCTest

/// iPad (#16): the hardware-keyboard session commands, the ⌘K palette, and a second window with
/// its own sessions and its own lock cover. iPad only: they run under `--sizes` (or `--device`
/// with an iPad) and skip on a phone.
extension DonutUITests {
    var sessionChips: XCUIElementQuery { app.buttons.matching(NSPredicate(format: "label CONTAINS ' on testsshd (dev)'")) }

    /// ⌘T opens a shell tab, ⌘1/⌘2 switch between tabs, ⌘W closes the current one.
    @objc func testOnIPadKeyboardCommandsOpenSwitchAndCloseSessions() throws {
        try XCTSkipUnless(isPad, "iPad only (--sizes)")
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        typeInTerminal("first-tab\n")
        waitTerminal("first-tab")
        waitFor("one tab", timeout: 10) { self.sessionChips.count == 1 }

        app.typeKey("t", modifierFlags: .command)
        waitFor("⌘T opened no second tab", timeout: 15) { self.sessionChips.count == 2 }
        waitTerminal("donut mosh ok", timeout: 20)
        XCTAssertFalse(terminalText().contains("first-tab"), "⌘T showed the first tab, not a new shell")

        app.typeKey("1", modifierFlags: .command)
        waitFor("⌘1 didn't switch to the first tab", timeout: 10) { self.terminalText().contains("first-tab") }
        app.typeKey("2", modifierFlags: .command)
        waitFor("⌘2 didn't switch to the second tab", timeout: 10) { !self.terminalText().contains("first-tab") }

        app.typeKey("w", modifierFlags: .command)
        waitFor("⌘W didn't close the tab", timeout: 10) { self.sessionChips.count == 1 }
    }

    /// ⌘K opens the palette; typing ranks its entries (the core's paletteRank), and picking the
    /// top one opens it.
    @objc func testOnIPadCommandPaletteRanksAndOpens() throws {
        try XCTSkipUnless(isPad, "iPad only (--sizes)")
        XCTAssertTrue(app.staticTexts["testsshd (dev)"].waitForExistence(timeout: 10))
        app.typeKey("k", modifierFlags: .command)
        let query = app.textFields["palette.query"]
        XCTAssertTrue(query.waitForExistence(timeout: 10), "⌘K opened no palette")
        query.typeText("files")
        let top = app.buttons["palette.item.0"]
        XCTAssertTrue(top.waitForExistence(timeout: 5))
        XCTAssertTrue(top.label.hasPrefix("Files on testsshd (dev)"), "\"files\" ranked \(top.label) first")
        query.typeText(XCUIKeyboardKey.delete.rawValue + XCUIKeyboardKey.delete.rawValue + XCUIKeyboardKey.delete.rawValue
                       + XCUIKeyboardKey.delete.rawValue + XCUIKeyboardKey.delete.rawValue + "nwshl")
        // A scattered match: "New shell on testsshd (dev)".
        XCTAssertTrue(eventually(5) { self.app.buttons["palette.item.0"].label.hasPrefix("New shell on") }, "subsequence: \(app.buttons["palette.item.0"].label)")
        query.typeText("\n")
        waitTerminal("donut mosh ok", timeout: 20)
        XCTAssertEqual(sessionChips.count, 1, "the palette's New shell didn't open one tab")
    }

    /// A second window (the palette's "New window") starts without the first window's sessions;
    /// after a long background both windows are covered by the lock.
    @objc func testOnIPadSecondWindowHasItsOwnSessionsAndItsOwnLock() throws {
        try XCTSkipUnless(isPad, "iPad only (--sizes)")
        relaunch(["DONUT_NO_LOCK": nil, "DONUT_TEST_LOCK": "1"])
        XCTAssertTrue(app.staticTexts["donut is locked"].waitForExistence(timeout: 10), "the test lock isn't up (DEBUG build?)")
        app.buttons["Unlock"].tap()
        XCTAssertTrue(holds("unlocked") { !self.app.staticTexts["donut is locked"].exists })
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        waitFor("one tab", timeout: 10) { self.sessionChips.count == 1 }

        app.typeKey("k", modifierFlags: .command)
        let query = app.textFields["palette.query"]
        XCTAssertTrue(query.waitForExistence(timeout: 10))
        query.typeText("new window")
        let item = app.buttons["palette.item.0"]
        XCTAssertTrue(item.waitForExistence(timeout: 5) && item.label.hasPrefix("New window"), item.label)
        item.tap()
        waitFor("no second window", timeout: 15) { self.app.windows.count >= 2 }
        // The new window opens on the hosts list, with no open-sessions button (it has none).
        waitFor("the second window shows no hosts list", timeout: 10) { self.app.navigationBars["donut"].exists }
        XCTAssertEqual(sessionChips.count, 1, "the first window's tab was duplicated")
        XCTAssertFalse(app.buttons.matching(NSPredicate(format: "label ENDSWITH 'open sessions'")).count > 1,
                       "the second window lists the first window's sessions")

        // Past the 60 s lock delay in the background: every window is covered.
        XCUIDevice.shared.press(.home)
        idle(62)
        app.activate()
        waitFor("the lock didn't cover both windows", timeout: 15) { self.app.staticTexts.matching(NSPredicate(format: "label == %@", "donut is locked")).count >= 2 }
    }
}

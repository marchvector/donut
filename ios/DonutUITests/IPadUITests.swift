import XCTest

/// iPad (#16): the hardware-keyboard session commands, the ⌘K palette, and a second window with
/// its own sessions and its own lock cover. iPad only: they run under `--sizes` (or `--device`
/// with an iPad) and skip on a phone.
extension DonutUITests {
    /// The session strip's chips. The strip shows only with two or more sessions, so one session
    /// counts 0 here.
    var sessionChips: XCUIElementQuery { app.buttons.matching(NSPredicate(format: "label CONTAINS ' on testsshd (dev)'")) }

    /// ⌘T opens a shell tab, ⌘1/⌘2 switch between tabs, ⌘W closes the current one.
    @objc func testOnIPadKeyboardCommandsOpenSwitchAndCloseSessions() throws {
        try XCTSkipUnless(isPad, "iPad only (--sizes)")
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        typeInTerminal("first-tab\n")
        waitTerminal("first-tab")
        XCTAssertEqual(sessionChips.count, 0, "one session shows no strip")

        app.typeKey("t", modifierFlags: .command)
        waitFor("⌘T opened no second tab", timeout: 15) { self.sessionChips.count == 2 }
        waitTerminal("donut mosh ok", timeout: 20)
        XCTAssertFalse(terminalText().contains("first-tab"), "⌘T showed the first tab, not a new shell")

        app.typeKey("1", modifierFlags: .command)
        waitFor("⌘1 didn't switch to the first tab", timeout: 10) { self.terminalText().contains("first-tab") }
        app.typeKey("2", modifierFlags: .command)
        waitFor("⌘2 didn't switch to the second tab", timeout: 10) { !self.terminalText().contains("first-tab") }

        app.typeKey("w", modifierFlags: .command)
        waitFor("⌘W didn't close the tab", timeout: 10) { self.sessionChips.count == 0 }
        waitFor("⌘W closed the wrong tab", timeout: 10) { self.terminalText().contains("first-tab") }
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
        XCTAssertEqual(sessionChips.count, 0, "the palette's New shell opened more than one session")
    }

    /// A second window (the palette's "New window") starts without the first window's sessions,
    /// and after a long background both windows are covered by the lock.
    @objc func testOnIPadSecondWindowHasItsOwnSessionsAndItsOwnLock() throws {
        try XCTSkipUnless(isPad, "iPad only (--sizes)")
        relaunch(["DONUT_NO_LOCK": nil, "DONUT_TEST_LOCK": "1"])
        XCTAssertTrue(app.staticTexts["donut is locked"].waitForExistence(timeout: 10), "the test lock isn't up (DEBUG build?)")
        app.buttons["Unlock"].tap()
        XCTAssertTrue(holds("unlocked") { !self.app.staticTexts["donut is locked"].exists })
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        app.typeKey("t", modifierFlags: .command)
        waitFor("two tabs in the first window", timeout: 15) { self.sessionChips.count == 2 }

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
        // Both scenes are in the accessibility tree (stacked, one in front): find each by what it
        // holds. The first window still has its two tabs; the new one has no terminal, no tabs and
        // no open-sessions button (the hosts list shows one only for its own window's sessions).
        let chipsIn = { (w: XCUIElement) in w.buttons.matching(NSPredicate(format: "label CONTAINS ' on testsshd (dev)'")).count }
        let wins = app.windows.allElementsBoundByIndex.filter { $0.navigationBars["donut"].exists }
        XCTAssertEqual(wins.count, 2, "not two windows with a hosts list: \(app.windows.count) windows")
        let first = wins.filter { $0.descendants(matching: .any)["terminal"].exists }
        let fresh = wins.filter { !$0.descendants(matching: .any)["terminal"].exists }
        XCTAssertEqual(first.count, 1, "the first window lost its terminal")
        XCTAssertEqual(fresh.count, 1, "no window without a terminal: the new window shows a session")
        if let f = first.first { XCTAssertEqual(chipsIn(f), 2, "the first window's tabs changed") }
        if let n = fresh.first {
            XCTAssertEqual(chipsIn(n), 0, "the new window shows tabs")
            // allElementsBoundByIndex, not firstMatch: with two windows at one frame, firstMatch
            // under a window resolved to the other window's button.
            let listed = n.buttons.matching(NSPredicate(format: "label ENDSWITH 'open sessions'")).allElementsBoundByIndex
            XCTAssertTrue(listed.isEmpty, "the new window lists sessions: \(listed.map(\.label))")
            let firstListed = first.first?.buttons.matching(NSPredicate(format: "label ENDSWITH 'open sessions'")).allElementsBoundByIndex.map(\.label) ?? []
            XCTAssertEqual(firstListed, ["2 open sessions"], "the first window's own list")
        }

        // Past the 60 s lock delay in the background, every window gets the lock cover.
        XCUIDevice.shared.press(.home)
        idle(62)
        app.activate()
        let covers = app.staticTexts.matching(NSPredicate(format: "label == %@", "donut is locked"))
        waitFor("the lock didn't cover both windows (\(covers.count) covers)", timeout: 15) { covers.count >= 2 }
    }
}

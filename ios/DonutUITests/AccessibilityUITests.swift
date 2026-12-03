import XCTest

/// Accessibility (#23): Xcode's accessibility audit over the main screens, what VoiceOver hears
/// on the key bar and the dashboard, the largest Dynamic Type size, and a right-to-left locale.
extension DonutUITests {
    /// The one audit exception, and why: the terminal grid draws text it doesn't own. Its size
    /// follows pinch-to-zoom (the user's choice, kept across launches), its colours are whatever
    /// the remote program asks for, and it scrolls instead of truncating. Everything else, on
    /// every screen, must pass.
    func auditIgnores(_ issue: XCUIAccessibilityAuditIssue) -> Bool {
        guard issue.element?.identifier == "terminal" else { return false }
        return [.dynamicType, .contrast, .textClipped].contains(issue.auditType)
    }

    func audit(_ screen: String, _ types: XCUIAccessibilityAuditType = .all, file: StaticString = #filePath, line: UInt = #line) {
        var found: [String] = []
        do {
            try app.performAccessibilityAudit(for: types) { issue in
                if self.auditIgnores(issue) { return true }
                found.append("\(issue.auditType.rawValue) \(issue.element?.identifier ?? "") \"\(issue.element?.label ?? "")\": \(issue.compactDescription)")
                return true // collected: reported below, all at once
            }
        } catch {
            XCTFail("\(screen): the audit didn't run: \(error)", file: file, line: line)
        }
        XCTAssertTrue(found.isEmpty, "\(screen): \(found.count) accessibility issue(s):\n" + found.joined(separator: "\n"), file: file, line: line)
    }

    /// The audit on every main screen: hosts, a host's dashboard, the terminal with its key bar,
    /// Files, Company, Spend.
    @objc func testAccessibilityAudit() {
        XCTAssertTrue(app.staticTexts["testsshd (dev)"].waitForExistence(timeout: 10))
        audit("Hosts")
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
        XCTAssertTrue(app.buttons["answer-t1-2"].waitForExistence(timeout: 15))
        audit("Host dashboard")
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        focusTerminal()
        audit("Terminal + key bar")
        goBack()
        tapCell("Files")
        XCTAssertTrue(reveal(app.staticTexts["notes.txt"], timeout: 15))
        audit("Files")
        goBack()
        tapCell("Company")
        XCTAssertTrue(app.staticTexts["Acme Robotics"].waitForExistence(timeout: 15))
        audit("Company")
        goBack()
        tapCell("Spend")
        XCTAssertTrue(reveal(app.staticTexts["Ada Ceo"], timeout: 15))
        audit("Spend")
    }

    /// VoiceOver through the key bar: every key says a word, not a glyph, and the sticky
    /// modifiers say whether they are armed (that used to be colour only).
    @objc func testVoiceOverKeyBar() {
        openShell()
        focusTerminal()
        let glyphs = ["esc", "tab", "↑", "↓", "←", "→", "^C", "|", "~", "/", "-", "_", "`", "{", "}", "[", "]", "<", ">", "$", "&", "paste"]
        for g in glyphs {
            let key = app.buttons["key.\(g)"]
            XCTAssertTrue(key.exists, "no key.\(g)")
            XCTAssertNotEqual(key.label, g, "key \(g) is read out as its glyph")
            XCTAssertTrue(key.label.count > 2 && key.label.allSatisfy { $0.isLetter || $0 == " " }, "key \(g) says \"\(key.label)\"")
        }
        XCTAssertEqual(app.buttons["keybar.compose"].label, "Compose or dictate")

        let ctrl = app.buttons["key.ctrl"]
        XCTAssertTrue(ctrl.exists, "the Ctrl modifier isn't reachable")
        XCTAssertEqual(ctrl.label, "Control")
        XCTAssertEqual(ctrl.value as? String, "Off")
        ctrl.tap()
        waitFor("Ctrl armed for the next key", timeout: 3) { ctrl.value as? String == "Next key" && ctrl.isSelected }
        ctrl.tap()
        waitFor("Ctrl locked", timeout: 3) { ctrl.value as? String == "Locked" }
        ctrl.tap()
        waitFor("Ctrl off again", timeout: 3) { ctrl.value as? String == "Off" && !ctrl.isSelected }
        let alt = app.buttons["key.alt"]
        XCTAssertEqual(alt.label, "Alt")
        XCTAssertEqual(alt.value as? String, "Off")
    }

    /// VoiceOver on the dashboard: an agent row says who it is and that it's blocked (the state
    /// dot is colour only), and a one-tap answer says what it sends.
    @objc func testVoiceOverDashboard() {
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
        let row = app.buttons.matching(NSPredicate(format: "label CONTAINS 'acme-eng-lead'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 15), "acme-eng-lead isn't one button")
        XCTAssertTrue(row.label.contains("blocked"), "row says \"\(row.label)\", not that it's blocked")
        let answer = app.buttons["answer-t1-2"]
        XCTAssertTrue(reveal(answer, timeout: 15))
        XCTAssertTrue(answer.label.contains("SQLite"), "answer says \"\(answer.label)\"")
    }

    // MARK: Dynamic Type

    static let largestText = ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategoryAccessibilityXXXL"]

    /// The largest accessibility text size: nothing clips, and the whole flow still works
    /// (host, Needs you, a one-tap answer, the shell, compose).
    @objc func testLargestDynamicType() {
        relaunch(arguments: Self.largestText)
        let host = app.staticTexts["testsshd (dev)"]
        XCTAssertTrue(host.waitForExistence(timeout: 10))
        audit("Hosts at AX5", [.textClipped, .dynamicType])
        host.tap()
        XCTAssertTrue(reveal(app.staticTexts["Needs you"], timeout: 15))
        XCTAssertTrue(reveal(app.buttons["answer-t1-2"], timeout: 15), "one-tap answer unreachable at AX5")
        audit("Host dashboard at AX5", [.textClipped, .dynamicType])
        tapCell("Shell", timeout: 30)
        waitTerminal("donut mosh ok")
        focusTerminal()
        let compose = app.buttons["keybar.compose"]
        XCTAssertTrue(compose.isHittable)
        compose.tap()
        let box = app.textViews["compose.text"]
        XCTAssertTrue(box.waitForExistence(timeout: 5))
        XCTAssertTrue(reveal(app.buttons["compose.send"], timeout: 5), "Send is off screen at AX5")
        box.tap()
        box.typeText("big text")
        app.buttons["compose.send"].tap()
        waitTerminal("big text")
    }

    // MARK: right to left

    static let rightToLeft = ["-AppleLanguages", "(ar)", "-AppleLocale", "ar_SA",
                              "-AppleTextDirection", "YES", "-NSForceRightToLeftWritingDirection", "YES"]

    /// An Arabic, right-to-left phone: the chrome mirrors (Back sits on the right), names and
    /// terminal text stay in their own order, and the locale's number format doesn't break Spend.
    @objc func testRightToLeftLocale() {
        relaunch(arguments: Self.rightToLeft)
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
        let window = app.windows.firstMatch.frame
        let back = app.navigationBars.buttons.element(boundBy: 0)
        XCTAssertTrue(back.waitForExistence(timeout: 5))
        XCTAssertGreaterThan(back.frame.midX, window.midX, "Back isn't on the right: the layout didn't mirror")
        // A row's name is the agent's, unmirrored.
        XCTAssertTrue(app.staticTexts["acme-eng-lead"].exists)
        let answer = app.buttons["answer-t1-2"]
        XCTAssertTrue(reveal(answer, timeout: 15))
        XCTAssertTrue(answer.label.contains("SQLite"))

        tapCell("Shell")
        waitTerminal("donut mosh ok")
        typeInTerminal("abc 123\n")
        waitTerminal("abc 123")
        goBack()

        tapCell("Spend")
        XCTAssertTrue(reveal(app.staticTexts["Ada Ceo"], timeout: 15), "no spend rows in Arabic")
        XCTAssertFalse(labelled("hasn't recorded any spend").exists, "spend.json not read")
    }
}

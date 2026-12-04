import XCTest

/// The agent-view features (#3 #4 #6 #7 #8 #15) against testsshd's fake hc: t1 (acme-eng-lead)
/// turns blocked on an AskUserQuestion list, lab-box/t9 (rory) is blocked on a Bash permission,
/// and the SFTP sandbox holds teams.json and a spend.json with tokens around today.
extension DonutUITests {
    func any(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }

    func labelled(_ text: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", text)).firstMatch
    }

    /// Host → Layouts → pick `name` from the toolbar picker.
    func openLayout(_ name: String) {
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15), "hub never went live")
        tapCell("Layouts")
        let picker = app.buttons["layout-picker"]
        XCTAssertTrue(picker.waitForExistence(timeout: 10))
        // The catalog loads after the screen appears; the menu is empty until then.
        let item = app.buttons[name].firstMatch
        for _ in 0..<5 where !item.exists {
            picker.tap()
            if item.waitForExistence(timeout: 2) { break }
            app.tap() // close the (still empty) menu
        }
        XCTAssertTrue(item.exists, "no \(name) in the layout picker")
        item.tap()
    }

    @objc func testLayoutPickerKanban() {
        openLayout("Kanban")
        XCTAssertTrue(any("layout-board").waitForExistence(timeout: 10))
        let blocked = any("board-column-lane:blocked")
        XCTAssertTrue(blocked.waitForExistence(timeout: 10))
        // Both blocked agents sit in the first (Blocked) lane.
        XCTAssertTrue(blocked.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'acme-eng-lead'")).firstMatch.waitForExistence(timeout: 10))
        XCTAssertTrue(blocked.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'rory'")).firstMatch.exists)
        XCTAssertTrue(app.staticTexts["Working"].exists || any("board-column-lane:working").exists)
    }

    @objc func testWallShowsLiveScreens() {
        openLayout("Wall")
        XCTAssertTrue(any("wall").waitForExistence(timeout: 10))
        let card = any("wall-card-t1")
        XCTAssertTrue(card.waitForExistence(timeout: 10))
        // The card's mini-screen is t1's real screen tail (its question prompt), read via hc.
        let shows = NSPredicate { _, _ in card.label.contains("Enter to select") }
        XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: shows, evaluatedWith: nil)], timeout: 15), .completed,
                       "wall card: \(card.label)")
        XCTAssertTrue(any("wall-card-lab-box/t9").exists)
    }

    @objc func testOneTapAnswers() {
        openHost()
        // t1's question: a plain option answers in one tap.
        let sqlite = app.buttons["answer-t1-2"]
        XCTAssertTrue(reveal(sqlite, timeout: 20), "no one-tap answer for t1")
        XCTAssertTrue(sqlite.label.contains("SQLite"), sqlite.label)
        sqlite.tap()
        XCTAssertTrue(reveal(app.staticTexts["Sent \"SQLite\""], timeout: 10))
        // rory's Bash permission: option 2 keeps applying, so it asks a second time.
        let lasting = app.buttons["answer-lab-box/t9-2"]
        XCTAssertTrue(reveal(lasting, timeout: 10), "no one-tap answer for rory")
        lasting.tap()
        let confirm = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Yes, '")).firstMatch
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "a lasting permission went without a second ask")
        // Dismiss without choosing (a popover-style dialog has no Cancel button).
        if app.buttons["Cancel"].exists { app.buttons["Cancel"].firstMatch.tap() }
        else { app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.08)).tap() }
        XCTAssertTrue(confirm.waitForNonExistence(timeout: 5))
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Sent \"Yes'")).firstMatch.exists, "cancel still sent")
    }

    @objc func testFocusLayoutAnswersThroughPromptAnswers() throws {
        openLayout("Focus")
        // The focus layout pages through blocked agents; each shows the shared one-tap answers.
        let answer = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'answer-'")).firstMatch
        XCTAssertTrue(answer.waitForExistence(timeout: 15), "focus panel has no one-tap answers")
        XCTAssertTrue(app.textFields["focus.reply"].exists || app.textViews["focus.reply"].exists)
        // Answer from the focus panel (a plain, not lasting, option of whichever agent it shows),
        // and the send is confirmed there.
        let plain = [("answer-t1-2", "SQLite"), ("answer-lab-box/t9-1", "Yes")].first { app.buttons[$0.0].exists }
        let (id, label) = try XCTUnwrap(plain, "no plain answer in the focus panel")
        app.buttons[id].firstMatch.tap()
        XCTAssertTrue(reveal(labelled("Sent \"\(label)"), timeout: 10), "the focus answer wasn't sent")
    }

    @objc func testSpendView() {
        openHost()
        tapCell("Spend")
        XCTAssertTrue(app.navigationBars["Spend"].waitForExistence(timeout: 10))
        XCTAssertTrue(reveal(app.staticTexts["Ada Ceo"], timeout: 15), "no agent spend rows")
        // Ada Ceo spent 1,500 tokens today (the figure is formatted for the phone's locale).
        let ada = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH '1500 tokens today' OR label BEGINSWITH '1,500 tokens today'")).firstMatch
        XCTAssertTrue(ada.waitForExistence(timeout: 5))
        XCTAssertFalse(labelled("hasn't recorded any spend").exists, "spend.json not read")
    }

    @objc func testFleetCombinesNeedsYou() {
        let fleet = app.buttons["open-fleet"].firstMatch
        XCTAssertTrue(fleet.waitForExistence(timeout: 10))
        fleet.tap()
        let count = any("fleet-needs-you-count")
        XCTAssertTrue(count.waitForExistence(timeout: 10))
        let two = NSPredicate { _, _ in count.label.hasPrefix("2 need you") }
        XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: two, evaluatedWith: nil)], timeout: 20), .completed, count.label)
        XCTAssertTrue(reveal(labelled("acme-eng-lead"), timeout: 10))
    }
}

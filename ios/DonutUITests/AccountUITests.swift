import XCTest

/// The Account module (#74) against testsshd's fake cswap: each test runs only on its host of the
/// account scenario, e.g.
/// `DONUT_SCENARIOS="account#ready account#none account#hostile account#switch-fails account#broken" scripts/ios-ui-tests.sh`.
extension DonutUITests {
    /// The account card: More → Account on a phone (the card and every account fill the page);
    /// in the iPad's sidebar, opened into the accounts sheet with a tap.
    func openAccounts(file: StaticString = #filePath, line: UInt = #line) {
        let more = app.buttons["shell.tab.more"]
        if more.waitForExistence(timeout: 10) {
            more.tap()
            tapCell("more.account", file: file, line: line)
        } else {
            let card = app.descendants(matching: .any)["account.card"].firstMatch
            XCTAssertTrue(card.waitForExistence(timeout: 20), "no account card in the sidebar", file: file, line: line)
            XCTAssertTrue(app.descendants(matching: .any)["account.label"].waitForExistence(timeout: 20), file: file, line: line)
            card.tap()
        }
    }

    func accountEl(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }

    @objc func testInAccountReadyShowsTheDefaultAndSwitches() {
        openHost()
        openAccounts()
        XCTAssertTrue(accountEl("account.label").waitForExistence(timeout: 20), "the card shows an account")
        XCTAssertEqual(accountEl("account.label").label, "main", "the default login, account 2")
        XCTAssertTrue(accountEl("account.title").label.contains("CLAUDE ACCOUNT"), "nothing focused: the host's default")
        XCTAssertTrue(accountEl("account.meter.7d").label.contains("91%"))
        XCTAssertTrue(reveal(accountEl("account.row.3")), "every account is listed")
        XCTAssertTrue(app.staticTexts["relogin_required"].firstMatch.exists, "#3 needs a new sign-in")
        XCTAssertTrue(reveal(accountEl("account.default.2")))
        // t2's session is pinned to #1; tapping it puts it on the card.
        let session = accountEl("account.session.t2")
        XCTAssertTrue(reveal(session))
        session.tap()
        XCTAssertTrue(accountEl("account.note").waitForExistence(timeout: 5))
        XCTAssertTrue(accountEl("account.note").label.contains("default is #2"))
        // Make #1 the default, behind a confirm.
        openAccountsAgainIfSheetClosed()
        let make = accountEl("account.makeDefault.1")
        XCTAssertTrue(reveal(make))
        make.tap()
        confirmSwitch()
        XCTAssertTrue(accountEl("account.default.1").waitForExistence(timeout: 20), "#1 is the default now")
        XCTAssertFalse(accountEl("account.default.2").exists)
    }

    /// The confirm's "Make default". Not `app.buttons["Make default"]`: every row's own button
    /// has that label too, so firstMatch can be a row (which just asks again).
    private func confirmSwitch(file: StaticString = #filePath, line: UInt = #line) {
        let isConfirm = NSPredicate(format: "label == 'Make default' AND NOT (identifier BEGINSWITH 'account.makeDefault.')")
        let confirm = app.buttons.matching(isConfirm).firstMatch
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "a switch asks first", file: file, line: line)
        confirm.tap()
    }

    /// On an iPad tapping a session closes the sheet; open it again.
    private func openAccountsAgainIfSheetClosed() {
        guard !app.buttons["shell.tab.more"].exists, !accountEl("account.row.1").exists else { return }
        accountEl("account.card").tap()
        _ = accountEl("account.row.1").waitForExistence(timeout: 5)
    }

    @objc func testInAccountSwitchFailsSaysWhy() {
        openHost()
        openAccounts()
        let make = accountEl("account.makeDefault.1")
        XCTAssertTrue(reveal(make, timeout: 20))
        make.tap()
        confirmSwitch()
        let err = accountEl("account.switchError")
        XCTAssertTrue(err.waitForExistence(timeout: 20))
        XCTAssertTrue(err.label.contains("keychain is locked"), err.label)
        XCTAssertTrue(accountEl("account.default.2").exists, "nothing changed")
    }

    @objc func testInAccountNoneGreysTheCard() {
        openHost()
        let more = app.buttons["shell.tab.more"]
        if more.waitForExistence(timeout: 10) {
            more.tap()
            tapCell("more.account")
        }
        XCTAssertTrue(accountEl("account.unavailable").waitForExistence(timeout: 20), "no cswap: greyed with a hint")
        XCTAssertTrue(accountEl("module.hint.account").waitForExistence(timeout: 20))
        XCTAssertFalse(accountEl("account.card").exists)
    }

    /// cswap is there but its list is an error (a locked keychain): the card says so, no account.
    @objc func testInAccountBrokenSaysCswapListedNothing() {
        openHost()
        let more = app.buttons["shell.tab.more"]
        if more.waitForExistence(timeout: 10) {
            more.tap()
            tapCell("more.account")
        }
        let empty = accountEl("account.empty")
        XCTAssertTrue(empty.waitForExistence(timeout: 20), "the card says why there's no account")
        XCTAssertTrue(empty.label.contains("didn't list"), empty.label)
        XCTAssertFalse(accountEl("account.label").exists)
    }

    @objc func testInAccountHostileShowsOnlyCleanText() {
        openHost()
        openAccounts()
        XCTAssertTrue(accountEl("account.label").waitForExistence(timeout: 20))
        let hidden = CharacterSet(charactersIn: "\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\u{2066}\u{2067}\u{2068}\u{2069}\u{200B}\u{FEFF}").union(.controlCharacters)
        for el in app.staticTexts.allElementsBoundByIndex where el.exists {
            XCTAssertNil(el.label.rangeOfCharacter(from: hidden), "hidden characters reached the screen: \(el.label.debugDescription)")
        }
        XCTAssertTrue(reveal(accountEl("account.row.4")))
        XCTAssertFalse(accountEl("account.row.9").exists, "a forged second list is ignored")
    }
}

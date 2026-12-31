import XCTest

/// Pane and agent focus (slice 35) against the herdr-plus scenario: picking a pane or a space in
/// Spaces, or an agent in Agents, makes it the focused terminal; Files and Changes follow its
/// folder and Account's `session` card its Claude session (t3 is pinned to account #1 by cswap
/// run, t1 uses the default #2). `DONUT_SCENARIOS=herdr-plus scripts/ios-ui-tests.sh`.
extension DonutUITests {
    /// A More-tab module's page (phone).
    private func openMore(_ id: String) {
        app.buttons["shell.tab.more"].tap()
        tapCell("more.\(id)")
    }

    /// What the Files or Changes folder menu shows (the folder's path).
    private func folderShown(_ module: String) -> String {
        let menu = any("\(module).folder")
        XCTAssertTrue(menu.waitForExistence(timeout: 15), "no \(module) folder menu")
        return menu.value as? String ?? ""
    }

    private func waitFolder(_ module: String, _ path: String, file: StaticString = #filePath, line: UInt = #line) {
        waitFor("\(module) doesn't follow the focus to \(path): \(folderShown(module))", timeout: 15, file: file, line: line) {
            self.folderShown(module) == path
        }
    }

    @objc func testInHerdrPlusPickedPaneOrAgentIsTheFocus() throws {
        try XCTSkipIf(isPad, "phone layout (the iPad's columns show the same modules side by side)")
        openHerdrTab("spaces")
        XCTAssertTrue(any("spaces.row.api").waitForExistence(timeout: 20))
        // A pane picked in Spaces: t3, whose Claude session is pinned to account #1.
        let t3 = any("spaces.pane.Rotate the session keys")
        if !t3.exists { any("spaces.tabs.api").tap() }
        XCTAssertTrue(reveal(t3), "the api tab's panes")
        t3.tap()
        openMore("account")
        let title = accountEl("account.title")
        XCTAssertTrue(title.waitForExistence(timeout: 20))
        waitFor("the card doesn't follow t3's session: \(title.label)", timeout: 20) { title.label.lowercased().contains("session") }
        XCTAssertTrue(accountEl("account.note").waitForExistence(timeout: 10), "t3 is pinned: the card says so")
        XCTAssertTrue(accountEl("account.note").label.contains("default is #2"), accountEl("account.note").label)
        goBack()
        tapCell("more.files")
        waitFolder("files", "/home/fake/src/api")
        goBack()
        // A space picked: its pane, t5 in web.
        app.buttons["shell.tab.spaces"].tap()
        XCTAssertTrue(reveal(any("spaces.row.web")))
        any("spaces.row.web").tap()
        openMore("changes")
        waitFolder("changes", "/home/fake/src/web")
        goBack()
        // An agent picked in Agents (it opens its terminal): t1, on the default account.
        app.buttons["shell.tab.agents"].tap()
        let t1 = any("agents.row.t1")
        XCTAssertTrue(reveal(t1))
        t1.tap()
        goBack()
        openMore("files")
        waitFolder("files", "/home/fake/src/api/server")
        goBack()
        tapCell("more.account")
        XCTAssertTrue(accountEl("account.label").waitForExistence(timeout: 20))
        waitFor("the card doesn't follow t1 to the default: \(accountEl("account.label").label)", timeout: 20) {
            self.accountEl("account.label").label == "main"
                && !(self.accountEl("account.note").exists && self.accountEl("account.note").label.contains("pinned"))
        }
        XCTAssertTrue(accountEl("account.title").label.lowercased().contains("session"), accountEl("account.title").label)
        // Leave the api space's tab list closed, as the other herdr-plus tests expect (phone-local
        // choices are saved on the device).
        goBack()
        app.buttons["shell.tab.spaces"].tap()
        XCTAssertTrue(any("spaces.row.api").waitForExistence(timeout: 10))
        if any("spaces.tab.server").exists { any("spaces.tabs.api").tap() }
        XCTAssertTrue(herdrGone(any("spaces.tab.server"), timeout: 5), "the api tab list stayed open")
    }
}

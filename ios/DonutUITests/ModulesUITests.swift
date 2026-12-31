import XCTest

/// The modules (#71): the host's shell (the phone's bottom bar, the iPad's columns) and Settings →
/// Modules, against testsshd's fake capability probe. `testModules…` run on the default scenario;
/// `testInModules<Host>…` only on that host of the modules scenario, e.g.
/// `DONUT_SCENARIOS="modules#full modules#bare modules#locked modules#hostile modules#partial" scripts/ios-ui-tests.sh`.
extension DonutUITests {
    /// Settings → Modules: through More on a phone, the toolbar's menu on an iPad.
    func openModulesScreen(file: StaticString = #filePath, line: UInt = #line) {
        let more = app.buttons["shell.tab.more"]
        if more.waitForExistence(timeout: 10) {
            more.tap()
            tapCell("more.modules", file: file, line: line)
        } else {
            let menu = app.buttons["shell.menu"]
            XCTAssertTrue(menu.waitForExistence(timeout: 10), "no More tab and no menu", file: file, line: line)
            menu.tap()
            app.buttons["Modules…"].firstMatch.tap()
        }
        XCTAssertTrue(app.navigationBars["Modules"].waitForExistence(timeout: 10), "the Modules screen didn't open", file: file, line: line)
    }

    func moduleRow(_ id: String) -> XCUIElement { app.descendants(matching: .any)["modules.row.\(id)"].firstMatch }
    func moduleHint(_ id: String) -> XCUIElement { app.descendants(matching: .any)["modules.hint.\(id)"].firstMatch }

    /// Scrolls the Modules list to a module's row, up first: an earlier check may have left the
    /// list scrolled past it (reveal swipes down the list first, which never finds a row above).
    @discardableResult
    func showModuleRow(_ id: String) -> Bool {
        let row = moduleRow(id)
        let list = mainList.exists ? mainList : app!
        for _ in 0..<6 where !(row.exists && row.isHittable) { list.swipeDown() }
        for _ in 0..<12 where !(row.exists && row.isHittable) { list.swipeUp() }
        return row.exists && row.isHittable
    }

    /// The hint under a module, once the probe has decided it (not "Checking…").
    func settledHint(_ id: String, timeout: TimeInterval = 20) -> String {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            showModuleRow(id)
            let h = moduleHint(id)
            if h.exists, !h.label.contains("Checking") { return h.label }
            if !h.exists, moduleRow(id).exists { return "" }
            Thread.sleep(forTimeInterval: 0.3)
        }
        return moduleHint(id).exists ? moduleHint(id).label : ""
    }

    /// The phone's bottom bar is there with the Agents tab on (today's host screen under it),
    /// and turning a module off in Settings → Modules takes its tab away.
    @objc func testModulesShellFollowsTheModulesScreen() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "the phone's bottom bar")
        openHost()
        for tab in ["spaces", "agents", "work", "more"] {
            XCTAssertTrue(app.buttons["shell.tab.\(tab)"].waitForExistence(timeout: 10), "no \(tab) tab")
        }
        XCTAssertTrue(app.buttons["shell.tab.agents"].isSelected, "a host opens on Agents")
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15), "Agents is the host screen")
        // Work holds GitHub and Jira; the default host has neither tool, so both say why.
        app.buttons["shell.tab.work"].tap()
        XCTAssertTrue(app.descendants(matching: .any)["work.unavailable.work-github"].waitForExistence(timeout: 5))
        let hint = app.descendants(matching: .any)["module.hint.work-github"]
        XCTAssertTrue(hint.waitForExistence(timeout: 20))
        XCTAssertTrue(app.descendants(matching: .any)["module.setup.work-github"].waitForExistence(timeout: 20), "gh is missing: Set up")
        openModulesScreen()
        // Agents has its tab to itself (Spaces shares one with Tabs and Panes).
        let agents = app.switches["modules.toggle.agents"].firstMatch
        XCTAssertTrue(reveal(agents))
        XCTAssertEqual(agents.value as? String, "1")
        agents.switches.firstMatch.exists ? agents.switches.firstMatch.tap() : agents.tap()
        XCTAssertEqual(agents.value as? String, "0")
        goBack()
        XCTAssertTrue(app.buttons["shell.tab.more"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["shell.tab.agents"].exists, "Agents is off: no Agents tab")
        XCTAssertTrue(app.buttons["shell.tab.spaces"].exists, "the other tabs stay")
        // More keeps the host's own tools.
        XCTAssertTrue(app.descendants(matching: .any)["more.host"].exists)
    }

    /// A module's settings are main-plus's options, and a change sticks.
    @objc func testModulesSettingsMirrorMainPlus() {
        openHost()
        openModulesScreen()
        tapCell("modules.settings.spaces")
        let picker = app.descendants(matching: .any)["module-settings.space_tabs"].firstMatch
        XCTAssertTrue(picker.waitForExistence(timeout: 5))
        picker.tap()
        app.buttons["Always"].firstMatch.tap()
        XCTAssertTrue(app.buttons["module-settings.space_tabs"].firstMatch.label.contains("Always")
                      || app.staticTexts["Always"].exists, "the choice didn't stick")
    }

    @objc func testInModulesFullEveryModuleIsReady() {
        openHost()
        openModulesScreen()
        for id in ["spaces", "agents", "tabs", "panes", "account", "files", "changes", "work-github", "work-jira", "setup"] {
            XCTAssertTrue(reveal(moduleRow(id)), "no \(id) row")
            XCTAssertEqual(settledHint(id, timeout: 5), "", "\(id) should be ready")
        }
        // Below the modules: what the probe found.
        let hc = app.descendants(matching: .any)["modules.fact.hc"].firstMatch
        XCTAssertTrue(reveal(hc), "the probe's facts")
        XCTAssertTrue(hc.label.contains("hc 0.1.23"), "the probe's hc version: \(hc.label)")
    }

    @objc func testInModulesBareGreysWhatTheHostLacks() {
        openHost()
        openModulesScreen()
        XCTAssertTrue(settledHint("agents").contains("hc"), "no hc: Agents says so")
        XCTAssertTrue(app.buttons["modules.setup.agents"].exists, "and offers Set up")
        XCTAssertTrue(settledHint("work-github").contains("GitHub CLI"))
        XCTAssertEqual(settledHint("files", timeout: 3), "", "Files needs only SFTP")
        XCTAssertTrue(showModuleRow("agents"))
        app.buttons["modules.setup.agents"].tap()
        XCTAssertTrue(app.staticTexts["Action: install-hc"].waitForExistence(timeout: 5))
    }

    /// The Spaces module itself says why it is empty on a host without hc, with Set up, instead
    /// of waiting forever on "Connecting to hc…".
    @objc func testInModulesBareSpacesSaysWhyAndOffersSetUp() {
        openHost()
        let spaces = app.buttons["shell.tab.spaces"]
        if spaces.waitForExistence(timeout: 10) { spaces.tap() }
        XCTAssertTrue(app.descendants(matching: .any)["module.setup.spaces"].firstMatch.waitForExistence(timeout: 20), "no hc: Spaces offers Set up")
        let hint = app.descendants(matching: .any)["module.hint.spaces"].firstMatch
        XCTAssertTrue(hint.label.contains("hc"), "hint: \(hint.label) \(hint.debugDescription)")
        XCTAssertFalse(app.descendants(matching: .any)["herdr.empty"].exists, "not an endless Connecting to hc…")
    }

    @objc func testInModulesLockedAsksToUnlockTheKeychain() {
        openHost()
        openModulesScreen()
        XCTAssertTrue(settledHint("work-github").contains("keychain is locked"))
        XCTAssertTrue(settledHint("work-jira").contains("twg isn't signed in"))
        XCTAssertTrue(settledHint("spaces").contains("herdr-app"))
        XCTAssertEqual(settledHint("agents", timeout: 3), "")
    }

    @objc func testInModulesHostileShowsOnlyCleanText() {
        openHost()
        openModulesScreen()
        XCTAssertTrue(settledHint("spaces").contains("update hc"))
        let os = app.descendants(matching: .any)["modules.fact.os"].firstMatch
        XCTAssertTrue(reveal(os))
        XCTAssertFalse(os.label.contains("Windows"), "a line after the end is ignored")
        let hidden = CharacterSet(charactersIn: "\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\u{2066}\u{2067}\u{2068}\u{2069}\u{200B}\u{FEFF}").union(.controlCharacters)
        for el in app.staticTexts.allElementsBoundByIndex where el.exists {
            XCTAssertNil(el.label.rangeOfCharacter(from: hidden), "hidden characters reached the screen: \(el.label.debugDescription)")
        }
    }

    @objc func testInModulesPartialKeepsUnreachedModulesChecking() {
        openHost()
        openModulesScreen()
        XCTAssertTrue(reveal(moduleRow("work-github")))
        Thread.sleep(forTimeInterval: 3) // the probe has answered (cut short after git)
        XCTAssertTrue(moduleHint("work-github").label.contains("Checking"), "cut off before gh: not known, not missing")
        XCTAssertEqual(settledHint("changes", timeout: 3), "", "git was reached")
    }
}

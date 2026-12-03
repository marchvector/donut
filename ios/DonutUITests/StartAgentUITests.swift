import XCTest

/// Start an agent (#11): template from the fake hc's templates.list, folder from the SFTP
/// sandbox, a typed prompt; it opens in a tab and shows on the dashboard.
extension DonutUITests {
    @objc func testStartAgentFromPhone() {
        openHost()
        let start = app.buttons["host.startAgent"]
        XCTAssertTrue(start.waitForExistence(timeout: 15))
        start.tap()

        app.buttons["start.template"].firstMatch.tap()
        tapCell("reviewer", timeout: 10)

        tapCell("start.folder", timeout: 5)
        tapCell("projects")
        tapCell("demo")
        app.buttons["folder.use"].tap()

        let name = app.textFields["start.name"]
        XCTAssertTrue(name.waitForExistence(timeout: 5))
        name.tap()
        name.typeText("ui-start")
        let prompt = app.textViews["start.prompt"]
        prompt.tap()
        prompt.typeText("review main.rs")
        app.buttons["start.launch"].tap()

        // The new agent opens in a tab (testsshd's mosh ignores the attach command) …
        waitTerminal("donut mosh ok")
        // … and is on the dashboard, announced by hc's created event.
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(app.staticTexts["ui-start"].waitForExistence(timeout: 15))
    }
}

import XCTest

/// Scenario smoke tests (#17): each runs only when scripts/ios-ui-tests.sh serves its scenario
/// (`testIn<Scenario>…`, see DonutUITests.runsInThisScenario), e.g.
/// `DONUT_SCENARIOS="default empty needs-you big-org" scripts/ios-ui-tests.sh`.
extension DonutUITests {
    @objc func testInEmptyHostHasNoAgents() {
        openHost()
        tapCell("Shell") // the host screen is up and live
        waitTerminal("donut mosh ok")
        goBack()
        XCTAssertFalse(app.staticTexts["Needs you"].waitForExistence(timeout: 3), "an empty host has no one blocked")
    }

    @objc func testInNeedsYouListsEveryBlockedKind() {
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
        for name in ["bash-mkdir", "pick-region", "needs-login", "plan-review", "remote-perm"] {
            XCTAssertTrue(reveal(labelled(name), timeout: 20), "\(name) isn't listed")
        }
    }

    /// big-org's 60 agents through one of its own label layouts (team.company is just an hc label
    /// now: the org view and its By team layout are gone, #70).
    @objc func testInBigOrgGroupsByALabelLayout() {
        openLayout("By company")
        for group in ["acme", "globex", "initech"] {
            XCTAssertTrue(reveal(app.staticTexts[group].firstMatch, timeout: 15), "no \(group) group")
        }
        let picker = app.buttons["layout-picker"]
        picker.tap()
        XCTAssertTrue(app.buttons["Kanban"].firstMatch.waitForExistence(timeout: 5), "the picker didn't open")
        XCTAssertFalse(app.buttons["By team"].firstMatch.exists, "the org's By team layout is still offered")
    }
}

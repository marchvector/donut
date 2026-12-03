import XCTest

/// Scenario smoke tests (#17): each runs only when scripts/ios-ui-tests.sh serves its scenario
/// (`testIn<Scenario>…`, see DonutUITests.runsInThisScenario), e.g.
/// `DONUT_SCENARIOS="default empty needs-you big-org" scripts/ios-ui-tests.sh`.
extension DonutUITests {
    @objc func testInEmptyHostHasNoAgents() {
        openHost()
        tapCell("Shell") // the host screen is up and live
        waitTerminal("donut mosh ok")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertFalse(app.staticTexts["Needs you"].waitForExistence(timeout: 3), "an empty host has no one blocked")
    }

    @objc func testInNeedsYouListsEveryBlockedKind() {
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
        for name in ["bash-mkdir", "pick-region", "needs-login", "plan-review", "remote-perm"] {
            XCTAssertTrue(reveal(labelled(name), timeout: 20), "\(name) isn't listed")
        }
    }

    @objc func testInBigOrgShowsEveryCompany() {
        openHost()
        tapCell("Company")
        // One company at a time; the others are segments of the picker above it.
        for company in ["Acme Robotics", "Globex Labs", "Initech"] {
            let segment = app.buttons[company].firstMatch
            XCTAssertTrue(segment.waitForExistence(timeout: 15), "no \(company) in the company picker")
            segment.tap()
            XCTAssertTrue(app.staticTexts[company].waitForExistence(timeout: 5), "\(company) didn't open")
        }
    }
}

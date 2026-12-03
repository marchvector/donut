import XCTest

/// hc version skew, restarts and scale (#22). Each runs only against its scenario
/// (`testIn<Scenario>…`), e.g. `DONUT_SCENARIOS="restart removed scale" scripts/ios-ui-tests.sh`.
/// Timeline times are from the moment the host screen subscribes (tools/testsshd/scenarios).
extension DonutUITests {
    /// A static text whose label contains `text` (row labels carry more than the name).
    func text(containing text: String) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", text)).firstMatch
    }

    /// Wait until `el` is gone (a row that left the list).
    @discardableResult
    func waitGone(_ el: XCUIElement, timeout: TimeInterval) -> Bool {
        XCTWaiter().wait(for: [expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: el)], timeout: timeout) == .completed
    }

    /// Swipe a row right and tap Peek (the row's leading swipe action).
    func peek(_ name: String) {
        let row = app.staticTexts[name].firstMatch
        XCTAssertTrue(reveal(row, timeout: 15), "no \(name) row")
        row.swipeRight()
        let button = app.buttons["Peek"].firstMatch
        XCTAssertTrue(button.waitForExistence(timeout: 5), "no Peek action on \(name)")
        button.tap()
    }

    // MARK: restart

    /// restart.json: two gaps, then hc restarts at 6.1 s and renumbers (builder t1 → t2), and
    /// builder turns blocked at 6.7 s. The dashboard comes back with builder in Needs you, the
    /// trouble banner goes away, and Peek reads builder at its new address.
    @objc func testInRestartDashboardRecoversAndFollowsTheNewAddresses() {
        openHost()
        XCTAssertTrue(app.staticTexts["builder"].waitForExistence(timeout: 15), "the dashboard never filled")
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 25), "builder's post-restart question never showed")
        XCTAssertTrue(app.staticTexts["builder"].exists)
        XCTAssertTrue(app.staticTexts["reviewer"].exists, "a restart must not drop the other agents")
        // The hub's trouble banner ("hc events channel closed", "… gap; resubscribing") clears.
        let banner = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'hc events channel' OR label CONTAINS 'resubscribing'")).firstMatch
        XCTAssertTrue(waitGone(banner, timeout: 10), "the restart banner stayed: \(banner.label)")
        // Peek uses builder's address after the restart (t2), not the one it had (now reviewer's).
        peek("builder")
        XCTAssertTrue(text(containing: "fake screen of t2").waitForExistence(timeout: 10),
                      "Peek after the restart didn't read builder's new address")
        XCTAssertFalse(text(containing: "Couldn't read the screen").exists, "Peek failed after the restart")
    }

    // MARK: removed while viewed

    /// removed.json: doomed (t1) is removed at 12 s while its terminal is open. The attach ends
    /// with hc's note instead of hanging or crashing, and back on the host doomed is gone while
    /// survivor stays.
    @objc func testInRemovedTerminalRemovedWhileViewed() {
        openHost()
        tapCell("doomed")
        waitTerminal("donut mosh ok", timeout: 20)
        waitTerminal("t1 was removed", timeout: 30)
        XCTAssertEqual(app.state, .runningForeground, "the app went away")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(app.staticTexts["survivor"].waitForExistence(timeout: 10))
        XCTAssertTrue(waitGone(app.staticTexts["doomed"], timeout: 10), "doomed is still listed after its removal")
    }

    /// doomed's chat is open when it is removed: the view says so, and the app stays usable.
    @objc func testInRemovedChatOfARemovedAgent() {
        openHost()
        let row = app.staticTexts["doomed"]
        XCTAssertTrue(row.waitForExistence(timeout: 15))
        row.swipeLeft()
        tapCell("Chat", timeout: 5)
        XCTAssertTrue(text(containing: "no such terminal").waitForExistence(timeout: 30),
                      "the chat of a removed agent never said it is gone")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(waitGone(app.staticTexts["doomed"], timeout: 10))
        // wrapped-up finishes at 14 s and leaves the list too; survivor is untouched.
        XCTAssertTrue(waitGone(app.staticTexts["wrapped-up"], timeout: 15), "a finished agent stayed in the list")
        XCTAssertTrue(app.staticTexts["survivor"].exists)
        XCTAssertFalse(app.staticTexts["finished-job"].exists, "an agent that finished before we connected is not live")
    }

    // MARK: scale

    /// scale.json: 1,000 terminals, 200 agents, 20 blocked; from 3 s, 20 status events a second
    /// for 30 s. The dashboard fills within a budget, and while the churn runs scrolling the
    /// list and opening an agent stay within theirs (XCTMetric).
    @objc func testInScaleDashboardStaysResponsiveUnderChurn() {
        let start = Date()
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 20))
        XCTAssertTrue(text(containing: "agent-0").waitForExistence(timeout: 10), "no agent rows")
        let filled = Date().timeIntervalSince(start)
        XCTAssertLessThan(filled, 15, "1,000 terminals took \(filled)s to show")

        let list = app.collectionViews.firstMatch
        XCTAssertTrue(list.waitForExistence(timeout: 5))
        let budget = BudgetMetric()
        let options = XCTMeasureOptions()
        options.iterationCount = 3
        // Scrolling the 200-agent list during churn: frame hitches are recorded by the signpost
        // metric (results bundle); the budget metric fails the test when an iteration (a fling
        // down and back, then the app answering a query) is too slow.
        measure(metrics: [XCTOSSignpostMetric.scrollingAndDecelerationMetric, XCTClockMetric(), budget], options: options) {
            list.swipeUp(velocity: .fast)
            list.swipeDown(velocity: .fast)
            // An accessibility query waits for the app's main thread: a busy main thread shows here.
            _ = app.staticTexts["Agents"].exists
        }
        XCTAssertFalse(budget.seconds.isEmpty, "the budget metric recorded nothing")
        for (i, s) in budget.seconds.enumerated() {
            XCTAssertLessThan(s, 8, "scroll iteration \(i) took \(s)s under churn")
        }

        // Opening an agent's terminal from the churning list still responds.
        // Whichever agent row is on screen: every agent churns (t1 leaves Needs you at 3 s), so a
        // named one may have moved anywhere in the 200-row list by now.
        let row = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'agent-0'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10), "no agent row on screen")
        let opened = Date()
        row.tap()
        waitTerminal("donut mosh ok", timeout: 20)
        XCTAssertLessThan(Date().timeIntervalSince(opened), 15, "opening an agent under churn was too slow")
    }
}

/// Wall time of each measured iteration, kept for the test to check against a budget. An
/// XCTMetric so it runs in `measure` alongside Apple's metrics and lands in the results bundle.
/// `copy` returns the same object, so every iteration's time is in `seconds`.
final class BudgetMetric: NSObject, XCTMetric {
    private(set) var seconds: [Double] = []

    func copy(with zone: NSZone? = nil) -> Any { self }

    func reportMeasurements(from startTime: XCTPerformanceMeasurementTimestamp,
                            to endTime: XCTPerformanceMeasurementTimestamp) throws -> [XCTPerformanceMeasurement] {
        let s = endTime.date.timeIntervalSince(startTime.date)
        seconds.append(s)
        return [XCTPerformanceMeasurement(identifier: "co.tyev.donut.budget", displayName: "Iteration wall time", doubleValue: s, unitSymbol: "s")]
    }
}

import XCTest

/// The Spaces and Agents modules (#72) against the herdr-plus scenario's herdr-app layout:
/// `DONUT_SCENARIOS=herdr-plus scripts/ios-ui-tests.sh`. Tabs and Panes (#73) are in
/// HerdrPlusTabsUITests.swift.
extension DonutUITests {
    /// The host open on one of the phone's tabs (an iPad shows every module in its columns).
    func openHerdrTab(_ tab: String, file: StaticString = #filePath, line: UInt = #line) {
        openHost()
        let b = app.buttons["shell.tab.\(tab)"]
        if b.waitForExistence(timeout: 10) { b.tap() }
    }

    /// Spaces lists the layout's spaces with git and nesting; folding and the tab list are the phone's.
    @objc func testInHerdrPlusSpacesShowGitNestingAndTabs() {
        openHerdrTab("spaces")
        XCTAssertTrue(any("spaces.row.api").waitForExistence(timeout: 20), "the host's spaces")
        XCTAssertTrue(any("spaces.git.api").waitForExistence(timeout: 20), "git info over SSH")
        XCTAssertTrue(any("spaces.git.api").label.contains("acme-api · spike"), any("spaces.git.api").label)
        XCTAssertTrue(reveal(any("spaces.row.gpu")), "lab's space through doc.get on")
        XCTAssertTrue(reveal(any("spaces.row.docs")), "docs nested under web")
        any("spaces.fold.web").tap()
        XCTAssertTrue(herdrGone(any("spaces.row.docs"), timeout: 5), "folded away")
        any("spaces.fold.web").tap()
        XCTAssertTrue(any("spaces.row.docs").waitForExistence(timeout: 5))
        // space_tabs is click: the api space's tabs and, under its split tab, the panes.
        XCTAssertFalse(any("spaces.tab.server").exists)
        any("spaces.tabs.api").tap()
        XCTAssertTrue(any("spaces.tab.server").waitForExistence(timeout: 5))
        XCTAssertTrue(any("spaces.pane.zsh").exists, "the split tab's panes")
    }

    /// Agents: the header, needs-you first, helpers under their agent (folded on a tap), and a pin.
    @objc func testInHerdrPlusAgentsSortHelpersAndPins() {
        openHerdrTab("agents")
        let header = any("agents.header")
        XCTAssertTrue(header.waitForExistence(timeout: 20))
        XCTAssertTrue(header.label.contains("Agents 4") && header.label.contains("1 needs you"), header.label)
        XCTAssertTrue(any("agents.group.Needs you").exists)
        XCTAssertTrue(any("agents.row.t3").exists, "the blocked agent")
        XCTAssertTrue(any("agents.row.t4").exists, "nested under t3 by its label")
        XCTAssertTrue(reveal(any("agents.row.t7")), "t1's helper")
        any("agents.fold.t1").tap()
        XCTAssertTrue(herdrGone(any("agents.row.t7"), timeout: 5), "helpers folded")
        // A pin is a label on the host: it comes back with the agent in Pinned.
        XCTAssertTrue(reveal(any("agents.pin.t1")))
        any("agents.pin.t1").tap()
        let pinned = NSPredicate(format: "label == 'Unpin'")
        expectation(for: pinned, evaluatedWith: any("agents.pin.t1"))
        waitForExpectations(timeout: 10)
        XCTAssertTrue(any("agents.hostTools").exists, "the host's own tools stay reachable")
    }

    /// True once `e` is gone (within `timeout`).
    func herdrGone(_ e: XCUIElement, timeout: TimeInterval) -> Bool {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if !e.exists { return true }
            Thread.sleep(forTimeInterval: 0.2)
        }
        return !e.exists
    }
}

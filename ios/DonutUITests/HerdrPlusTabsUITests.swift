import XCTest

/// The Tabs and Panes modules (#73) against the herdr-plus scenario: the api space's tab strip,
/// the split server tab's pane switcher and headers, and a New tab that joins the space.
/// `DONUT_SCENARIOS=herdr-plus scripts/ios-ui-tests.sh`.
extension DonutUITests {
    /// The Spaces tab's Tabs or Panes module (a segment of its picker on a phone; a column on an iPad).
    func openHerdrModule(_ title: String) {
        openHerdrTab("spaces")
        XCTAssertTrue(any("spaces.row.api").waitForExistence(timeout: 20))
        any("spaces.row.api").tap()
        let seg = app.segmentedControls["shell.picker"].buttons[title]
        if seg.waitForExistence(timeout: 5) { seg.tap() }
    }

    @objc func testInHerdrPlusTabStripAndPaneSwitcher() {
        openHerdrModule("Tabs")
        XCTAssertTrue(any("tabs.tab.server").waitForExistence(timeout: 15), "the api space's strip")
        XCTAssertTrue(any("tabs.tab.Write the migration").exists, "an unnamed tab reads as its agent")
        XCTAssertTrue(any("tabs.panes").exists, "the split server tab's pane switcher")
        any("tabs.tab.Write the migration").tap()
        XCTAssertTrue(herdrGone(any("tabs.panes"), timeout: 5), "one pane: no switcher")
        any("tabs.tab.server").tap()
        // Panes (split layout): every pane of the server tab, each with a header and zoom. A
        // phone switches to it; an iPad shows it under the strip.
        let panesSeg = app.segmentedControls["shell.picker"].buttons["Panes"]
        if panesSeg.exists { panesSeg.tap() }
        for label in ["Fix the login flow", "zsh", "Rotate the session keys"] {
            XCTAssertTrue(reveal(any("panes.header.\(label)")), "no header for \(label)")
        }
        XCTAssertTrue(any("panes.zoom.zsh").exists)
    }

    @objc func testInHerdrPlusNewTabJoinsTheSpace() {
        openHerdrModule("Tabs")
        XCTAssertTrue(any("tabs.tab.server").waitForExistence(timeout: 15))
        XCTAssertFalse(any("tabs.tab.zsh").exists)
        any("tabs.new").tap()
        app.buttons["New tab"].firstMatch.tap()
        // Started through hc with the space's labels; herdr-app (the fake) adopts it, and it's selected.
        XCTAssertTrue(any("tabs.tab.zsh").waitForExistence(timeout: 15), "the new tab in the strip")
        XCTAssertTrue(herdrGone(any("tabs.pending"), timeout: 15), "adopted into the layout")
        XCTAssertFalse(any("herdr.actionProblem").exists)
    }
}

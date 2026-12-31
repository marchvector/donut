import XCTest

/// iPad in portrait (slice 34): the host sidebar steps aside once a host is open, and the Work
/// panel (GitHub, Jira) opens in a sheet instead of covering the centre column. Landscape keeps
/// the three columns. iPad only: `scripts/ios-ui-tests.sh <iPad udid> --scenario herdr-plus`.
extension DonutUITests {
    @objc func testInHerdrPlusWorkOpensAsSheetInPortraitOnIPad() throws {
        try XCTSkipUnless(isPad, "iPad only")
        XCUIDevice.shared.orientation = .portrait
        defer { XCUIDevice.shared.orientation = .portrait }
        openHost()
        let api = any("spaces.row.api")
        XCTAssertTrue(api.waitForExistence(timeout: 20), "the left column's spaces")
        XCTAssertTrue(api.isHittable, "the host sidebar covers the left column")
        let center = any("shell.column.center")
        XCTAssertTrue(center.exists)
        let centerWidth = center.frame.width
        // Work starts closed in portrait, and opens as a sheet: the centre keeps its width.
        XCTAssertFalse(any("shell.column.right").exists, "the Work column is open over the centre")
        let work = app.buttons["shell.work"]
        XCTAssertTrue(work.waitForExistence(timeout: 5))
        XCTAssertEqual(work.value as? String, "sheet")
        work.tap()
        let sheet = any("shell.work.sheet")
        XCTAssertTrue(sheet.waitForExistence(timeout: 5), "Work didn't open as a sheet")
        XCTAssertFalse(any("shell.column.right").exists, "Work opened as a column, not a sheet")
        app.buttons["Done"].firstMatch.tap()
        XCTAssertTrue(herdrGone(sheet, timeout: 5), "the sheet stayed up")
        XCTAssertEqual(center.frame.width, centerWidth, accuracy: 1, "the centre column changed width")
        // Landscape: the three columns, Work among them.
        XCUIDevice.shared.orientation = .landscapeLeft
        waitFor("Work isn't a column in landscape", timeout: 10) { self.app.buttons["shell.work"].value as? String == "column" }
        XCTAssertTrue(any("shell.column.right").waitForExistence(timeout: 5), "no Work column in landscape")
        XCTAssertFalse(any("shell.work.sheet").exists)
    }

    /// `side_panel` off (#75, run on a device in slice 36): Files' toolbar button goes, and the
    /// menu opens Files in a sheet instead of beside the pane.
    @objc func testInHerdrPlusSidePanelOffOpensFilesFromTheMenuOnIPad() throws {
        try XCTSkipUnless(isPad, "iPad only")
        openHost()
        XCTAssertTrue(app.buttons["shell.side.files"].waitForExistence(timeout: 20))
        flipFilesSidePanel()
        XCTAssertTrue(herdrGone(app.buttons["shell.side.files"], timeout: 5), "Files is still a side panel")
        app.buttons["shell.menu"].tap()
        app.buttons["Files"].firstMatch.tap()
        XCTAssertTrue(app.navigationBars["Files"].waitForExistence(timeout: 10), "Files didn't open as a sheet")
        XCTAssertTrue(any("files.folder").waitForExistence(timeout: 20))
        XCTAssertFalse(any("shell.column.side").exists, "Files opened beside the pane")
        // Module settings outlive a launch: put it back for the tests after this one.
        app.buttons["Done"].firstMatch.tap()
        flipFilesSidePanel()
        XCTAssertTrue(app.buttons["shell.side.files"].waitForExistence(timeout: 5), "side_panel didn't come back on")
    }

    /// Modules → Files → Settings → flip "Beside the pane", then back to the shell.
    private func flipFilesSidePanel() {
        openModulesScreen()
        // The Modules sheet's own list: reveal() would swipe the columns behind it.
        // Dragged by screen points: the list's query stops matching once its first row scrolls off.
        let list = app.collectionViews.containing(.any, identifier: "modules.row.agents").firstMatch
        XCTAssertTrue(list.waitForExistence(timeout: 5))
        let f = list.frame, origin = app.coordinate(withNormalizedOffset: .zero)
        let from = origin.withOffset(CGVector(dx: f.midX, dy: f.maxY - 60)), to = origin.withOffset(CGVector(dx: f.midX, dy: f.minY + 60))
        let settings = app.buttons["modules.settings.files"].firstMatch
        for _ in 0..<6 where !(settings.exists && settings.isHittable) { from.press(forDuration: 0.05, thenDragTo: to) }
        XCTAssertTrue(settings.isHittable, "no Settings for Files")
        settings.tap()
        let toggle = any("module-settings.side_panel")
        XCTAssertTrue(toggle.waitForExistence(timeout: 5), "no side_panel switch")
        let sw = toggle.switches.firstMatch
        (sw.exists ? sw : toggle).tap()
        app.navigationBars.buttons["Modules"].firstMatch.tap() // back to the list, then Done
        XCTAssertTrue(app.buttons["Done"].firstMatch.waitForExistence(timeout: 5))
        app.buttons["Done"].firstMatch.tap()
    }
}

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
}

import XCTest

/// Screenshot regression (#27): every main screen × scenario × light/dark × small/large text,
/// compared with the goldens in ios/DonutUITests/Goldens/<device>/ by `SnapshotDiff` (per
/// channel and per image tolerance; the status bar and the system keyboard are masked).
///
/// Run: `scripts/ios-ui-tests.sh --snapshots` (compare) or `scripts/update-goldens.sh` (record).
/// The runner reads and writes the Mac's files directly (the simulator shares its file system):
///
/// | Runner env | Meaning |
/// |---|---|
/// | DONUT_SNAPSHOT_MODE | `compare` (default) or `record` |
/// | DONUT_GOLDENS_DIR | the Goldens folder (default: next to this file) |
/// | DONUT_SNAPSHOT_OUT | where a failure's golden / actual / diff PNGs go (default: the runner's tmp) |
///
/// Goldens are per device and OS (`iPhone-17-Pro-iOS-27.0`): one font change in an OS update is
/// a new set, not a thousand failures. A device with no golden folder at all is skipped (record
/// one with update-goldens.sh); inside a recorded set, a screen with a golden that doesn't match,
/// can't be reached, or has no golden yet fails.
extension DonutUITests {
    struct SnapshotVariant {
        let dark: Bool
        let largeText: Bool
        var name: String { (dark ? "dark" : "light") + "-" + (largeText ? "large" : "small") }
        /// Small = the smallest standard size, large = the largest accessibility size.
        var arguments: [String] {
            ["-UIPreferredContentSizeCategoryName",
             largeText ? "UICTContentSizeCategoryAccessibilityXXXL" : "UICTContentSizeCategoryXS"]
        }
        static let all = [false, true].flatMap { dark in [false, true].map { SnapshotVariant(dark: dark, largeText: $0) } }
    }

    var snapshotRecording: Bool { env["DONUT_SNAPSHOT_MODE"] == "record" }

    /// (screen, scenario) pairs that legitimately have no screen: gamma has no hc, so no Company,
    /// Spend or layouts.
    static let snapshotExpectedAbsent: Set<String> = [
        "company.multi-host#gamma", "spend.multi-host#gamma", "kanban.multi-host#gamma", "wall.multi-host#gamma",
    ]

    var goldensRoot: URL {
        if let d = env["DONUT_GOLDENS_DIR"], !d.isEmpty { return URL(fileURLWithPath: d) }
        return URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Goldens")
    }

    var snapshotOut: URL {
        if let d = env["DONUT_SNAPSHOT_OUT"], !d.isEmpty { return URL(fileURLWithPath: d) }
        return URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("donut-snapshots")
    }

    /// `iPhone-SE-3rd-generation-iOS-27.0`: the simulator's device type and OS.
    var deviceKey: String {
        let name = env["SIMULATOR_DEVICE_NAME"] ?? UIDevice.current.model
        let os = UIDevice.current.systemVersion.split(separator: ".").prefix(2).joined(separator: ".")
        let slug = name.map { $0.isLetter || $0.isNumber ? String($0) : "-" }.joined()
            .split(separator: "-").joined(separator: "-")
        return "\(slug)-iOS-\(os)"
    }

    var deviceGoldens: URL { goldensRoot.appendingPathComponent(deviceKey) }

    func goldenName(_ screen: String, _ v: SnapshotVariant) -> String { "\(screen).\(scenario.replacingOccurrences(of: "#", with: "-")).\(v.name)" }

    /// Run `screen` in every variant: relaunch with its text size and appearance, `open` it (true
    /// once it's on screen and settled), then compare or record. Failures are collected so one
    /// bad variant doesn't hide the other three.
    func snapshot(_ screen: String, variants: [SnapshotVariant] = SnapshotVariant.all, open: () -> Bool) throws {
        let fm = FileManager.default
        if !snapshotRecording {
            try XCTSkipUnless(fm.fileExists(atPath: deviceGoldens.path),
                              "no goldens for \(deviceKey) (scripts/update-goldens.sh records them)")
        }
        let before = XCUIDevice.shared.appearance
        addTeardownBlock { XCUIDevice.shared.appearance = before }
        XCUIDevice.shared.orientation = .portrait
        continueAfterFailure = true
        var problems: [String] = []
        for v in variants {
            let name = goldenName(screen, v)
            let golden = deviceGoldens.appendingPathComponent(name + ".png")
            XCUIDevice.shared.appearance = v.dark ? .dark : .light
            relaunch(arguments: v.arguments)
            guard open() else {
                // Not every scenario has every screen (no hc, no teams), but only the pairs named
                // in snapshotExpectedAbsent may be missing; any other unreachable screen fails,
                // with a golden or without one (which would otherwise never be recorded).
                if fm.fileExists(atPath: golden.path) { problems.append("\(name): screen not reachable, but it has a golden") }
                else if !Self.snapshotExpectedAbsent.contains("\(screen).\(scenario)") {
                    problems.append("\(name): screen not reachable and no golden (if this scenario really lacks it, add it to snapshotExpectedAbsent)")
                }
                continue
            }
            let (image, masks) = settledScreenshot(largeText: v.largeText)
            if snapshotRecording {
                do { try SnapshotDiff.writePNG(image, to: golden) } catch { problems.append("\(name): can't write \(golden.path): \(error)") }
                continue
            }
            guard let expected = SnapshotDiff.loadPNG(golden) else {
                try? SnapshotDiff.writePNG(image, to: snapshotOut.appendingPathComponent(name + ".actual.png"))
                problems.append("\(name): no golden (new screen? record it with scripts/update-goldens.sh)")
                continue
            }
            let options = SnapshotDiff.Options(masks: masks.volatile, fixedMasks: masks.chrome)
            let result = SnapshotDiff.compare(golden: expected, actual: image, options: options)
            if !result.passes(options) {
                problems.append("\(name): \(result.summary)")
                let out = snapshotOut
                try? SnapshotDiff.writePNG(expected, to: out.appendingPathComponent(name + ".golden.png"))
                try? SnapshotDiff.writePNG(image, to: out.appendingPathComponent(name + ".actual.png"))
                if let d = result.diffImage { try? SnapshotDiff.writePNG(d, to: out.appendingPathComponent(name + ".diff.png")) }
                try? Data("\(name)\t\(result.summary)\n".utf8).write(to: out.appendingPathComponent(name + ".txt"))
                let maskNote = XCTAttachment(string: "masks (pixels):\n" + masks.volatile.map { "\($0)" }.joined(separator: "\n")
                                             + "\nchrome:\n" + masks.chrome.map { "\($0)" }.joined(separator: "\n"))
                maskNote.name = "\(name).masks.txt"
                maskNote.lifetime = .keepAlways
                add(maskNote)
                for (label, img) in [("golden", expected), ("actual", image), ("diff", result.diffImage)] {
                    guard let img, let png = SnapshotDiff.pngData(img) else { continue }
                    let a = XCTAttachment(data: png, uniformTypeIdentifier: "public.png")
                    a.name = "\(name).\(label).png"
                    a.lifetime = .keepAlways
                    add(a)
                }
            }
        }
        XCTAssertTrue(problems.isEmpty, "\(screen) on \(deviceKey):\n" + problems.joined(separator: "\n")
                      + "\nreport: \(snapshotOut.path)")
    }

    /// A screenshot once two in a row agree (animations done, the feed's first events in), and the
    /// pixel rects to leave out: the status bar (its clock) and the system keyboard.
    func settledScreenshot(largeText: Bool = false) -> (CGImage, (chrome: [CGRect], volatile: [CGRect])) {
        var last: CGImage?
        var shot = XCUIScreen.main.screenshot()
        for _ in 0..<8 {
            idle(0.6)
            shot = XCUIScreen.main.screenshot()
            guard let cg = shot.image.cgImage else { break }
            if let prev = last, SnapshotDiff.compare(golden: prev, actual: cg, options: .init(channelTolerance: 0, maxDifferingFraction: 0)).passes(.init(channelTolerance: 0, maxDifferingFraction: 0)) {
                break
            }
            last = cg
        }
        let image = shot.image
        let scale = image.scale
        var masks: [CGRect] = []
        let statusBar = XCUIApplication(bundleIdentifier: "com.apple.springboard").statusBars.firstMatch
        let bar = statusBar.exists ? statusBar.frame : app.statusBars.firstMatch.exists ? app.statusBars.firstMatch.frame : .zero
        // No status bar found: the top safe area of any current iPhone or iPad is at most 62 pt.
        masks.append(bar.isEmpty ? CGRect(x: 0, y: 0, width: image.size.width, height: 62) : bar)
        for k in app.keyboards.allElementsBoundByIndex where k.exists { masks.append(k.frame) }
        // The home indicator: system chrome that is in some runs' screenshots and not in others
        // (the goldens of one recording have it, the next run's don't). It is a ~145 x 5 pt bar
        // centred 8-13 pt above the bottom edge; on its own it was 0.2 % of the pixels, the whole
        // tolerance. No XCUI element for it, so its place; an iPhone SE has none, and masking a
        // sliver of empty bottom margin there costs nothing.
        masks.append(CGRect(x: image.size.width / 2 - 85, y: image.size.height - 18, width: 170, height: 15))
        let chrome = masks
        masks = []
        // Text that depends on the clock or on what earlier tests did, not on the screen's code:
        // file ages and sizes ("9 seconds ago", "156 bytes · 44 minutes ago"), agent ages ("3m ago"),
        // and the host's address, whose port testsshd picks afresh on every run.
        // Only the text leaves themselves: a whole row (or a container whose label carries the
        // address) hid most of the Files and hosts screens. SnapshotDiff fails past 25 % masked.
        let volatile = NSPredicate(format: "label MATCHES %@", #"(?s).*(\bago\b|\bbytes\b|127\.0\.0\.1:[0-9]+).*"#)
        for t in app.staticTexts.matching(volatile).allElementsBoundByIndex where t.exists && !t.frame.isEmpty && t.frame.height < image.size.height * 0.4 {
            masks.append(t.frame)
        }
        // At AX5 "9 seconds ago" and "33 seconds ago" wrap onto different lines, so the row's
        // height moves with the clock: there, the row that holds an age is masked whole.
        if largeText {
            let ages = NSPredicate(format: "label MATCHES %@", #"(?s).*\bago\b.*"#)
            for c in app.cells.matching(ages).allElementsBoundByIndex where c.exists && !c.frame.isEmpty && c.frame.height < image.size.height * 0.4 {
                masks.append(c.frame)
            }
        }
        let px = { (r: [CGRect]) in r.map { CGRect(x: $0.minX * scale, y: $0.minY * scale, width: $0.width * scale, height: $0.height * scale) } }
        return (image.cgImage!, (px(chrome), px(masks)))
    }

    // MARK: screens

    /// Opens the host and waits for its screen to be live (or for its no-hc / failed state).
    func openHostSettled() -> Bool {
        let row = app.staticTexts["testsshd (dev)"].firstMatch
        guard row.waitForExistence(timeout: 10) else { return false }
        row.tap()
        // The host screen is up: its top section, or for a host with many agents (big-org,
        // scale) the Needs you / Agents header. "Shell" alone is below the fold there, which
        // made every screen behind the dashboard "unreachable" and silently unrecorded.
        let up = NSPredicate { _, _ in
            ["Shell", "Needs you", "Agents"].contains { self.app.staticTexts[$0].firstMatch.exists }
        }
        guard XCTWaiter().wait(for: [expectation(for: up, evaluatedWith: nil)], timeout: 15) == .completed else { return false }
        idle(1.5) // the scenario's first events (default: t1 turns blocked at 300 ms)
        return true
    }

    /// Straight to a screen below the host's agent list, through the DEBUG `--open-url` launch
    /// argument (the same route a tapped link takes). Scrolling a long list to Shell / Files /
    /// Port forwards at AX5 sometimes ran out of time, which made a screen "unreachable" on one
    /// run and not the next.
    func openByLink(_ route: String, until ready: XCUIElement, timeout: TimeInterval = 20) -> Bool {
        relaunch(arguments: app.launchArguments + ["--open-url", "donut://host/\(hostId)/\(route)"])
        return ready.waitForExistence(timeout: timeout)
    }

    func openFromHost(_ cell: String, until ready: XCUIElement, timeout: TimeInterval = 15) -> Bool {
        guard openHostSettled() else { return false }
        let find = { self.app.buttons[cell].firstMatch.exists ? self.app.buttons[cell].firstMatch : self.app.staticTexts[cell].firstMatch }
        guard reveal(finding: find, timeout: 30) else { return false }
        find().tap()
        return ready.waitForExistence(timeout: timeout)
    }

    @objc func testSnapshotHosts() throws {
        try snapshot("hosts") { app.staticTexts["testsshd (dev)"].waitForExistence(timeout: 10) }
    }

    @objc func testSnapshotDashboard() throws {
        try snapshot("dashboard") { openHostSettled() }
    }

    @objc func testSnapshotTerminal() throws {
        try snapshot("terminal") {
            guard openByLink("shell", until: terminal) else { return false }
            focusTerminal() // with the keyboard up, as a tap on Shell leaves it
            // The whole software keyboard, not the key bar alone: iOS minimises the keyboard to
            // its accessory once it has seen a hardware keyboard, which moves the key bar to the
            // bottom (ios-ui-tests.sh turns that off; this says so if it comes back).
            let keyboardUp = NSPredicate { _, _ in self.app.keyboards.firstMatch.exists && self.app.keyboards.firstMatch.frame.height > 150 }
            guard XCTWaiter().wait(for: [expectation(for: keyboardUp, evaluatedWith: nil)], timeout: 10) == .completed else {
                XCTFail("terminal: the software keyboard didn't come up (minimised to the key bar?)")
                return false
            }
            // The grid reaches down to the key bar: no dead band between them.
            let bar = app.buttons["keybar.compose"].frame
            XCTAssertLessThan(bar.minY - terminal.frame.maxY, 12,
                              "the terminal stops \(Int(bar.minY - terminal.frame.maxY)) pt above the key bar (terminal \(terminal.frame), key bar \(bar), keyboard \(app.keyboards.firstMatch.frame))")
            // The hostile shell answers the first resize with 4 MiB of R, which scrolls the banner
            // away (as waitForHostileBanner accepts): the flood on screen means the banner went by.
            let hostile = scenario == "hostile"
            let p = NSPredicate { _, _ in
                let t = self.terminalText()
                return t.contains("donut mosh ok") || (hostile && t.contains(String(repeating: "R", count: 40)))
            }
            guard XCTWaiter().wait(for: [expectation(for: p, evaluatedWith: nil)], timeout: 15) == .completed else { return false }
            // The flood keeps arriving for a while: shoot it once the screen text stops changing,
            // or each run catches a different last line.
            if hostile {
                var last = ""
                for _ in 0..<20 {
                    let now = terminalText()
                    if now == last { break }
                    last = now
                    idle(1.5)
                }
            }
            return true
        }
    }

    /// Small text only: every Files row shows its file's age, which moves with the clock, and at
    /// AX5 a different age wraps differently and moves every row below it. (testLargestDynamicType
    /// covers Files at AX5.)
    @objc func testSnapshotFiles() throws {
        try snapshot("files", variants: SnapshotVariant.all.filter { !$0.largeText }) {
            guard openByLink("files", until: app.navigationBars.element(boundBy: 0)) else { return false }
            // Off the host screen and past "Opening files…" (the listing or its error).
            guard app.staticTexts["Port forwards"].waitForNonExistence(timeout: 10),
                  labelled("Opening files").waitForNonExistence(timeout: 15) else { return false }
            idle(1)
            return true
        }
    }

    @objc func testSnapshotCompany() throws {
        try snapshot("company") { openFromHost("Company", until: app.navigationBars["Company"]) && { idle(2); return true }() }
    }

    @objc func testSnapshotSpend() throws {
        try snapshot("spend") { openFromHost("Spend", until: app.navigationBars["Spend"]) && { idle(2); return true }() }
    }

    @objc func testSnapshotForwards() throws {
        try snapshot("forwards") { openByLink("forwards", until: app.textFields["forward.port"]) }
    }

    @objc func testSnapshotFleet() throws {
        try snapshot("fleet") {
            let fleet = app.buttons["open-fleet"].firstMatch
            guard fleet.waitForExistence(timeout: 10) else { return false }
            fleet.tap()
            guard any("fleet-needs-you-count").waitForExistence(timeout: 15) else { return false }
            idle(2)
            return true
        }
    }

    /// Host → Layouts → `layout` from the picker, settled.
    func openLayoutSettled(_ layout: String, until ready: String) -> Bool {
        guard openFromHost("Layouts", until: app.buttons["layout-picker"]) else { return false }
        let item = app.buttons[layout].firstMatch
        for _ in 0..<5 where !item.exists {
            app.buttons["layout-picker"].tap()
            if item.waitForExistence(timeout: 2) { break }
            app.tap()
        }
        guard item.exists else { return false }
        item.tap()
        guard any(ready).waitForExistence(timeout: 10) else { return false }
        idle(2)
        return true
    }

    @objc func testSnapshotKanban() throws {
        try snapshot("kanban") { openLayoutSettled("Kanban", until: "layout-board") }
    }

    @objc func testSnapshotWall() throws {
        try snapshot("wall") { openLayoutSettled("Wall", until: "wall") }
    }
}

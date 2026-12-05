import XCTest

/// App lifecycle and OS (#23): background → resume, kill → relaunch, a memory warning, rotation
/// and screen sizes. Default-scenario tests.
///
/// "10 minutes in the background" is really "the TCP connections died while we were away" (iOS
/// cuts a suspended app's sockets; a NAT forgets them). scripts/ios-ui-tests.sh runs a second
/// testsshd with `--drop-after S` (DONUT_TEST_DROP_PORT / _PIN / _AFTER) that cuts every TCP
/// connection S seconds in, so a background of S + 10 seconds makes the same thing happen in
/// under a minute. `testNightlyBackgroundTenMinutes` does the honest ten minutes against the
/// normal server, in the nightly run only (`--nightly`).
extension DonutUITests {
    var env: [String: String] { ProcessInfo.processInfo.environment }

    /// The `--drop-after` testsshd: its port, pin and drop time (seconds).
    func dropServer(file: StaticString = #filePath, line: UInt = #line) throws -> (port: Int, pin: String, after: Double) {
        let port = try XCTUnwrap(env["DONUT_TEST_DROP_PORT"].flatMap { Int($0) },
                                 "run via scripts/ios-ui-tests.sh: it starts the --drop-after server", file: file, line: line)
        let pin = try XCTUnwrap(env["DONUT_TEST_DROP_PIN"], file: file, line: line)
        return (port, pin, env["DONUT_TEST_DROP_AFTER"].flatMap { Double($0) } ?? 20)
    }

    /// Wait without polling the app (a plain sleep would block the runner's run loop).
    func idle(_ seconds: TimeInterval) {
        _ = XCTWaiter().wait(for: [XCTestExpectation(description: "idle \(seconds)s")], timeout: seconds)
    }

    func waitFor(_ what: String, timeout: TimeInterval, file: StaticString = #filePath, line: UInt = #line, _ ok: @escaping () -> Bool) {
        let p = NSPredicate { _, _ in ok() }
        XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: p, evaluatedWith: nil)], timeout: timeout), .completed,
                       what, file: file, line: line)
    }

    /// Opens a `donut://` link in the running app, as tapping it elsewhere would. (XCUIApplication.open
    /// relaunches the app instead.) The system may first ask whether to open donut: say yes.
    func openLinkInRunningApp(_ link: String, file: StaticString = #filePath, line: UInt = #line) {
        XCUIDevice.shared.system.open(URL(string: link)!)
        let open = XCUIApplication(bundleIdentifier: "com.apple.springboard").buttons["Open"]
        if open.waitForExistence(timeout: 3) { open.tap() }
        waitFor("the link didn't bring donut back to the front", timeout: 10, file: file, line: line) { self.app.state == .runningForeground }
    }

    /// Home button, `seconds` away (the app is suspended), then back.
    func background(for seconds: TimeInterval, file: StaticString = #filePath, line: UInt = #line) {
        XCUIDevice.shared.press(.home)
        waitFor("app never left the foreground", timeout: 10, file: file, line: line) { self.app.state != .runningForeground }
        idle(seconds)
        app.activate()
        waitFor("app didn't come back", timeout: 15, file: file, line: line) { self.app.state == .runningForeground }
    }

    /// The terminal has the keyboard (its key bar is the keyboard's accessory): tap it if not.
    /// A tap on a focused terminal would take the keyboard away, so only when it isn't.
    func focusTerminal() {
        if !app.buttons["keybar.compose"].waitForExistence(timeout: 2) { terminal.tap() }
        XCTAssertTrue(app.buttons["keybar.compose"].waitForExistence(timeout: 5), "the terminal won't take the keyboard")
    }

    func typeInTerminal(_ text: String) {
        focusTerminal()
        app.typeText(text)
    }

    /// The navigation bar's back button. Not "the bar's first button": on an iPad that is the
    /// sidebar's own toolbar (the device key) when the detail column has its own bar.
    func goBack() {
        let back = app.navigationBars.buttons.matching(identifier: "BackButton").allElementsBoundByIndex.last { $0.isHittable }
        (back ?? app.navigationBars.buttons.element(boundBy: 0)).tap()
    }

    /// The terminal's rows (its accessibility value is the screen, one line per row).
    func terminalRows() -> Int { terminalText().components(separatedBy: "\n").count }

    /// The last `[resize CxR]` testsshd's plain SSH shell printed (it answers every window change).
    func lastRemoteSize() -> (cols: Int, rows: Int)? {
        let text = terminalText()
        guard let re = try? NSRegularExpression(pattern: #"\[resize (\d+)x(\d+)\]"#),
              let m = re.matches(in: text, range: NSRange(text.startIndex..., in: text)).last,
              let c = Range(m.range(at: 1), in: text), let r = Range(m.range(at: 2), in: text) else { return nil }
        return (Int(text[c]) ?? 0, Int(text[r]) ?? 0)
    }

    var hubProblem: XCUIElement { labelled("SSH connection closed") }

    /// The host screen is live on a working hc feed: Needs you and its agents, no connection
    /// trouble shown.
    func assertHubLive(timeout: TimeInterval = 20, file: StaticString = #filePath, line: UInt = #line) {
        // The host screen is a lazy list that may still be scrolled down to Shell from before:
        // reveal() scrolls until the rows exist.
        XCTAssertTrue(reveal(app.staticTexts["Needs you"], timeout: timeout), "hub isn't live", file: file, line: line)
        XCTAssertTrue(hubProblem.waitForNonExistence(timeout: timeout),
                      "the host screen still says \"\(hubProblem.label)\": the hc feed didn't reconnect", file: file, line: line)
        XCTAssertTrue(reveal(app.staticTexts["acme-eng-lead"], timeout: timeout), "no acme-eng-lead row", file: file, line: line)
    }

    /// hc really answers on the current connection, not a stale table over a dead one: Peek
    /// reads acme-eng-lead's screen (testsshd's `fake screen of t1`) through `terminal.read`.
    func assertHcAnswers(file: StaticString = #filePath, line: UInt = #line) {
        let row = app.staticTexts["acme-eng-lead"]
        XCTAssertTrue(row.waitForExistence(timeout: 15), file: file, line: line)
        row.swipeRight()
        let peek = app.buttons["Peek"].firstMatch
        XCTAssertTrue(peek.waitForExistence(timeout: 5), "no Peek swipe action", file: file, line: line)
        peek.tap()
        let screen = labelled("fake screen of t1")
        let ok = screen.waitForExistence(timeout: 15)
        XCTAssertTrue(ok, "Peek got no screen from hc (\(labelled("Couldn't read the screen").exists ? "Couldn't read the screen" : "nothing")): the feed is dead",
                      file: file, line: line)
        // Drag the sheet by its title bar to the bottom edge: a quick swipe on the inline title
        // doesn't move a sheet on iOS 26+ (it stays at its medium detent).
        let bar = app.navigationBars["acme-eng-lead"].firstMatch
        bar.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            .press(forDuration: 0.1, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.99)))
        XCTAssertTrue(screen.waitForNonExistence(timeout: 5), "Peek sheet didn't close", file: file, line: line)
    }

    // MARK: background → resume

    /// The phone sleeps past the death of every TCP connection: the mosh shell is the same
    /// session (what was on screen is still there, typing still echoes) and the host screen's hc
    /// feed reconnects by itself instead of sitting on "SSH connection closed".
    @objc func testBackgroundResumeMoshSurvivesAndHubReconnects() throws {
        let drop = try dropServer()
        relaunch(environment: ["DONUT_SEED_HOSTS": seed(port: drop.port, pin: drop.pin)])
        openHost()
        assertHubLive()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        let before = "before-bg-\(Int(Date().timeIntervalSince1970))"
        typeInTerminal(before + "\n")
        waitTerminal(before)

        let away = env["DONUT_TEST_BACKGROUND_SECONDS"].flatMap { Double($0) } ?? drop.after + 10
        background(for: away)

        // Same mosh session: the old line is still on screen and new input still round-trips.
        waitTerminal(before, timeout: 20)
        typeInTerminal("after-bg\n")
        waitTerminal("after-bg", timeout: 20)
        XCTAssertFalse(app.buttons["Reconnect"].exists, "mosh should ride out a dead TCP connection")

        goBack()
        // Before the fix the feed sat on "SSH connection closed" over a stale table; give the
        // core time to notice the dead connection, then insist on a working one.
        idle(3)
        assertHubLive()
        assertHcAnswers()
    }

    /// A plain SSH (no mosh) shell can't survive its TCP connection: after the resume it says so
    /// and offers Reconnect, and Reconnect gives a working new shell.
    @objc func testBackgroundResumeSshOffersReconnect() throws {
        let drop = try dropServer()
        relaunch(environment: ["DONUT_SEED_HOSTS": seed(port: drop.port, pin: drop.pin, useMosh: false)])
        openHost()
        tapCell("Shell")
        waitTerminal("donut testsshd")
        let before = "ssh-before-\(Int(Date().timeIntervalSince1970))"
        typeInTerminal(before + "\n")
        waitTerminal(before)

        background(for: env["DONUT_TEST_BACKGROUND_SECONDS"].flatMap { Double($0) } ?? drop.after + 10)

        let reconnect = app.buttons["Reconnect"]
        XCTAssertTrue(reconnect.waitForExistence(timeout: 20), "a dead SSH shell should offer Reconnect; screen: \(terminalText())")
        reconnect.tap()
        waitFor("Reconnect should start a new shell", timeout: 20) {
            let t = self.terminalText()
            return t.contains("donut testsshd") && !t.contains(before)
        }
        typeInTerminal("ssh-after\n")
        waitTerminal("ssh-after")
    }

    /// The honest version: ten real minutes in the background against the normal server. Only
    /// in the nightly run (`scripts/ios-ui-tests.sh --nightly`, .github/workflows/nightly.yml).
    @objc func testNightlyBackgroundTenMinutes() throws {
        try XCTSkipUnless(env["DONUT_NIGHTLY"] == "1", "nightly only (scripts/ios-ui-tests.sh --nightly)")
        openHost()
        assertHubLive()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        let before = "nightly-\(Int(Date().timeIntervalSince1970))"
        typeInTerminal(before + "\n")
        waitTerminal(before)

        background(for: env["DONUT_NIGHTLY_BACKGROUND_SECONDS"].flatMap { Double($0) } ?? 600)

        waitTerminal(before, timeout: 30)
        typeInTerminal("nightly-after\n")
        waitTerminal("nightly-after", timeout: 30)
        goBack()
        idle(3)
        assertHubLive(timeout: 45)
        assertHcAnswers()
    }

    // MARK: kill → relaunch

    /// Killed with a live shell and hub: the next launch connects afresh (a new mosh session, not
    /// a half-restored one) and the dashboard comes up live.
    @objc func testKillAndRelaunchConnectsFresh() {
        openShell()
        let marker = "killed-\(Int(Date().timeIntervalSince1970))"
        typeInTerminal(marker + "\n")
        waitTerminal(marker)
        app.terminate()
        XCTAssertEqual(app.state, .notRunning)

        app.launch()
        openHost()
        assertHubLive()
        assertHcAnswers()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        XCTAssertFalse(terminalText().contains(marker), "a relaunch showed the killed session's screen")
        typeInTerminal("relaunched\n")
        waitTerminal("relaunched")
    }

    /// The system kills a suspended app; the pinned agent's focus view comes back on its own.
    @objc func testKillWhileBackgroundedRestoresFocusPin() {
        addTeardownBlock { [self] in
            // Never leave a pin behind: every later launch would open on it.
            if app.state != .runningForeground { app.launch() }
            let pin = app.buttons["focus.pin"]
            if pin.waitForExistence(timeout: 10), pin.label == "Unpin" { pin.tap() }
        }
        openHost()
        let row = app.staticTexts["acme-eng-lead"]
        XCTAssertTrue(row.waitForExistence(timeout: 15))
        row.swipeRight()
        let pinButton = app.buttons["Pin"].firstMatch
        XCTAssertTrue(pinButton.waitForExistence(timeout: 5), "no Pin swipe action")
        pinButton.tap()

        XCUIDevice.shared.press(.home)
        waitFor("app never left the foreground", timeout: 10) { self.app.state != .runningForeground }
        app.terminate()
        app.launchEnvironment["DONUT_TEST_CLEAR_FOCUS"] = nil // this launch must find the pin
        app.launch()

        let pin = app.buttons["focus.pin"]
        XCTAssertTrue(pin.waitForExistence(timeout: 20), "the pinned agent's focus view didn't come back after the kill")
        XCTAssertEqual(pin.label, "Unpin")
        XCTAssertTrue(labelled("acme-eng-lead").waitForExistence(timeout: 10))
        pin.tap()
        // The focus view shows the pinned agent, so unpinning empties it.
        XCTAssertTrue(app.staticTexts["Nothing pinned"].waitForExistence(timeout: 5), "Unpin didn't take")
    }

    // MARK: memory warning

    /// A memory warning (the notification UIKit posts; a debug-only Darwin notification, DebugHooks,
    /// asks the app to post it, since a test can't ask the simulator for one) leaves every session alive:
    /// both tabs, the same mosh screen, a live hub.
    @objc func testMemoryWarningKeepsSessions() {
        relaunch(environment: ["DONUT_TEST_MEMORY_PROBE": "1"])
        let probe = app.descendants(matching: .any)["debug.memory-warnings"].firstMatch
        XCTAssertTrue(probe.waitForExistence(timeout: 10), "no memory-warning probe (DEBUG build?)")
        let warnings = { Int(self.app.descendants(matching: .any)["debug.memory-warnings"].firstMatch.value as? String ?? "") ?? -1 }
        XCTAssertEqual(warnings(), 0)
        openHost()
        assertHubLive()
        tapCell("acme-eng-lead")
        waitTerminal("donut mosh ok")
        goBack()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        let marker = "mem-\(Int(Date().timeIntervalSince1970))"
        typeInTerminal(marker + "\n")
        waitTerminal(marker)
        let chips = app.buttons.matching(NSPredicate(format: "label CONTAINS ' on testsshd (dev)'"))
        waitFor("two sessions before the warning", timeout: 10) { chips.count == 2 }

        // DebugHooks in the app turns this Darwin notification into UIKit's memory warning.
        CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(),
                                             CFNotificationName("com.marchvector.donut.debug.memory-warning" as CFString), nil, nil, true)
        // The app got it: UIKit's memory warning reached its observers. Without this, "nothing
        // happened" would also pass when the warning never arrived.
        waitFor("the memory warning to arrive", timeout: 10) { warnings() == 1 }
        idle(2)
        XCTAssertEqual(app.state, .runningForeground, "the app died on a memory warning")

        waitTerminal(marker)
        typeInTerminal("after-warning\n")
        waitTerminal("after-warning")
        XCTAssertEqual(chips.count, 2, "a memory warning closed a session")
        goBack()
        assertHubLive()
        assertHcAnswers()
    }

    // MARK: rotation

    /// Landscape gives the mosh terminal fewer rows (the grid really resizes) and it keeps
    /// working; portrait gives them back.
    @objc func testRotationResizesTerminal() {
        addTeardownBlock { XCUIDevice.shared.orientation = .portrait }
        XCUIDevice.shared.orientation = .portrait
        openShell()
        focusTerminal()
        waitFor("terminal has rows", timeout: 10) { self.terminalRows() > 5 }
        let portrait = terminalRows()

        XCUIDevice.shared.orientation = .landscapeLeft
        waitFor("landscape should give fewer rows than portrait's \(portrait)", timeout: 15) { self.terminalRows() < portrait }
        let window = app.windows.firstMatch.frame
        XCTAssertGreaterThan(window.width, window.height, "the app didn't rotate")
        XCTAssertTrue(terminal.frame.width > terminal.frame.height, "terminal isn't landscape: \(terminal.frame)")
        typeInTerminal("landscape\n")
        waitTerminal("landscape")
        XCTAssertTrue(app.buttons["keybar.compose"].isHittable, "the key bar is off screen in landscape")

        XCUIDevice.shared.orientation = .portrait
        waitFor("portrait should give the rows back (\(portrait))", timeout: 15) { self.terminalRows() >= portrait }
        typeInTerminal("portrait\n")
        waitTerminal("portrait")
    }

    /// The remote end hears about it: an SSH PTY gets a window change, wider in landscape.
    @objc func testRotationSendsWindowSizeToHost() throws {
        addTeardownBlock { XCUIDevice.shared.orientation = .portrait }
        XCUIDevice.shared.orientation = .portrait
        let env = ProcessInfo.processInfo.environment
        let port = try XCTUnwrap(env["DONUT_TEST_PORT"].flatMap { Int($0) }), pin = try XCTUnwrap(env["DONUT_TEST_PIN"])
        relaunch(environment: ["DONUT_SEED_HOSTS": seed(port: port, pin: pin, useMosh: false)])
        openHost()
        tapCell("Shell")
        waitTerminal("donut testsshd")
        focusTerminal()
        waitFor("the host never heard the portrait size", timeout: 10) { self.lastRemoteSize() != nil }
        idle(1) // the keyboard settles: its own window change comes first
        let portrait = try XCTUnwrap(lastRemoteSize())

        XCUIDevice.shared.orientation = .landscapeLeft
        waitFor("no wider window change after rotating (portrait \(portrait))", timeout: 15) {
            guard let s = self.lastRemoteSize() else { return false }
            return s.cols > portrait.cols && s.rows < portrait.rows
        }
        XCUIDevice.shared.orientation = .portrait
        waitFor("no window change back to portrait's \(portrait.cols) columns", timeout: 15) { self.lastRemoteSize()?.cols == portrait.cols }
    }

    // MARK: screen sizes (scripts/ios-ui-tests.sh --sizes runs these on an iPhone SE and an iPad)

    var isPad: Bool { UIDevice.current.userInterfaceIdiom == .pad }
    /// iPhone SE class: 4.7-inch, 375 points wide, no home indicator.
    var isSmallPhone: Bool { !isPad && min(app.windows.firstMatch.frame.width, app.windows.firstMatch.frame.height) <= 375 }

    /// On an iPhone SE the whole flow fits: the one-tap answers, the shell row and a terminal
    /// with a usable width, the key bar above the keyboard.
    @objc func testOnSmallPhoneEverythingFits() throws {
        try XCTSkipUnless(isSmallPhone, "small iPhones only (--sizes)")
        openHost()
        assertHubLive()
        let answer = app.buttons["answer-t1-2"]
        XCTAssertTrue(reveal(answer, timeout: 15), "t1's one-tap answer doesn't fit")
        XCTAssertLessThanOrEqual(answer.frame.maxX, app.windows.firstMatch.frame.maxX + 0.5, "answer runs off screen")
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        focusTerminal()
        let compose = app.buttons["keybar.compose"], esc = app.buttons["key.esc"]
        XCTAssertTrue(compose.isHittable && esc.isHittable, "key bar not reachable")
        XCTAssertGreaterThan(terminal.frame.height, compose.frame.height * 3, "the keyboard leaves no terminal")
        // 375 points of 13 pt monospaced text is ~47 columns: 40 x's fit on one row (a line
        // that wraps shows up split across two rows and doesn't match).
        let row = String(repeating: "x", count: 40)
        typeInTerminal(row + "\n")
        waitTerminal(row)
    }

    /// On an iPad the hosts stay in the sidebar while a host's screens fill the detail column.
    @objc func testOnIPadSplitViewKeepsHostsBesideDetail() throws {
        try XCTSkipUnless(isPad, "iPad only (--sizes)")
        addTeardownBlock { XCUIDevice.shared.orientation = .portrait }
        XCUIDevice.shared.orientation = .landscapeLeft
        let row = app.staticTexts["testsshd (dev)"].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        XCTAssertTrue(labelled("Pick a host").waitForExistence(timeout: 5), "no empty detail column")
        let rowFrame = row.frame
        row.tap()
        assertHubLive()
        // The host's name is also the detail column's title now, so find the sidebar's own row
        // (where it was) and the sidebar by its bar.
        let sidebarRow = app.staticTexts.matching(NSPredicate(format: "label == %@", "testsshd (dev)")).allElementsBoundByIndex
            .first { abs($0.frame.minX - rowFrame.minX) < 1 && abs($0.frame.minY - rowFrame.minY) < 1 }
        XCTAssertTrue(sidebarRow?.isHittable == true, "the sidebar went away when a host opened")
        let sidebar = app.navigationBars["donut"]
        XCTAssertTrue(sidebar.exists, "no sidebar bar")
        XCTAssertGreaterThanOrEqual(app.staticTexts["Needs you"].frame.minX, sidebar.frame.maxX, "detail isn't beside the sidebar")
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        XCTAssertGreaterThan(terminal.frame.width, app.windows.firstMatch.frame.width / 2, "terminal squeezed")
        typeInTerminal("ipad\n")
        waitTerminal("ipad")
    }
}

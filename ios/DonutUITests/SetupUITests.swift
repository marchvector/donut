import XCTest

/// Guided host setup (#78) against testsshd's fake setup (fakes/setup.rs): every command shown
/// before it runs, sudo confirmed twice, streamed output, the device code, failures, then the
/// re-check. Each test runs only on its host of the setup scenario:
/// `DONUT_SCENARIOS="setup#linux setup#mac setup#fail" scripts/ios-ui-tests.sh`.
extension DonutUITests {
    func setupEl(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }

    /// A module's Set up, from Settings → Modules (the same on a phone and an iPad).
    func openSetup(for module: String, file: StaticString = #filePath, line: UInt = #line) {
        openModulesScreen(file: file, line: line)
        _ = settledHint(module)
        let b = app.buttons["modules.setup.\(module)"]
        XCTAssertTrue(reveal(b), "no Set up for \(module)", file: file, line: line)
        b.tap()
        XCTAssertTrue(setupEl("setup.flow.title").waitForExistence(timeout: 10), "the setup flow didn't open", file: file, line: line)
    }

    /// Host setup's own list: More on a phone, the menu on an iPad.
    func openHostSetup(file: StaticString = #filePath, line: UInt = #line) {
        let more = app.buttons["shell.tab.more"]
        if more.waitForExistence(timeout: 10) {
            more.tap()
            tapCell("more.setup", file: file, line: line)
        } else {
            app.buttons["shell.menu"].tap()
            app.buttons["Host setup"].firstMatch.tap()
        }
    }

    /// Run, confirm (and confirm sudo when asked), then wait for the result.
    func runSetup(sudo: Bool, file: StaticString = #filePath, line: UInt = #line) {
        let run = app.buttons["setup.run"]
        XCTAssertTrue(reveal(run), "no Run", file: file, line: line)
        run.tap()
        let confirm = app.alerts.buttons["Run"].firstMatch
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "no confirmation before running", file: file, line: line)
        confirm.tap()
        let again = app.alerts.buttons["Run with sudo"].firstMatch
        if sudo {
            XCTAssertTrue(again.waitForExistence(timeout: 5), "sudo wasn't confirmed a second time", file: file, line: line)
            again.tap()
        } else {
            XCTAssertFalse(again.waitForExistence(timeout: 1), "a second confirm without sudo", file: file, line: line)
        }
    }

    func waitForSetupResult(ok: Bool, timeout: TimeInterval = 30, file: StaticString = #filePath, line: UInt = #line) {
        let want = setupEl(ok ? "setup.result.ok" : "setup.result.failed")
        XCTAssertTrue(want.waitForExistence(timeout: timeout), "no \(ok ? "success" : "failure")", file: file, line: line)
    }

    func setupOutput() -> String { setupEl("setup.output").label }

    @objc func testInSetupLinuxInstallsGhWithSudoThenOffersTheLogin() {
        openHost()
        openSetup(for: "work-github")
        XCTAssertTrue(setupEl("setup.step.0.command").label.contains("sudo -n apt-get"), "the exact command is shown")
        XCTAssertTrue(setupEl("setup.step.0.sudo").exists, "marked as sudo")
        runSetup(sudo: true)
        waitForSetupResult(ok: true)
        XCTAssertTrue(setupOutput().contains("Setting up gh"), "streamed output: \(setupOutput())")
        XCTAssertFalse(setupOutput().contains("\u{1b}"), "escapes stripped")
        XCTAssertTrue(reveal(setupEl("setup.next.gh-login")), "the re-check found gh signed out: sign in next")
    }

    @objc func testInSetupLinuxConnectsJiraWithoutKeepingTheToken() {
        openHost()
        openSetup(for: "work-jira")
        let token = app.secureTextFields["setup.input.token"]
        XCTAssertTrue(reveal(token), "the token field hides what's typed")
        // A bad input is refused before anything runs.
        app.textFields["setup.input.site"].tap()
        app.textFields["setup.input.site"].typeText("example")
        app.textFields["setup.input.email"].tap()
        app.textFields["setup.input.email"].typeText("not-an-email")
        token.tap()
        token.typeText("ATATT3xFfGF0abc")
        app.buttons["setup.run"].tap()
        XCTAssertTrue(setupEl("setup.input.email.problem").waitForExistence(timeout: 5))
        XCTAssertFalse(app.alerts.firstMatch.exists, "nothing to confirm with a bad input")
        let email = app.textFields["setup.input.email"]
        email.tap()
        email.press(forDuration: 1.2)
        if app.menuItems["Select All"].waitForExistence(timeout: 2) { app.menuItems["Select All"].tap() }
        email.typeText("dev@example.com")
        XCTAssertTrue(setupEl("setup.step.0.command").label.contains("jira.env"))
        XCTAssertFalse(setupEl("setup.step.0.command").label.contains("ATATT3xFfGF0abc"), "the token is never in the command")
        runSetup(sudo: false)
        waitForSetupResult(ok: true)
        XCTAssertFalse((token.value as? String ?? "").contains("•"), "the token is dropped once it has run")
        goBack()
        XCTAssertEqual(settledHint("work-jira", timeout: 10), "", "Jira is ready after the re-check")
    }

    @objc func testInSetupLinuxStartsTheNotifierFromHostSetup() {
        openHost()
        openHostSetup()
        let row = setupEl("setup.suggestion.start-notifier")
        XCTAssertTrue(reveal(row), "Host setup lists the stopped notifier")
        row.tap()
        XCTAssertTrue(setupEl("setup.step.1.command").label.contains("systemctl --user"))
        let relay = app.textFields["setup.input.relay"]
        XCTAssertTrue(reveal(relay))
        relay.tap()
        relay.typeText("https://push.example.org")
        runSetup(sudo: false)
        waitForSetupResult(ok: true)
        XCTAssertTrue(setupOutput().contains("donut-notifier is running"))
    }

    @objc func testInSetupMacSignsInWithADeviceCode() {
        openHost()
        openSetup(for: "work-github")
        XCTAssertTrue(setupEl("setup.step.0.command").label.contains("gh auth login"))
        runSetup(sudo: false)
        let code = setupEl("setup.devicecode")
        XCTAssertTrue(code.waitForExistence(timeout: 10), "the one-time code is shown")
        XCTAssertEqual(code.label, "4F2A-9C1B", "cleaned of its escapes")
        XCTAssertTrue(setupEl("setup.devicecode.open").exists, "with GitHub's page one tap away")
        waitForSetupResult(ok: true)
        goBack()
        XCTAssertEqual(settledHint("work-github", timeout: 10), "", "GitHub is ready after the re-check")
    }

    @objc func testInSetupFailShowsWhyAndNeverSendsAPassword() {
        openHost()
        openSetup(for: "changes")
        XCTAssertTrue(setupEl("setup.step.0.command").label.contains("sudo -n dnf install -y git"))
        runSetup(sudo: true)
        waitForSetupResult(ok: false)
        XCTAssertTrue(setupEl("setup.result.failed").label.contains("password"), setupEl("setup.result.failed").label)
        XCTAssertTrue(setupEl("setup.sudo.copy").exists, "the command can be copied for the Shell")
        goBack()
        _ = settledHint("changes")
        XCTAssertTrue(settledHint("changes").contains("git"), "still missing after the re-check")
        // The device code expires: shown, then the failure, its bidi override stripped.
        let gh = app.buttons["modules.setup.work-github"]
        XCTAssertTrue(reveal(gh))
        gh.tap()
        runSetup(sudo: false)
        XCTAssertTrue(setupEl("setup.devicecode").waitForExistence(timeout: 10))
        waitForSetupResult(ok: false)
        XCTAssertTrue(setupOutput().contains("expired"))
        XCTAssertNil(setupOutput().rangeOfCharacter(from: CharacterSet(charactersIn: "\u{202E}\u{1b}")))
    }
}

import XCTest

/// The scenarios that had no test of their own (#17 #18 #22): each `testIn<Scenario>…` checks
/// from the screen what its scenario promises (tools/testsshd/scenarios/*.json). Timeline times
/// count from the moment the host screen subscribes.
extension DonutUITests {
    /// The row button of an agent (its label is the name, then the state line).
    func agentRow(_ name: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", name)).firstMatch
    }

    /// Wait until `f` holds, polling; true when it did.
    func eventually(_ timeout: TimeInterval, _ f: @escaping () -> Bool) -> Bool {
        XCTWaiter().wait(for: [expectation(for: NSPredicate { _, _ in f() }, evaluatedWith: nil)], timeout: timeout) == .completed
    }

    // MARK: live

    /// live.json: builder turns blocked at 2 s and working again at 5 s; reviewer's block at 3 s is
    /// never sent, so it only shows after the client notices the gap (4 s) and re-subscribes; a
    /// scout is created at 6 s and removed at 9.5 s; builder is done at 8 s.
    @objc func testInLiveTimelineShowsBlockedWorkingDoneAndTheScout() {
        openHost()
        XCTAssertTrue(agentRow("builder").waitForExistence(timeout: 15), "the dashboard never filled")
        XCTAssertTrue(eventually(8) { self.agentRow("builder").label.contains("blocked") }, "builder never showed blocked: \(agentRow("builder").label)")
        XCTAssertTrue(app.staticTexts["Needs you"].exists)
        // The dropped event: reviewer is blocked only in the snapshot after the gap.
        XCTAssertTrue(eventually(15) { self.agentRow("reviewer").label.contains("blocked") },
                      "reviewer's block (a dropped event) never showed after the re-subscribe: \(agentRow("reviewer").label)")
        XCTAssertTrue(eventually(10) { self.agentRow("scout").exists }, "the scout created at 6 s never appeared")
        XCTAssertTrue(eventually(10) { self.agentRow("builder").label.contains("done") }, "builder never showed done: \(agentRow("builder").label)")
        XCTAssertTrue(waitGone(agentRow("scout"), timeout: 10), "the scout removed at 9.5 s is still listed")
        // After the 11 s heartbeat's gap, reviewer's dropped "done" lands through the snapshot too.
        XCTAssertTrue(eventually(15) { self.agentRow("reviewer").label.contains("done") }, "reviewer never showed done: \(agentRow("reviewer").label)")
        XCTAssertFalse(app.staticTexts["Needs you"].exists, "no one is blocked at the end")
    }

    // MARK: repos

    /// repos.json: the Repo layout groups agents by their real git repo with the branch on each
    /// card (beta is on feature/login); alpha-agent's Changes lists the files its transcript
    /// edited, and a diff is git's, from the sandbox repo.
    @objc func testInReposBranchesAndChangesComeFromTheRealRepos() {
        openHost()
        XCTAssertTrue(agentRow("alpha-agent").waitForExistence(timeout: 15))
        tapCell("Layouts")
        let picker = app.buttons["layout-picker"]
        XCTAssertTrue(picker.waitForExistence(timeout: 10))
        let item = app.buttons["By repo"].firstMatch
        for _ in 0..<5 where !item.exists {
            picker.tap()
            if item.waitForExistence(timeout: 2) { break }
            app.tap()
        }
        XCTAssertTrue(item.exists, "no By repo layout in the picker")
        item.tap()
        XCTAssertTrue(labelled("branch feature/login").waitForExistence(timeout: 20), "beta's branch isn't on its card")
        XCTAssertTrue(labelled("branch main").exists, "alpha's branch isn't on its card")
        XCTAssertTrue(labelled("loose-agent").exists, "the agent outside any repo is missing")
        goBack()

        let row = agentRow("alpha-agent")
        XCTAssertTrue(reveal(row, timeout: 10))
        row.press(forDuration: 1.2)
        let changes = app.buttons["Changes"].firstMatch
        XCTAssertTrue(changes.waitForExistence(timeout: 5), "alpha-agent offers no Changes")
        changes.tap()
        XCTAssertTrue(app.staticTexts["app.py"].waitForExistence(timeout: 15), "Changes doesn't list src/app.py")
        XCTAssertTrue(app.staticTexts["new.md"].exists, "Changes doesn't list notes/new.md")
        app.staticTexts["app.py"].tap()
        XCTAssertTrue(labelled("hello, donut").waitForExistence(timeout: 15), "the diff of app.py isn't git's")
    }

    // MARK: multi-host

    /// multi-host#alpha: this host's own agents and files, none of beta's.
    @objc func testInMultiHostAlphaShowsOnlyAlphasAgentsAndFiles() {
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
        XCTAssertTrue(agentRow("alpha-lead").label.contains("blocked"), agentRow("alpha-lead").label)
        XCTAssertTrue(agentRow("alpha-dev").exists && agentRow("alpha-ops").exists)
        XCTAssertFalse(agentRow("beta-builder").exists, "another host's agent on alpha")
        tapCell("Files")
        XCTAssertTrue(app.staticTexts["alpha.txt"].waitForExistence(timeout: 15), "alpha's files aren't listed")
    }

    /// multi-host#beta: its blocked permission, and only its own agents and files.
    @objc func testInMultiHostBetaShowsItsAgentsAndFiles() {
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
        XCTAssertTrue(agentRow("beta-builder").label.contains("blocked · permission"), agentRow("beta-builder").label)
        XCTAssertTrue(agentRow("beta-tester").exists)
        XCTAssertFalse(agentRow("alpha-lead").exists, "another host's agent on beta")
        tapCell("Files")
        XCTAssertTrue(app.staticTexts["README.md"].waitForExistence(timeout: 15), "beta's files aren't listed")
        XCTAssertFalse(app.staticTexts["alpha.txt"].exists, "alpha's file on beta")
    }

    // MARK: hc version skew

    /// older-hc / newer-hc: the host says its hc speaks another protocol generation (update donut
    /// or hc), lists no agents, and the shell still works.
    func skewSaysSoAndTheShellWorks(_ agent: String) {
        openHost()
        XCTAssertTrue(labelled("different protocol generation").waitForExistence(timeout: 20), "the skew isn't explained")
        XCTAssertFalse(agentRow(agent).exists, "an agent of an hc donut can't speak to is listed")
        tapCell("Shell")
        waitTerminal("donut mosh ok", timeout: 20)
    }

    @objc func testInOlderHcSaysSoAndTheShellStillWorks() { skewSaysSoAndTheShellWorks("old-timer") }

    @objc func testInNewerHcSaysSoAndTheShellStillWorks() { skewSaysSoAndTheShellWorks("tomorrow") }

    /// future-hc: unknown fields, states, kinds and event types never blank the list or raise a
    /// banner; the created event after them lands, and navigator's question at 2.7 s shows.
    @objc func testInFutureHcUnknownDataNeverBlanksTheDashboard() {
        openHost()
        XCTAssertTrue(agentRow("navigator").waitForExistence(timeout: 15), "the dashboard never filled")
        XCTAssertTrue(eventually(10) { self.agentRow("newcomer").exists }, "the created event after unknown ones never landed")
        XCTAssertTrue(eventually(10) { self.agentRow("navigator").label.contains("blocked") }, "navigator's question never showed")
        XCTAssertFalse(agentRow("sleeper").exists, "an unknown terminal state is shown as a live agent")
        XCTAssertFalse(labelled("resubscribing").exists, "unknown data made the hub resubscribe")
        XCTAssertTrue(agentRow("dreamer").exists && agentRow("asker").exists)
    }
}

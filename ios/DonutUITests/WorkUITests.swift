import XCTest

/// The Work modules (#76 GitHub, #77 Jira) against testsshd's fake gh and twg
/// (tools/testsshd/src/fakes/github.rs, jira.rs).
/// `testInWork<Host>…` run only on that host of the work scenario, e.g.
/// `DONUT_SCENARIOS="work#ready work#relocked work#hostile" scripts/ios-ui-tests.sh`.
extension DonutUITests {
    /// The Work panel: the phone's Work tab, or the iPad's inspector (shown by default).
    func openWork(file: StaticString = #filePath, line: UInt = #line) {
        let tab = app.buttons["shell.tab.work"]
        if tab.waitForExistence(timeout: 10) {
            tab.tap()
        } else if !app.descendants(matching: .any)["shell.column.right"].exists {
            let work = app.buttons["shell.work"]
            XCTAssertTrue(work.waitForExistence(timeout: 10), "no Work tab and no Work button", file: file, line: line)
            work.tap()
        }
    }

    /// Mine lists the PRs involving you with their state, a PR opens its details, Issues lists
    /// issues, Watched with no repos says so, and Send to agent types into an agent.
    @objc func testInWorkReadyListsSearchesAndSends() {
        openHost()
        openWork()
        let pr = any("github.pr.acme-labs/rocket#12")
        XCTAssertTrue(pr.waitForExistence(timeout: 30), "PR 12 involves you")
        XCTAssertTrue(app.staticTexts["Add the countdown widget"].exists)
        XCTAssertTrue(app.staticTexts["Approved"].exists, "the review decision")
        XCTAssertTrue(any("github.pr.acme-labs/fuel#15").exists)
        XCTAssertFalse(any("github.pr.acme-labs/fuel#16").exists, "16 doesn't involve you")

        // The details: reviews, requested reviewers, the description.
        app.staticTexts["Add the countdown widget"].tap()
        XCTAssertTrue(any("github.detail.title").waitForExistence(timeout: 20))
        XCTAssertTrue(reveal(any("github.detail.requested")))
        XCTAssertTrue(any("github.detail.requested").label.contains("cy-m") || app.staticTexts["cy-m, launch-team"].exists)
        app.buttons["Done"].firstMatch.tap()

        // Send to agent.
        any("github.send.acme-labs/rocket#12").tap()
        let go = app.buttons["work.send.go"]
        XCTAssertTrue(go.waitForExistence(timeout: 10))
        let prompt = any("work.send.prompt")
        prompt.tap()
        prompt.typeText("Fix the failing check")
        go.tap()
        XCTAssertTrue(go.waitForNonExistence(timeout: 15), "sent: the sheet closes")

        // Issues, then a search.
        app.buttons["Issues"].firstMatch.tap()
        XCTAssertTrue(any("github.issue.acme-labs/rocket#4").waitForExistence(timeout: 20))
        app.buttons["PRs"].firstMatch.tap()
        app.buttons["Watched"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["No watched repos yet"].waitForExistence(timeout: 20))
        app.buttons["Mine"].firstMatch.tap()
        let search = any("github.search")
        search.tap()
        search.typeText("acme-labs/fuel\n")
        XCTAssertTrue(any("github.pr.acme-labs/fuel#16").waitForExistence(timeout: 20), "a repo's name lists its open PRs")
    }

    /// The probe saw gh signed in, but its keychain has locked since: the list says so.
    @objc func testInWorkRelockedSaysToUnlockTheKeychain() {
        openHost()
        openWork()
        XCTAssertTrue(app.staticTexts["The keychain is locked"].waitForExistence(timeout: 30))
        XCTAssertTrue(app.staticTexts["security unlock-keychain"].exists)
        XCTAssertTrue(app.buttons["work.retry"].exists)
    }

    /// Hostile PR text reaches the screen cleaned, and a bad link never does.
    @objc func testInWorkHostileShowsOnlyCleanText() {
        openHost()
        openWork()
        XCTAssertTrue(any("github.pr.acme-labs/rocket#66").waitForExistence(timeout: 30))
        XCTAssertFalse(any("github.pr.../../etc#68").exists, "a bad repo is dropped")
        let hidden = CharacterSet(charactersIn: "\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\u{2066}\u{2067}\u{2068}\u{2069}\u{200B}\u{FEFF}").union(.controlCharacters)
        for el in app.staticTexts.allElementsBoundByIndex where el.exists {
            XCTAssertNil(el.label.rangeOfCharacter(from: hidden), "hidden characters reached the screen: \(el.label.debugDescription)")
        }
    }

    /// The Work panel's Jira tab (the shell's GitHub · Jira switch).
    func openJira(file: StaticString = #filePath, line: UInt = #line) {
        openWork(file: file, line: line)
        let jira = app.buttons["Jira"].firstMatch
        XCTAssertTrue(jira.waitForExistence(timeout: 10), "no Jira in the Work switch", file: file, line: line)
        jira.tap()
    }

    /// Mine groups your open issues by status (two pages of the fake's), Sprint and All switch the
    /// scope, a key opens that issue, and Send to agent works from a row.
    @objc func testInWorkReadyJiraGroupsSearchesAndSends() {
        openHost()
        openJira()
        XCTAssertTrue(any("jira.issue.ROCK-12").waitForExistence(timeout: 30))
        XCTAssertTrue(any("jira.issue.ROCK-15").exists, "the second page arrived")
        XCTAssertTrue(any("jira.group.In Progress").exists && any("jira.group.Code Review").exists)
        XCTAssertFalse(any("jira.issue.ROCK-2").exists, "done ones are left out")
        any("jira.group.In Progress").tap()
        XCTAssertTrue(any("jira.issue.ROCK-12").waitForNonExistence(timeout: 5), "a folded status hides its issues")
        any("jira.group.In Progress").tap()
        app.buttons["Sprint"].firstMatch.tap()
        XCTAssertTrue(any("jira.issue.FUEL-7").waitForExistence(timeout: 20))
        app.buttons["All"].firstMatch.tap()
        XCTAssertTrue(any("jira.issue.FUEL-9").waitForExistence(timeout: 20))
        let search = any("jira.search")
        search.tap()
        search.typeText("ROCK-2\n")
        XCTAssertTrue(any("jira.issue.ROCK-2").waitForExistence(timeout: 20), "a key opens that issue")
        any("jira.send.ROCK-2").tap()
        let go = app.buttons["work.send.go"]
        XCTAssertTrue(go.waitForExistence(timeout: 10))
        go.tap()
        XCTAssertTrue(go.waitForNonExistence(timeout: 15))
    }

    /// twg has signed out since the probe: the Jira tab says to sign in.
    @objc func testInWorkRelockedJiraSaysToSignIn() {
        openHost()
        openJira()
        XCTAssertTrue(app.staticTexts["twg isn't signed in"].waitForExistence(timeout: 30))
        XCTAssertTrue(app.staticTexts["twg login"].exists)
    }

    @objc func testInWorkHostileJiraShowsOnlyCleanText() {
        openHost()
        openJira()
        XCTAssertTrue(any("jira.issue.ROCK-66").waitForExistence(timeout: 30))
        XCTAssertTrue(app.staticTexts["Evil summary"].exists)
        let hidden = CharacterSet(charactersIn: "\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\u{2066}\u{2067}\u{2068}\u{2069}\u{200B}\u{FEFF}").union(.controlCharacters)
        for el in app.staticTexts.allElementsBoundByIndex where el.exists {
            XCTAssertNil(el.label.rangeOfCharacter(from: hidden), "hidden characters reached the screen: \(el.label.debugDescription)")
        }
    }
}

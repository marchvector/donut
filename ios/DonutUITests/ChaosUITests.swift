import XCTest

/// Mosh over a damaged network (#19). scripts/ios-ui-tests.sh serves the pseudo-scenario
/// `chaos-<profile>` as the default scenario with testsshd's `--mosh-chaos`, so the app's mosh
/// traffic runs through a tools/udp-chaos relay (docs/TESTING.md), e.g.
/// `scripts/ios-ui-tests.sh --scenario chaos-lossy --scenario chaos-blackout`.
/// Each test runs only on its own scenario (`testIn<Scenario>…`).
extension DonutUITests {
    /// The "No contact for Ns; mosh will catch up" banner over the terminal.
    var noContactBanner: XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'No contact for'")).firstMatch
    }

    /// How many times `word` is on the terminal screen.
    func terminalCount(_ word: String) -> Int {
        terminalText().components(separatedBy: word).count - 1
    }

    /// 30 % loss both ways (`lossy:rate=0.3`): every line typed arrives, exactly once.
    @objc func testInChaosLossyTypingArrivesOnce() {
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok", timeout: 30)
        let words = ["lossy-alpha", "lossy-bravo", "lossy-charlie", "lossy-delta"]
        for w in words {
            app.typeText("\(w)\n")
            waitTerminal(w, timeout: 30)
        }
        // Converged: nothing was lost, repeated or left half-drawn.
        let end = Date().addingTimeInterval(10)
        while Date() < end, !words.allSatisfy({ terminalCount($0) == 1 }) { usleep(200_000) }
        for w in words {
            XCTAssertEqual(terminalCount(w), 1, "\(w) shown \(terminalCount(w)) times: \(terminalText())")
        }
    }

    /// 10 s of total loss starting 8 s after the mosh session starts
    /// (`blackout:after=8000,for=10000`): the banner appears, clears, and the session resumes,
    /// including what was typed in the dark.
    @objc func testInChaosBlackoutBannerAppearsClearsAndResumes() {
        openHost()
        tapCell("Shell")
        waitTerminal("donut mosh ok")
        app.typeText("before-dark\n")
        waitTerminal("before-dark")
        XCTAssertFalse(noContactBanner.exists, "banner while the network is fine")

        // The window opens 8 s in; no contact is reported after 6.5 s of silence.
        XCTAssertTrue(noContactBanner.waitForExistence(timeout: 25), "no banner during the blackout")
        app.typeText("in-the-dark\n")

        let gone = NSPredicate(format: "exists == false")
        let cleared = XCTWaiter().wait(for: [expectation(for: gone, evaluatedWith: noContactBanner)], timeout: 25)
        XCTAssertEqual(cleared, .completed, "the banner never cleared after the blackout")
        waitTerminal("in-the-dark", timeout: 15)
        app.typeText("after-dark\n")
        waitTerminal("after-dark", timeout: 15)
        XCTAssertEqual(terminalCount("in-the-dark"), 1, "typed-in-the-dark line repeated: \(terminalText())")
    }
}

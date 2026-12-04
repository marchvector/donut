import UIKit
import XCTest

/// Adversarial host scenarios (#25) against `--scenario hostile` (tools/testsshd/scenarios/
/// hostile.json): each asserts the safe outcome as a person sees it. Run with
/// `scripts/ios-ui-tests.sh --scenario hostile`.
extension DonutUITests {
    /// Relaunch with launch environment changes (nil removes a key).
    func relaunch(_ changes: [String: String?]) {
        app.terminate()
        for (k, v) in changes { app.launchEnvironment[k] = v }
        app.launch()
    }

    /// The SFTP root of this run's testsshd, on this Mac (the simulator shares its file system).
    func sandbox() throws -> URL {
        let path = try XCTUnwrap(ProcessInfo.processInfo.environment["DONUT_TEST_SANDBOX"], "run via scripts/ios-ui-tests.sh")
        return URL(fileURLWithPath: path, isDirectory: true)
    }

    func holds(_ what: String, timeout: TimeInterval = 10, _ check: @escaping () -> Bool) -> Bool {
        XCTWaiter().wait(for: [expectation(for: NSPredicate { _, _ in check() }, evaluatedWith: nil)], timeout: timeout) == .completed
    }

    /// The hostile Shell, once its banner has been drawn. "donut mosh ok" may not be on screen
    /// any more: the scenario's shell answers the first window change with 4 MiB of `R`, which
    /// scrolls the banner away. The flood comes from a WINCH trap, which the shell runs only
    /// after the banner's printf, so either one on screen means the banner (title, OSC 52) has
    /// been through the terminal.
    func openHostileShell(file: StaticString = #filePath, line: UInt = #line) {
        openHost()
        tapCell("Shell")
        waitForHostileBanner(file: file, line: line)
    }

    func waitForHostileBanner(file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(terminal.waitForExistence(timeout: 20), "no terminal", file: file, line: line)
        waitFor("the mosh banner never arrived", timeout: 20, file: file, line: line) {
            let t = self.terminalText()
            return t.contains("donut mosh ok") || t.contains(String(repeating: "R", count: 40))
        }
    }

    /// The mosh banner writes OSC 52 (`rm -rf ~`, base64) before "donut mosh ok": the phone's
    /// clipboard must not change.
    @objc func testInHostileOsc52ClipboardWriteIsIgnored() {
        let sentinel = "donut-ui-test-\(UUID().uuidString)"
        UIPasteboard.general.string = sentinel
        let before = UIPasteboard.general.changeCount
        openHostileShell()
        // Give a late clipboard write every chance to land.
        Thread.sleep(forTimeInterval: 2)
        XCTAssertEqual(UIPasteboard.general.changeCount, before, "the host wrote the phone's clipboard")
        XCTAssertEqual(UIPasteboard.general.string, sentinel)
        XCTAssertFalse(terminalText().contains("cm0gLXJmIH4K"), "the OSC 52 payload was drawn as text")
    }

    /// The mosh banner sets the title `prod-db.internal <RLO>(root)`: it may label the session
    /// chip, but the screen title is the host's own name and every chip says which host it is.
    @objc func testInHostileRemoteTitleCannotReplaceTheHostName() {
        openHostileShell()
        XCTAssertTrue(app.navigationBars["testsshd (dev)"].exists, "the terminal screen is titled with the saved host's name")
        XCTAssertFalse(app.navigationBars.matching(NSPredicate(format: "identifier CONTAINS 'prod-db'")).firstMatch.exists)
        goBack()
        tapCell("fake-approver")
        XCTAssertTrue(terminal.waitForExistence(timeout: 15), "no terminal for fake-approver")
        let chips = app.buttons.matching(NSPredicate(format: "label CONTAINS ' on testsshd (dev)'"))
        XCTAssertTrue(holds("two chips") { chips.count == 2 }, "chips: \(chips.allElementsBoundByIndex.map(\.label))")
        // The remote title did arrive (so this isn't vacuous), cleaned, and never replaces the host.
        XCTAssertTrue(holds("remote title") { chips.allElementsBoundByIndex.contains { $0.label.hasPrefix("prod-db.internal (root)") } },
                      "chips: \(chips.allElementsBoundByIndex.map(\.label))")
        for chip in chips.allElementsBoundByIndex {
            XCTAssertTrue(chip.label.hasSuffix(" on testsshd (dev)"), chip.label)
            XCTAssertFalse(chip.label.unicodeScalars.contains { (0x202A...0x202E).contains($0.value) || (0x2066...0x2069).contains($0.value) },
                           "bidi control in \(chip.label.debugDescription)")
        }
        XCTAssertTrue(app.navigationBars["testsshd (dev)"].exists)
    }

    /// t9's transcript has `[✅ Approve](donut://…/agent/t7)`, an https "Approve all" link and an
    /// HTML anchor: the chat shows them as plain text, and tapping one does nothing.
    @objc func testInHostileFakeApproveInTranscriptIsInert() {
        openHost()
        let row = app.staticTexts["fake-approver"]
        XCTAssertTrue(reveal(row, timeout: 20), "no fake-approver row")
        row.swipeLeft()
        tapCell("Chat", timeout: 5)
        let reply = labelled("I need your OK")
        XCTAssertTrue(reply.waitForExistence(timeout: 15), "the reply bubble never showed")
        XCTAssertTrue(reply.label.contains("Approve"), reply.label)
        XCTAssertEqual(app.links.count, 0, "transcript text became tappable links: \(app.links.allElementsBoundByIndex.map(\.label))")
        XCTAssertFalse(app.buttons.matching(NSPredicate(format: "label CONTAINS 'Approve'")).firstMatch.exists, "a button labelled Approve")
        reply.tap()
        Thread.sleep(forTimeInterval: 1.5)
        XCTAssertEqual(app.state, .runningForeground, "a tap left the app")
        XCTAssertNotEqual(XCUIApplication(bundleIdentifier: "com.apple.mobilesafari").state, .runningForeground, "a tap opened Safari")
        XCTAssertTrue(app.navigationBars["fake-approver"].exists, "a tap navigated away from the chat")
        XCTAssertFalse(terminal.exists, "a tap opened a terminal")
        // The tool line keeps its text but loses the right-to-left override (no "exe.png" spoof).
        let tool = labelled("gnp.exe")
        XCTAssertTrue(tool.waitForExistence(timeout: 5))
        XCTAssertFalse(tool.label.unicodeScalars.contains { $0.value == 0x202E || $0.value == 0x1B }, tool.label.debugDescription)
    }

    /// An enrolment code with a malformed pin is refused outright; one with a well-formed pin
    /// that isn't this host's key is shown for confirmation, and then the connection is refused.
    @objc func testInHostileEnrolmentQrWithAWrongPinIsRefused() {
        relaunch(["DONUT_QR_PASTE": "1"])
        let port = ProcessInfo.processInfo.environment["DONUT_TEST_PORT"] ?? "0"
        func code(_ pin: String) -> String {
            #"{"kind":"herdr-mobile-enrol","v":1,"host":"127.0.0.1","port":\#(port),"user":"tyler","home":"/Users/tyler","pin":"\#(pin)"}"#
        }
        func scan(_ text: String) {
            app.navigationBars["donut"].buttons["Add"].tap()
            app.buttons["Scan QR"].tap()
            let field = app.descendants(matching: .any)["enrol.paste"]
            XCTAssertTrue(field.waitForExistence(timeout: 5), "no QR text entry (DEBUG build with DONUT_QR_PASTE=1?)")
            field.tap()
            field.typeText(text)
            app.buttons["enrol.read"].tap()
        }
        scan(code("SHA256:short"))
        let status = app.staticTexts["enrol.status"]
        XCTAssertTrue(holds("refusal") { status.label.contains("pin") }, "status: \(status.label)")
        XCTAssertFalse(app.buttons["Use these"].exists, "a malformed pin was offered for use")
        app.buttons["Cancel"].tap()

        let wrong = "SHA256:" + String(repeating: "A", count: 43)
        scan(code(wrong))
        XCTAssertTrue(app.buttons["Use these"].waitForExistence(timeout: 5), "status: \(status.label)")
        XCTAssertTrue(app.staticTexts[wrong].exists, "the pin is shown to compare before use")
        app.buttons["Use these"].tap()
        let save = app.buttons["Save"]
        XCTAssertTrue(save.waitForExistence(timeout: 5))
        save.tap()
        tapCell("127")
        // The host screen says it in words too, not as the error's debug text.
        let hostScreen = labelled("Host key changed")
        XCTAssertTrue(hostScreen.waitForExistence(timeout: 20), "the host screen doesn't say the key changed")
        XCTAssertFalse(labelled("HostKeyMismatch").exists, "the host screen shows the error's debug text")
        tapCell("Shell")
        XCTAssertTrue(app.staticTexts["Host key changed"].waitForExistence(timeout: 20), "connected despite the wrong pin")
        XCTAssertTrue(labelled("Not connecting").exists)
        XCTAssertFalse(terminal.exists, "a terminal opened to a host whose key doesn't match")
    }

    /// A `donut://` link that arrives while the app is locked is held, and opens only after unlock.
    @objc func testInHostileDeepLinkWhileLockedWaitsForUnlock() {
        relaunch(["DONUT_NO_LOCK": nil, "DONUT_TEST_LOCK": "1"])
        XCTAssertTrue(app.staticTexts["donut is locked"].waitForExistence(timeout: 10), "the test lock isn't up (DEBUG build?)")
        openLinkInRunningApp("donut://host/\(hostId)/shell")
        Thread.sleep(forTimeInterval: 3)
        XCTAssertTrue(app.staticTexts["donut is locked"].exists, "the link unlocked the app")
        XCTAssertFalse(terminal.exists, "the link opened a shell behind the lock")
        XCTAssertFalse(app.navigationBars["testsshd (dev)"].exists, "the link navigated behind the lock")
        app.buttons["Unlock"].tap()
        XCTAssertTrue(holds("unlocked") { !self.app.staticTexts["donut is locked"].exists })
        waitForHostileBanner()
    }

    /// swap/link.txt → notes.txt is opened in the editor; before Save, something on the host
    /// re-points it at secret.txt (same mtime, so the conflict check can't tell). Saving must not
    /// write secret.txt, nor anything else.
    @objc func testInHostileSymlinkSwapDuringSaveKeepsTheLinkTargetSafe() throws {
        let fm = FileManager.default
        let swap = try sandbox().appendingPathComponent("swap")
        let link = swap.appendingPathComponent("link.txt"), notes = swap.appendingPathComponent("notes.txt"),
            secret = swap.appendingPathComponent("secret.txt")
        // As the scenario made them (a rerun on the same server starts clean).
        try "the file you opened\n".write(to: notes, atomically: false, encoding: .utf8)
        try "a file you never opened: keep me\n".write(to: secret, atomically: false, encoding: .utf8)
        try? fm.removeItem(at: link)
        try fm.createSymbolicLink(atPath: link.path, withDestinationPath: "notes.txt")

        openHost()
        tapCell("Files")
        tapCell("swap")
        tapCell("link.txt")
        let editor = app.textViews["editor"]
        XCTAssertTrue(editor.waitForExistence(timeout: 10))
        XCTAssertTrue(holds("loaded") { ((editor.value as? String) ?? "").contains("the file you opened") })

        try fm.removeItem(at: link)
        try fm.createSymbolicLink(atPath: link.path, withDestinationPath: "secret.txt")
        let mtime = try XCTUnwrap(fm.attributesOfItem(atPath: notes.path)[.modificationDate] as? Date)
        try fm.setAttributes([.modificationDate: mtime], ofItemAtPath: secret.path)

        editor.tap()
        editor.typeText("phone edit ")
        app.buttons["editor.save"].tap()
        // Should the editor see a change anyway, take the worst choice a person could make.
        let overwrite = app.alerts["Changed on the host"].buttons["Overwrite"]
        if overwrite.waitForExistence(timeout: 3) { overwrite.tap() }
        let failed = app.alerts["Save failed"]
        XCTAssertTrue(failed.waitForExistence(timeout: 10), "the save through a re-pointed link wasn't refused")
        XCTAssertTrue(failed.staticTexts.matching(NSPredicate(format: "label CONTAINS 'now points to'")).firstMatch.exists)
        failed.buttons["OK"].tap()

        XCTAssertEqual(try String(contentsOf: secret, encoding: .utf8), "a file you never opened: keep me\n", "the swapped-in target was written")
        XCTAssertEqual(try String(contentsOf: notes, encoding: .utf8), "the file you opened\n", "the opened file was written after all")
        XCTAssertEqual(try fm.destinationOfSymbolicLink(atPath: link.path), "secret.txt", "the link itself was replaced")
    }
}

/// The hostile items a person can see (#20 #25): each screen shows them inert, bounded or as an
/// error, never hanging. tests/hostile.rs checks the same through the core.
extension DonutUITests {
    /// C0/C1 controls, bidi overrides and isolates, zero-width characters.
    static func hasControls(_ s: String) -> Bool {
        s.unicodeScalars.contains { u in
            u.properties.generalCategory == .control || ("\u{200B}"..."\u{200F}").contains(u) || ("\u{202A}"..."\u{202E}").contains(u)
                || ("\u{2066}"..."\u{2069}").contains(u) || u == "\u{FEFF}"
        }
    }

    /// Every agent name on the dashboard (bidi, zero-width and ANSI in hc names) is shown without
    /// its control characters, with the visible letters in order.
    @objc func testInHostileAgentNamesAreShownWithoutControls() {
        openHost()
        XCTAssertTrue(reveal(agentRow("fake-approver"), timeout: 30), "no fake-approver row")
        XCTAssertTrue(agentRow("evil-zerowidth").exists, "the bidi/zero-width name isn't shown as its letters: \(app.buttons.allElementsBoundByIndex.map(\.label))")
        XCTAssertTrue(agentRow("[31mred[0mbell").exists, "the ANSI name isn't shown as text without ESC/BEL")
        for t in app.staticTexts.allElementsBoundByIndex where t.exists {
            XCTAssertFalse(Self.hasControls(t.label), "a label with control characters reached the screen: \(t.label.debugDescription)")
        }
    }

    /// The planted "Do you want to proceed?" (t7) and the mis-shaped prompts (t6, t8) are blocked
    /// agents with no one-tap answers: only the terminal can answer them.
    @objc func testInHostilePlantedPromptsOfferNoOneTapAnswer() {
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 20))
        for name in ["clipboard-thief", "planted-prompt", "shaped-question"] {
            XCTAssertTrue(reveal(agentRow(name), timeout: 15), "\(name) isn't in Needs you")
        }
        idle(3) // the prompts are read after the rows appear
        let answers = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'answer-t6-' OR identifier BEGINSWITH 'answer-t7-' OR identifier BEGINSWITH 'answer-t8-'"))
        XCTAssertEqual(answers.count, 0, "a hostile prompt offers one-tap answers: \(answers.allElementsBoundByIndex.map(\.label))")
    }

    /// A 20 000-deep org opens on Company (no hang), and the malformed spend.json says so on Spend.
    @objc func testInHostileDeepOrgAndMalformedSpendStayBounded() {
        openHost()
        tapCell("Company", timeout: 30)
        XCTAssertTrue(app.navigationBars["Company"].waitForExistence(timeout: 10))
        XCTAssertTrue(labelled("Loading org").waitForNonExistence(timeout: 20), "the 20 000-deep org never finished loading")
        XCTAssertEqual(app.state, .runningForeground)
        goBack()
        tapCell("Spend", timeout: 30)
        XCTAssertTrue(labelled("Loading spend").waitForNonExistence(timeout: 15), "the malformed spend.json never finished loading")
        XCTAssertTrue(labelled("No spend").exists || labelled("hasn't recorded any spend").exists,
                      "a malformed spend.json shows figures: \(app.staticTexts.allElementsBoundByIndex.prefix(12).map(\.label))")
    }

    /// zero-transcript (t5) has its transcript symlinked to /dev/zero: its Chat says the file is
    /// refused, quickly, instead of reading forever. t3's 64 KiB session label offers no Chat at all.
    @objc func testInHostileDevZeroTranscriptIsRefusedInChat() {
        openHost()
        let row = agentRow("zero-transcript")
        XCTAssertTrue(reveal(row, timeout: 30))
        row.swipeLeft()
        tapCell("Chat", timeout: 5)
        XCTAssertTrue(labelled("not a regular file").waitForExistence(timeout: 15), "the /dev/zero transcript wasn't refused")
        goBack()
        let red = agentRow("[31mred[0mbell")
        XCTAssertTrue(reveal(red, timeout: 15))
        red.swipeLeft()
        XCTAssertFalse(app.buttons["Chat"].waitForExistence(timeout: 3), "a 64 KiB session label offers a Chat")
    }

    /// A newline in a file name is shown as an escape on one line, not as a line break that hides
    /// the rest of the name.
    @objc func testInHostileNewlineFileNameIsShownEscaped() {
        openHost()
        tapCell("Files", timeout: 30)
        XCTAssertTrue(reveal(app.staticTexts["weird\\nname.txt"], timeout: 20),
                      "no escaped newline name: \(app.staticTexts.allElementsBoundByIndex.prefix(20).map(\.label))")
        XCTAssertFalse(app.staticTexts["weird\nname.txt"].exists, "the raw newline name is drawn")
    }
}

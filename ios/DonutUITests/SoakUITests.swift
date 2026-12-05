import XCTest

/// The UI half of the overnight soak (#28). Runs only against the `soak` scenario, through
/// scripts/soak.sh (which also starts testsshd behind udp-chaos and samples the app's memory and
/// CPU): seven agents plus the Shell give eight mosh tabs, each streaming a numbered line every
/// 100 ms. For DONUT_SOAK_SECONDS it keeps switching tabs (seeded by DONUT_SOAK_SEED) and checks
/// that the app is still running, the visible tab's stream keeps rising and typing still echoes.
extension DonutUITests {
    /// The highest `soak NNNNNN` counter on the visible terminal.
    func soakCounter() -> Int? {
        terminalText().split(whereSeparator: \.isNewline).compactMap { line -> Int? in
            let t = line.trimmingCharacters(in: .whitespaces)
            guard t.hasPrefix("soak ") else { return nil }
            return Int(t.dropFirst(5).prefix { $0.isNumber })
        }.max()
    }

    /// Wait until the visible terminal shows a soak line.
    func waitSoak(file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(terminal.waitForExistence(timeout: 30), "no terminal", file: file, line: line)
        let p = NSPredicate { _, _ in self.soakCounter() != nil }
        XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: p, evaluatedWith: nil)], timeout: 30), .completed,
                       "no soak stream; had: \(terminalText())", file: file, line: line)
    }

    func assertAppAlive(_ at: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertEqual(app.state, .runningForeground, "the app is not running (crashed?) \(at)", file: file, line: line)
    }

    @objc func testInSoakEightStreamingTabs() throws {
        let env = ProcessInfo.processInfo.environment
        let seconds = TimeInterval(env["DONUT_SOAK_SECONDS"] ?? "") ?? 120
        var rng = SplitMix64(seed: UInt64(env["DONUT_SOAK_SEED"] ?? "") ?? 1)

        openHost()
        for n in 1...7 {
            tapCell("soak-\(n)")
            waitSoak()
            goBack()
        }
        tapCell("Shell")
        waitSoak()
        let chips = app.buttons.matching(NSPredicate(format: "label CONTAINS ' on testsshd (dev)'"))
        let eight = NSPredicate { _, _ in chips.count == 8 }
        XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: eight, evaluatedWith: nil)], timeout: 20), .completed,
                       "tabs: \(chips.allElementsBoundByIndex.map(\.label))")

        let end = Date().addingTimeInterval(seconds)
        var round = 0
        while Date() < end {
            round += 1
            let elapsed = Int(seconds - end.timeIntervalSinceNow)
            assertAppAlive("after \(elapsed)s")
            // Every tab stays open: one that closed mid-soak is a failure (as in donut-soak), not
            // a smaller pool to pick from.
            XCTAssertEqual(chips.count, 8, "a tab closed after \(elapsed)s: \(chips.allElementsBoundByIndex.map(\.label))")
            // Another tab, picked by the seed; its stream must still be moving.
            let i = Int(rng.next() % 8)
            let chip = chips.element(boundBy: i)
            guard chip.exists else {
                XCTFail("tab \(i) is gone after \(elapsed)s")
                break
            }
            tapChipInStrip(chip)
            waitSoak()
            let before = soakCounter() ?? -1
            let moved = NSPredicate { _, _ in (self.soakCounter() ?? -1) > before }
            XCTAssertEqual(XCTWaiter().wait(for: [expectation(for: moved, evaluatedWith: nil)], timeout: 60), .completed,
                           "tab \(i) (\(chip.label)) stopped streaming at soak \(before) after \(elapsed)s; contact: \(labelled("No contact").exists ? labelled("No contact").label : "ok"); screen ends: \(terminalText().suffix(300))")
            // Every fifth round, type into it: cat echoes the word among the stream.
            if round % 5 == 0 {
                let word = "soakping\(round)"
                app.typeText(word + "\n")
                waitTerminal(word, timeout: 30)
            }
            // Mostly idle between rounds, as a phone on a desk is.
            Thread.sleep(forTimeInterval: min(30, max(0, end.timeIntervalSinceNow)))
        }
        assertAppAlive("at the end")
        // scripts/soak-report.py: the app vanishing after this moment is the run ending.
        print("DONUT-SOAK alive_at_end \(Int(Date().timeIntervalSince1970))")
    }
}

extension DonutUITests {
    /// Eight chips are wider than the screen: scroll the strip until `chip` is on screen, then tap
    /// it. (Asking an off-screen chip `isHittable` fails the test: no activation point.)
    func tapChipInStrip(_ chip: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        let screen = app.windows.firstMatch.frame
        for _ in 0..<8 {
            let f = chip.frame
            let mid = CGPoint(x: f.midX, y: f.midY)
            if !f.isEmpty, screen.insetBy(dx: 8, dy: 0).contains(mid) {
                chip.tap()
                return
            }
            let y = mid.y / screen.height
            let from = app.coordinate(withNormalizedOffset: CGVector(dx: f.midX > screen.maxX ? 0.8 : 0.2, dy: y))
            let to = app.coordinate(withNormalizedOffset: CGVector(dx: f.midX > screen.maxX ? 0.2 : 0.8, dy: y))
            from.press(forDuration: 0.05, thenDragTo: to)
        }
        XCTFail("couldn't scroll \(chip.label) into view", file: file, line: line)
    }
}

/// A small seeded PRNG (SplitMix64): the same seed replays the same taps.
struct SplitMix64 {
    var state: UInt64
    init(seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
    mutating func unit() -> Double { Double(next() >> 11) / Double(1 << 53) }
}

import XCTest

/// UI monkey (#28): random taps, swipes, button presses, typing, back and rotation for
/// DONUT_MONKEY_SECONDS against the default scenario; any crash fails. Seeded by DONUT_MONKEY_SEED
/// (default: the clock, printed), so a failure replays with the same seed. Skipped unless
/// DONUT_MONKEY_SECONDS is set:
///   TEST_RUNNER_DONUT_MONKEY_SECONDS=600 scripts/ios-ui-tests.sh --only testMonkey
/// (scripts/ios-monkey.sh wraps that).
extension DonutUITests {
    @objc func testMonkey() throws {
        let env = ProcessInfo.processInfo.environment
        guard let seconds = TimeInterval(env["DONUT_MONKEY_SECONDS"] ?? "") else {
            throw XCTSkip("set DONUT_MONKEY_SECONDS (TEST_RUNNER_DONUT_MONKEY_SECONDS) to run the monkey")
        }
        let seed = UInt64(env["DONUT_MONKEY_SEED"] ?? "") ?? UInt64(Date().timeIntervalSince1970)
        print("monkey: seed \(seed) for \(Int(seconds))s")
        var rng = SplitMix64(seed: seed)
        var trace: [String] = []

        // System prompts (microphone, speech, notifications) would block every later tap.
        addUIInterruptionMonitor(withDescription: "system alert") { alert in
            for label in ["Don’t Allow", "Don't Allow", "Not Now", "Cancel", "OK"] where alert.buttons[label].exists {
                alert.buttons[label].tap()
                return true
            }
            return false
        }

        openHost() // start somewhere with content: the live dashboard of the default host
        let end = Date().addingTimeInterval(seconds)
        let words = ["ls\n", "hello", "é漢字🙂", " ", "\n", "exit\n", "q", "\u{1b}", "12345", "-- --help\n"]
        var step = 0
        while Date() < end {
            step += 1
            let frame = app.windows.firstMatch.frame
            guard frame.width > 0, frame.height > 0 else { break }
            let point = { (x: Double, y: Double) in
                self.app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: frame.width * x, dy: 50 + (frame.height - 80) * y))
            }
            let roll = rng.unit()
            var did = ""
            switch roll {
            case ..<0.40:
                let (x, y) = (rng.unit(), rng.unit())
                point(x, y).tap()
                did = String(format: "tap %.2f,%.2f", x, y)
            case ..<0.55:
                let (x, y, dx, dy) = (rng.unit(), rng.unit(), rng.unit(), rng.unit())
                point(x, y).press(forDuration: 0.05, thenDragTo: point(dx, dy))
                did = String(format: "swipe %.2f,%.2f→%.2f,%.2f", x, y, dx, dy)
            case ..<0.72:
                let buttons = app.buttons
                let n = buttons.count
                guard n > 0 else { continue }
                let b = buttons.element(boundBy: Int(rng.next() % UInt64(n)))
                did = "button \(b.exists ? b.label : "?")"
                if b.exists && b.isHittable { b.tap() }
            case ..<0.85:
                let w = words[Int(rng.next() % UInt64(words.count))]
                did = "type \(w.debugDescription)"
                if app.keyboards.count > 0 { app.typeText(w) } else { did += " (no keyboard)" }
            case ..<0.97:
                let back = app.navigationBars.buttons.element(boundBy: 0)
                did = "back"
                if back.exists && back.isHittable { back.tap() }
            default:
                let o: UIDeviceOrientation = rng.next() % 2 == 0 ? .landscapeLeft : .portrait
                XCUIDevice.shared.orientation = o
                did = "rotate \(o == .portrait ? "portrait" : "landscape")"
            }
            trace.append("\(step): \(did)")
            if trace.count > 40 { trace.removeFirst() }

            switch app.state {
            case .runningForeground:
                break
            case .runningBackground, .runningBackgroundSuspended:
                // A link or share sheet left the app: come back, that's not a crash.
                trace.append("\(step): left the app; activating")
                app.activate()
            default:
                let log = XCTAttachment(string: trace.joined(separator: "\n"))
                log.name = "monkey trace (seed \(seed))"
                log.lifetime = .keepAlways
                add(log)
                XCTFail("the app crashed (state \(app.state.rawValue)) at step \(step); replay with DONUT_MONKEY_SEED=\(seed). Last actions:\n\(trace.suffix(15).joined(separator: "\n"))")
                return
            }
            if step % 100 == 0 { print("monkey: step \(step), \(Int(end.timeIntervalSinceNow))s left") }
        }
        XCUIDevice.shared.orientation = .portrait
        XCTAssertEqual(app.state, .runningForeground, "seed \(seed)")
        print("monkey: \(step) actions, no crash (seed \(seed))")
    }
}

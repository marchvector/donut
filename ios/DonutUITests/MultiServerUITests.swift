import XCTest

/// Several hosts, each with one fault (#18): tools/testsshd/fleet.sh's standard set, started by
/// `scripts/ios-ui-tests.sh --fleet`. Without a fleet these skip (and the runner fails a --fleet
/// run that skips them). Every fleet server serves the default scenario (acme-eng-lead and rory
/// blocked). The iOS twin of android/…/MultiServerUITests.kt.
extension DonutUITests {
    /// Relaunch with exactly these saved hosts: (name, fleet server, pinned?).
    func relaunchWithHosts(_ hosts: [(String, (port: Int, pin: String?), Bool)]) {
        let rows = hosts.enumerated().map { i, h -> String in
            let pin = h.2 ? h.1.pin.map { #""\#($0)""# } ?? "null" : "null"
            return #"{"id":"00000000-0000-4000-8000-00000000000\#(i)","name":"\#(h.0)","host":"127.0.0.1","port":\#(h.1.port),"user":"tyler","pin":\#(pin),"useMosh":true}"#
        }
        relaunch(environment: ["DONUT_SEED_HOSTS": "[" + rows.joined(separator: ",") + "]"])
    }

    /// The fleet server's own key (`presented`), which differs from `pin` for keychanged.
    func fleetPresented(_ name: String) -> String? {
        manifest.first { $0["name"] as? String == name }?["presented"] as? String
    }

    func openHostNamed(_ name: String) {
        let row = app.staticTexts[name].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10), "no host row \(name)")
        row.tap()
    }

    func hostRowSwipe(_ name: String, _ action: String) {
        let row = app.staticTexts[name].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10), "no host row \(name)")
        row.swipeLeft()
        let b = app.buttons[action].firstMatch
        XCTAssertTrue(b.waitForExistence(timeout: 5), "no \(action) on \(name)")
        b.tap()
    }

    /// Relaunch from what the app saved (no seed): a write that never reached disk shows here.
    func relaunchFromSaved() {
        app.terminate()
        app.launchEnvironment["DONUT_SEED_HOSTS"] = nil
        app.launch()
    }

    func fill(_ field: String, _ text: String, replace: Bool = false) {
        let f = app.textFields[field].firstMatch
        XCTAssertTrue(f.waitForExistence(timeout: 5), "no \(field) field")
        f.tap()
        if replace, let old = f.value as? String, !old.isEmpty {
            f.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: old.count))
        }
        f.typeText(text)
    }

    /// Add a host by hand, trust its key on first connect, rename it, delete it: each saved across
    /// a relaunch from disk (no seed), and the rename keeps the trusted pin.
    @objc func testFleetAddTrustRenameDeleteHostIsSaved() throws {
        let second = try requireFleet("second")
        let presented = try XCTUnwrap(fleetPresented("second"))
        app.navigationBars.buttons.matching(NSPredicate(format: "label == 'Add' OR identifier == 'plus' OR label == 'plus'")).firstMatch.tap()
        let byHand = app.buttons["Add by hand"].firstMatch
        XCTAssertTrue(byHand.waitForExistence(timeout: 5), "no Add by hand")
        byHand.tap()
        fill("Name", "second box")
        fill("Host (MagicDNS or IP)", "127.0.0.1")
        fill("Port", "\(second.port)", replace: true)
        fill("User", "tyler")
        app.buttons["Save"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["tyler@127.0.0.1:\(second.port)"].waitForExistence(timeout: 5), "the new host isn't listed")

        // Added: saved to disk.
        relaunchFromSaved()
        XCTAssertTrue(app.staticTexts["second box"].waitForExistence(timeout: 10), "the added host wasn't saved")

        // First connection: the fingerprint to compare, then trust → live.
        openHostNamed("second box")
        XCTAssertTrue(labelled("First connection to 127.0.0.1").waitForExistence(timeout: 30), "no first-connection prompt")
        XCTAssertTrue(app.staticTexts[presented].exists, "the presented key isn't shown")
        app.buttons["Trust and connect"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 30))
        goBack()

        // Renamed; the trusted pin stays.
        hostRowSwipe("second box", "Edit")
        XCTAssertTrue(app.staticTexts[presented].waitForExistence(timeout: 5), "the editor doesn't show the pinned key")
        fill("Name", "renamed box", replace: true)
        app.buttons["Save"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["renamed box"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.staticTexts["second box"].exists)

        // The rename and the pin reached disk: after a relaunch it opens with no Trust prompt.
        relaunchFromSaved()
        openHostNamed("renamed box")
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 30), "the renamed host didn't connect")
        XCTAssertFalse(app.buttons["Trust and connect"].exists, "asked to trust a pinned host again")
        goBack()

        hostRowSwipe("renamed box", "Delete")
        XCTAssertTrue(waitGone(app.staticTexts["renamed box"], timeout: 5), "the host wasn't deleted")
        relaunchFromSaved()
        XCTAssertTrue(app.navigationBars["donut"].waitForExistence(timeout: 10))
        idle(1)
        XCTAssertFalse(app.staticTexts["renamed box"].exists, "the deleted host came back")
    }

    /// A pinned host presenting a different key: the host screen and the shell refuse, in words.
    @objc func testFleetWrongHostKeyIsBlocked() throws {
        let s = try requireFleet("keychanged")
        relaunchWithHosts([("moved box", s, true)])
        openHostNamed("moved box")
        XCTAssertTrue(labelled("Host key changed").waitForExistence(timeout: 30), "the key change isn't named")
        XCTAssertFalse(labelled("expected=").exists, "debug text on the host screen")
        XCTAssertFalse(app.buttons["Trust and connect"].exists, "offered to trust the new key")
        tapCell("Shell")
        XCTAssertTrue(labelled("Host key changed").waitForExistence(timeout: 30))
        XCTAssertTrue(labelled("Not connecting").exists)
        XCTAssertFalse(terminal.exists, "a terminal opened to a host whose key doesn't match")
    }

    /// The host refuses the phone's key: say so and what to do.
    @objc func testFleetRejectedKeySaysWhatToDo() throws {
        let s = try requireFleet("rejectkeys")
        relaunchWithHosts([("strict box", s, true)])
        openHostNamed("strict box")
        XCTAssertTrue(labelled("refused this phone's key").waitForExistence(timeout: 30))
        XCTAssertTrue(labelled("authorized_keys").exists)
        XCTAssertFalse(labelled("user=").exists, "debug text on the host screen")
        tapCell("Shell")
        XCTAssertTrue(labelled("refused this phone's key").waitForExistence(timeout: 30))
        XCTAssertTrue(app.buttons["Retry"].exists)
    }

    /// No hc: the host screen says so, and the shell still works.
    @objc func testFleetNoHcHostStillHasAShell() throws {
        let s = try requireFleet("nohc")
        relaunchWithHosts([("plain box", s, true)])
        openHostNamed("plain box")
        XCTAssertTrue(labelled("No herdr on this host").waitForExistence(timeout: 30))
        XCTAssertFalse(labelled("detail=").exists)
        tapCell("Shell")
        waitTerminal("donut mosh ok", timeout: 20)
    }

    /// No mosh-server: the shell falls back to SSH, says so, and typing works.
    @objc func testFleetNoMoshFallsBackToSsh() throws {
        let s = try requireFleet("nomosh")
        relaunchWithHosts([("ssh box", s, true)])
        openHostNamed("ssh box")
        tapCell("Shell")
        waitTerminal("donut testsshd", timeout: 20)
        XCTAssertTrue(labelled("mosh unavailable, using SSH").waitForExistence(timeout: 10))
        XCTAssertFalse(labelled("detail=").exists)
        typeInTerminal("over ssh\n")
        waitTerminal("over ssh")
    }

    /// Nothing listens: a clear message and Retry, not "Connecting…" forever.
    @objc func testFleetUnreachableHostSaysSo() throws {
        let s = try requireFleet("unreachable")
        relaunchWithHosts([("gone box", (s.port, "SHA256:" + String(repeating: "A", count: 43)), true)])
        openHostNamed("gone box")
        XCTAssertTrue(app.buttons["Retry"].waitForExistence(timeout: 30), "no Retry for an unreachable host")
        XCTAssertFalse(labelled("detail=").exists)
        XCTAssertFalse(app.staticTexts["Connecting…"].exists)
    }

    /// The fleet view over good + second + nohc + keychanged: what works fills in (4 need you: two
    /// agents on each working host), the rest say why.
    @objc func testFleetViewCombinesHostsAndNamesProblems() throws {
        let good = try requireFleet("good"), second = try requireFleet("second")
        let nohc = try requireFleet("nohc"), changed = try requireFleet("keychanged")
        relaunchWithHosts([("good box", good, true), ("second box", second, true), ("plain box", nohc, true), ("moved box", changed, true)])
        let fleet = app.descendants(matching: .any)["open-fleet"].firstMatch
        XCTAssertTrue(fleet.waitForExistence(timeout: 10))
        fleet.tap()
        let count = app.descendants(matching: .any)["fleet-needs-you-count"].firstMatch
        XCTAssertTrue(eventually(30) { count.exists && count.label.hasPrefix("4 need you") }, "not 4 need you: \(count.label)")
        XCTAssertTrue(reveal(labelled("No herdr"), timeout: 10), "no No herdr for the hc-less host")
        XCTAssertTrue(reveal(labelled("Host key changed"), timeout: 10), "the key change isn't named")
        XCTAssertFalse(labelled("expected=").exists || labelled("detail=").exists, "debug text in the fleet view")
    }
}

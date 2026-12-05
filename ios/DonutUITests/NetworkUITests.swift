import XCTest

/// Network conditions (#24): every case either connects or shows a clear message, within a bound
/// (the core's default timeouts: 10 s DNS, 10 s TCP connect, 20 s SSH handshake).
///
/// The DNS and Tailscale-down cases need no server. The others need the fleet's `ipv6`,
/// `captive` and `slowssh` servers (tools/testsshd/fleet.sh's standard set), so run with
/// `scripts/ios-ui-tests.sh --fleet`; without a fleet they skip.
extension DonutUITests {
    /// Relaunch with one saved host and open it.
    func openNetworkHost(_ name: String, host: String, port: Int, pin: String? = nil) {
        app.terminate()
        let pinJSON = pin.map { #""\#($0)""# } ?? "null"
        let seed = #"[{"id":"\#(hostId)","name":"\#(name)","host":"\#(host)","port":\#(port),"user":"tyler","pin":\#(pinJSON),"useMosh":true}]"#
        app = XCUIApplication()
        app.launchEnvironment = ["DONUT_SEED_HOSTS": seed, "DONUT_NO_LOCK": "1", "DONUT_NO_PUSH": "1"]
        app.launch()
        let row = app.staticTexts[name].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10), "no host row \(name)")
        row.tap()
    }

    func requireFleet(_ name: String) throws -> (port: Int, pin: String?) {
        guard let s = fleetServer(name) else { throw XCTSkip("needs the fleet's \(name) server (scripts/ios-ui-tests.sh --fleet)") }
        return s
    }

    /// A static text containing every one of `parts` (case-insensitive).
    func text(containing parts: String...) -> XCUIElement {
        let preds = parts.map { NSPredicate(format: "label CONTAINS[c] %@", $0) }
        return app.staticTexts.matching(NSCompoundPredicate(andPredicateWithSubpredicates: preds)).firstMatch
    }

    /// Wait for a message, asserting it came within `within` seconds of `start` (no hang).
    func expectMessage(_ el: XCUIElement, within: TimeInterval, since start: Date, _ what: String,
                       file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(el.waitForExistence(timeout: within), "no \(what) message within \(within)s", file: file, line: line)
        XCTAssertLessThan(Date().timeIntervalSince(start), within, "\(what) took too long", file: file, line: line)
    }

    @objc func testNetworkDnsFailureSaysTheNameDoesNotResolve() {
        let t0 = Date()
        openNetworkHost("dns-fail", host: "donut-test.invalid", port: 22)
        expectMessage(text(containing: "can't find donut-test.invalid", "doesn't resolve"), within: 15, since: t0, "DNS")
        XCTAssertTrue(app.buttons["Retry"].exists, "a failed host offers Retry")
        // The shell says the same, under "Couldn't connect".
        tapCell("Shell")
        XCTAssertTrue(app.staticTexts["Couldn't connect"].waitForExistence(timeout: 15))
        XCTAssertTrue(text(containing: "doesn't resolve").exists)
    }

    @objc func testNetworkTailscaleDownSaysNoAnswerAndNamesTheVpn() {
        // TEST-NET-1 is never routed: like a tailnet address with Tailscale off.
        let t0 = Date()
        openNetworkHost("tailnet-box", host: "192.0.2.1", port: 22)
        let timedOut = text(containing: "no answer from 192.0.2.1", "Tailscale")
        let noRoute = text(containing: "can't reach 192.0.2.1")
        let ok = XCTWaiter().wait(for: [expectation(for: NSPredicate { _, _ in timedOut.exists || noRoute.exists }, evaluatedWith: nil)],
                                  timeout: 20) == .completed
        XCTAssertTrue(ok, "no clear unreachable message within 20s")
        XCTAssertLessThan(Date().timeIntervalSince(t0), 20)
        XCTAssertFalse(app.staticTexts["Connecting…"].exists, "still connecting after the error")
    }

    @objc func testNetworkCaptivePortalSaysSignInFirst() throws {
        let s = try requireFleet("captive")
        let t0 = Date()
        openNetworkHost("cafe-wifi", host: "127.0.0.1", port: s.port, pin: s.pin)
        // The portal keeps the connection open, so this is bounded by the handshake timeout.
        expectMessage(text(containing: "answered, but not with SSH", "sign in"), within: 30, since: t0, "captive portal")
        // Nothing the portal sent is shown.
        XCTAssertFalse(text(containing: "Guest Wi-Fi").exists)
    }

    @objc func testNetworkThirtySecondHandshakeTimesOutClearly() throws {
        let s = try requireFleet("slowssh")
        let t0 = Date()
        openNetworkHost("slow-host", host: "127.0.0.1", port: s.port, pin: s.pin)
        XCTAssertTrue(app.staticTexts["Connecting…"].waitForExistence(timeout: 5), "shows that it is connecting")
        expectMessage(text(containing: "accepted the connection, but SSH didn't finish within 20 s"), within: 30, since: t0, "handshake timeout")
        XCTAssertTrue(app.buttons["Retry"].exists)
    }

    @objc func testNetworkIPv6OnlyHostConnectsAndMoshWorks() throws {
        let s = try requireFleet("ipv6")
        openNetworkHost("v6-only", host: "::1", port: s.port, pin: s.pin)
        // The dashboard comes up over IPv6 (the fleet serves the default scenario)...
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 20), "no dashboard from an IPv6-only host")
        // ...and mosh's UDP goes to the same IPv6 address.
        tapCell("Shell")
        waitTerminal("donut mosh ok", timeout: 20)
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "mosh unavailable")).firstMatch.exists,
                       "fell back to SSH instead of mosh")
        app.typeText("over v6\n")
        waitTerminal("over v6")
    }
}

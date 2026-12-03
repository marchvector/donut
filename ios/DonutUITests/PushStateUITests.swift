import XCTest

/// Push taps and stored state in the real app (#26), against the default scenario. A tap is
/// simulated with the DEBUG `--push-tap <userInfo JSON>` launch argument (HostsScreen), sent 300 ms
/// after launch; the device key is damaged before anything loads it with `DONUT_TEST_KEYCHAIN`
/// (`corrupt` or `missing`, see DeviceKey.applyTestHook). The macOS half of these checks is
/// scripts/swift-state-tests.sh.
extension DonutUITests {
    /// Launch again with these arguments and environment on top of setUp's.
    func relaunch(arguments: [String] = [], environment: [String: String] = [:]) {
        app.terminate()
        app.launchArguments += arguments
        for (k, v) in environment { app.launchEnvironment[k] = v }
        app.launch()
    }

    /// donut-notifier's payload for one agent: `{"aps": …, "donut": {"route", "address"}}`.
    func pushPayload(route: String, address: String) -> String {
        #"{"aps":{"alert":{"title":"acme-eng-lead","body":"acme-eng-lead has a question"},"badge":2},"donut":{"route":"\#(route)","address":"\#(address)"}}"#
    }

    var transcriptLine: XCUIElement { app.staticTexts["Can you make the login page load faster?"] }

    /// The control for the next test: a tap for a saved, pinned host opens that agent's chat.
    @objc func testPushTapOpensTheAgentsChat() {
        relaunch(arguments: ["--push-tap", pushPayload(route: hostId, address: "t1")])
        XCTAssertTrue(transcriptLine.waitForExistence(timeout: 20), "the tap didn't open acme-eng-lead's chat")
    }

    /// The phone deleted a host, but that host's notifier still has its token and pushes. The tap
    /// must open nothing (and not crash): the app stays on the host list.
    @objc func testPushTapForADeletedHostGoesNowhere() {
        let gone = "0D5E1A52-7C3B-4E8B-9A11-2B7F3C4D5E6F"
        let seed = app.launchEnvironment["DONUT_SEED_HOSTS"]!
        // First the host is saved, alongside the testsshd one...
        let withOld = seed.replacingOccurrences(of: "}]", with: #"},{"id":"\#(gone)","name":"old mac","host":"127.0.0.1","port":1,"user":"tyler","pin":"SHA256:gone"}]"#)
        relaunch(environment: ["DONUT_SEED_HOSTS": withOld])
        XCTAssertTrue(app.staticTexts["old mac"].waitForExistence(timeout: 10))
        // ...then it's deleted, and its notifier's push is tapped.
        relaunch(arguments: ["--push-tap", pushPayload(route: gone, address: "t1")], environment: ["DONUT_SEED_HOSTS": seed])
        let row = app.staticTexts["testsshd (dev)"]
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["old mac"].exists)
        XCTAssertFalse(transcriptLine.waitForExistence(timeout: 4), "a tap for a deleted host opened a chat")
        XCTAssertEqual(app.state, .runningForeground, "the tap crashed the app")
        XCTAssertTrue(row.isHittable, "the tap navigated away from the host list")
        // The app is still usable: the remaining host opens.
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15))
    }

    /// A tap naming an agent address the app refuses (an option-like string) opens nothing.
    @objc func testPushTapWithABadAddressGoesNowhere() {
        relaunch(arguments: ["--push-tap", pushPayload(route: hostId, address: "-rf")])
        let row = app.staticTexts["testsshd (dev)"]
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["Needs you"].waitForExistence(timeout: 4), "the tap opened the host")
        XCTAssertTrue(row.isHittable && app.buttons["device-key"].isHittable, "the tap navigated away from the host list")
    }

    func openDeviceKey() {
        let key = app.buttons["device-key"]
        XCTAssertTrue(key.waitForExistence(timeout: 10), "no key button on the host list")
        key.tap()
        XCTAssertTrue(any("key-line").waitForExistence(timeout: 10))
    }

    func assertKeyReplaced(saying words: String, file: StaticString = #filePath, line: UInt = #line) {
        openDeviceKey()
        let notice = any("key-recovered")
        XCTAssertTrue(notice.waitForExistence(timeout: 10), "no notice that the key was replaced", file: file, line: line)
        XCTAssertTrue(notice.label.contains(words) && notice.label.contains("authorized_keys"), notice.label, file: file, line: line)
        XCTAssertTrue(any("key-line").label.hasPrefix("ecdsa-sha2-nistp256 "), "no new key: \(any("key-line").label)", file: file, line: line)
        app.buttons["Done"].tap()
        // The new key works (testsshd takes any key): the hub goes live.
        openHost()
        XCTAssertTrue(app.staticTexts["Needs you"].waitForExistence(timeout: 15), "the new key didn't connect", file: file, line: line)
    }

    @objc func testCorruptedKeychainKeyIsReplacedWithANotice() {
        relaunch(environment: ["DONUT_TEST_KEYCHAIN": "corrupt"])
        assertKeyReplaced(saying: "couldn't be read")
    }

    @objc func testMissingKeychainKeyIsReplacedWithANotice() {
        relaunch(environment: ["DONUT_TEST_KEYCHAIN": "missing"])
        assertKeyReplaced(saying: "was missing")
    }

    /// The same key loads quietly on the next launch: no notice without a reason.
    @objc func testIntactKeyHasNoNotice() {
        relaunch(environment: ["DONUT_TEST_KEYCHAIN": "corrupt"])
        openDeviceKey()
        let replaced = any("key-line").label
        XCTAssertTrue(any("key-recovered").waitForExistence(timeout: 5))
        relaunch(environment: ["DONUT_TEST_KEYCHAIN": ""])
        openDeviceKey()
        XCTAssertEqual(any("key-line").label, replaced, "the replacement key wasn't kept")
        XCTAssertFalse(any("key-recovered").exists, "a notice for a key that loaded fine")
    }
}

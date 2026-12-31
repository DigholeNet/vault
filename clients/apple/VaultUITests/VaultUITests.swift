import XCTest

final class VaultUITests: XCTestCase {
    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    @MainActor
    private func configuredApplication() -> XCUIApplication {
        let app = XCUIApplication()
        #if os(iOS)
        // appLanguage is Vault's runtime override, separate from AppleLanguages.
        app.launchArguments += [
            "-AppleLanguages", "(en)", "-AppleLocale", "en_US",
            "-appLanguage", "en", "-AppleInterfaceStyle", "Light"
        ]
        #endif
        return app
    }

    @MainActor
    private func launchApplication() -> XCUIApplication {
        let app = configuredApplication()
        app.launch()
        addTeardownBlock { @MainActor in
            if (self.testRun?.failureCount ?? 0) > 0 {
                self.attachScreenshot("Failure", app: app)
                let tree = XCTAttachment(string: app.debugDescription)
                tree.name = "Failure accessibility tree"
                tree.lifetime = .keepAlways
                self.add(tree)
            }
            app.terminate()
        }
        return app
    }

    @MainActor
    private func attachScreenshot(_ name: String, app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    @MainActor
    func testAppLaunch() throws {
        _ = launchApplication()
    }

    #if os(iOS)
    @MainActor
    private func selectTab(_ label: String, in app: XCUIApplication, ready: XCUIElement) {
        let tab = app.tabBars.buttons[label]
        XCTAssertTrue(tab.waitForExistence(timeout: 10), app.debugDescription)
        tab.tap()
        XCTAssertTrue(ready.waitForExistence(timeout: 10), app.debugDescription)
        let selected = XCTNSPredicateExpectation(
            predicate: NSPredicate { _, _ in tab.exists && tab.isSelected }, object: nil
        )
        XCTAssertEqual(XCTWaiter.wait(for: [selected], timeout: 10), .completed)
    }

    @MainActor
    func testProfileMenu() throws {
        let app = configuredApplication()
        let profiles = ["Home", "Work"].map {
            ["name": $0, "host": "example.com", "port": 9527, "dnsIpv4": "", "dnsIpv6": "", "mtu": ""] as [String: Any]
        }
        let store = try JSONSerialization.data(withJSONObject: ["version": 1, "selectedProfileName": "Home", "profiles": profiles])
        let hex = store.map { String(format: "%02x", $0) }.joined()
        app.launchArguments += ["-connectionProfiles.v1", "<\(hex)>"]
        app.launch()
        defer { app.terminate() }
        let menu = app.buttons["Switch Profile"]
        XCTAssertTrue(menu.waitForExistence(timeout: 8), app.debugDescription)
        menu.tap()
        XCTAssertTrue(app.buttons["Work"].waitForExistence(timeout: 5), app.debugDescription)
        attachScreenshot("Profile menu", app: app)
        XCTAssertTrue(app.staticTexts["Home"].exists, app.debugDescription)
    }

    @MainActor
    func testSystemLanguageLabelRefreshes() {
        let app = launchApplication()
        let picker = app.buttons["configure.language"]
        selectTab("Configure", in: app, ready: picker)
        picker.tap()
        XCTAssertTrue(app.buttons["System Default"].waitForExistence(timeout: 5))
        app.buttons["Español"].tap()
        XCTAssertTrue(app.staticTexts["Idioma"].waitForExistence(timeout: 5))
        picker.tap()
        XCTAssertTrue(app.buttons["Predeterminado del sistema"].waitForExistence(timeout: 5))
        app.buttons["English"].tap()
    }

    @MainActor
    func testStatusPage() throws {
        let app = launchApplication()
        let tab = app.tabBars.buttons["Status"]
        XCTAssertTrue(tab.waitForExistence(timeout: 10), app.debugDescription)
        XCTAssertTrue(tab.isSelected)
        let connection = app.buttons["vpn.connection"]
        XCTAssertTrue(connection.waitForExistence(timeout: 10), app.debugDescription)
        XCTAssertTrue(connection.isEnabled)
        XCTAssertFalse(connection.frame.isEmpty)
        XCTAssertEqual(app.buttons.matching(identifier: "vpn.connection").count, 1)
        XCTAssertGreaterThanOrEqual(connection.frame.width.rounded(), 160)
        XCTAssertGreaterThanOrEqual(connection.frame.height.rounded(), 122)
        XCTAssertEqual(connection.label, app.staticTexts["No configuration"].exists ? "Add Profile" : "Connect")
        XCTAssertTrue(
            app.windows.firstMatch.frame.contains(connection.frame),
            "Connection control is outside the app window: \(connection.frame)"
        )
        XCTAssertTrue(app.staticTexts["No configuration"].exists || app.staticTexts["Disconnected"].exists)
        let badge = app.descendants(matching: .any)["vpn.statusBadge"]
        XCTAssertTrue(badge.exists)
        XCTAssertEqual(badge.label, connection.label == "Add Profile" ? "No configuration" : "Disconnected")
        attachScreenshot("iOS Status", app: app)
        if app.staticTexts["No configuration"].exists {
            connection.tap()
            XCTAssertTrue(app.textFields["Profile Name"].waitForExistence(timeout: 5))
        }
    }

    @MainActor
    func testDiagnosticsAndRuntimeLogs() throws {
        let app = launchApplication()
        let start = app.buttons["diagnostics.run"]
        selectTab("Diagnostics", in: app, ready: start)
        XCTAssertEqual(start.label, "Start Direct Checks")
        let probe = app.textFields["diagnostics.probeDomains"]
        let save = app.buttons["Save"]
        XCTAssertFalse(probe.exists)
        app.buttons["diagnostics.targets"].tap()
        XCTAssertTrue(probe.waitForExistence(timeout: 5))
        XCTAssertTrue(save.exists)
        XCTAssertGreaterThan(save.frame.minY, probe.frame.maxY)
        app.buttons["Cancel"].tap()
        XCTAssertTrue(probe.waitForNonExistence(timeout: 5))
        let logs = app.buttons["Runtime Logs"]
        XCTAssertTrue(logs.exists)
        XCTAssertGreaterThanOrEqual(logs.frame.height, 44)
        XCTAssertGreaterThan(logs.frame.width, 100)
        XCTAssertTrue(start.isEnabled)
        start.tap()
        let outcome = app.staticTexts.matching(NSPredicate(
            format: "label IN %@",
            ["Connectivity checks passed", "Connectivity issues found", "Diagnostics incomplete",
             "Application access · Failed", "Application access · Timed out", "Route mismatch", "Route data unavailable"]
        )).firstMatch
        XCTAssertTrue(outcome.waitForExistence(timeout: 45), app.debugDescription)
        attachScreenshot("iOS Connection Checks", app: app)
        XCTAssertFalse(app.staticTexts["Tunnel DNS · IPv4"].exists)
        XCTAssertFalse(app.navigationBars.buttons["diagnostics.run"].exists)
        XCTAssertFalse(app.buttons["Cancel"].exists)
        XCTAssertFalse(app.buttons["Copy"].exists)

        XCTAssertTrue(logs.wait(for: \.isHittable, toEqual: true, timeout: 10), app.debugDescription)
        logs.tap()
        if !logs.wait(for: \.isSelected, toEqual: true, timeout: 3) {
            // Retry only the tab tap so missing log controls still fail the test.
            logs.tap()
        }
        XCTAssertTrue(logs.wait(for: \.isSelected, toEqual: true, timeout: 10), app.debugDescription)
        let copy = app.buttons["Copy all"]
        XCTAssertTrue(copy.waitForExistence(timeout: 10), app.debugDescription)
        let clear = app.buttons["Clear all"]
        XCTAssertTrue(clear.exists)
        let tabBar = app.tabBars.firstMatch
        XCTAssertLessThanOrEqual(copy.frame.maxY, tabBar.frame.minY, app.debugDescription)
        XCTAssertLessThanOrEqual(clear.frame.maxY, tabBar.frame.minY, app.debugDescription)
        XCTAssertFalse(start.exists)
        XCTAssertFalse(app.switches["Auto-scroll"].exists)
        XCTAssertTrue(app.textFields["diagnostics.search"].exists)
        let emptyLogs = app.staticTexts["No log content found."]
        let logsLoaded = XCTNSPredicateExpectation(
            predicate: NSPredicate { _, _ in clear.isEnabled || emptyLogs.exists }, object: nil
        )
        XCTAssertEqual(XCTWaiter.wait(for: [logsLoaded], timeout: 10), .completed)
        if clear.isEnabled {
            clear.tap()
            let confirmation = app.alerts["Clear runtime logs?"]
            XCTAssertTrue(confirmation.waitForExistence(timeout: 10))
            XCTAssertTrue(confirmation.buttons["Clear all"].exists)
            confirmation.buttons["Cancel"].tap()
            XCTAssertFalse(confirmation.exists)
            XCTAssertTrue(clear.isEnabled)
        } else {
            XCTAssertFalse(copy.isEnabled)
        }
        attachScreenshot("iOS Diagnostics Logs", app: app)
        let search = app.textFields["diagnostics.search"]
        let reset = app.buttons["diagnostics.clearSearch"]
        XCTAssertFalse(reset.exists)
        search.tap()
        search.typeText("HTTPS")
        XCTAssertTrue(reset.waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Copy results"].exists)
        XCTAssertTrue(app.staticTexts["Only matching entries will be copied."].exists)
        attachScreenshot("iOS Filtered Logs", app: app)
        reset.tap()
        XCTAssertTrue(reset.waitForNonExistence(timeout: 5))
        XCTAssertTrue(copy.waitForExistence(timeout: 5))
        app.buttons["Connection Checks"].tap()
        XCTAssertTrue(start.waitForExistence(timeout: 5))
        XCTAssertFalse(app.textFields["diagnostics.search"].exists)
        logs.tap()
        XCTAssertTrue(copy.waitForExistence(timeout: 5))
        XCTAssertFalse(start.exists)
    }

    @MainActor
    func testDiagnosticsDismissesKeyboardOutsideInput() {
        let app = launchApplication()
        let probe = app.textFields["diagnostics.probeDomains"]
        let keyboard = app.keyboards.firstMatch
        let targets = app.buttons["diagnostics.targets"]
        selectTab("Diagnostics", in: app, ready: targets)
        targets.tap()
        XCTAssertTrue(probe.waitForExistence(timeout: 5))

        probe.tap()
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5), app.debugDescription)
        app.staticTexts["diagnostics.targets.title"].tap()
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5), app.debugDescription)

        probe.tap()
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5), app.debugDescription)
        app.buttons["Cancel"].tap()
        app.buttons["Runtime Logs"].tap()
        XCTAssertTrue(app.buttons["Clear all"].waitForExistence(timeout: 5), app.debugDescription)
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5), app.debugDescription)
    }

    @MainActor
    func testProfileEditorDismissesKeyboardOutsideInput() {
        let app = launchApplication()
        let addProfile = app.buttons["Add Profile"]
        let keyboard = app.keyboards.firstMatch
        selectTab("Configure", in: app, ready: addProfile)
        attachScreenshot("iOS Profiles", app: app)
        addProfile.tap()

        let name = app.textFields["Profile Name"]
        XCTAssertTrue(name.waitForExistence(timeout: 5), app.debugDescription)
        XCTAssertFalse(app.tabBars.buttons["Configure"].exists)
        attachScreenshot("iOS Profile Editor", app: app)
        name.tap()
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5), app.debugDescription)
        app.textFields["Host"].tap()
        XCTAssertTrue(keyboard.exists, app.debugDescription)
        app.staticTexts["Profile Details"].tap()
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5), app.debugDescription)

        app.textFields["Port"].tap()
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5), app.debugDescription)
        app.staticTexts["Profile Details"].tap()
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5), app.debugDescription)
    }

    @MainActor
    func testAboutPage() throws {
        let app = launchApplication()
        let description = app.staticTexts["An open-source, self-hosted VPN for all your devices"]
        selectTab("About", in: app, ready: description)
        XCTAssertEqual(description.label, "An open-source, self-hosted VPN for all your devices")
        for label in ["https://github.com/DigholeNet/vault", "License", "Privacy policy"] {
            // SwiftUI Link is exposed as a button on recent iOS versions.
            XCTAssertTrue(app.buttons[label].exists || app.links[label].exists, label)
        }
        XCTAssertFalse(app.buttons["View Logs"].exists)
        XCTAssertFalse(app.buttons["Copy"].exists)
        attachScreenshot("iOS About", app: app)
    }
    #endif

    @MainActor
    func testLaunchPerformance() throws {
        measure(metrics: [XCTApplicationLaunchMetric()]) {
            let app = configuredApplication()
            app.launch()
            app.terminate()
        }
    }
}

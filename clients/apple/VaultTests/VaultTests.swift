import Combine
import NetworkExtension
import VaultCore
import XCTest
#if os(macOS)
import SystemExtensions
import SwiftUI
#endif
@testable import Vault

final class LocalizationTests: XCTestCase {
    func testLanguageSelection() {
        XCTAssertEqual(AppLanguage.matching(["fr", "zh-HK"]), .zhHant)
        XCTAssertEqual(AppLanguage.matching(["zh-Hans-TW"]), .zhHans)
        XCTAssertEqual(AppLanguage.matching(["zh-Hant-CN"]), .zhHant)
        XCTAssertEqual(AppLanguage.matching(["fr"]), .en)
    }

    func testNativeResourcesAndFormats() throws {
        let suite = "LocalizationTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set("zh_TW", forKey: "appLanguage")
        let manager = LanguageManager(defaults: defaults)
        XCTAssertEqual(manager.language, .zhHant)
        func resource(_ key: String, _ tag: String) throws -> String {
            let path = try XCTUnwrap(Bundle.main.path(forResource: tag, ofType: "lproj"))
            let bundle = try XCTUnwrap(Bundle(path: path))
            let text = bundle.localizedString(forKey: key, value: nil, table: nil)
            XCTAssertNotEqual(text, key)
            return text
        }
        let traditional = try resource("status_connected", "zh-Hant")
        XCTAssertEqual(manager.tr("status_connected"), traditional)
        manager.language = .zhHans
        XCTAssertNotEqual(manager.tr("status_connected"), traditional)
        for key in ["status_connected", "switch_profile_title", "delete_profile_title"] {
            XCTAssertEqual(manager.tr(key), try resource(key, "zh-Hans"))
        }
        let confirmation = try resource("delete_profile_confirmation", "zh-Hans")
        XCTAssertEqual(manager.tr("delete_profile_confirmation", "50%"), confirmation.replacingOccurrences(of: "%1$@", with: "50%"))
        let summary = manager.tr("diagnostic_summary_success", Int64(1), 1.2)
        XCTAssertTrue(summary.contains("1.2"))
        XCTAssertFalse(summary.contains("%"))
        manager.language = .japanese
        XCTAssertEqual(manager.tr("status_connected"), try resource("status_connected", "ja"))
        for language in AppLanguage.allCases where language != .system {
            manager.language = language
            XCTAssertEqual(manager.tr("language_system"), try resource("language_system", language.rawValue))
            XCTAssertEqual(language.nativeName, try resource("language_native", language.rawValue))
        }
        manager.language = .en
        XCTAssertEqual(manager.tr("diagnostic_summary_success", Int64(1), 1.2), "1 check · 1.2 s")
        XCTAssertEqual(manager.tr("diagnostic_summary_success", Int64(0), 1.2), "0 checks · 1.2 s")
        XCTAssertEqual(manager.tr("diagnostic_summary_partial", Int64(1), Int64(2), Int64(1)), "Passed 1/2 · Failed 1")
        XCTAssertEqual(manager.tr("status_using_profile", "50%"), "Using profile: 50%")
        XCTAssertEqual(manager.tr("probe_detail", Int64(1), Int64(2), "34 ms"), "Passed 1/2 · 34 ms")
        manager.language = .spanish
        XCTAssertEqual(manager.tr("diagnostic_summary_success", Int64(1), 1.2), "1 comprobación · 1,2 s")
        XCTAssertEqual(manager.tr("diagnostic_summary_success", Int64(2), 1.2), "2 comprobaciones · 1,2 s")
    }
}

final class VaultTests: XCTestCase {
    func makeConfig() throws -> (config: VaultConfig, defaults: UserDefaults) {
        let suite = "VaultTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        addTeardownBlock { defaults.removePersistentDomain(forName: suite) }
        var passwords: [String: String] = [:]
        let config = VaultConfig(defaults: defaults, passwordStore: { name in
            PasswordPersistence(
                read: { passwords[name] ?? "" },
                write: { passwords[name] = $0 },
                readLegacy: { nil },
                clearLegacy: {}
            )
        })
        return (config, defaults)
    }

    @discardableResult
    func saveTestProfile(
        _ config: VaultConfig,
        name: String = "Test",
        host: String = "test.invalid",
        password: String = "test-password"
    ) -> Bool {
        var draft = ConnectionDraft()
        draft.name = name
        draft.host = host
        draft.password = password
        return config.saveProfile(draft) == nil
    }

    func testIsolatedStorage() throws {
        let (config, defaults) = try makeConfig()
        XCTAssertFalse(config.id.isEmpty)
        XCTAssertEqual(defaults.string(forKey: "id"), config.id)
        XCTAssertTrue(saveTestProfile(config))
        XCTAssertEqual(config.host, "test.invalid")
        XCTAssertEqual(config.password, "test-password")
        XCTAssertNil(defaults.object(forKey: "host"))
        XCTAssertNotNil(defaults.data(forKey: "connectionProfiles.v1"))
        config.retryPasswordStorage()
        XCTAssertNil(config.passwordStorageError)
    }

    func testStatusTitles() {
        XCTAssertEqual(VaultConnectionPhase.disconnected.statusTitle(hasProfiles: true), "status_disconnected")
        XCTAssertEqual(VaultConnectionPhase.disconnected.statusTitle(hasProfiles: false), "status_no_profile")
        XCTAssertEqual(VaultConnectionPhase.connecting.statusTitle(hasProfiles: true), "status_connecting")
        XCTAssertEqual(VaultConnectionPhase.connected.statusTitle(hasProfiles: true), "status_connected")
        XCTAssertEqual(VaultConnectionPhase.disconnecting.statusTitle(hasProfiles: true), "status_disconnecting")
    }

    func testQuickDisconnectFeedback() {
        XCTAssertEqual(VaultConnectionPhase.disconnected.displayedDuringDisconnect(feedbackActive: true), .disconnecting)
        XCTAssertEqual(VaultConnectionPhase.disconnected.displayedDuringDisconnect(feedbackActive: false), .disconnected)
        let states: [VaultConnectionPhase] = [
            .connecting, .connected, .reconnecting, .disconnecting, .failed, .disconnectFailed, .permissionRequired
        ]
        for state in states {
            XCTAssertEqual(state.displayedDuringDisconnect(feedbackActive: true), state)
        }
    }

    func testConnectionActionLabels() {
        XCTAssertEqual(VaultConnectionPhase.disconnected.actionTitle(noProfile: true), "add_profile")
        let actions: [(VaultConnectionPhase, String)] = [
            (.disconnected, "status_connect"), (.connecting, "status_cancel_connection"),
            (.connected, "status_disconnect"), (.reconnecting, "status_disconnect"),
            (.disconnecting, "status_wait"), (.failed, "retry"),
            (.disconnectFailed, "retry_disconnect"), (.permissionRequired, "status_authorize")
        ]
        for (phase, action) in actions {
            XCTAssertEqual(phase.actionTitle(noProfile: false), action)
        }
    }

    func testConnectionToggle() {
        let data = AppData()
        for (status, enabled) in [(VpnStatus.disconnected, true), (.connecting, true), (.connected, true), (.disconnecting, false)] {
            data.vpnStatus = status
            XCTAssertEqual(data.canToggleConnection, enabled)
        }
        data.reportDisconnectFailure()
        XCTAssertTrue(data.canToggleConnection)
    }

    #if os(macOS)
    @MainActor
    func testMenuPopoverFitsAcrossConnectionPhases() throws {
        let (config, _) = try makeConfig()
        XCTAssertTrue(saveTestProfile(config, name: "Work network"))
        let data = AppData()
        let manager = VpnManager(config: config, appData: data)
        for status in [VpnStatus.disconnected, .connecting, .connected, .disconnecting] {
            data.vpnStatus = status
            data.connectedSince = status == .connected ? Date() : nil
            let menu = MacosMenuView(vpnManager: manager)
                .environmentObject(config)
                .environmentObject(data)
                .environmentObject(LanguageManager.shared)
            let host = NSHostingView(rootView: menu)
            let size = host.fittingSize
            XCTAssertEqual(size.width, 340, accuracy: 1)
            XCTAssertGreaterThan(size.height, 250)
            if status == .connected {
                XCTAssertGreaterThan(size.height, 400)
            }
        }
    }

    func testConnectionAction() {
        XCTAssertEqual(ConnectionAction(status: .disconnected, configured: false), .configure)
        XCTAssertEqual(ConnectionAction(status: .disconnected, configured: true), .connect)
        for status in [VpnStatus.connecting, .connected, .disconnecting] {
            XCTAssertEqual(ConnectionAction(status: status, configured: false), .disconnect)
            XCTAssertEqual(ConnectionAction(status: status, configured: true), .disconnect)
        }
    }

    func testConnectionTitles() {
        let data = AppData()
        XCTAssertEqual(data.connectionActionTitle, "status_connect")
        data.connectionError = "failed"
        XCTAssertEqual(data.connectionActionTitle, "retry")
        data.vpnStatus = .connecting
        XCTAssertEqual(data.connectionActionTitle, "status_cancel_connection")
        data.isRecovering = true
        XCTAssertEqual(data.connectionActionTitle, "status_disconnect")
        data.vpnStatus = .connected
        XCTAssertEqual(data.connectionActionTitle, "status_disconnect")
        data.vpnStatus = .disconnecting
        XCTAssertFalse(data.canToggleConnection)
        data.reportDisconnectFailure()
        XCTAssertEqual(data.connectionActionTitle, "retry_disconnect")
        data.vpnStatus = .disconnected
        XCTAssertEqual(data.connectionActionTitle, "retry_disconnect")
        data.vpnStatus = .disconnecting
        data.connectionError = nil
        XCTAssertEqual(data.connectionActionTitle, "status_disconnecting")
    }
    #endif

    func testAssignedAddressParsing() {
        let addresses = "192.168.10.2/2607:8700:5500:d2b6:0:1:0:3".parsedIPv4AndIPv6()
        XCTAssertEqual(addresses.ipv4, "192.168.10.2")
        XCTAssertEqual(addresses.ipv6, "2607:8700:5500:d2b6:0:1:0:3")
        XCTAssertNil("".parsedIPv4AndIPv6().ipv4)
        XCTAssertNil("192.168.10.2/".parsedIPv4AndIPv6().ipv6)
    }

    func testLicenses() throws {
        for name in ["LICENSE", "NOTICE"] {
            let url = try XCTUnwrap(Bundle.main.url(forResource: name, withExtension: nil))
            XCTAssertFalse(try String(contentsOf: url, encoding: .utf8).isEmpty)
        }
    }
}

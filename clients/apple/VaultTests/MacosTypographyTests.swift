#if os(macOS)
import SwiftUI
import XCTest
import VaultCore
@testable import Vault

extension VaultTests {
    @MainActor
    func testMacosWindowLayouts() throws {
        let config = try makeConfig().config
        let data = AppData()
        let manager = VpnManager(config: config, appData: data)
        func check<V: View>(_ content: V, _ name: String, width: CGFloat, height: CGFloat) throws {
            let view = NSHostingView(rootView: content.environmentObject(data)
                .environmentObject(config).environmentObject(LanguageManager.shared))
            view.sizingOptions = []
            let size = NSSize(width: width, height: height)
            let window = NSWindow(contentRect: NSRect(origin: .zero, size: size),
                                  styleMask: .borderless, backing: .buffered, defer: false)
            window.contentView = view
            window.setContentSize(size)
            view.layoutSubtreeIfNeeded()
            XCTAssertLessThanOrEqual(view.fittingSize.width, width, name)
            let bitmap = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
            view.cacheDisplay(in: view.bounds, to: bitmap)
            let image = try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            let attachment = XCTAttachment(data: image, uniformTypeIdentifier: "public.png")
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
        }
        for (width, height) in [(800, 620), (680, 488)] {
            try check(MacosConfigureView(config: config), "Settings-\(width)", width: CGFloat(width), height: CGFloat(height))
        }
        for (width, height) in [(649, 620), (529, 488)] {
            let about = MacosAboutView().frame(minHeight: CGFloat(height)).vaultScreenBackground()
            try check(about, "About-\(width)", width: CGFloat(width), height: CGFloat(height))
        }
        try check(LogSearchField(text: .constant("")), "Log search", width: 440, height: 32)
        try check(LogSearchField(text: .constant("HTTPS")).colorScheme(.dark),
                  "Filtered log search", width: 440, height: 32)
        for height in [720, 688] {
            try check(MacosStatusView(vpnManager: manager), "Checks-\(height)", width: 960, height: CGFloat(height))
        }
        XCTAssertTrue(saveTestProfile(config, name: "Work"))
        try check(MacosConfigureView(config: config), "General", width: 680, height: 488)
        data.vpnStatus = .connected
        data.connectedSince = Date().addingTimeInterval(-240)
        data.applyStatus(ProviderStatus(ip: "10.8.0.4", stats: .zero, session: "preview", publicIp: "192.0.2.8"))
        try check(MacosStatusView(vpnManager: manager), "Tunnel", width: 960, height: 688)
        let menu = MacosMenuView(vpnManager: manager)
        let measured = NSHostingView(rootView: menu.environmentObject(data)
            .environmentObject(config).environmentObject(LanguageManager.shared)).fittingSize
        XCTAssertEqual(measured.width, 340, accuracy: 1)
        try check(menu, "Menu", width: 340, height: measured.height)
    }
}
#endif

// SPDX-License-Identifier: MIT
import SwiftUI
import XCTest
@testable import Vault

private struct LogTabFixture: View {
    let showingLogs: Bool
    let text: String

    var body: some View {
        DiagnosticsPanes(showingLogs: showingLogs) {
            Text("Checks")
        } logs: {
            LogTextView(text: text, search: "")
        }
    }
}

#if os(macOS)
private typealias NativeView = NSView
private typealias Console = NSTextView
#else
private typealias NativeView = UIView
private typealias Console = UITextView
#endif

extension VaultTests {
    @MainActor
    func testLogConsoleSurvivesTabSwitch() throws {
        let text = String(repeating: "[INFO] [app] Connection check completed\n", count: 2_000)
        func root(_ active: Bool) -> LogTabFixture { LogTabFixture(showingLogs: active, text: text) }
        func console(in view: NativeView) -> Console? {
            if let editor = view as? Console { return editor }
            for child in view.subviews {
                if let editor = console(in: child) { return editor }
            }
            return nil
        }
        #if os(macOS)
        let host = NSHostingView(rootView: root(false))
        host.sizingOptions = []
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 920, height: 540),
                              styleMask: .borderless, backing: .buffered, defer: false)
        window.contentView = host
        func show(_ active: Bool) -> Console? {
            host.rootView = root(active)
            host.layoutSubtreeIfNeeded()
            return console(in: host)
        }
        #else
        let host = UIHostingController(rootView: root(false))
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 720))
        window.rootViewController = host
        window.isHidden = false
        defer { window.isHidden = true }
        func show(_ active: Bool) -> Console? {
            host.rootView = root(active)
            host.view.setNeedsLayout()
            host.view.layoutIfNeeded()
            return console(in: host.view)
        }
        #endif

        XCTAssertNil(show(false))
        let editor = try XCTUnwrap(show(true))
        let selection = NSRange(location: 20, length: 5)
        #if os(macOS)
        XCTAssertEqual(editor.string, text)
        XCTAssertTrue(try XCTUnwrap(editor.layoutManager).allowsNonContiguousLayout)
        editor.setSelectedRange(selection)
        #else
        XCTAssertEqual(editor.text, text)
        editor.selectedRange = selection
        #endif
        _ = show(false)
        XCTAssertTrue(show(true) === editor)
        #if os(macOS)
        XCTAssertEqual(editor.selectedRange(), selection)
        #else
        XCTAssertEqual(editor.selectedRange, selection)
        #endif
    }
}

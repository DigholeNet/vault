#if os(macOS)
import AppKit
import SwiftUI

/// AppKit renders large logs lazily and keeps text selection responsive.
struct LogTextView: NSViewRepresentable {
    let text: String
    let search: String

    func makeCoordinator() -> LogAppearance { LogAppearance() }

    var followsTail = true
    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        if let view = scroll.documentView as? NSTextView {
            // Only lay out the visible range, even when jumping to the tail.
            view.layoutManager?.allowsNonContiguousLayout = true
            view.isEditable = false
            view.isSelectable = true
            view.font = .monospacedSystemFont(ofSize: 12, weight: .regular)
            view.textContainerInset = NSSize(width: 16, height: 16)
            view.backgroundColor = NSColor(Color(vaultHex: "101729"))
            view.textColor = NSColor(Color(vaultHex: "F1F5F9"))
            view.insertionPointColor = NSColor(Color(vaultHex: "F1F5F9"))
        }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let view = scroll.documentView as? NSTextView,
              view.string != text || context.coordinator.search != search else { return }
        let origin = scroll.contentView.bounds.origin
        let selection = view.selectedRange()
        let font = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)
        view.textStorage?.setAttributedString(context.coordinator.render(text, search: search, font: font))
        let location = min(selection.location, view.string.utf16.count)
        view.setSelectedRange(NSRange(location: location, length: min(selection.length, view.string.utf16.count - location)))
        if followsTail {
            // Wait for SwiftUI to size the scroll view before revealing the tail.
            DispatchQueue.main.async { [weak scroll, weak view] in
                guard let scroll, let view, view.string == text,
                      view.window?.occlusionState.contains(.visible) == true else { return }
                scroll.layoutSubtreeIfNeeded()
                view.scrollRangeToVisible(NSRange(location: text.utf16.count, length: 0))
            }
        } else { scroll.contentView.scroll(to: origin)
            scroll.reflectScrolledClipView(scroll.contentView)
        }
    }
}
#endif

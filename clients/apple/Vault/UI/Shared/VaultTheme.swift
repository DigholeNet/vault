import SwiftUI
import VaultCore

#if os(iOS)
import UIKit
#else
import AppKit
#endif

enum VaultTheme {
    #if os(macOS)
    static let cardRadius: CGFloat = 14
    static let controlHeight: CGFloat = 32
    static let linkFont = Font.body
    static let sectionFont = Font.headline
    static let actionFontSize: CGFloat = 13
    #else
    static let cardRadius: CGFloat = 20
    static let controlHeight: CGFloat = 48
    static let linkFont = Font.subheadline
    static let sectionFont = Font.subheadline.bold()
    static let actionFontSize: CGFloat = 15
    #endif

    static let primary = Color(vaultLight: "4842BF", dark: "BCBFFF")
    static let primaryDark = Color(vaultLight: "3730A3", dark: "C7D2FE")
    static let action = Color(vaultHex: "514BC8")
    static let onPrimary = Color.white
    static let background = Color(vaultLight: "F4F6FA", dark: "101625")
    static let surface = Color(vaultLight: "FFFFFF", dark: "1D263A")
    static let surfaceMuted = Color(vaultLight: "E8EDF5", dark: "28334A")
    static let surfaceSubtle = surfaceMuted
    static let indigoSoft = Color(vaultLight: "EEEFFB", dark: "313657")
    static let textPrimary = Color(vaultLight: "151F37", dark: "F3F5FF")
    static let textSecondary = Color(vaultLight: "53627A", dark: "BBC6DD")
    static let textDisabled = Color(vaultLight: "8A96A8", dark: "8A96A8")
    static let outline = Color(vaultLight: "DFE5EF", dark: "35425A")
    static let connectionPermission = Color(vaultLight: "89591F", dark: "EAC087")
    static let diagnosticWarning = connectionPermission
    static let warningSurface = Color(vaultLight: "FAF3E8", dark: "3B3531")
    static let danger = Color(vaultLight: "A73551", dark: "F3A7B7")
    static let failureSurface = Color(vaultLight: "FCF2F5", dark: "392B3C")
    static let heroText = Color(vaultHex: "F1F5F9")
    static let heroSecondary = Color(vaultHex: "D7DFEF")
    static let powerFill = Color(vaultLight: "FFFFFF", dark: "DEE4FF")
    static let heroPower = Color(vaultLight: "4842BF", dark: "403DA8")
    static let heroSurface = Color(vaultLight: "182654", dark: "222F56")
    static let fieldSurface = Color(vaultLight: "F8FAFD", dark: "151E30")
    static let fieldOutline = Color(vaultLight: "748199", dark: "838FA9")
}

extension Color {
    init(vaultHex hex: String) {
        let value = UInt64(hex, radix: 16) ?? 0
        self.init(
            .sRGB,
            red: Double((value >> 16) & 0xFF) / 255,
            green: Double((value >> 8) & 0xFF) / 255,
            blue: Double(value & 0xFF) / 255,
            opacity: 1
        )
    }

    init(vaultLight light: String, dark: String) {
        #if os(iOS)
        self.init(uiColor: UIColor { traits in
            UIColor(Color(vaultHex: traits.userInterfaceStyle == .dark ? dark : light))
        })
        #else
        self.init(nsColor: NSColor(name: nil) { appearance in
            let darkAppearance = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            return NSColor(Color(vaultHex: darkAppearance ? dark : light))
        })
        #endif
    }
}

struct VaultCardModifier: ViewModifier {
    let padding: CGFloat
    let cornerRadius: CGFloat
    let fill: Color

    func body(content: Content) -> some View {
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(fill, in: RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .strokeBorder(VaultTheme.outline, lineWidth: 1)
            }
    }
}

extension View {
    func vaultCard(padding: CGFloat = 16, cornerRadius: CGFloat = VaultTheme.cardRadius, fill: Color = VaultTheme.surface) -> some View {
        modifier(VaultCardModifier(padding: padding, cornerRadius: cornerRadius, fill: fill))
    }

    func vaultScreenBackground() -> some View {
        background(VaultTheme.background.ignoresSafeArea())
    }

    func vaultLogClearConfirmation(isPresented: Binding<Bool>, onClear: @escaping () -> Void) -> some View {
        modifier(VaultLogClearConfirmation(isPresented: isPresented, onClear: onClear))
    }
}

private struct VaultLogClearConfirmation: ViewModifier {
    @EnvironmentObject private var languageManager: LanguageManager
    @Binding var isPresented: Bool
    let onClear: () -> Void

    func body(content: Content) -> some View {
        content.alert(languageManager.tr("clear_runtime_logs_title"), isPresented: $isPresented) {
            Button(languageManager.tr("clear_all_logs"), role: .destructive, action: onClear)
            Button(languageManager.tr("cancel_description"), role: .cancel) {}
        } message: {
            Text(languageManager.tr("clear_runtime_logs_message"))
        }
    }
}

struct VaultPageHeader: View {
    let title: String
    let subtitle: String
    @ScaledMetric(relativeTo: .title) private var titleSize = 28.0

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.system(size: titleSize, weight: .bold))
                .foregroundStyle(VaultTheme.textPrimary)
            if !subtitle.isEmpty {
                Text(subtitle)
                    .font(.footnote)
                    .foregroundStyle(VaultTheme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct VaultStatusBadge: View {
    let title: String
    var active = false
    @ScaledMetric(relativeTo: .caption) private var titleSize = 12.0

    var body: some View {
        HStack(spacing: 7) {
            Circle()
                .fill(active ? VaultTheme.primary : VaultTheme.textDisabled)
                .frame(width: 6, height: 6)
            Text(title)
                .font(.system(size: titleSize, weight: .semibold))
                .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(active ? VaultTheme.primaryDark : VaultTheme.textSecondary)
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .background(
            active ? VaultTheme.indigoSoft : VaultTheme.surfaceSubtle,
            in: Capsule()
        )
        .accessibilityElement(children: .combine)
    }
}

struct VaultIconTile: View {
    let systemName: String
    var size: CGFloat = 44
    var emphasized = true

    var body: some View {
        Image(systemName: systemName)
            .font(.system(size: size * 0.45, weight: .medium))
            .foregroundStyle(emphasized ? VaultTheme.primary : VaultTheme.textSecondary)
            .frame(width: size, height: size)
            .background(emphasized ? VaultTheme.indigoSoft : VaultTheme.surfaceMuted, in: RoundedRectangle(cornerRadius: size * 0.32, style: .continuous))
            .accessibilityHidden(true)
    }
}

struct VaultStatusIcon: View {
    enum Kind: String {
        case passed = "VaultStatusPassed"
        case failed = "VaultStatusFailed"
        case skipped = "VaultStatusSkipped"
    }

    let kind: Kind
    let size: CGFloat

    var body: some View {
        Image(kind.rawValue)
            .renderingMode(.template)
            .resizable()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

struct VaultSection<Content: View>: View {
    let title: String
    let padding: CGFloat
    let spacing: CGFloat
    @ViewBuilder let content: Content

    init(_ title: String, padding: CGFloat = 16, spacing: CGFloat = 12, @ViewBuilder content: () -> Content) {
        self.title = title
        self.padding = padding
        self.spacing = spacing
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: spacing) {
            Text(title)
                .font(VaultTheme.sectionFont)
                .foregroundStyle(VaultTheme.textPrimary)
            content
        }
        .vaultCard(padding: padding)
    }
}

struct VaultInfoCallout: View {
    let title: String
    let detail: String
    @ScaledMetric(relativeTo: .footnote) private var titleSize = 13.0
    @ScaledMetric(relativeTo: .caption) private var detailSize = 12.0

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: "info.circle")
                .font(.system(size: 18))
                .foregroundStyle(VaultTheme.textSecondary)
                .frame(width: 30, height: 30)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 6) {
                Text(title).font(.system(size: titleSize, weight: .bold))
                Text(detail).font(.system(size: detailSize)).foregroundStyle(VaultTheme.textSecondary)
            }
            .foregroundStyle(VaultTheme.textPrimary)
        }
        .vaultCard(padding: 18)
    }
}

struct VaultPrimaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @ScaledMetric(relativeTo: .body) private var labelSize = VaultTheme.actionFontSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: labelSize, weight: .semibold))
            .foregroundStyle(VaultTheme.onPrimary)
            .frame(maxWidth: .infinity, minHeight: VaultTheme.controlHeight)
            .background(VaultTheme.action, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .opacity(isEnabled ? (configuration.isPressed ? 0.78 : 1) : 0.45)
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.985 : 1)
    }
}

struct VaultSecondaryButtonStyle: ButtonStyle {
    var isDestructive = false
    var isPending = false
    @Environment(\.isEnabled) private var isEnabled
    @ScaledMetric(relativeTo: .body) private var labelSize = VaultTheme.actionFontSize

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: labelSize, weight: .semibold))
            .foregroundStyle(isPending ? VaultTheme.textSecondary : (isDestructive ? VaultTheme.danger : VaultTheme.primaryDark))
            .frame(maxWidth: .infinity, minHeight: VaultTheme.controlHeight)
            .background(isPending ? VaultTheme.surfaceMuted : (isDestructive ? VaultTheme.surfaceMuted : VaultTheme.indigoSoft), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .opacity(isEnabled || isPending ? (configuration.isPressed ? 0.7 : 1) : 0.45)
    }
}

struct VaultAddressRow: View {
    let title: String
    let address: String
    let symbol: String
    var color: Color = VaultTheme.textSecondary
    var stacked = false
    var truncatesMiddle = false
    @EnvironmentObject private var languageManager: LanguageManager
    @ScaledMetric(relativeTo: .caption) private var textSize = 12.0
    @State private var showsFullAddress = false

    var body: some View {
        if truncatesMiddle {
            ViewThatFits(in: .horizontal) {
                inlineRow
                HStack(spacing: 10) {
                    label.fixedSize()
                    Button { showsFullAddress = true } label: {
                        addressText
                            .foregroundStyle(VaultTheme.primary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .frame(maxWidth: .infinity, alignment: .trailing)
                    }
                    .buttonStyle(.plain)
                }
            }
            .alert(Text(verbatim: title), isPresented: $showsFullAddress) {
                Button(languageManager.tr("copy"), action: copyAddress)
                Button(languageManager.tr("cancel_description"), role: .cancel) {}
            } message: {
                Text(verbatim: address)
            }
        } else if stacked {
            stackedRow
        } else {
            ViewThatFits(in: .horizontal) {
                inlineRow
                stackedRow
            }
        }
    }

    private var inlineRow: some View {
        HStack(spacing: 10) {
            label
            Spacer(minLength: 0)
            addressText
                .foregroundStyle(VaultTheme.textPrimary)
                .textSelection(.enabled)
                .fixedSize(horizontal: true, vertical: false)
        }
    }

    private var stackedRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            label
            addressText
                .foregroundStyle(VaultTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var label: some View {
        Label {
            Text(verbatim: title).font(.system(size: textSize)).foregroundStyle(VaultTheme.textSecondary)
        } icon: {
            Image(systemName: symbol).font(.system(size: 14)).foregroundStyle(color)
                .frame(width: 18).accessibilityHidden(true)
        }
    }

    private var addressText: Text {
        Text(verbatim: address)
            .font(.system(size: textSize, design: .monospaced))
    }

    private func copyAddress() {
        #if os(iOS)
        UIPasteboard.general.string = address
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(address, forType: .string)
        #endif
    }
}

struct VaultTrafficColumn: View {
    let title: String
    let symbol: String
    let packets: UInt64
    let bytes: UInt64
    let rate: UInt64
    var spacing: CGFloat = 7
    @EnvironmentObject var languageManager: LanguageManager
    @ScaledMetric(relativeTo: .body) private var rateSize = 17.0
    @ScaledMetric(relativeTo: .caption) private var detailSize = 12.0

    var body: some View {
        VStack(spacing: spacing) {
            HStack(spacing: 6) {
                Image(systemName: symbol).foregroundStyle(VaultTheme.textSecondary)
                Text(languageManager.tr(title))
                    .font(.system(size: detailSize))
                    .foregroundStyle(VaultTheme.textSecondary)
            }
            Text(PacketStats.formatBytes(rate) + "/s")
                .font(.system(size: rateSize, weight: .bold, design: .monospaced))
                .foregroundStyle(VaultTheme.textPrimary)
            Text(PacketStats.formatBytes(bytes))
                .font(.system(size: detailSize))
                .monospacedDigit()
                .foregroundStyle(VaultTheme.textSecondary)
            Text(languageManager.tr("packets", Int64(clamping: packets)))
                .font(.system(size: detailSize))
                .monospacedDigit()
                .foregroundStyle(VaultTheme.textSecondary)
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
    }
}

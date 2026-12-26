// SPDX-License-Identifier: MIT
import Foundation
import SwiftUI
import VaultCore

/// Keeps the Rust snapshot as the only result model. A local failure can
/// invalidate its verdict without losing observations collected before cancellation.
struct DiagnosticsResult: Sendable {
    let snapshot: DiagnosticSnapshot?
    var message: String?

    init(snapshot: DiagnosticSnapshot? = nil, message: String? = nil) {
        self.snapshot = snapshot
        self.message = message
    }

    var engineState: DiagnosticState { message == nil ? snapshot?.state ?? .incomplete : .incomplete }
    var domains: [String]? { snapshot?.domains }
    var checks: [DiagnosticCheck]? { snapshot?.checks }
    var probes: [DiagnosticProbe]? { snapshot?.probes }
    var durationMs: UInt64? { snapshot?.durationMs }
    var activeCheck: String? { snapshot?.activeStage.map { String(describing: $0) } }

    var summary: String {
        if let message { return message }
        guard let snapshot else { return "INCOMPLETE" }
        if snapshot.cancelled { return "INCOMPLETE - diagnostics cancelled or tunnel session changed" }
        let prefix = snapshot.running ? "RUNNING"
            : snapshot.state == .passed ? "OK" : snapshot.state == .failed ? "PROBLEMS FOUND" : "INCOMPLETE"
        let details = snapshot.routeIssues + snapshot.routeUnavailable
        return prefix + (details.isEmpty ? "" : " - " + details.joined(separator: "; "))
    }

    var lines: [String] {
        guard let snapshot else { return [] }
        return snapshot.probes.map {
            "[probe] \($0.stage) \($0.domain): \($0.displayDetail) duration=\($0.durationMs)ms"
        } + (snapshot.routeIssues + snapshot.routeUnavailable).map { "[probe] route: \($0)" }
    }
}

extension DiagnosticCheck {
    var id: String { String(describing: stage) }
}

extension DiagnosticProbe {
    var id: UInt64 { request.id }
    var stage: String { String(describing: request.stage) }
    var domain: String { request.domain }
    var displayDetail: String {
        let target: String
        switch request.operation {
        case .dns(let server, _): target = "\(server): "
        case .tcp(let address, let port): target = "\(address):\(port) · "
        case .https(let address, let port): target = address.map { "\($0):\(port) · " } ?? ""
        case .ping(let address, let sequence, let size): target = "\(address) seq=\(sequence) size=\(size) · "
        case .route: target = ""
        }
        return target + detail
    }
}

/// App-only formatting shared by the iOS and macOS layouts.
enum DiagnosticsPresentation {
    struct CheckRow {
        let state: DiagnosticState?
        let active: Bool
        let hasMeasurements: Bool
        /// Localization key or a numeric passed/attempted count.
        let resultText: String
        let durationMs: UInt64?
    }

    static func checkRow(_ id: String, result: DiagnosticsResult?, running: Bool) -> CheckRow {
        let check = result?.checks?.first { $0.id == id }
        let active = running && (result?.activeCheck ?? "dns") == id && check == nil
        let text = check.map { $0.attempted == 0 ? "Not measured" : "\($0.passed)/\($0.attempted)" }
            ?? (active ? "Checking" : (running ? "Waiting" : "Not measured"))
        let duration = check.flatMap { $0.attempted > 0 && $0.sampleCount != 0 ? $0.durationMs : nil }
        return CheckRow(state: check?.state, active: active, hasMeasurements: (check?.attempted ?? 0) > 0,
            resultText: text, durationMs: duration)
    }

    static func resultTitle(_ result: DiagnosticsResult?, running: Bool) -> String {
        if running { return "Checking connection…" }
        if passed(result) { return "Connectivity checks passed" }
        return incomplete(result) ? "Diagnostics incomplete" : "Connectivity issues found"
    }

    static let checkIDs = [
        "dns", "tcp", "https", "dns6", "tcp6", "https6", "application", "ping", "ping6"
    ]
    static func requiredChecks(_ result: DiagnosticsResult?) -> [String] {
        visibleChecks(result).filter { !pingCheckIDs.contains($0) }
    }

    static func firstFailure(_ result: DiagnosticsResult?) -> String? {
        requiredChecks(result).first { id in
            result?.checks?.contains { $0.id == id && $0.state == .failed } == true
        }
    }

    static func failedDomain(_ result: DiagnosticsResult?, stage: String) -> String? {
        let domains = Set(result?.probes?.filter { $0.stage == stage && !$0.succeeded }.map(\.domain) ?? [])
        guard domains.count == 1, let domain = domains.first, !domain.isEmpty else { return nil }
        return domain
    }

    enum RouteProblem {
        case mismatch, unavailable
    }

    static func routeProblem(_ result: DiagnosticsResult?) -> RouteProblem? {
        guard let snapshot = result?.snapshot, !snapshot.running, !snapshot.cancelled else { return nil }
        if !snapshot.routeIssues.isEmpty { return .mismatch }
        return snapshot.routeUnavailable.isEmpty ? nil : .unavailable
    }

    static func failureReason(_ result: DiagnosticsResult?, stage: String) -> String {
        let probes = result?.probes?.filter { $0.stage == stage && !$0.succeeded } ?? []
        guard !probes.isEmpty, probes.allSatisfy({ $0.errorKind == .timeout }) else { return "Failed" }
        return "Timed out"
    }

    static func visibleChecks(_ result: DiagnosticsResult?) -> [String] {
        result?.snapshot?.plannedChecks.map { String(describing: $0) } ?? checkIDs
    }

    static let pingCheckIDs = ["ping", "ping6"]
    static let pingNote =
        "Ping is informational. ICMP may be filtered; no reply alone does not mean the VPN is broken. RTT averages replies only."

    static func label(for id: String) -> String {
        [
            "dns": "Tunnel DNS · IPv4", "tcp": "Tunnel TCP · IPv4",
            "https": "Tunnel HTTPS · IPv4", "dns6": "Tunnel DNS · AAAA", "tcp6": "Tunnel TCP · IPv6",
            "https6": "Tunnel HTTPS · IPv6", "application": "Application access",
            "ping": "Ping · IPv4", "ping6": "Ping · IPv6"
        ][id] ?? id
    }

    static func passed(_ result: DiagnosticsResult?) -> Bool {
        result?.engineState == .passed
    }

    static func incomplete(_ result: DiagnosticsResult?) -> Bool {
        result?.engineState == .incomplete
    }

    static func domainState(_ result: DiagnosticsResult, domain: String) -> DiagnosticState {
        result.snapshot?.domainStates.first { $0.domain == domain }?.state ?? .incomplete
    }

    static func filteredLogs(_ text: String, source: String, search: String) -> String {
        guard source != "all" || !search.isEmpty else { return text }
        return text.components(separatedBy: "\n").filter {
            // Include Rust records in the tunnel filter; the shared source tag does
            // not distinguish app-process diagnostics from provider-process records.
            (source == "all" || $0.contains("[\(source)]") || (source == "ne" && $0.contains("[rust]")))
                && (search.isEmpty || $0.localizedCaseInsensitiveContains(search))
        }.joined(separator: "\n")
    }

    static func connectionDuration(_ elapsed: TimeInterval) -> String {
        let seconds = max(0, Int(elapsed))
        return String(format: "%02d:%02d:%02d", seconds / 3600, (seconds / 60) % 60, seconds % 60)
    }
}

struct DiagnosticRouteRow: View {
    let problem: DiagnosticsPresentation.RouteProblem
    @EnvironmentObject private var language: LanguageManager

    var body: some View {
        let failed = problem == .mismatch
        HStack(spacing: 8) {
            Image(systemName: failed ? "xmark.circle" : "info.circle")
                .foregroundStyle(failed ? VaultTheme.danger : VaultTheme.diagnosticWarning)
                .accessibilityHidden(true)
            Text(language.tr("Tunnel route")).fontWeight(.semibold)
            Spacer()
            Text(language.tr(failed ? "Mismatch" : "Not verified"))
                .foregroundStyle(failed ? VaultTheme.danger : VaultTheme.textSecondary)
                .multilineTextAlignment(.trailing)
                #if os(macOS)
                .frame(width: 80)
                #endif
            #if os(macOS)
            Text("—").frame(width: 126, alignment: .trailing)
            Color.clear.frame(width: 16, height: 1)
            #endif
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .frame(minHeight: VaultTheme.controlHeight)
        .background(failed ? VaultTheme.failureSurface : Color.clear)
        .accessibilityElement(children: .combine)
    }
}

struct DiagnosticTargets: View {
    @ObservedObject var model: DiagnosticsViewModel
    @EnvironmentObject private var config: VaultConfig
    @EnvironmentObject private var language: LanguageManager
    @State private var presented = false

    var body: some View {
        Button {
            presented = true
        } label: {
            HStack {
                Text(language.tr("Test targets"))
                if let domains = model.result?.domains {
                    Text("· \(domains.count)").monospacedDigit()
                } else if !config.diagnosticDomains.isEmpty {
                    Text("· \(config.diagnosticDomains.count)").monospacedDigit()
                }
                Spacer(minLength: 8)
                Image(systemName: "chevron.right").imageScale(.small)
            }
            .font(VaultTheme.linkFont)
            .frame(minHeight: VaultTheme.controlHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(VaultTheme.primary)
        .accessibilityIdentifier("diagnostics.targets")
        .sheet(isPresented: $presented) {
            ProbeDomainsEditor(domains: model.result?.domains ?? [], readOnly: model.running)
        }
    }
}

private struct ProbeDomainsEditor: View {
    let domains: [String]
    let readOnly: Bool
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject var config: VaultConfig
    @EnvironmentObject var languageManager: LanguageManager
    @State private var draft = ""
    @State private var feedback: String?
    @State private var discard = false
    private var changed: Bool { draft != config.probeDomains }
    private var valid: Bool { SettingsValidation.isValidProbeList(draft) }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(languageManager.tr("Test targets")).font(.headline)
                .accessibilityIdentifier("diagnostics.targets.title")
                .onTapGesture {
                    #if os(iOS)
                    IosKeyboardDismissal.dismiss()
                    #endif
                }
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if !domains.isEmpty {
                        Text(languageManager.tr("This run")).font(VaultTheme.sectionFont)
                        Text(domains.joined(separator: ", ")).textSelection(.enabled)
                    }
                    if !readOnly {
                        Text(languageManager.tr("Next run")).font(VaultTheme.sectionFont)
                        TextField(languageManager.tr("Probe Domains"), text: $draft, axis: .vertical)
                            .textFieldStyle(.plain)
                            .lineLimit(1...5)
                            .autocorrectionDisabled()
                            #if os(iOS)
                            .textInputAutocapitalization(.never)
                            #endif
                            .accessibilityIdentifier("diagnostics.probeDomains")
                            #if os(macOS)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 6)
                            #else
                            .padding(12)
                            #endif
                            .frame(minHeight: VaultTheme.controlHeight)
                            .background(VaultTheme.fieldSurface, in: RoundedRectangle(cornerRadius: 13))
                            .overlay {
                                RoundedRectangle(cornerRadius: 13)
                                    .strokeBorder(valid ? VaultTheme.fieldOutline : VaultTheme.danger)
                            }
                        Text(languageManager.tr(valid
                            ? "Diagnostic probe domains, separated by commas. Leave empty to use defaults."
                            : "Enter up to 32 domain names, separated by commas, without URLs."))
                            .font(.callout)
                            .foregroundStyle(valid ? VaultTheme.textSecondary : VaultTheme.danger)
                        Button(languageManager.tr("Restore defaults")) { draft = "" }
                            .buttonStyle(.plain)
                            .foregroundStyle(VaultTheme.primary)
                            .frame(minHeight: VaultTheme.controlHeight)
                        if let feedback {
                            Text(languageManager.tr(feedback)).foregroundStyle(VaultTheme.danger)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack {
                Button(languageManager.tr("Cancel")) {
                    if changed { discard = true } else { dismiss() }
                }
                .buttonStyle(VaultSecondaryButtonStyle())
                if !readOnly {
                    Button(languageManager.tr("Save")) {
                        feedback = config.saveProbeDomains(draft)
                        if feedback == nil { dismiss() }
                    }
                    .buttonStyle(VaultPrimaryButtonStyle())
                    .disabled(!valid || !changed)
                }
            }
        }
        .padding(20)
        .onAppear { draft = config.probeDomains }
        .interactiveDismissDisabled(changed)
        .confirmationDialog(languageManager.tr("Discard unsaved changes?"), isPresented: $discard) {
            Button(languageManager.tr("Discard"), role: .destructive) { dismiss() }
            Button(languageManager.tr("Cancel"), role: .cancel) {}
        }
        #if os(iOS)
        .presentationDetents([.medium, .large])
        #else
        .frame(width: 460, height: 370)
        #endif
    }
}

struct LogSearchField: View {
    @EnvironmentObject private var languageManager: LanguageManager
    @Binding var text: String
    @FocusState private var focused: Bool

    #if os(iOS)
    private let height: CGFloat = 44
    #else
    private let height: CGFloat = 32
    #endif

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .font(.body)
                .foregroundStyle(VaultTheme.textSecondary)
                .accessibilityHidden(true)
            let title = languageManager.tr("Search logs")
            TextField(title, text: $text, prompt: Text(title).foregroundColor(VaultTheme.textSecondary))
                .textFieldStyle(.plain)
                .focused($focused)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                .submitLabel(.search)
                #endif
                .accessibilityIdentifier("diagnostics.search")
            if !text.isEmpty {
                Button {
                    text = ""
                    focused = true
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(VaultTheme.textSecondary)
                        .frame(width: height, height: height)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(languageManager.tr("Clear search"))
                .accessibilityIdentifier("diagnostics.clearSearch")
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, text.isEmpty ? 12 : 0)
        .frame(minHeight: height)
        .background(VaultTheme.fieldSurface, in: RoundedRectangle(cornerRadius: 12))
        .overlay {
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(focused ? VaultTheme.primary : VaultTheme.fieldOutline, lineWidth: focused ? 2 : 1)
                .allowsHitTesting(false)
        }
    }
}

/// Retain the native console and its scroll position between visits. The
/// diagnostics view observes traffic, so unmount it while reading logs.
struct DiagnosticsPanes<Checks: View, Logs: View>: View {
    let showingLogs: Bool
    @ViewBuilder let checks: () -> Checks
    @ViewBuilder let logs: () -> Logs
    @State private var openedLogs = false

    var body: some View {
        ZStack {
            if !showingLogs { checks() }
            if showingLogs || openedLogs {
                logs()
                    .opacity(showingLogs ? 1 : 0)
                    .disabled(!showingLogs)
                    .allowsHitTesting(showingLogs)
                    .accessibilityHidden(!showingLogs)
                    .onAppear { openedLogs = true }
            }
        }
    }
}

// Preserve plain text and selection offsets when highlighting log records.
final class LogAppearance {
    var search = ""

    #if os(iOS)
    typealias Ink = UIColor
    static let base = VaultTheme.textSecondary
    static let warning = VaultTheme.diagnosticWarning
    static let error = VaultTheme.danger
    static let match = VaultTheme.indigoSoft
    #else
    typealias Ink = NSColor
    // The macOS console keeps a dark background in both appearances.
    static let base = Color(vaultHex: "F3F5FF")
    static let warning = Color(vaultHex: "EAC087")
    static let error = Color(vaultHex: "F3A7B7")
    static let match = Color(vaultHex: "313657")
    #endif

    func render(_ text: String, search: String, font: Any) -> NSAttributedString {
        self.search = search
        let output = NSMutableAttributedString(string: text, attributes: [.font: font, .foregroundColor: Ink(Self.base)])
        let source = text as NSString
        // Limit styling work for common one-character queries without truncating results.
        func mark(_ term: String, key: NSAttributedString.Key, color: Color) {
            var start = 0
            for _ in 0..<1000 {
                let remaining = NSRange(location: start, length: source.length - start)
                let range = source.range(of: term, options: .caseInsensitive, range: remaining)
                guard range.location != NSNotFound, range.length > 0 else { break }
                output.addAttribute(key, value: Ink(color), range: range)
                start = NSMaxRange(range)
            }
        }
        mark("[WARNING]", key: .foregroundColor, color: Self.warning)
        mark("[WARN]", key: .foregroundColor, color: Self.warning)
        mark("[ERROR]", key: .foregroundColor, color: Self.error)
        if !search.isEmpty { mark(search, key: .backgroundColor, color: Self.match) }
        return output
    }
}

#if os(macOS)
import AppKit
import SwiftUI
import VaultCore

struct MacosStatusView: View {
    let vpnManager: VpnManager
    @EnvironmentObject var languageManager: LanguageManager
    @State private var tab = 0
    @StateObject private var model = DiagnosticsViewModel()
    @State private var followsTail = true
    @State private var windowVisible = false
    @State private var confirmsLogClear = false
    @State private var lastLogCopy: Date?

    var body: some View {
        VStack(spacing: 0) {
            Picker("", selection: $tab) {
                Text(languageManager.tr("Connection Diagnostics")).tag(0)
                Text(languageManager.tr("Runtime Logs")).tag(1)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .frame(width: 286)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .trailing) {
                if tab == 0 { DiagnosticTargets(model: model).fixedSize() }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 8)
            Divider().overlay(VaultTheme.outline)
            DiagnosticsPanes(showingLogs: tab == 1) {
                MacosConnectionDiagnostics(vpnManager: vpnManager, model: model)
            } logs: {
                logs
            }
            Divider().overlay(VaultTheme.outline)
            HStack(spacing: 12) {
                if tab == 1 {
                    Toggle(languageManager.tr("Auto-scroll"), isOn: $followsTail)
                        .toggleStyle(.switch)
                        .controlSize(.small)
                }
                Spacer()
                if tab == 1 {
                    if lastLogCopy != nil {
                        HStack(spacing: 4) {
                            VaultStatusIcon(kind: .passed, size: 16)
                            Text(languageManager.tr("Copied to clipboard.")).font(.callout)
                        }
                        .foregroundStyle(VaultTheme.primary)
                    } else if let message = model.logMessage {
                        Text(languageManager.tr(message))
                            .font(.callout)
                            .foregroundStyle(VaultTheme.textSecondary)
                    }
                    Button {
                        confirmsLogClear = true
                    } label: {
                        Label(languageManager.tr(model.clearingLogs ? "Clearing…" : "Clear"), systemImage: "trash")
                    }
                    .buttonStyle(VaultSecondaryButtonStyle(isDestructive: true))
                    .frame(width: 130)
                    .disabled(model.clearingLogs || model.logText.isEmpty)
                }
                Button { copy(tab == 0 ? model.diagnosticText : model.filteredLogText) } label: {
                    let copyAll = model.logFilter == "all" && model.logSearch.isEmpty
                    let title = tab == 0 ? "Copy report" : (copyAll ? "Copy all" : "Copy results")
                    Label(languageManager.tr(title), systemImage: "doc.on.doc")
                }
                .buttonStyle(VaultSecondaryButtonStyle())
                .frame(width: 130)
                .disabled(tab == 0 ? model.result == nil : model.filteredLogText.isEmpty)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
        }
        .background(VaultTheme.background)
        .tint(VaultTheme.primary)
        .task(id: lastLogCopy) {
            guard lastLogCopy != nil else { return }
            do {
                try await Task.sleep(for: .seconds(2))
                lastLogCopy = nil
            } catch { return }
        }
        .vaultLogClearConfirmation(isPresented: $confirmsLogClear) {
            Task { await model.clearLogs(using: vpnManager) }
        }
        .onAppear {
            windowVisible = NSApp.windows.first { $0.identifier?.rawValue == "status" }?
                .occlusionState.contains(.visible) ?? false
        }
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didChangeOcclusionStateNotification)) { notification in
            guard let window = notification.object as? NSWindow, window.identifier?.rawValue == "status" else { return }
            windowVisible = window.occlusionState.contains(.visible)
        }
        .task(id: tab == 1 && windowVisible) {
            guard tab == 1, windowVisible else { return }
            await model.refreshLogs(using: vpnManager)
        }
    }

    private var logs: some View {
        VStack(spacing: 0) {
            HStack(spacing: 16) {
                Picker("", selection: $model.logFilter) {
                    Text(languageManager.tr("All")).tag("all")
                    Text(languageManager.tr("Application")).tag("app")
                    Text(languageManager.tr("Tunnel")).tag("ne")
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 260)
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass")
                        .foregroundStyle(VaultTheme.textSecondary)
                    TextField(languageManager.tr("Search logs"), text: $model.logSearch)
                        .textFieldStyle(.plain)
                }
                .padding(.horizontal, 12)
                .frame(minHeight: VaultTheme.controlHeight)
                .background(VaultTheme.fieldSurface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay {
                    RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(VaultTheme.fieldOutline)
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 8)
            Group {
                if model.loadingLogs {
                    ProgressView(languageManager.tr("Loading logs..."))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(VaultTheme.surfaceMuted)
                } else if model.filteredLogText.isEmpty {
                    Text(languageManager.tr("No matching logs."))
                        .foregroundStyle(VaultTheme.textSecondary)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(VaultTheme.surfaceMuted)
                } else {
                    LogTextView(text: model.filteredLogText, search: model.logSearch, followsTail: followsTail)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
            .padding(.horizontal, 20)
            .padding(.bottom, 14)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        if NSPasteboard.general.setString(text, forType: .string), tab == 1 {
            lastLogCopy = .now
        }
    }
}

// Observe traffic state only while the diagnostics tab is visible. Runtime Logs
// must not redraw when the provider publishes its per-second byte counters.
private struct MacosDiagnosticsAction: View {
    let vpnManager: VpnManager
    @ObservedObject var model: DiagnosticsViewModel
    @EnvironmentObject var languageManager: LanguageManager

    var body: some View {
        if model.running {
            Button(languageManager.tr(model.cancelRequested ? "Cancelling…" : "Cancel checks")) {
                model.cancel(using: vpnManager)
            }
            .buttonStyle(VaultSecondaryButtonStyle(isPending: model.cancelRequested))
            .frame(width: 180)
            .disabled(model.cancelRequested)
        } else {
            Button {
                model.runFromUI(using: vpnManager)
            } label: {
                Label(languageManager.tr(model.result == nil ? "Run Diagnostics" : "Run Again"), systemImage: "arrow.clockwise")
            }
            .buttonStyle(VaultPrimaryButtonStyle())
            .frame(width: 180)
            .disabled(model.running)
        }
    }
}

private struct MacosConnectionDiagnostics: View {
    let vpnManager: VpnManager
    @ObservedObject var model: DiagnosticsViewModel
    @EnvironmentObject var appData: AppData
    @EnvironmentObject var languageManager: LanguageManager
    @State private var expandedChecks: Set<String> = []
    private var result: DiagnosticsResult? { model.result }
    private var running: Bool { model.running }
    private var startedAt: TimeInterval? { model.startedAt }
    private var progressReceived: TimeInterval { model.progressReceived }
    private var completedAt: Date? { model.completedAt }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                if running || result != nil {
                    VStack(alignment: .leading, spacing: 12) {
                        HStack(spacing: 16) {
                            resultHeader
                            MacosDiagnosticsAction(vpnManager: vpnManager, model: model)
                        }
                        if model.connectionChanged(appData) {
                            Text(languageManager.tr("Connection changed. Run again for current results."))
                        } else if !running, !model.wasCancelled, !model.passed, !model.incomplete,
                                  DiagnosticsPresentation.firstFailure(result) != nil {
                            Text(languageManager.tr("Retry or compare with another target."))
                        }
                        if let result, !running, !model.wasCancelled, !model.passed,
                           result.message != nil || !(result.snapshot?.routeIssues.isEmpty ?? true)
                            || !(result.snapshot?.routeUnavailable.isEmpty ?? true) {
                            Text(result.summary).font(.callout).textSelection(.enabled)
                                .foregroundStyle(VaultTheme.textSecondary)
                        }
                        Divider()
                        Text(languageManager.tr(model.scope(for: appData))).font(.headline)
                        if !model.connectionChanged(appData), appData.vpnStatus == .connected {
                            sessionAddresses
                        }
                    }
                    .vaultCard()
                    if result?.snapshot != nil {
                        checkTable
                        .onChange(of: model.completedAt) { _, date in
                            if date != nil, !model.wasCancelled, expandedChecks.isEmpty,
                               let id = DiagnosticsPresentation.firstFailure(result) {
                                expandedChecks.insert(id)
                            }
                        }
                        .onChange(of: startedAt) { _, start in
                            if start != nil { expandedChecks.removeAll() }
                        }
                    }
                    Text(languageManager.tr(DiagnosticsPresentation.pingNote))
                        .font(.callout)
                        .foregroundStyle(VaultTheme.textSecondary)
                    if running && !model.cancelRequested {
                        Text(languageManager.tr(result?.activeCheck == "icmp"
                                ? "Completing optional tunnel observations…"
                                : "Results update as each check completes."))
                            .font(.body)
                            .foregroundStyle(VaultTheme.textSecondary)
                    }
                    if let result, !result.lines.isEmpty {
                        DisclosureGroup(languageManager.tr("Target Details")) {
                            let domains = result.domains ?? []
                            ForEach(domains, id: \.self) { domain in
                                DisclosureGroup(domain) {
                                    if let probes = result.probes, probes.contains(where: { $0.domain == domain }) {
                                        probeDetails(probes.filter { $0.domain == domain }, byDomain: true)
                                    } else {
                                        Text(result.lines.filter { $0.contains(domain) }.joined(separator: "\n"))
                                            .font(.system(.callout, design: .monospaced))
                                            .textSelection(.enabled)
                                            .frame(maxWidth: .infinity, alignment: .leading)
                                            .padding(.vertical, 8)
                                    }
                                }
                                .padding(.vertical, 5)
                            }
                        }
                        .font(.body)
                    }
                } else {
                    HStack(spacing: 14) {
                        VaultIconTile(systemName: "waveform.path.ecg", size: 44)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(languageManager.tr("Check your connection"))
                                .font(.title2.weight(.semibold))
                                .foregroundStyle(VaultTheme.textPrimary)
                            Text(languageManager.tr(appData.vpnStatus == .connected
                                ? "Test VPN DNS, TCP and HTTPS, plus application access."
                                : "Connect to run the full tunnel checks."))
                                .font(.callout)
                                .foregroundStyle(VaultTheme.textSecondary)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        MacosDiagnosticsAction(vpnManager: vpnManager, model: model)
                    }
                    .frame(maxWidth: .infinity)
                    .vaultCard()
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var resultHeader: some View {
        HStack(alignment: .top, spacing: 14) {
            if running && !model.cancelRequested {
                ProgressView().controlSize(.large).padding(8)
            } else if model.wasCancelled || model.cancelRequested {
                Image(systemName: "info.circle")
                    .symbolRenderingMode(.monochrome)
                    .font(.system(size: 28))
                    .foregroundStyle(VaultTheme.textSecondary)
                    .frame(width: 34, height: 34)
                    .accessibilityHidden(true)
            } else {
                VaultStatusIcon(kind: passed ? .passed : .failed, size: 24)
                    .padding(8)
                    .background(passed ? VaultTheme.indigoSoft :
                        (incomplete ? VaultTheme.warningSurface : VaultTheme.failureSurface), in: RoundedRectangle(cornerRadius: 12))
                    .foregroundStyle(passed ? VaultTheme.primary
                        : (incomplete ? VaultTheme.diagnosticWarning : VaultTheme.danger))
            }
            VStack(alignment: .leading, spacing: 6) {
                Text(model.heading(languageManager))
                    .font(.title2.weight(.semibold))
                    .foregroundStyle(VaultTheme.textPrimary)
                if model.wasCancelled {
                    Text(languageManager.tr("Completed results are still available."))
                        .foregroundStyle(VaultTheme.textSecondary)
                } else if running, !model.cancelRequested, let startedAt {
                    TimelineView(.periodic(from: .now, by: 0.1)) { _ in
                        Text(languageManager
                            .tr("Elapsed") + "  \(max(0, Int((ProcessInfo.processInfo.systemUptime - startedAt) * 1000))) ms")
                            .font(.body)
                            .monospacedDigit()
                            .foregroundStyle(VaultTheme.textSecondary)
                    }
                    ProgressView(
                        value: Double(result?.checks?.count ?? 0),
                        total: Double(DiagnosticsPresentation.visibleChecks(result).count)
                    )
                    .tint(VaultTheme.primary)
                    .frame(maxWidth: 300)
                } else if !running {
                    HStack(spacing: 10) {
                        if let completedAt { Text(completedAt, style: .time) }
                        if let duration = result?.durationMs {
                            Text(languageManager.tr("Total duration") + "  \(duration) ms")
                        }
                    }
                    .font(.body)
                    .monospacedDigit()
                    .foregroundStyle(VaultTheme.textSecondary)
                }
            }
            Spacer()
        }
    }

    private var sessionAddresses: some View {
        let active = appData.vpnStatus == .connected || appData.isRecovering
        let addresses = appData.assignedIp.parsedIPv4AndIPv6()
        return VStack(alignment: .leading, spacing: 12) {
            if active, !appData.publicIp.isEmpty {
                VaultAddressRow(title: "WAN", address: appData.publicIp, symbol: "globe", truncatesMiddle: true)
                Divider().overlay(VaultTheme.outline)
            }
            if let ipv4 = addresses.ipv4, active {
                VaultAddressRow(title: "IPv4", address: ipv4, symbol: "server.rack")
            }
            if let ipv6 = addresses.ipv6, active {
                VaultAddressRow(title: "IPv6", address: ipv6, symbol: "server.rack")
            }
            if addresses.ipv4 == nil && addresses.ipv6 == nil {
                HStack(spacing: 8) {
                    Image(systemName: "server.rack").foregroundStyle(VaultTheme.textSecondary)
                    Text(languageManager.tr(active ? "Waiting for server-assigned addresses…" : "Disconnected"))
                        .font(.system(.callout, design: .monospaced))
                        .foregroundStyle(VaultTheme.textSecondary)
                        .textSelection(.enabled)
                }
            }
        }
    }

    private func probeDetails(_ probes: [DiagnosticProbe], byDomain: Bool) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(probes, id: \.id) { probe in
                HStack(alignment: .top, spacing: 8) {
                    VaultStatusIcon(kind: probe.succeeded ? .passed : .failed, size: 20)
                        .foregroundStyle(probe.succeeded ? VaultTheme.primary : VaultTheme.danger)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(byDomain ? languageManager.tr(checkLabel(probe.stage)) : probe.domain)
                            .textSelection(.enabled)
                            .font(.body.weight(.medium))
                        Text(probe.displayDetail)
                            .font(.system(.callout, design: .monospaced))
                            .foregroundStyle(VaultTheme.textSecondary)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                        if let tls = probe.tlsDurationMs {
                            Text("TLS  \(tls) ms")
                                .font(.system(.callout, design: .monospaced))
                                .foregroundStyle(VaultTheme.textSecondary)
                        }
                    }
                    Spacer(minLength: 8)
                    Text("\(probe.durationMs) ms")
                        .font(.system(.callout, design: .monospaced))
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(VaultTheme.surfaceSubtle, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private var checkTable: some View {
        VStack(spacing: 0) {
            HStack {
                Text(languageManager.tr("Check"))
                Spacer()
                Text(languageManager.tr("Result")).frame(width: 80)
                Text(languageManager.tr("Average duration")).frame(width: 126, alignment: .trailing)
                Color.clear.frame(width: 16, height: 1)
            }
            .font(.headline)
            .foregroundStyle(VaultTheme.textSecondary)
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .background(VaultTheme.surfaceMuted)
            if !running, !model.wasCancelled, let problem = DiagnosticsPresentation.routeProblem(result) {
                DiagnosticRouteRow(problem: problem)
                Divider()
            }
            ForEach(DiagnosticsPresentation.visibleChecks(result), id: \.self) { id in
                if id == DiagnosticsPresentation.visibleChecks(result).first(where: DiagnosticsPresentation.pingCheckIDs.contains) {
                    Text(languageManager.tr("Additional checks")).font(.headline)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .background(VaultTheme.surfaceMuted)
                }
                let row = DiagnosticsPresentation.checkRow(id, result: result, running: running && !model.cancelRequested)
                let probes = result?.probes?.filter { $0.stage == id } ?? []
                let expanded = !probes.isEmpty && expandedChecks.contains(id)
                let label = HStack(spacing: 8) {
                    if row.active {
                        ProgressView().controlSize(.mini).frame(width: 22)
                    } else {
                        VaultStatusIcon(
                            kind: row.state == .passed ? .passed : (row.state == .failed ? .failed : .skipped),
                            size: 22
                        )
                            .foregroundStyle(row.state == .passed ? VaultTheme.primary
                                : (row.state == .failed ? VaultTheme.danger : VaultTheme.textSecondary))
                    }
                    Text(languageManager.tr(checkLabel(id))).font(.body)
                    Spacer()
                    Text(languageManager.tr(row.resultText))
                        .font(.body)
                        .monospacedDigit()
                        .foregroundStyle(VaultTheme.textSecondary)
                        .frame(width: 80)
                    if row.state != nil {
                        Text(row.durationMs.map { "\($0) ms" } ?? "—")
                            .font(.system(.callout, design: .monospaced))
                            .frame(width: 126, alignment: .trailing)
                            .help(languageManager.tr(DiagnosticsPresentation.pingCheckIDs.contains(id)
                                    ? "Mean round-trip time of received replies."
                                    : "Mean request time, including failures and retries."))
                    } else if row.active {
                        TimelineView(.periodic(from: .now, by: 0.1)) { _ in
                            Text("\(max(0, Int((ProcessInfo.processInfo.systemUptime - progressReceived) * 1000))) ms")
                                .font(.system(.callout, design: .monospaced))
                                .foregroundStyle(VaultTheme.textSecondary)
                        }
                        .frame(width: 126, alignment: .trailing)
                    } else {
                        Text("—")
                            .foregroundStyle(VaultTheme.textSecondary)
                            .frame(width: 126, alignment: .trailing)
                    }
                    Image(systemName: "chevron.right")
                        .foregroundStyle(VaultTheme.textSecondary)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                        .frame(width: 16)
                        .opacity(probes.isEmpty ? 0 : 1)
                        .accessibilityHidden(true)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 7)
                .frame(minHeight: 34)
                .background(row.state == .failed && !DiagnosticsPresentation.pingCheckIDs.contains(id)
                    ? VaultTheme.failureSurface : Color.clear)
                .contentShape(Rectangle())
                if probes.isEmpty {
                    label
                } else {
                    Button {
                        if expanded { expandedChecks.remove(id) } else { expandedChecks.insert(id) }
                    } label: { label }
                    .buttonStyle(.plain)
                    .accessibilityValue(languageManager.tr(expanded ? "Expanded" : "Collapsed"))
                }
                if expanded {
                    probeDetails(probes, byDomain: false)
                        .padding(.horizontal, 14)
                        .padding(.bottom, 10)
                }
                if id != DiagnosticsPresentation.visibleChecks(result).last {
                    Divider().overlay(VaultTheme.outline)
                }
            }
        }
        .background(VaultTheme.surface)
        .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(VaultTheme.outline)
        }
    }

    private var passed: Bool { model.passed }
    private var incomplete: Bool { model.incomplete }
    private func checkLabel(_ id: String) -> String { DiagnosticsPresentation.label(for: id) }
}
#endif

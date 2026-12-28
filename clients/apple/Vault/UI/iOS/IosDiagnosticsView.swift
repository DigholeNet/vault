import SwiftUI
import VaultCore

#if os(iOS)
struct IosDiagnosticsView: View {
    let vpnManager: VpnManager
    @Environment(\.scenePhase) private var scenePhase
    @EnvironmentObject var appData: AppData
    @EnvironmentObject var languageManager: LanguageManager
    @State private var pageWidth: CGFloat = .infinity
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    private var pageInset: CGFloat { pageWidth <= 360 ? 16 : 20 }

    @StateObject private var model = DiagnosticsViewModel()
    @State private var tab = 0
    @State private var lastCopy: Date?
    @State private var expandedChecks: Set<String> = []
    @State private var confirmsLogClear = false

    private func tr(_ key: String) -> String { languageManager.tr(key) }

    var body: some View {
        VStack(spacing: 0) {
            VaultPageHeader(
                title: tr("nav_diagnostics"),
                subtitle: ""
            )
            .padding(.horizontal, pageInset)

            diagnosticTabs
                .padding(.horizontal, pageInset)
                .padding(.vertical, 10)

            DiagnosticsPanes(showingLogs: tab == 1) { checks } logs: { logs }
        }
        .onGeometryChange(for: CGFloat.self, of: { $0.size.width }) { pageWidth = $0 }
        .vaultScreenBackground()
        .navigationBarHidden(true)
        .vaultLogClearConfirmation(isPresented: $confirmsLogClear) {
            Task { await model.clearLogs(using: vpnManager) }
        }
        .task(id: tab == 1 && scenePhase == .active) {
            guard tab == 1, scenePhase == .active else { return }
            await model.refreshLogs(using: vpnManager)
        }
    }

    private var diagnosticTabs: some View {
        HStack(spacing: 0) {
            diagnosticTab(title: tr("checks"), index: 0)
            diagnosticTab(title: tr("runtime_logs"), index: 1)
        }
        .padding(4)
        .background(VaultTheme.surfaceMuted, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    private func diagnosticTab(title: String, index: Int) -> some View {
        let selected = tab == index
        return Button {
            if !selected { IosKeyboardDismissal.dismiss() }
            tab = index
        } label: {
            Text(title)
                .font(.caption.weight(selected ? .bold : .regular))
                .foregroundStyle(selected ? VaultTheme.primary : VaultTheme.textSecondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 4)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, minHeight: 46)
                .background(
                    selected ? VaultTheme.surface : Color.clear,
                    in: RoundedRectangle(cornerRadius: 13, style: .continuous)
                )
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var checks: some View {
        ScrollView {
            VStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        Text(tr(model.scope(for: appData)))
                        Spacer()
                        if let date = model.completedAt { Text(date, style: .time) }
                    }
                    .font(.caption)
                    .foregroundStyle(VaultTheme.textSecondary)
                    resultHeader
                    if model.connectionChanged(appData) {
                        Text(tr("connection_changed")).font(.callout)
                    } else if !model.running, !model.incomplete, !model.passed, !model.wasCancelled,
                              DiagnosticsPresentation.firstFailure(model.result) != nil {
                        Text(tr("compare_target")).font(.callout)
                    }
                    if !model.running, !model.passed, !model.wasCancelled, let result = model.result,
                       result.message != nil || !(result.snapshot?.routeIssues.isEmpty ?? true)
                        || !(result.snapshot?.routeUnavailable.isEmpty ?? true) {
                        Text(result.summary).font(.caption).textSelection(.enabled)
                            .foregroundStyle(VaultTheme.textSecondary)
                    }
                    runButton
                }
                .vaultCard()

                DiagnosticTargets(model: model)
                if let result = model.result, result.snapshot != nil {
                    let checks = DiagnosticsPresentation.requiredChecks(result)
                    VStack(spacing: 0) {
                        if !model.running, !model.wasCancelled, let problem = DiagnosticsPresentation.routeProblem(result) {
                            DiagnosticRouteRow(problem: problem)
                            Divider()
                        }
                        ForEach(checks, id: \.self) { id in
                            checkCard(id, result: result)
                            if id != checks.last { Divider() }
                        }
                    }
                    .vaultCard(padding: 0)
                    if DiagnosticsPresentation.visibleChecks(result).contains(where: DiagnosticsPresentation.pingCheckIDs.contains) {
                        DisclosureGroup(tr("additional_checks")) {
                            ForEach(DiagnosticsPresentation.visibleChecks(result).filter {
                                DiagnosticsPresentation.pingCheckIDs.contains($0)
                            }, id: \.self) { id in
                                checkCard(id, result: result)
                            }
                        }
                        .vaultCard()
                    }
                }
                if let result = model.result, !model.running {
                    if let domains = result.domains, !domains.isEmpty {
                        DisclosureGroup(tr("target_details")) {
                            ForEach(domains, id: \.self) { domain in
                                NavigationLink {
                                    IosDiagnosticsDetailView(result: result, domain: domain)
                                } label: {
                                    HStack {
                                        let state = DiagnosticsPresentation.domainState(result, domain: domain)
                                        VaultStatusIcon(
                                            kind: state == .passed ? .passed : (state == .failed ? .failed : .skipped),
                                            size: 22
                                        )
                                            .foregroundStyle(state == .passed ? VaultTheme.primary
                                                : (state == .failed ? VaultTheme.danger : VaultTheme.textSecondary))
                                        Text(domain).foregroundStyle(VaultTheme.textPrimary)
                                        Spacer()
                                        Image(systemName: "chevron.right")
                                            .font(.system(size: 12))
                                            .foregroundStyle(VaultTheme.textSecondary)
                                    }
                                    .vaultCard()
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }

                if model.result?.snapshot != nil {
                    Text(tr("duration_help"))
                        .font(.caption)
                        .foregroundStyle(VaultTheme.textSecondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(.horizontal, pageInset)
            .padding(.bottom, 20)
        }
        .scrollDismissesKeyboard(.interactively)
        .onChange(of: model.completedAt) { _, date in
            if date != nil, !model.wasCancelled, expandedChecks.isEmpty,
               let failed = DiagnosticsPresentation.firstFailure(model.result) {
                expandedChecks.insert(failed)
            }
        }
    }

    private var runButton: some View {
        Button {
            IosKeyboardDismissal.dismiss()
            if model.running {
                model.cancel(using: vpnManager)
            } else {
                expandedChecks.removeAll()
                model.runFromUI(using: vpnManager)
            }
        } label: {
            if model.running {
                Text(runTitle)
            } else {
                Label(runTitle, systemImage: "waveform.path.ecg").imageScale(.large)
            }
        }
        .buttonStyle(DiagnosticButtonStyle(
            kind: model.cancelRequested ? .cancelling : (model.running ? .cancel : .primary)
        ))
        .accessibilityIdentifier("diagnostics.run")
        .disabled(model.cancelRequested)
    }

    private var runTitle: String {
        if model.running { return tr(model.cancelRequested ? "checks_cancelling" : "cancel_checks") }
        if model.result != nil { return tr("run_again") }
        return tr(appData.vpnStatus == .connected ? "run_diagnostics" : "diagnostic_start_direct")
    }

    private var resultHeader: some View {
        let idle = !model.running && model.result == nil
        let hasIssue = !idle && !model.running && !model.wasCancelled && !model.passed
        let neutral = idle || model.wasCancelled
        let issueTint = model.incomplete ? VaultTheme.diagnosticWarning : VaultTheme.danger
        let connected = appData.vpnStatus == .connected
        let tint = neutral || model.cancelRequested ? VaultTheme.textSecondary
            : (hasIssue ? issueTint : VaultTheme.primaryDark)
        return HStack(alignment: .center, spacing: 12) {
            if model.running {
                ProgressView().tint(VaultTheme.primary).frame(width: 28, height: 28)
            } else {
                Group {
                    if neutral {
                        Image(systemName: "info.circle")
                            .symbolRenderingMode(.monochrome)
                            .font(.system(size: 18, weight: .semibold))
                    } else {
                        VaultStatusIcon(kind: hasIssue ? .failed : .passed, size: 24)
                    }
                }
                    .foregroundStyle(model.passed ? VaultTheme.primary : tint)
                    .padding(6)
                    .background(hasIssue ? (model.incomplete ? VaultTheme.warningSurface : VaultTheme.failureSurface)
                                : (neutral ? VaultTheme.surfaceMuted : VaultTheme.indigoSoft),
                                in: RoundedRectangle(cornerRadius: 12))
                    .frame(width: 36, height: 36)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(idle ? tr("connection_check_title")
                    : model.heading(languageManager))
                    .font(.title3.bold())
                    .foregroundStyle(VaultTheme.textPrimary)
                if idle {
                    Text(tr(connected ? "checks_intro"
                        : "diagnostic_offline_detail"))
                        .font(.caption)
                        .foregroundStyle(VaultTheme.textSecondary)
                } else if model.wasCancelled {
                    Text(tr("checks_cancelled_detail"))
                        .font(.caption)
                        .foregroundStyle(VaultTheme.textSecondary)
                } else if model.running, !model.cancelRequested, let startedAt = model.startedAt {
                    TimelineView(.periodic(from: .now, by: 0.1)) { _ in
                        let elapsed = max(0, Int((ProcessInfo.processInfo.systemUptime - startedAt) * 1000))
                        Text(languageManager.tr("elapsed", Int64(elapsed)))
                            .font(.caption).monospacedDigit().foregroundStyle(VaultTheme.primary)
                    }
                    let planned = model.result?.snapshot?.plannedChecks.count ?? 0
                    if planned > 0 {
                        ProgressView(value: Double(model.result?.checks?.count ?? 0), total: Double(planned))
                            .tint(VaultTheme.primary)
                    }
                } else if !model.running, let result = model.result, let snapshot = result.snapshot {
                    let required = DiagnosticsPresentation.requiredChecks(result)
                    let count = required.count
                    let passed = snapshot.checks.filter { required.contains($0.id) && $0.state == .passed }.count
                    let failed = snapshot.checks.filter { required.contains($0.id) && $0.state == .failed }.count
                    let seconds = Double(snapshot.durationMs) / 1_000
                    Text(hasIssue && failed > 0
                        ? languageManager.tr("diagnostic_summary_partial", Int64(passed), Int64(count), Int64(failed))
                        : languageManager.tr("diagnostic_summary_success", Int64(count), seconds))
                        .font(.caption).monospacedDigit()
                        .foregroundStyle(VaultTheme.textSecondary)
                    if model.incomplete, let failure = DiagnosticsPresentation.firstFailure(result) {
                        Text(tr(DiagnosticsPresentation.label(for: failure)) + " · " + tr("diagnostic_row_failed"))
                            .font(.subheadline.weight(.medium))
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, minHeight: 62, alignment: .leading)
    }

    private func checkCard(_ id: String, result: DiagnosticsResult) -> some View {
        let row = DiagnosticsPresentation.checkRow(id, result: result, running: model.running && !model.cancelRequested)
        let probes = result.probes?.filter { $0.stage == id } ?? []
        let expanded = expandedChecks.contains(id) && !probes.isEmpty

        return VStack(alignment: .leading, spacing: 0) {
            if probes.isEmpty {
                checkRow(id, row: row, expandable: false, expanded: false)
            } else {
                Button {
                    if expanded { expandedChecks.remove(id) } else { expandedChecks.insert(id) }
                } label: {
                    checkRow(id, row: row, expandable: true, expanded: expanded)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityValue(expanded ? tr("diagnostic_expanded") : tr("diagnostic_collapsed"))
            }

            if expanded {
                Divider().overlay(VaultTheme.outline)
                VStack(alignment: .leading, spacing: 8) {
                    if DiagnosticsPresentation.pingCheckIDs.contains(id) {
                        Text(tr(DiagnosticsPresentation.pingNote)).foregroundStyle(VaultTheme.textSecondary)
                    }
                    ForEach(probes, id: \.id) { probe in
                        probeLines(probe)
                    }
                }
                .font(.caption)
                .padding(.vertical, 8)
            }
        }
        .padding(.horizontal, 16)
        .background(row.state == .failed && !DiagnosticsPresentation.pingCheckIDs.contains(id)
                    ? VaultTheme.failureSurface : Color.clear)
    }

    private func checkRow(
        _ id: String, row: DiagnosticsPresentation.CheckRow, expandable: Bool, expanded: Bool
    ) -> some View {
        let passed = row.state == .passed
        let tint = passed ? VaultTheme.primary : (row.state == .failed ? VaultTheme.danger : VaultTheme.textSecondary)
        let duration = row.durationMs.map { "\($0) ms" }
        let result = row.measurement.map {
            languageManager.tr("probe_detail", Int64($0.passed), Int64($0.attempted), duration ?? "—")
        } ?? tr(row.resultText)
        return HStack(spacing: 10) {
            Group {
                if row.active {
                    ProgressView().controlSize(.small)
                } else {
                    VaultStatusIcon(kind: passed ? .passed : (row.state == .failed ? .failed : .skipped), size: 22)
                }
            }
            .foregroundStyle(tint)
            .frame(width: 26, height: 26)
            .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 4) {
                Text(tr(DiagnosticsPresentation.label(for: id)))
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(VaultTheme.textPrimary)
                Text(result)
                    .font(.caption).monospacedDigit()
                    .foregroundStyle(tint)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            if expandable {
                Image(systemName: "chevron.right")
                    .rotationEffect(.degrees(expanded ? 90 : 0))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(VaultTheme.textSecondary)
                    .accessibilityHidden(true)
            }
        }
        .padding(.vertical, 10)
        .frame(minHeight: 56)
    }

    private func probeLines(_ probe: DiagnosticProbe) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            probeLine("\(probe.domain) · \(probe.displayDetail)", duration: probe.durationMs)
            if let tls = probe.tlsDurationMs {
                probeLine(tr("diagnostic_tls_handshake"), duration: tls)
            }
        }
    }

    private func probeLine(_ detail: String, duration: UInt64) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text(detail).foregroundStyle(VaultTheme.textSecondary)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text("\(duration) ms").monospacedDigit()
                .foregroundStyle(VaultTheme.textPrimary)
                .fixedSize()
        }
        .fontDesign(.monospaced)
    }

}

private extension IosDiagnosticsView {
    var logs: some View {
        VStack(spacing: 8) {
            // UIKit can expose a transparent text field to accessibility and keyboard focus.
            if tab == 1 {
                LogSearchField(text: $model.logSearch)
            }
            Picker(tr("runtime_logs"), selection: $model.logFilter) {
                Text(tr("log_source_all")).tag("all")
                Text(tr("log_source_app")).tag("app")
                Text(tr("log_source_tunnel")).tag("ne")
            }
            .pickerStyle(.segmented)
            Group {
                if model.loadingLogs || model.clearingLogs {
                    ProgressView(tr(model.clearingLogs ? "diagnostic_logs_clearing" : "diagnostic_logs_loading"))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if model.filteredLogText.isEmpty {
                    Text(tr(model.logText.isEmpty ? "no_logs" : "no_matching_logs"))
                        .font(.subheadline)
                        .foregroundStyle(VaultTheme.textSecondary)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    LogTextView(text: model.filteredLogText, search: model.logSearch).padding(.vertical, 8)
                }
            }
            .layoutPriority(-1)
            .background(VaultTheme.surface)
            .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: 18, style: .continuous)
                    .strokeBorder(VaultTheme.outline)
            }

            HStack(spacing: 6) {
                if lastCopy != nil {
                    VaultStatusIcon(kind: .passed, size: 16)
                }
                let hint = model.logsFiltered ? "filtered_log_hint"
                    : "log_selection_hint"
                Text(tr(lastCopy != nil ? "diagnostic_logs_copied" : hint))
                    .font(.caption)
            }
            .foregroundStyle(lastCopy != nil ? VaultTheme.primary : VaultTheme.textSecondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            if let message = model.logMessage {
                Text(tr(message)).font(.caption).foregroundStyle(VaultTheme.textSecondary)
            }
            let actionLayout = dynamicTypeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(spacing: 8))
                : AnyLayout(HStackLayout(spacing: 16))
            actionLayout {
                Button(role: .destructive) {
                    confirmsLogClear = true
                } label: {
                    Text(tr("clear_all_logs"))
                }
                .buttonStyle(DiagnosticButtonStyle(kind: .destructive))
                .disabled(model.clearingLogs || model.loadingLogs || model.logText.isEmpty)
                Button {
                    UIPasteboard.general.string = model.filteredLogText
                    lastCopy = .now
                } label: {
                    Text(tr(model.logsFiltered ? "copy_results" : "copy_all_logs"))
                }
                .buttonStyle(DiagnosticButtonStyle(kind: .tonal))
                .disabled(model.clearingLogs || model.loadingLogs || model.filteredLogText.isEmpty)
            }
        }
        .padding(.horizontal, pageInset)
        .padding(.bottom, 8)
        .task(id: lastCopy) {
            guard lastCopy != nil else { return }
            do {
                try await Task.sleep(for: .seconds(2))
                lastCopy = nil
            } catch { return }
        }
    }
}

private struct DiagnosticButtonStyle: ButtonStyle {
    enum Kind { case primary, cancel, cancelling, tonal, destructive }
    var kind: Kind
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        let runAction = kind == .primary || kind == .cancel || kind == .cancelling
        let (fill, text): (Color, Color) = switch kind {
        case .primary: (VaultTheme.action, VaultTheme.onPrimary)
        case .cancelling: (VaultTheme.surfaceMuted, VaultTheme.textSecondary)
        case .destructive: (VaultTheme.surfaceMuted, VaultTheme.danger)
        case .cancel, .tonal: (VaultTheme.indigoSoft, VaultTheme.primaryDark)
        }
        return configuration.label
            .font(.caption.weight(.semibold))
            .foregroundStyle(isEnabled || kind == .cancelling ? text : VaultTheme.textDisabled)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: runAction ? 50 : 44)
            .background(fill, in: RoundedRectangle(cornerRadius: runAction ? 16 : 14))
            .contentShape(Rectangle())
            .opacity(configuration.isPressed ? 0.78 : 1)
    }
}

private struct IosDiagnosticsDetailView: View {
    let result: DiagnosticsResult
    let domain: String
    @EnvironmentObject var languageManager: LanguageManager

    var body: some View {
        List {
            ForEach((result.probes ?? []).filter { $0.domain == domain }, id: \.id) { probe in
                Section {
                    HStack(alignment: .top, spacing: 10) {
                        VaultStatusIcon(kind: probe.succeeded ? .passed : .failed, size: 20)
                            .foregroundStyle(probe.succeeded ? VaultTheme.primary : VaultTheme.danger)
                        VStack(alignment: .leading, spacing: 8) {
                            HStack(alignment: .top) {
                                Text(languageManager.tr(DiagnosticsPresentation.label(for: probe.stage)))
                                Spacer(minLength: 4)
                                Text("\(probe.durationMs) ms").monospacedDigit().fixedSize()
                            }
                            Text(probe.displayDetail)
                                .font(.footnote).foregroundStyle(VaultTheme.textSecondary).textSelection(.enabled)
                            if let tls = probe.tlsDurationMs {
                                Text("TLS  \(tls) ms")
                                    .font(.footnote).monospacedDigit().foregroundStyle(VaultTheme.textSecondary)
                            }
                        }
                    }
                }
                .listRowBackground(VaultTheme.surface)
            }
            if (result.probes ?? []).filter({ $0.domain == domain }).isEmpty {
                Text(result.lines.filter { $0.contains(domain) }.joined(separator: "\n"))
                    .font(.footnote).textSelection(.enabled)
                    .listRowBackground(VaultTheme.surface)
            }
        }
        .font(.subheadline)
        .scrollContentBackground(.hidden)
        .vaultScreenBackground()
        .navigationTitle(domain)
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarHidden(false)
    }
}
#endif

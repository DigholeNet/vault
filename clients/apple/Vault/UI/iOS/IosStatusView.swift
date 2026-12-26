import SwiftUI
import VaultCore

#if os(iOS)
struct IosStatusView: View {
    var vpnManager: VpnManager
    var openNewProfile: () -> Void = {}
    @EnvironmentObject var appData: AppData
    @EnvironmentObject var config: VaultConfig
    @EnvironmentObject var languageManager: LanguageManager
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .title2) private var statusTitleSize = 21.0
    @ScaledMetric(relativeTo: .title) private var durationSize = 26.0
    @ScaledMetric(relativeTo: .caption) private var detailSize = 12.0
    @State private var pendingProfileSwitch: String?

    private var parsedIPs: (ipv4: String?, ipv6: String?) {
        appData.assignedIp.parsedIPv4AndIPv6()
    }

    @State private var disconnectFeedback = false

    private var phase: VaultConnectionPhase {
        appData.connectionPhase.displayedDuringDisconnect(feedbackActive: disconnectFeedback)
    }

    private var badgePhase: VaultConnectionPhase {
        phase == .disconnectFailed ? appData.tunnelPhase : phase
    }

    private var noProfile: Bool { phase == .disconnected && config.profiles.isEmpty }
    private var isConnected: Bool { phase == .connected }
    private var compact: Bool { availableWidth < 390 }
    private var stacked: Bool { dynamicTypeSize.isAccessibilitySize || availableWidth <= 360 }
    @State private var availableWidth: CGFloat = .infinity
    private func statusTitle(for state: VaultConnectionPhase) -> String {
        languageManager.tr(state == .connected ? "Connected" : state.statusTitle(hasProfiles: !config.profiles.isEmpty))
    }

    private var statusBadge: some View {
        let tunnel = badgePhase
        return VaultStatusBadge(title: statusTitle(for: tunnel), active: tunnel == .connected)
            .accessibilityIdentifier("vpn.statusBadge")
    }

    var body: some View {
        ScrollView {
            VStack(spacing: compact ? 12 : 16) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 12) {
                        VaultPageHeader(title: "Vault", subtitle: "")
                            .fixedSize(horizontal: true, vertical: false)
                        Spacer(minLength: 0)
                        statusBadge.fixedSize(horizontal: true, vertical: false)
                    }
                    VStack(alignment: .leading, spacing: 8) {
                        VaultPageHeader(title: "Vault", subtitle: "")
                        statusBadge
                    }
                }

                if badgePhase.isBusy {
                    if let name = vpnManager.activeProfileName ?? config.selectedProfileName {
                        profileLabel(name, allowsSwitching: false)
                    }
                } else if !noProfile {
                    profileSelector
                }
                connectionHero

                if phase == .disconnected && !noProfile {
                    VaultInfoCallout(
                        title: languageManager.tr("Ready to connect"),
                        detail: languageManager
                            .tr(
                                "Review the server configuration, then tap the power button. Network details and live traffic appear after connecting."
                            )
                    )
                } else if appData.vpnStatus == .connected {
                    networkDetails
                    traffic
                }
            }
            .padding(.horizontal, availableWidth <= 360 ? 16 : 20)
            .padding(.bottom, 20)
        }
        .onGeometryChange(for: CGFloat.self, of: { $0.size.width }) { availableWidth = $0 }
        .vaultScreenBackground()
        .navigationBarHidden(true)
        .task(id: disconnectFeedback) {
            guard disconnectFeedback else { return }
            try? await Task.sleep(for: .milliseconds(500))
            if !Task.isCancelled { disconnectFeedback = false }
        }
        .onDisappear { disconnectFeedback = false }
        .onChange(of: phase.isBusy) { _, busy in
            if busy { pendingProfileSwitch = nil }
        }
        .confirmationDialog(
            languageManager.tr("Switch Profile?"),
            isPresented: Binding(
                get: { pendingProfileSwitch != nil },
                set: { if !$0 { pendingProfileSwitch = nil } }
            ),
            titleVisibility: .visible
        ) {
            if let name = pendingProfileSwitch {
                Button(languageManager.tr("Disconnect and Connect")) {
                    pendingProfileSwitch = nil
                    guard !phase.isBusy else { return }
                    vpnManager.requestProfileSelection(name)
                }
            }
            Button(languageManager.tr("Cancel"), role: .cancel) { pendingProfileSwitch = nil }
        } message: {
            if let name = pendingProfileSwitch {
                Text(languageManager.tr("The current tunnel will disconnect before connecting to") + " \(name).")
            }
        }
    }

    private var connectionDetail: String? {
        switch phase {
        case .disconnected:
            noProfile ? languageManager.tr("No server configuration has been added.")
                : config.selectedProfileName.map { languageManager.tr("Using profile: %@", $0) }
        case .connecting: languageManager.tr("Establishing a secure tunnel")
        case .reconnecting: languageManager.tr("Restoring the secure tunnel")
        case .disconnecting: languageManager.tr("Closing the secure tunnel")
        case .connected: nil
        case .disconnectFailed: languageManager.tr(appData.disconnectFailureDetail)
        case .failed, .permissionRequired:
            appData.connectionError.map { languageManager.tr($0) }
        }
    }

    private var connectionHero: some View {
        VStack(spacing: 0) {
            Text(statusTitle(for: phase))
                .font(.system(size: statusTitleSize, weight: .bold))
                .foregroundStyle(isConnected ? VaultTheme.heroText : VaultTheme.textPrimary)

            Button(action: toggleConnection) {
                VaultConnectionActionLabel(phase: phase, noProfile: noProfile)
            }
            .buttonStyle(VaultConnectionPressStyle(showsDisabledAppearance: false))
            .disabled(phase == .disconnecting || !appData.canToggleConnection)
            .accessibilityLabel(languageManager.tr(phase.actionTitle(noProfile: noProfile)))
            .accessibilityIdentifier("vpn.connection")
            .padding(.top, 6)

            if phase == .connected {
                ConnectionDurationView(
                    since: appData.connectedSince ?? .now,
                    size: durationSize,
                    design: .monospaced,
                    color: VaultTheme.heroText,
                    verticalPadding: 0
                )
                .padding(.top, 4)
            }

            if let detail = connectionDetail {
                Text(detail)
                    .font(.system(size: detailSize))
                    .foregroundStyle(VaultTheme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 2)
            }
        }
        .multilineTextAlignment(.center)
        .padding(.horizontal, 20)
        .padding(.vertical, compact ? 14 : 20)
        .frame(maxWidth: .infinity)
        .frame(minHeight: compact ? 200 : 224, alignment: .top)
        .background(isConnected ? VaultTheme.heroSurface : VaultTheme.surfaceMuted)
        .clipShape(RoundedRectangle(cornerRadius: 24))
        .overlay {
            RoundedRectangle(cornerRadius: 24)
                .strokeBorder(isConnected ? Color.clear : VaultTheme.outline, lineWidth: 1)
        }
    }

    private func toggleConnection() {
        // Keep a quick stop visible without delaying teardown or changing the system state.
        if phase == .connected || phase == .connecting || phase == .reconnecting {
            disconnectFeedback = true
        }
        vpnManager.toggleConnection { openNewProfile() }
    }

    @ViewBuilder
    private var networkDetails: some View {
        let ips = parsedIPs
        if !appData.publicIp.isEmpty || ips.ipv4 != nil || ips.ipv6 != nil {
            VaultSection(languageManager.tr("Network details"), padding: 14, spacing: 10) {
                VStack(spacing: 8) {
                    if !appData.publicIp.isEmpty {
                        VaultAddressRow(title: "WAN", address: appData.publicIp, symbol: "globe", truncatesMiddle: true)
                    }
                    if !appData.publicIp.isEmpty, ips.ipv4 != nil || ips.ipv6 != nil {
                        Divider().overlay(VaultTheme.outline)
                    }
                    if let ipv4 = ips.ipv4 {
                        VaultAddressRow(title: "IPv4", address: ipv4, symbol: "server.rack", stacked: stacked)
                    }
                    if let ipv6 = ips.ipv6 {
                        VaultAddressRow(title: "IPv6", address: ipv6, symbol: "server.rack", stacked: stacked)
                    }
                }
            }
        }
    }

    private var traffic: some View {
        VaultSection(languageManager.tr("Live traffic"), padding: 14, spacing: 10) {
            let layout = stacked ? AnyLayout(VStackLayout(spacing: 12)) : AnyLayout(HStackLayout(spacing: 0))
            layout {
                VaultTrafficColumn(
                    title: "Uplink", symbol: "arrow.up",
                    packets: appData.packetsSent, bytes: appData.bytesSent,
                    rate: appData.bytesSentPerSecond, spacing: 4
                )
                Rectangle()
                    .fill(VaultTheme.outline)
                    .frame(width: stacked ? nil : 1, height: stacked ? 1 : 80)
                VaultTrafficColumn(
                    title: "Downlink", symbol: "arrow.down",
                    packets: appData.packetsReceived, bytes: appData.bytesReceived,
                    rate: appData.bytesReceivedPerSecond, spacing: 4
                )
            }
        }
    }

    private var displayedProfileName: String? {
        (appData.vpnStatus == .connected ? vpnManager.activeProfileName : nil) ?? config.selectedProfileName
    }

    private var profileSelection: Binding<String?> {
        Binding(
            get: { displayedProfileName },
            set: { name in
                guard let name, name != displayedProfileName, !phase.isBusy,
                      appData.switchingProfileName == nil else { return }
                if appData.vpnStatus == .disconnected {
                    vpnManager.requestProfileSelection(name)
                } else {
                    pendingProfileSwitch = name
                }
            }
        )
    }

    @ViewBuilder
    private var profileSelector: some View {
        if config.profiles.isEmpty {
            Button { appData.showConfigureGuide = true } label: {
                HStack(spacing: 12) {
                    VaultIconTile(systemName: "plus")
                    Text(languageManager.tr("Add Profile"))
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(VaultTheme.textPrimary)
                    Spacer()
                    Image(systemName: "chevron.right").foregroundStyle(VaultTheme.textSecondary)
                }
                .vaultCard(padding: 12, cornerRadius: 16)
            }
            .buttonStyle(.plain)
        } else {
            Menu {
                Picker(languageManager.tr("Switch Profile"), selection: profileSelection) {
                    ForEach(config.profiles, id: \.name) { profile in
                        Text(profile.name).tag(Optional(profile.name))
                    }
                }
                .pickerStyle(.inline)
                .labelsHidden()
            } label: {
                profileLabel(displayedProfileName ?? languageManager.tr("Add Profile"), allowsSwitching: true)
            }
            .buttonStyle(.plain)
            .disabled(appData.switchingProfileName != nil)
        }
    }

    private func profileLabel(_ name: String, allowsSwitching: Bool) -> some View {
        HStack(spacing: 12) {
            Image(systemName: "server.rack")
                .foregroundStyle(VaultTheme.textSecondary)
                .frame(width: 24)
                .accessibilityHidden(true)
            Text(name)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(VaultTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            if allowsSwitching {
                Text(languageManager.tr("Switch Profile"))
                    .font(.caption)
                    .foregroundStyle(VaultTheme.textSecondary)
                Image(systemName: "chevron.right")
                    .font(.system(size: 11))
                    .foregroundStyle(VaultTheme.textSecondary)
                    .accessibilityHidden(true)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .frame(minHeight: 56)
        .contentShape(Rectangle())
        .background(VaultTheme.surface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(VaultTheme.outline)
        }
    }
}

#Preview {
    let config = VaultConfig()
    let appData = AppData()
    let vpnManager = VpnManager(config: config, appData: appData)
    IosStatusView(vpnManager: vpnManager)
        .environmentObject(appData)
        .environmentObject(config)
        .environmentObject(LanguageManager.shared)
}
#endif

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
        languageManager.tr(state.statusTitle(hasProfiles: !config.profiles.isEmpty))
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
                        VaultPageHeader(title: languageManager.tr("app_name"), subtitle: "")
                            .fixedSize(horizontal: true, vertical: false)
                        Spacer(minLength: 0)
                        statusBadge.fixedSize(horizontal: true, vertical: false)
                    }
                    VStack(alignment: .leading, spacing: 8) {
                        VaultPageHeader(title: languageManager.tr("app_name"), subtitle: "")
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
                        title: languageManager.tr("ready_to_connect"),
                        detail: languageManager
                            .tr(
                                "ready_to_connect_detail"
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
            languageManager.tr("switch_profile_title"),
            isPresented: Binding(
                get: { pendingProfileSwitch != nil },
                set: { if !$0 { pendingProfileSwitch = nil } }
            ),
            titleVisibility: .visible
        ) {
            if let name = pendingProfileSwitch {
                Button(languageManager.tr("disconnect_and_connect")) {
                    pendingProfileSwitch = nil
                    guard !phase.isBusy else { return }
                    vpnManager.requestProfileSelection(name)
                }
            }
            Button(languageManager.tr("cancel_description"), role: .cancel) { pendingProfileSwitch = nil }
        } message: {
            if let name = pendingProfileSwitch {
                Text(languageManager.tr("switch_profile_confirmation", name))
            }
        }
    }

    private var connectionDetail: String? {
        switch phase {
        case .disconnected:
            noProfile ? languageManager.tr("status_no_profile_detail")
                : config.selectedProfileName.map { languageManager.tr("status_using_profile", $0) }
        case .connecting: languageManager.tr("status_connecting_detail")
        case .reconnecting: languageManager.tr("status_reconnecting_detail")
        case .disconnecting: languageManager.tr("status_disconnecting_detail")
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
            VaultSection(languageManager.tr("network_details"), padding: 14, spacing: 10) {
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
        VaultSection(languageManager.tr("live_traffic"), padding: 14, spacing: 10) {
            let layout = stacked ? AnyLayout(VStackLayout(spacing: 12)) : AnyLayout(HStackLayout(spacing: 0))
            layout {
                VaultTrafficColumn(
                    title: "uplink", symbol: "arrow.up",
                    packets: appData.packetsSent, bytes: appData.bytesSent,
                    rate: appData.bytesSentPerSecond, spacing: 4
                )
                Rectangle()
                    .fill(VaultTheme.outline)
                    .frame(width: stacked ? nil : 1, height: stacked ? 1 : 80)
                VaultTrafficColumn(
                    title: "downlink", symbol: "arrow.down",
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
                    Text(languageManager.tr("add_profile"))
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
                Picker(languageManager.tr("switch_profile"), selection: profileSelection) {
                    ForEach(config.profiles, id: \.name) { profile in
                        Text(profile.name).tag(Optional(profile.name))
                    }
                }
                .pickerStyle(.inline)
                .labelsHidden()
            } label: {
                profileLabel(displayedProfileName ?? languageManager.tr("add_profile"), allowsSwitching: true)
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
                Text(languageManager.tr("switch_profile"))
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

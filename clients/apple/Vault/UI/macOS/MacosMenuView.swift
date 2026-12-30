#if os(macOS)
import AppKit
import SwiftUI
import VaultCore

struct MacosMenuLabel: View {
    @ObservedObject var appData: AppData
    @ObservedObject var config: VaultConfig
    @EnvironmentObject var languageManager: LanguageManager

    var body: some View {
        let title = languageManager.tr(appData.connectionPhase.statusTitle(hasProfiles: !config.profiles.isEmpty))
        Label {
            Text(title)
        } icon: {
            Image("MenuIcon").renderingMode(.original)
        }
        .help("Vault · " + title)
        .accessibilityLabel("Vault · " + title)
        .onChange(of: languageManager.language) { _, _ in WindowManager.shared.refreshTitles() }
    }
}

struct MacosMenuView: View {
    let vpnManager: VpnManager
    @EnvironmentObject var appData: AppData
    @EnvironmentObject var config: VaultConfig
    @EnvironmentObject var languageManager: LanguageManager
    @Environment(\.dismiss) private var dismiss
    @State private var pendingProfileSwitch: String?
    private enum Action: CaseIterable { case connection, settings, diagnostics, quit }
    @State private var focusedAction: Action?

    private var phase: VaultConnectionPhase { appData.connectionPhase }
    private var noProfile: Bool { phase == .disconnected && config.profiles.isEmpty }
    private var statusTitle: String {
        languageManager.tr(appData.tunnelPhase.statusTitle(hasProfiles: !config.profiles.isEmpty))
    }
    private var emphasizesBadge: Bool { appData.tunnelPhase == .connected }
    private var connectionControlEnabled: Bool {
        appData.canToggleConnection
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                MacosAppIcon(size: 24)
                Text(languageManager.tr("app_name"))
                    .font(.title2.weight(.semibold))
                    .foregroundStyle(VaultTheme.textPrimary)
                Spacer()
                VaultStatusBadge(title: statusTitle, active: emphasizesBadge)
            }
            Divider().overlay(VaultTheme.outline)

            if appData.tunnelPhase.isBusy {
                if let name = vpnManager.activeProfileName ?? config.selectedProfileName {
                    profileLabel(name, allowsSwitching: false)
                }
            } else if !config.profiles.isEmpty {
                profileSelector
            }

            connectionHero

            if appData.vpnStatus == .connected {
                sessionAddresses
                traffic
            }

            Divider().overlay(VaultTheme.outline)
            HStack(spacing: 0) {
                Button { open("configure") } label: {
                    footerLabel("settings", symbol: "gearshape")
                }
                .keyboardShortcut(",")
                .macosKeyboardAction(focus: $focusedAction, id: .settings) { open("configure") }
                Divider().frame(height: 22)
                Button { open("status") } label: {
                    footerLabel("nav_diagnostics", symbol: "waveform.path.ecg")
                }
                .macosKeyboardAction(focus: $focusedAction, id: .diagnostics) { open("status") }
                Divider().frame(height: 22)
                Button {
                    dismiss()
                    NSApp.terminate(nil)
                } label: {
                    footerLabel("quit", symbol: "power")
                }
                .keyboardShortcut("q")
                .macosKeyboardAction(focus: $focusedAction, id: .quit) {
                    dismiss()
                    NSApp.terminate(nil)
                }
            }
            .buttonStyle(.plain)
            .foregroundStyle(VaultTheme.textSecondary)
        }
        .font(.body)
        .padding(.horizontal, 16)
        .padding(.top, 12)
        .padding(.bottom, 6)
        .frame(width: 340)
        .fixedSize(horizontal: false, vertical: true)
        .background(VaultTheme.background)
        // Keep confirmation in this window so the menu bar extra never loses focus to a dialog.
        .disabled(pendingProfileSwitch != nil)
        .accessibilityHidden(pendingProfileSwitch != nil)
        .overlay {
            if let name = pendingProfileSwitch {
                Color.black.opacity(0.2)
                switchConfirmation(name)
            }
        }
        .macosKeyboardNavigation { [focus = $focusedAction] event in
            if event.type == .leftMouseDown {
                focus.wrappedValue = nil
                return false
            }
            let modifiers = event.modifierFlags.intersection([.command, .control, .option, .shift])
            if event.keyCode == 53, modifiers.isEmpty {
                if !event.isARepeat { handleEscape() }
                return true
            }
            guard pendingProfileSwitch == nil else { return false }
            if event.keyCode == 48, modifiers.subtracting(.shift).isEmpty {
                let order = Action.allCases.filter { $0 != .connection || connectionControlEnabled }
                if let current = focus.wrappedValue, let index = order.firstIndex(of: current) {
                    focus.wrappedValue = order[(index + (modifiers.contains(.shift) ? order.count - 1 : 1)) % order.count]
                } else {
                    focus.wrappedValue = modifiers.contains(.shift) ? order.last : order.first
                }
                event.window?.makeFirstResponder(nil)
                return true
            }
            guard modifiers.isEmpty, !event.isARepeat, [36, 49, 76].contains(event.keyCode),
                  let selected = focus.wrappedValue else { return false }
            switch selected {
            case .connection:
                if connectionControlEnabled { toggleConnection() }
            case .diagnostics: open("status")
            case .settings: open("configure")
            case .quit:
                dismiss()
                NSApp.terminate(nil)
            }
            return true
        }
        .onExitCommand(perform: handleEscape)
        .onDisappear { pendingProfileSwitch = nil }
        .onAppear { focusedAction = nil }
        .onChange(of: appData.showConfigureGuide) { _, show in
            if show {
                appData.showConfigureGuide = false
                open("configure")
            }
        }
        .onChange(of: phase.isBusy) { _, busy in
            if busy { pendingProfileSwitch = nil }
        }
    }

    private func handleEscape() {
        if pendingProfileSwitch != nil {
            pendingProfileSwitch = nil
        } else {
            dismiss()
        }
    }

    private func switchConfirmation(_ name: String) -> some View {
        VStack(spacing: 12) {
            Text(languageManager.tr("switch_profile_title"))
                .font(.headline)
            Text(languageManager.tr("switch_profile_confirmation", name))
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            VStack(spacing: 8) {
                Button(languageManager.tr("disconnect_and_connect")) {
                    pendingProfileSwitch = nil
                    guard !phase.isBusy else { return }
                    vpnManager.requestProfileSelection(name)
                }
                .buttonStyle(VaultPrimaryButtonStyle())
                Button(languageManager.tr("cancel_description"), role: .cancel) {
                    pendingProfileSwitch = nil
                }
                .buttonStyle(VaultSecondaryButtonStyle())
                .keyboardShortcut(.cancelAction)
            }
        }
        .padding(16)
        .background(VaultTheme.surface, in: RoundedRectangle(cornerRadius: 16))
        .shadow(color: .black.opacity(0.15), radius: 10, y: 3)
        .padding(20)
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

    private var profileSelector: some View {
        Menu {
            // Keep the checkmark in the native menu state column so all titles align.
            Picker(languageManager.tr("switch_profile"), selection: profileSelection) {
                ForEach(config.profiles, id: \.name) { profile in
                    Text(profile.name).tag(Optional(profile.name))
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        } label: {
            profileLabel(displayedProfileName ?? "", allowsSwitching: true)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .disabled(appData.switchingProfileName != nil)
    }

    private func profileLabel(_ name: String, allowsSwitching: Bool) -> some View {
        HStack(spacing: 12) {
            Image(systemName: "server.rack")
                .foregroundStyle(VaultTheme.textSecondary)
                .frame(width: 24)
                .accessibilityHidden(true)
            Text(name)
                .font(.headline)
                .foregroundStyle(VaultTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            if allowsSwitching {
                Text(languageManager.tr("switch_profile"))
                    .font(.callout)
                    .foregroundStyle(VaultTheme.textSecondary)
                Image(systemName: "chevron.right")
                    .font(.subheadline)
                    .foregroundStyle(VaultTheme.textSecondary)
                    .accessibilityHidden(true)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .frame(minHeight: 38)
        .contentShape(Rectangle())
        .background(VaultTheme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(VaultTheme.outline)
        }
    }

    private var connectionHero: some View {
        let connected = phase == .connected
        return VStack(spacing: 0) {
            connectionButton
            if connected, let since = appData.connectedSince {
                ConnectionDurationView(
                    since: since,
                    size: 21,
                    design: .monospaced,
                    color: VaultTheme.heroText,
                    verticalPadding: 0
                )
                .padding(.top, 6)
            } else if !connected {
                Text(connectionDetail)
                    .font(.callout)
                    .foregroundStyle(VaultTheme.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 6)
            }
        }
        .multilineTextAlignment(.center)
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity)
        .background(connected ? VaultTheme.heroSurface : VaultTheme.surfaceMuted)
        .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(connected ? Color.clear : VaultTheme.outline)
        }
    }

    private var connectionDetail: String {
        switch phase {
        case .disconnected:
            return languageManager.tr(noProfile ? "status_no_profile_detail" : "tunnel_start")
        case .connecting: return languageManager.tr("status_connecting_detail")
        case .reconnecting: return languageManager.tr("status_reconnecting_detail")
        case .connected: return ""
        case .disconnecting:
            return languageManager.tr("status_disconnecting_detail")
        case .disconnectFailed: return languageManager.tr(appData.disconnectFailureDetail)
        case .failed:
            return languageManager.tr(appData.connectionError ?? "status_failed")
        case .permissionRequired:
            return languageManager.tr(AppData.vpnPermissionError)
        }
    }

    private var connectionButton: some View {
        let title = languageManager.tr(phase.actionTitle(noProfile: noProfile))
        return Button(action: toggleConnection) {
            VaultConnectionActionLabel(phase: phase, noProfile: noProfile)
        }
        .buttonStyle(VaultConnectionPressStyle(showsDisabledAppearance: false))
        .disabled(!connectionControlEnabled)
        .help(title)
        .accessibilityLabel(title)
        .macosKeyboardAction(
            focus: $focusedAction,
            id: .connection,
            enabled: connectionControlEnabled,
            action: toggleConnection
        )
    }

    private func footerLabel(_ title: String, symbol: String) -> some View {
        ViewThatFits(in: .horizontal) {
            Label(languageManager.tr(title), systemImage: symbol).fixedSize()
            Text(languageManager.tr(title))
        }
        .frame(maxWidth: .infinity, minHeight: VaultTheme.controlHeight)
        .contentShape(Rectangle())
    }

    @ViewBuilder
    private var sessionAddresses: some View {
        let addresses = appData.assignedIp.parsedIPv4AndIPv6()
        if !appData.publicIp.isEmpty || addresses.ipv4 != nil || addresses.ipv6 != nil {
            VStack(spacing: 9) {
                if !appData.publicIp.isEmpty {
                    VaultAddressRow(title: "WAN", address: appData.publicIp, symbol: "globe", truncatesMiddle: true)
                }
                if !appData.publicIp.isEmpty, addresses.ipv4 != nil || addresses.ipv6 != nil {
                    Divider().overlay(VaultTheme.outline)
                }
                if let ipv4 = addresses.ipv4 {
                    VaultAddressRow(title: "IPv4", address: ipv4, symbol: "server.rack")
                }
                if let ipv6 = addresses.ipv6 {
                    VaultAddressRow(title: "IPv6", address: ipv6, symbol: "server.rack")
                }
            }
            .vaultCard(padding: 12)
        }
    }

    private var traffic: some View {
        HStack(spacing: 0) {
            VaultTrafficColumn(
                title: "uplink", symbol: "arrow.up",
                packets: appData.packetsSent, bytes: appData.bytesSent, rate: appData.bytesSentPerSecond
            )
            Divider().frame(height: 88).overlay(VaultTheme.outline)
            VaultTrafficColumn(
                title: "downlink", symbol: "arrow.down",
                packets: appData.packetsReceived, bytes: appData.bytesReceived, rate: appData.bytesReceivedPerSecond
            )
        }
        .transaction { $0.animation = nil }
        .vaultCard(padding: 12)
    }

    private func toggleConnection() {
        vpnManager.toggleConnection { open("configure") }
    }

    private func open(_ id: String) {
        dismiss()
        WindowManager.shared.showWindow(withIdentifier: id)
    }
}

#endif

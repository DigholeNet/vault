#if os(macOS)
import AppKit
import ServiceManagement
import SwiftUI
import VaultCore

struct MacosConfigureView: View {
    enum Page: String, CaseIterable, Identifiable {
        case general = "general", profiles = "profiles", status = "nav_status", about = "nav_about"
        var id: String { rawValue }
        var symbol: String {
            switch self {
            case .general: "sun.max"
            case .profiles: "server.rack"
            case .status: "network"
            case .about: "info.circle"
            }
        }
    }

    private enum EditTarget: Hashable {
        case new
        case profile(String)
    }

    @ObservedObject var config: VaultConfig
    @EnvironmentObject var appData: AppData
    @EnvironmentObject var languageManager: LanguageManager
    @ObservedObject private var preferences = MacosPreferences.shared

    @State private var page: Page = .general
    @State private var draft = ConnectionDraft()
    @State private var savedDraft = ConnectionDraft()
    @State private var originalName: String?
    @State private var revealsPassword = false
    @FocusState private var passwordFocused: Bool
    @State private var feedback: String?
    @State private var isError = false
    @State private var loaded = false
    @State private var confirmDelete = false
    @State private var confirmDiscard = false
    @State private var pendingTarget: EditTarget?

    private var dirty: Bool { draft != savedDraft }
    private var validationError: String? { draft.validationError() }
    private var isActiveProfile: Bool {
        guard let originalName else { return false }
        if originalName == appData.switchingProfileName { return true }
        guard appData.vpnStatus != .disconnected else { return false }
        let activeName = appData.runningProfileName ?? appData.requestedProfileName ?? config.selectedProfileName
        return activeName == originalName
    }

    var body: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Page.allCases) { item in
                    Button { page = item } label: {
                        Label(languageManager.tr(item.rawValue), systemImage: item.symbol)
                            .font(.body.weight(page == item ? .semibold : .regular))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 10)
                            .frame(minHeight: 32)
                            .background(
                                page == item ? VaultTheme.indigoSoft : .clear,
                                in: RoundedRectangle(cornerRadius: 14, style: .continuous)
                            )
                            .foregroundStyle(page == item ? VaultTheme.primary : VaultTheme.textSecondary)
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(page == item ? .isSelected : [])
                    .keyboardShortcut(KeyEquivalent(Character(String((Page.allCases.firstIndex(of: item) ?? 0) + 1))))
                }
                Spacer()
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 12)
            .frame(width: 150)
            .frame(maxHeight: .infinity)
            .background(VaultTheme.surfaceMuted)
            Divider().overlay(VaultTheme.outline)
            VStack(alignment: .leading, spacing: 0) {
                Group {
                    if page == .about {
                        GeometryReader { bounds in
                            ScrollView {
                                MacosAboutView().frame(minHeight: bounds.size.height)
                            }
                        }
                    } else {
                        Text(languageManager.tr(page.rawValue))
                            .font(.title2.weight(.semibold))
                            .foregroundStyle(VaultTheme.textPrimary)
                            .padding(.horizontal, 20)
                            .padding(.top, 14)
                            .accessibilityAddTraits(.isHeader)
                        Form {
                            switch page {
                            case .profiles: profiles
                            case .status: status
                            case .general: general
                            case .about: EmptyView()
                            }
                        }
                        .formStyle(.grouped)
                        .scrollContentBackground(.hidden)
                    }
                }
                if page == .profiles, let message = (dirty || originalName != nil ? validationError : nil) ?? feedback {
                    Text(languageManager.tr(message))
                        .font(.callout)
                        .foregroundStyle(isError || validationError != nil ? VaultTheme.danger : VaultTheme.textSecondary)
                        .textSelection(.enabled)
                        .padding(.horizontal, 20)
                        .padding(.bottom, 10)
                }
                if page == .profiles {
                    HStack {
                        Spacer()
                        Button(languageManager.tr("save_description"), action: save)
                            .buttonStyle(VaultPrimaryButtonStyle())
                            .keyboardShortcut("s")
                            .frame(width: 120)
                            .disabled(validationError != nil)
                    }
                    .padding(.horizontal, 20)
                    .padding(.bottom, 14)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(VaultTheme.background)
        }
        .background(VaultTheme.background)
        .tint(VaultTheme.primary)
        .onAppear {
            guard !loaded else { return }
            loaded = true
            load(config.selectedProfileName.map(EditTarget.profile) ?? .new)
            if config.profiles.isEmpty { page = .profiles }
            preferences.refreshLoginStatus()
        }
        .onChange(of: config.selectedProfileName) { _, name in
            guard loaded else { return }
            if let name, name != originalName {
                requestEdit(.profile(name))
            } else if name == nil && originalName != nil {
                requestEdit(.new)
            }
        }
        .onChange(of: languageManager.language) { _, _ in WindowManager.shared.refreshTitles() }
        .alert(languageManager.tr("macos_login_failed"), isPresented: Binding(
            get: { preferences.launchError != nil }, set: { if !$0 { preferences.launchError = nil } }
        )) {
            Button(languageManager.tr("open_system_settings")) { SMAppService.openSystemSettingsLoginItems() }
            Button(languageManager.tr("ok"), role: .cancel) {}
        } message: {
            Text(languageManager.tr(preferences.launchError ?? ""))
        }
        .confirmationDialog(
            languageManager.tr("delete_profile_title"),
            isPresented: $confirmDelete,
            titleVisibility: .visible
        ) {
            Button(languageManager.tr("delete_action"), role: .destructive, action: deleteProfile)
            Button(languageManager.tr("cancel_description"), role: .cancel) {}
        } message: {
            if let originalName {
                Text(languageManager.tr("delete_profile_confirmation", originalName))
            }
        }
        .confirmationDialog(languageManager.tr("dismiss_draft"), isPresented: $confirmDiscard) {
            Button(languageManager.tr("discard_edit"), role: .destructive) {
                if let pendingTarget { load(pendingTarget) }
                pendingTarget = nil
            }
            Button(languageManager.tr("cancel_description"), role: .cancel) { pendingTarget = nil }
        }
    }

    private var profiles: some View {
        Group {
            Section {
                HStack {
                    Picker(languageManager.tr("profile"), selection: Binding(
                        get: { originalName ?? "" },
                        set: { requestEdit(.profile($0)) }
                    )) {
                        ForEach(config.profiles, id: \.name) { profile in
                            Text(profile.name).tag(profile.name)
                        }
                    }
                    .disabled(config.profiles.isEmpty)
                    Button { requestEdit(.new) } label: {
                        Image(systemName: "plus")
                    }
                    .help(languageManager.tr("add_profile"))
                    .accessibilityLabel(languageManager.tr("add_profile"))
                    Button(role: .destructive) { confirmDelete = true } label: {
                        Image(systemName: "trash")
                    }
                    .help(languageManager.tr("delete_profile"))
                    .accessibilityLabel(languageManager.tr("delete_profile"))
                    .disabled(originalName == nil || isActiveProfile)
                }
                if let profile = config.profiles.first(where: { $0.name == originalName }) {
                    HStack {
                        ProfileServerLabel(
                            host: profile.host, port: profile.port, milliseconds: profile.hostLatencyMs
                        )
                        Spacer()
                        if profile.name == config.selectedProfileName {
                            HStack(spacing: 4) {
                                VaultStatusIcon(kind: .passed, size: 20)
                                Text(languageManager.tr("profile_active"))
                                    .font(.callout.weight(.semibold))
                            }
                            .foregroundStyle(VaultTheme.primary)
                            .accessibilityElement(children: .combine)
                            .accessibilityLabel(languageManager.tr("used_for_connection"))
                        }
                    }
                }
            }
            Section(languageManager.tr("connection")) {
                profileField("profile_name", readOnly: isActiveProfile) {
                    TextField(languageManager.tr("profile_name"), text: $draft.name)
                        .disabled(isActiveProfile)
                }
                profileField("server_section") {
                    TextField(languageManager.tr("server_section"), text: $draft.host, prompt: Text("vpn.example.com"))
                        .autocorrectionDisabled()
                }
                profileField("port") {
                    TextField(languageManager.tr("port"), text: $draft.port)
                }
                profileField("password") {
                    Group {
                        if revealsPassword {
                            TextField(languageManager.tr("password"), text: $draft.password)
                        } else {
                            SecureField(languageManager.tr("password"), text: $draft.password)
                        }
                    }
                    .focused($passwordFocused)
                    let title = languageManager.tr(revealsPassword ? "hide_password" : "show_password")
                    Button {
                        revealsPassword.toggle()
                        passwordFocused = true
                    } label: {
                        Image(systemName: revealsPassword ? "eye.slash" : "eye")
                            .frame(width: 28, height: 28)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(VaultTheme.textSecondary)
                    .help(title)
                    .accessibilityLabel(title)
                }
                profileField("mtu") {
                    TextField(languageManager.tr("mtu"), text: $draft.mtu, prompt: Text("1280–1427"))
                }
            }
            Section(languageManager.tr("dns_servers")) {
                profileField("dns_ipv4_servers") {
                    TextField(languageManager.tr("dns_ipv4_servers"), text: $draft.dnsIpv4, prompt: Text("1.1.1.1, 8.8.8.8"))
                        .autocorrectionDisabled()
                }
                profileField("dns_ipv6_servers") {
                    TextField(languageManager.tr("dns_ipv6_servers"), text: $draft.dnsIpv6, prompt: Text("2001:4860:4860::8888, 2001:4860:4860::8844"))
                        .autocorrectionDisabled()
                }
                Text(languageManager.tr("dns_defaults_help"))
                    .font(.callout).foregroundStyle(VaultTheme.textSecondary)
            }
            if config.canRetryPassword(for: originalName) {
                let error = config.passwordStorageError
                Section {
                    if let error { Text(languageManager.tr(error)).foregroundStyle(.red) }
                    Button(languageManager.tr("retry")) {
                        let password = config.retryPasswordStorage(for: originalName)
                        if let error, config.passwordStorageError == nil, feedback == error { feedback = nil }
                        if let password {
                            if draft.password == savedDraft.password { draft.password = password }
                            savedDraft.password = password
                        }
                    }
                }
            }
        }
    }

    private var status: some View {
        Group {
            Section {
                if appData.vpnStatus == .connected || appData.isRecovering {
                    let addresses = appData.assignedIp.parsedIPv4AndIPv6()
                    if let ipv4 = addresses.ipv4 { addressRow("IPv4", ipv4) }
                    if let ipv6 = addresses.ipv6 { addressRow("IPv6", ipv6) }
                    if addresses.ipv4 == nil && addresses.ipv6 == nil {
                        Text(languageManager.tr("waiting_addresses"))
                            .foregroundStyle(.secondary)
                    }
                } else {
                    Text(languageManager.tr("addresses_after"))
                        .foregroundStyle(.secondary)
                }
            } header: {
                Text(languageManager.tr("tunnel_addresses"))
            } footer: {
                Text(languageManager.tr("addresses_change"))
            }
            Section(languageManager.tr("device_id")) {
                HStack {
                    Text(config.id).font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    copyButton(config.id)
                }
            }
        }
    }

    private var general: some View {
        Group {
            Section(languageManager.tr("startup")) {
                Toggle(languageManager.tr("macos_launch_login"), isOn: Binding(
                    get: { preferences.launchAtLogin }, set: { preferences.setLaunchAtLogin($0) }
                ))
                Toggle(languageManager.tr("auto_connect"), isOn: $preferences.autoConnect)
            }
            Section {
                Toggle(languageManager.tr("macos_show_dock"), isOn: $preferences.showInDock)
                Picker(languageManager.tr("language"), selection: $languageManager.language) {
                    ForEach(AppLanguage.allCases) { language in
                        Text(language.displayName).tag(language)
                    }
                }
            } header: {
                Text(languageManager.tr("appearance"))
            } footer: {
                Text(languageManager.tr("macos_window_close_hint"))
                    .font(.callout)
                    .foregroundStyle(VaultTheme.textSecondary)
            }
        }
        .toggleStyle(.switch)
    }

    private func copyButton(_ value: String) -> some View {
        Button(languageManager.tr("copy")) { copy(value) }
            .buttonStyle(VaultSecondaryButtonStyle())
            .frame(width: 72)
    }

    private func addressRow(_ family: String, _ value: String) -> some View {
        HStack {
            Text(family).foregroundStyle(.secondary).frame(width: 45, alignment: .leading)
            Text(value).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
            Spacer()
            copyButton(value)
        }
    }

    private func requestEdit(_ target: EditTarget) {
        if case .profile(let name) = target, name == originalName { return }
        guard dirty else {
            load(target)
            return
        }
        pendingTarget = target
        confirmDiscard = true
    }

    private func load(_ target: EditTarget) {
        switch target {
        case .new:
            originalName = nil
            draft = ConnectionDraft()
        case .profile(let name):
            originalName = name
            draft = config.draft(for: name)
        }
        savedDraft = draft
        feedback = nil
        isError = false
    }

    private func save() {
        feedback = nil
        isError = true
        if let originalName, draft.normalized.name != originalName, isActiveProfile {
            feedback = "error_profile_in_use"
            return
        }
        if let error = config.saveProfile(draft, originalName: originalName) {
            feedback = error
            return
        }
        let name = draft.normalized.name
        originalName = name
        draft = config.draft(for: name)
        savedDraft = draft
        isError = false
        feedback = "saved_changes"
    }

    private func deleteProfile() {
        guard let originalName else { return }
        if isActiveProfile {
            feedback = "error_profile_in_use"
            isError = true
            return
        }
        config.deleteProfile(originalName)
        load(config.selectedProfileName.map(EditTarget.profile) ?? .new)
    }

    private func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}

private extension MacosConfigureView {
    func profileField<Content: View>(
        _ key: String, readOnly: Bool = false, @ViewBuilder content: () -> Content
    ) -> some View {
        HStack(spacing: 12) {
            Text(languageManager.tr(key))
                .frame(width: 104, alignment: .leading)
                .accessibilityHidden(true)
            HStack(spacing: 4) { content() }
                .labelsHidden()
                .textFieldStyle(.plain)
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: VaultTheme.controlHeight)
                .background(readOnly ? VaultTheme.surfaceMuted : VaultTheme.fieldSurface,
                            in: RoundedRectangle(cornerRadius: 7))
                .overlay {
                    RoundedRectangle(cornerRadius: 7)
                        .strokeBorder(readOnly ? Color.clear : VaultTheme.fieldOutline)
                        .allowsHitTesting(false)
                }
        }
        .listRowInsets(EdgeInsets(top: 5, leading: 10, bottom: 5, trailing: 10))
    }
}

struct MacosWelcomeView: View {
    @EnvironmentObject var languageManager: LanguageManager
    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            HStack(spacing: 12) {
                MacosAppIcon(size: 40)
                Text(languageManager.tr("app_name")).font(.title2.weight(.semibold))
            }
            Text(languageManager.tr("get_started")).font(.headline)
            VStack(alignment: .leading, spacing: 14) {
                step("1", "configure_server_title", "configure_server_detail")
                step("2", "status_authorize", "macos_approve_vpn_detail")
                step("3", "status_connect", "macos_menu_guide")
            }
            HStack {
                Spacer()
                Button(languageManager.tr("configure_server_title")) {
                    WindowManager.shared.showWindow(withIdentifier: "configure")
                }.buttonStyle(.borderedProminent)
            }
        }
        .frame(minWidth: 504, maxWidth: .infinity, alignment: .leading)
        .padding(28)
    }

    private func step(_ number: String, _ title: String, _ detail: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Text(number).font(.headline).frame(width: 25, height: 25)
                .background(.blue.opacity(0.1), in: Circle()).foregroundStyle(.blue)
            VStack(alignment: .leading, spacing: 3) {
                Text(languageManager.tr(title)).font(.body.weight(.medium))
                Text(languageManager.tr(detail)).font(.body).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
#endif

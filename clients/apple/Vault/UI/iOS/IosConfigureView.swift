import SwiftUI
import VaultCore

#if os(iOS)
struct IosConfigureView: View {
    let vpnManager: VpnManager
    var opensNewProfile: Binding<Bool> = .constant(false)
    @EnvironmentObject var appData: AppData
    @EnvironmentObject var config: VaultConfig
    @EnvironmentObject var languageManager: LanguageManager

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .caption) private var fieldLabelSize = 12.0
    @ScaledMetric(relativeTo: .body) private var fieldTextSize = 16.0
    @State private var pageWidth: CGFloat = .infinity
    @State private var advanced = false
    @State private var isSecured = true
    @FocusState private var passwordFocused: Bool
    @State private var draft = ConnectionDraft()
    @State private var loadedPassword = ""
    @State private var originalName: String?
    @State private var isEditing = false
    @State private var feedback: String?
    @State private var confirmDelete = false
    @State private var pendingProfileSwitch: String?

    private var validationError: String? { draft.validationError() }
    private var canSwitchProfile: Bool {
        appData.vpnStatus == .disconnected || appData.vpnStatus == .connected
    }

    private var isActiveProfile: Bool {
        originalName.map { vpnManager.isProfileActive($0) } ?? false
    }

    private func edit(_ name: String?) {
        originalName = name
        draft = name.map { config.draft(for: $0) } ?? ConnectionDraft()
        loadedPassword = draft.password
        feedback = nil
        isSecured = true
        isEditing = true
    }

    private func save() {
        IosKeyboardDismissal.dismiss()
        if let originalName, draft.normalized.name != originalName, vpnManager.isProfileActive(originalName) {
            feedback = "error_profile_in_use"
            return
        }
        if let error = config.saveProfile(draft, originalName: originalName) {
            feedback = error
            return
        }
        isEditing = false
        feedback = nil
    }

    var body: some View {
        profileList
        .vaultScreenBackground()
        .toolbar(.hidden, for: .navigationBar)
        .onGeometryChange(for: CGFloat.self, of: { $0.size.width }) { pageWidth = $0 }
        .navigationDestination(isPresented: $isEditing) {
            editor
                .vaultScreenBackground()
                .navigationTitle(languageManager.tr("profile_details"))
                .navigationBarTitleDisplayMode(.inline)
                .toolbar(.visible, for: .navigationBar)
                .toolbar(.hidden, for: .tabBar)
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button(languageManager.tr("save_description"), action: save)
                            .disabled(validationError != nil)
                    }
                }
        }
        .onChange(of: opensNewProfile.wrappedValue, initial: true) { _, open in
            guard open else { return }
            opensNewProfile.wrappedValue = false
            edit(nil)
        }
        .confirmationDialog(
            languageManager.tr("delete_profile_title"),
            isPresented: $confirmDelete,
            titleVisibility: .visible
        ) {
            Button(languageManager.tr("delete_action"), role: .destructive) {
                if let originalName {
                    if vpnManager.isProfileActive(originalName) {
                        feedback = "error_profile_in_use"
                        return
                    }
                    config.deleteProfile(originalName)
                }
                isEditing = false
            }
            Button(languageManager.tr("cancel_description"), role: .cancel) {}
        } message: {
            if let originalName {
                Text(languageManager.tr("delete_profile_confirmation", originalName))
            }
        }
        .onChange(of: canSwitchProfile) { _, available in
            if !available { pendingProfileSwitch = nil }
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
                    guard canSwitchProfile else { return }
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

    private var profileList: some View {
        ScrollView {
            VStack(spacing: 16) {
                HStack(alignment: .center, spacing: 12) {
                    VaultPageHeader(
                        title: languageManager.tr("nav_configure"),
                        subtitle: languageManager.tr("configure_page_subtitle")
                    )
                    Button { edit(nil) } label: {
                        VaultIconTile(systemName: "plus", size: 48)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(languageManager.tr("add_profile"))
                }

                if config.profiles.isEmpty {
                    Button { edit(nil) } label: {
                        VStack(spacing: 12) {
                            VaultIconTile(systemName: "plus", size: 52)
                            Text(languageManager.tr("add_profile_empty"))
                                .font(.system(size: 13))
                                .foregroundStyle(VaultTheme.textSecondary)
                                .multilineTextAlignment(.center)
                        }
                        .frame(maxWidth: .infinity)
                        .vaultCard(padding: 28)
                    }
                    .buttonStyle(.plain)
                } else {
                    VStack(spacing: 12) {
                        ForEach(config.profiles, id: \VaultProfile.name) { profile in
                            profileRow(profile)
                        }
                    }
                }

                VStack(alignment: .leading, spacing: 12) {
                    Text(languageManager.tr("preferences"))
                        .font(.system(size: 13, weight: .bold))
                        .foregroundStyle(VaultTheme.textPrimary)
                    HStack(spacing: 14) {
                        Image(systemName: "globe")
                            .font(.system(size: 20, weight: .medium))
                            .foregroundStyle(VaultTheme.textSecondary)
                            .frame(width: 40)
                            .accessibilityHidden(true)
                        Text(languageManager.tr("language"))
                            .font(.system(size: 15, weight: .medium))
                        Spacer()
                        Picker(languageManager.tr("language"), selection: $languageManager.language) {
                            ForEach(AppLanguage.allCases) { language in
                                Text(language.displayName).tag(language)
                            }
                        }
                        .labelsHidden()
                        .tint(VaultTheme.textSecondary)
                    }
                    .vaultCard()
                }

                VaultInfoCallout(
                    title: languageManager.tr("save_before_connecting"),
                    detail: languageManager.tr("save_before_connecting_detail")
                )
            }
            .padding(.horizontal, pageWidth <= 360 ? 16 : 20)
            .padding(.bottom, 20)
        }
    }

    private func profileRow(_ profile: VaultProfile) -> some View {
        let selected = config.selectedProfileName == profile.name
        let layout = dynamicTypeSize.isAccessibilitySize || pageWidth <= 360
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(spacing: 12))
        return layout {
            Button { edit(profile.name) } label: {
                HStack(spacing: 12) {
                    Image(systemName: "server.rack")
                        .font(.system(size: 20, weight: .medium))
                        .foregroundStyle(VaultTheme.textSecondary)
                        .frame(width: 36)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 5) {
                        HStack(spacing: 4) {
                            Text(profile.name)
                                .font(.headline)
                                .foregroundStyle(VaultTheme.textPrimary)
                            Image(systemName: "chevron.right")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(VaultTheme.textSecondary)
                                .accessibilityHidden(true)
                        }
                        ProfileServerLabel(
                            host: profile.host, port: profile.port, milliseconds: profile.hostLatencyMs
                        )
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 0)
                }
            }
            .buttonStyle(.plain)
            if selected {
                VStack(spacing: 4) {
                    VaultStatusIcon(kind: .passed, size: 24)
                        .foregroundStyle(VaultTheme.primary)
                    Text(languageManager.tr("profile_active"))
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(VaultTheme.primary)
                }
                .accessibilityElement(children: .combine)
                .accessibilityLabel(languageManager.tr("used_for_connection"))
            } else if canSwitchProfile {
                Button {
                    guard canSwitchProfile else { return }
                    if appData.vpnStatus == .disconnected || profile.name == vpnManager.activeProfileName {
                        config.selectProfile(profile.name)
                    } else {
                        pendingProfileSwitch = profile.name
                    }
                } label: {
                    Text(languageManager.tr("use_profile"))
                        .padding(.horizontal, 14)
                }
                .buttonStyle(VaultSecondaryButtonStyle())
                .fixedSize(horizontal: true, vertical: false)
            }
        }
        .vaultCard(padding: 16, fill: selected ? VaultTheme.indigoSoft : VaultTheme.surface)
        .overlay {
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(selected ? VaultTheme.primary.opacity(0.45) : Color.clear, lineWidth: 1)
        }
    }

    private var editor: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(spacing: 16) {
                    VaultSection(languageManager.tr("basic_information")) {
                        field(languageManager.tr("profile_name")) {
                            TextField(languageManager.tr("profile_name"), text: $draft.name)
                                .autocorrectionDisabled()
                                .disabled(isActiveProfile)
                        }
                        field(languageManager.tr("device_id"), readOnly: true) {
                            // Constrain the line width without inserting characters into copied IDs.
                            let font = UIFont.monospacedSystemFont(ofSize: fieldTextSize, weight: .regular)
                            let half = String(config.id.prefix((config.id.count + 1) / 2))
                            let width = ceil((half as NSString).size(withAttributes: [.font: font]).width)
                            ViewThatFits(in: .horizontal) {
                                Text(config.id).fixedSize(horizontal: true, vertical: true)
                                Text(config.id)
                                    .frame(maxWidth: width, alignment: .leading)
                            }
                            .font(.system(size: fieldTextSize, design: .monospaced))
                            .textSelection(.enabled)
                        }
                    }

                    VaultSection(languageManager.tr("server_section")) {
                        field(languageManager.tr("server_host")) {
                            TextField(languageManager.tr("server_host"), text: $draft.host)
                                .autocorrectionDisabled().textInputAutocapitalization(.never)
                        }
                        field(languageManager.tr("port")) {
                            TextField(languageManager.tr("port"), text: Binding(
                                get: { draft.port },
                                set: { draft.port = String($0.filter { $0.isASCII && $0.isNumber }) }
                            ))
                            .keyboardType(.numberPad).autocorrectionDisabled()
                        }
                        field(languageManager.tr("password")) {
                            Group {
                                if isSecured {
                                    SecureField(languageManager.tr("password"), text: $draft.password)
                                } else {
                                    TextField(languageManager.tr("password"), text: $draft.password)
                                        .autocorrectionDisabled()
                                }
                            }
                            .textInputAutocapitalization(.never)
                            .focused($passwordFocused)
                            .padding(.trailing, 40)
                        }
                        .overlay(alignment: .trailing) {
                            Button {
                                isSecured.toggle()
                                passwordFocused = true
                            } label: {
                                Image(systemName: isSecured ? "eye.slash" : "eye")
                                    .frame(width: 44, height: 44)
                                    .contentShape(Rectangle())
                            }
                            .padding(.trailing, 4)
                            .foregroundStyle(VaultTheme.textSecondary)
                            .accessibilityLabel(languageManager.tr(isSecured ? "show_password" : "hide_password"))
                        }
                    }

                    VaultSection("DNS") {
                        field(languageManager.tr("dns_ipv4_servers")) {
                            TextField(languageManager.tr("dns_ipv4_servers"), text: $draft.dnsIpv4)
                                .autocorrectionDisabled().textInputAutocapitalization(.never)
                        }
                        field(languageManager.tr("dns_ipv6_servers")) {
                            TextField(languageManager.tr("dns_ipv6_servers"), text: $draft.dnsIpv6)
                                .autocorrectionDisabled().textInputAutocapitalization(.never)
                        }
                        Text(languageManager.tr("dns_defaults_help"))
                            .font(.system(size: 12)).foregroundStyle(VaultTheme.textSecondary)
                    }

                    DisclosureGroup(isExpanded: $advanced) {
                        field(languageManager.tr("mtu")) {
                            TextField(languageManager.tr("mtu"), text: $draft.mtu)
                                .keyboardType(.numberPad).autocorrectionDisabled()
                        }
                    } label: {
                        HStack {
                            Text(languageManager.tr("advanced_settings")).font(.subheadline.bold())
                            Spacer()
                            if !draft.mtu.isEmpty { Text("MTU " + draft.mtu).font(.caption) }
                        }
                        .foregroundStyle(VaultTheme.textPrimary)
                        .frame(minHeight: 44)
                    }
                    .vaultCard()
                    .onAppear { advanced = !SettingsValidation.isValidMTU(draft.mtu) }

                    if let feedback {
                        message(languageManager.tr(feedback), error: true)
                    } else if let validationError, originalName != nil || draft != ConnectionDraft() {
                        message(languageManager.tr(validationError), error: true)
                    }
                    if config.canRetryPassword(for: originalName) {
                        let error = config.passwordStorageError
                        VStack(alignment: .leading, spacing: 12) {
                            if let error { message(languageManager.tr(error), error: true) }
                            Button(languageManager.tr("retry")) {
                                let password = config.retryPasswordStorage(for: originalName)
                                if let error, config.passwordStorageError == nil, feedback == error { feedback = nil }
                                if let password {
                                    if draft.password == loadedPassword { draft.password = password }
                                    loadedPassword = password
                                }
                            }
                            .buttonStyle(VaultSecondaryButtonStyle())
                        }
                    }
                    if originalName != nil {
                        Button(languageManager.tr("delete_profile"), role: .destructive) {
                            IosKeyboardDismissal.dismiss()
                            confirmDelete = true
                        }
                        .font(.subheadline.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .foregroundStyle(VaultTheme.danger)
                        .background(VaultTheme.surfaceMuted, in: RoundedRectangle(cornerRadius: 14))
                        .buttonStyle(.plain)
                        .disabled(isActiveProfile)
                    }
                    Text(languageManager.tr("save_before_connecting"))
                        .font(.system(size: 12))
                        .foregroundStyle(VaultTheme.textSecondary)
                        .frame(maxWidth: .infinity)
                }
                .padding(.horizontal, pageWidth <= 360 ? 16 : 20)
                .padding(.bottom, 20)
            }
            .scrollDismissesKeyboard(.interactively)
            .onSubmit { IosKeyboardDismissal.dismiss() }
        }
    }

    private func field<Content: View>(
        _ title: String,
        readOnly: Bool = false,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.system(size: fieldLabelSize))
                .foregroundStyle(VaultTheme.textSecondary)
            content()
                .font(.system(size: fieldTextSize))
                .foregroundStyle(VaultTheme.textPrimary)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
        .background(
            readOnly ? VaultTheme.surfaceMuted : VaultTheme.fieldSurface,
            in: RoundedRectangle(cornerRadius: 12, style: .continuous)
        )
        .overlay {
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(readOnly ? Color.clear : VaultTheme.fieldOutline)
                .allowsHitTesting(false)
        }
    }

    private func message(_ text: String, error: Bool) -> some View {
        Text(text)
            .font(.system(size: 12))
            .foregroundStyle(error ? VaultTheme.danger : VaultTheme.textSecondary)
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
    }
}
#endif

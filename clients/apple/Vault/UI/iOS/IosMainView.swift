import SwiftUI

#if os(iOS)
private enum IosTab: CaseIterable {
    case status, configure, diagnostics, about

    var titleKey: String {
        switch self {
        case .status: "nav_status"
        case .configure: "nav_configure"
        case .diagnostics: "nav_diagnostics"
        case .about: "nav_about"
        }
    }

    var icon: String {
        switch self {
        case .status: "VaultTabStatus"
        case .configure: "VaultTabConfigure"
        case .diagnostics: "VaultTabDiagnostics"
        case .about: "VaultTabAbout"
        }
    }
}

struct IosMainView: View {
    var vpnManager: VpnManager
    @State private var selectedTab = IosTab.status
    @State private var opensNewProfile = false
    @EnvironmentObject var appData: AppData
    @EnvironmentObject var languageManager: LanguageManager

    var body: some View {
        TabView(selection: $selectedTab) {
            ForEach(IosTab.allCases, id: \.self) { tab in
                NavigationStack {
                    tabContent(tab)
                }
                .tabItem { Label(languageManager.tr(tab.titleKey), image: tab.icon) }
                .tag(tab)
            }
        }
        .background(IosKeyboardDismissal().allowsHitTesting(false))
        .onChange(of: selectedTab) { _, _ in IosKeyboardDismissal.dismiss() }
        .tint(VaultTheme.primary)
        .alert(
            languageManager.tr("server_missing"),
            isPresented: $appData.showConfigureGuide
        ) {
            Button(languageManager.tr("nav_configure")) { selectedTab = .configure }
            Button(languageManager.tr("cancel_description"), role: .cancel) {}
        } message: {
            Text(languageManager.tr("configure_hint"))
        }
    }

    @ViewBuilder
    private func tabContent(_ tab: IosTab) -> some View {
        switch tab {
        case .status:
            IosStatusView(vpnManager: vpnManager) {
                opensNewProfile = true
                selectedTab = .configure
            }
        case .configure:
            IosConfigureView(vpnManager: vpnManager, opensNewProfile: $opensNewProfile)
        case .diagnostics:
            IosDiagnosticsView(vpnManager: vpnManager)
        case .about:
            IosAboutView()
        }
    }
}

#Preview {
    let config = VaultConfig()
    let appData = AppData()
    let vpnManager = VpnManager(config: config, appData: appData)
    IosMainView(vpnManager: vpnManager)
        .environmentObject(appData)
        .environmentObject(config)
        .environmentObject(LanguageManager.shared)
}
#endif

import SwiftUI

#if os(iOS)
struct IosAboutView: View {
    @EnvironmentObject var languageManager: LanguageManager

    private var appIcon: UIImage? {
        let icons = Bundle.main.infoDictionary?["CFBundleIcons"] as? [String: Any]
        let primary = icons?["CFBundlePrimaryIcon"] as? [String: Any]
        let names = primary?["CFBundleIconFiles"] as? [String] ?? []
        return names.reversed().compactMap { UIImage(named: $0) }.first
    }

    var body: some View {
        VStack(spacing: 0) {
            VaultPageHeader(title: languageManager.tr("nav_about"), subtitle: "")
                .padding(.horizontal, 20)
            GeometryReader { bounds in
                ScrollView {
                    VStack(spacing: 20) {
                        if let icon = appIcon {
                            Image(uiImage: icon)
                                .resizable().scaledToFit().frame(width: 80, height: 80)
                                .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
                                .accessibilityHidden(true)
                        }
                        AboutContent()
                    }
                    .padding(20)
                    .frame(minHeight: bounds.size.height)
                }
                .scrollBounceBehavior(.basedOnSize)
            }
        }
        .vaultScreenBackground()
        .navigationBarHidden(true)
    }
}
#endif

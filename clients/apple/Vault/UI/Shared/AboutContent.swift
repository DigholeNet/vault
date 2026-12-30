// SPDX-License-Identifier: MIT
import Foundation
import SwiftUI

struct AboutContent: View {
    @EnvironmentObject private var languageManager: LanguageManager
    #if os(macOS)
    private let brandFont = Font.title.weight(.semibold)
    private let descriptionFont = Font.body
    private let detailFont = Font.body
    #else
    @ScaledMetric(relativeTo: .title) private var titleSize = 26.0
    private var brandFont: Font { .system(size: titleSize, weight: .bold) }
    @ScaledMetric(relativeTo: .body) private var descriptionSize = 14.0
    private var descriptionFont: Font { .system(size: descriptionSize) }
    private let detailFont = Font.footnote
    #endif

    private static let repository = URL(string: "https://github.com/DigholeNet/vault")!

    var body: some View {
        VStack(spacing: 0) {
            Text(languageManager.tr("app_name"))
                .font(brandFont)
                .foregroundStyle(VaultTheme.textPrimary)
            Text(languageManager.tr(
                "version_about_format",
                Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "unknown",
                Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "0"
            ))
            .font(detailFont)
            .foregroundStyle(VaultTheme.textSecondary)
            .padding(.top, 12)

            Text(languageManager.tr("about_description"))
                .font(descriptionFont)
                .foregroundStyle(VaultTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 22)

            Link(destination: Self.repository) {
                Text(verbatim: Self.repository.absoluteString)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(minHeight: VaultTheme.controlHeight)
                    .contentShape(Rectangle())
            }
            .padding(.top, 12)

            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    license
                    Text(verbatim: "·").foregroundStyle(VaultTheme.textPrimary).accessibilityHidden(true)
                    privacy
                }
                .fixedSize(horizontal: true, vertical: false)
                VStack(spacing: 0) {
                    license
                    privacy
                }
            }

            Text(languageManager.tr("copyright"))
                .foregroundStyle(VaultTheme.textSecondary)
                .padding(.top, 6)
        }
        .font(detailFont)
        .tint(VaultTheme.primary)
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
    }

    private var license: some View {
        Link(languageManager.tr("license_link"), destination: Self.repository.appendingPathComponent("blob/main/LICENSE"))
            .frame(minHeight: VaultTheme.controlHeight)
    }

    private var privacy: some View {
        Link(languageManager.tr("privacy_link"), destination: Self.repository.appendingPathComponent("blob/main/PRIVACY.md"))
            .frame(minHeight: VaultTheme.controlHeight)
    }
}

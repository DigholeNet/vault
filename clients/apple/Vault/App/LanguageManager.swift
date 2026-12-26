// SPDX-License-Identifier: MIT
import SwiftUI

enum AppLanguage: String, CaseIterable, Identifiable {
    case system, en
    case zhHans = "zh-Hans"
    case zhHant = "zh-Hant"
    case japanese = "ja"
    case spanish = "es"

    var id: String { rawValue }

    var nativeName: String {
        return makeBundle()?.localizedString(forKey: "language_native", value: rawValue, table: nil) ?? rawValue
    }

    static func matching(_ preferences: [String]) -> Self {
        for tag in preferences {
            let language = Locale.Language(identifier: tag)
            switch language.languageCode?.identifier {
            case "zh": return language.script?.identifier == "Hant" ? .zhHant : .zhHans
            case "en": return .en
            case "es": return .spanish
            case "ja": return .japanese
            default: continue
            }
        }
        return .en
    }

    fileprivate func makeBundle() -> Bundle? {
        guard let path = Bundle.main.path(forResource: rawValue, ofType: "lproj") else { return nil }
        return Bundle(path: path)
    }
}

final class LanguageManager: ObservableObject {
    static let shared = LanguageManager()
    private static let defaultsKey = "appLanguage"
    private let defaults: UserDefaults
    private let english = AppLanguage.en.makeBundle()
    private var bundle: Bundle?
    private(set) var locale: Locale

    @Published var language: AppLanguage {
        didSet {
            defaults.set(language.rawValue, forKey: Self.defaultsKey)
            let resolved = language == .system ? AppLanguage.matching(Locale.preferredLanguages) : language
            bundle = resolved.makeBundle()
            locale = Locale(identifier: resolved.rawValue)
        }
    }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        // Remove the legacy restart-based override before reading system preferences.
        defaults.removeObject(forKey: "AppleLanguages")
        let saved = defaults.string(forKey: Self.defaultsKey) ?? ""
        let selected = AppLanguage(rawValue: saved) ?? (["zh", "zh_TW"].contains(saved) ? .matching([saved]) : .system)
        let resolved = selected == .system ? AppLanguage.matching(Locale.preferredLanguages) : selected
        language = selected
        bundle = resolved.makeBundle()
        locale = Locale(identifier: resolved.rawValue)
    }

    func tr(_ key: String) -> String {
        let fallback = english?.localizedString(forKey: key, value: key, table: nil) ?? key
        return bundle?.localizedString(forKey: key, value: fallback, table: nil) ?? fallback
    }

    func tr(_ key: String, _ args: CVarArg...) -> String {
        String(format: tr(key), locale: locale, arguments: args)
    }
}

struct LanguagePicker: View {
    @EnvironmentObject private var manager: LanguageManager

    var body: some View {
        Picker(manager.tr("language"), selection: $manager.language) {
            Text(verbatim: manager.tr("language_system")).tag(AppLanguage.system)
            ForEach(AppLanguage.allCases.filter { $0 != .system }) { language in
                Text(verbatim: language.nativeName).tag(language)
            }
        }
        .id(manager.language)
    }
}

struct AppLocalization: ViewModifier {
    @ObservedObject private var manager = LanguageManager.shared

    func body(content: Content) -> some View {
        content.environmentObject(manager).environment(\.locale, manager.locale)
    }
}

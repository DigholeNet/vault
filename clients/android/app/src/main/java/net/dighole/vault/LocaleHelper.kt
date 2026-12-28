// SPDX-License-Identifier: MIT
package net.dighole.vault

import android.content.Context
import android.content.res.Configuration
import android.os.LocaleList
import androidx.core.app.LocaleManagerCompat
import net.dighole.vault.VaultVpnService.Companion.PREFS_NAME
import java.util.Locale

object LocaleHelper {
    private const val LANGUAGE_KEY = "app_language"

    const val LANGUAGE_SYSTEM = "system"
    const val LANGUAGE_ENGLISH = "en"
    const val LANGUAGE_CHINESE = "zh-Hans"
    const val LANGUAGE_CHINESE_TW = "zh-Hant"
    const val LANGUAGE_JAPANESE = "ja"
    const val LANGUAGE_SPANISH = "es"

    /**
     * Set application locale to specific language.
     * Use LANGUAGE_SYSTEM to follow system default.
     */
    fun setLocale(context: Context, languageCode: String): Context {
        saveLanguage(context, languageCode)
        return updateResources(context, languageCode)
    }

    /**
     * Get saved language setting, defaults to system language.
     */
    fun getSavedLanguage(context: Context): String {
        val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        return when (val saved = prefs.getString(LANGUAGE_KEY, LANGUAGE_SYSTEM)) {
            "zh" -> LANGUAGE_CHINESE
            "zh_TW" -> LANGUAGE_CHINESE_TW
            LANGUAGE_ENGLISH, LANGUAGE_CHINESE, LANGUAGE_CHINESE_TW, LANGUAGE_JAPANESE, LANGUAGE_SPANISH -> saved
            else -> LANGUAGE_SYSTEM
        }
    }

    private fun saveLanguage(context: Context, languageCode: String) {
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putString(LANGUAGE_KEY, languageCode)
            .apply()
    }

    private fun updateResources(context: Context, languageCode: String): Context {
        val tag = if (languageCode == LANGUAGE_SYSTEM) {
            val system = LocaleManagerCompat.getSystemLocales(context)
            (0 until system.size()).firstNotNullOfOrNull { system[it]?.let(::supportedTag) } ?: LANGUAGE_ENGLISH
        } else {
            languageCode
        }
        val locale = Locale.forLanguageTag(tag)

        // Do NOT call Locale.setDefault(locale) — it mutates global JVM state,
        // is not thread-safe, and can interfere with third-party libraries.
        // Locale is applied per-Context via createConfigurationContext().

        val config = Configuration(context.resources.configuration)
        config.setLocales(LocaleList(locale))
        return context.createConfigurationContext(config)
    }

    internal fun supportedTag(locale: Locale): String? = when (locale.language) {
        "zh" -> when {
            locale.script == "Hans" -> LANGUAGE_CHINESE
            locale.script == "Hant" || locale.country in setOf("TW", "HK", "MO") -> LANGUAGE_CHINESE_TW
            else -> LANGUAGE_CHINESE
        }
        LANGUAGE_ENGLISH, LANGUAGE_JAPANESE, LANGUAGE_SPANISH -> locale.language
        else -> null
    }

    /**
     * Apply saved locale or system default.
     * Called from BaseActivity.attachBaseContext before inflating localized views.
     */
    fun applySavedLocale(context: Context): Context {
        val language = getSavedLanguage(context)
        return updateResources(context, language)
    }

    fun getLanguageDisplayName(context: Context, languageCode: String): String {
        return when (languageCode) {
            LANGUAGE_SYSTEM -> context.getString(R.string.language_system)
            LANGUAGE_ENGLISH, LANGUAGE_CHINESE, LANGUAGE_CHINESE_TW, LANGUAGE_JAPANESE, LANGUAGE_SPANISH ->
                updateResources(context, languageCode).getString(R.string.language_native)
            else -> languageCode
        }
    }

}

// SPDX-License-Identifier: MIT
package net.dighole.vault

import android.content.Context
import android.text.SpannableString
import android.text.Spanned
import android.text.style.BackgroundColorSpan
import android.text.style.ForegroundColorSpan
import java.util.regex.Pattern

private const val MAX_MARKS = 1000
private val severity = Pattern.compile("""(?m)^\[[^\]\n]+] \[(WARNING|WARN|ERROR)]""")

internal fun Context.styledLogs(content: String, query: String): CharSequence {
    val result = SpannableString(content)
    val levels = severity.matcher(content)
    while (levels.find()) {
        val color = if (levels.group(1) == "ERROR") R.color.vault_danger else R.color.vault_diagnostic_warning
        result.setSpan(
            ForegroundColorSpan(getColor(color)), levels.start(1), levels.end(1),
            Spanned.SPAN_EXCLUSIVE_EXCLUSIVE
        )
    }
    if (query.isNotEmpty()) {
        val tint = getColor(R.color.vault_indigo_soft)
        var start = 0
        for (mark in 0 until MAX_MARKS) {
            val index = content.indexOf(query, start, ignoreCase = true)
            if (index < 0) break
            start = index + query.length
            result.setSpan(BackgroundColorSpan(tint), index, start, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
    }
    return result
}

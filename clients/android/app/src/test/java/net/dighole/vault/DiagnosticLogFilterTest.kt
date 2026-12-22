// SPDX-License-Identifier: MIT
package net.dighole.vault

import org.junit.Assert.assertEquals
import org.junit.Test

class DiagnosticLogFilterTest {
    @Test fun searchPreservesMatchingRecordsAndOrder() {
        val logs = "one HTTPS\ntwo DNS\nthree https"
        assertEquals(logs, filterDiagnosticLogs(logs, ""))
        assertEquals("one HTTPS\nthree https", filterDiagnosticLogs(logs, "https"))
        assertEquals("", filterDiagnosticLogs(logs, "missing"))
    }

    @Test fun literalSearchReturnsEachLineOnce() {
        assertEquals("[a] [A]\n[A]", filterDiagnosticLogs("[a] [A]\na\n[A]", "[A]"))
    }

    @Test fun largeLogKeepsAllRecordsInOrder() {
        val logs = (1..16000).joinToString("\n") { "entry $it" }
        val blocks = logBlocks(logs)
        assertEquals(250, blocks.size)
        assertEquals(logs, blocks.joinToString("\n"))
        assertEquals(emptyList<String>(), logBlocks(""))
    }

    @Test fun recordsMoveIntactToNextBlockWhenTheyFit() {
        val lines = listOf("a".repeat(8100), "b".repeat(150))
        assertEquals(lines, logBlocks(lines.joinToString("\n")))
    }

    @Test fun oversizedLineKeepsUnicodeCharactersIntact() {
        val prefix = "x".repeat(8191)
        assertEquals(listOf(prefix, "🔍end"), logBlocks(prefix + "🔍end"))
    }

    @Test fun sourceUsesTagAndCombinesWithLiteralSearch() {
        val app = "[time] [INFO] [Diagnostics] HTTPS [rust]"
        val vpn = "[time] [INFO] [VaultVpnService] connected"
        val core = "[time] [WARN] [rust] HTTPS timeout"
        val logs = listOf(app, vpn, core).joinToString("\n")
        assertEquals(app, filterDiagnosticLogs(logs, "", LogSource.APP))
        assertEquals("$vpn\n$core", filterDiagnosticLogs(logs, "", LogSource.TUNNEL))
        assertEquals(core, filterDiagnosticLogs(logs, "https", LogSource.TUNNEL))
        assertEquals("", filterDiagnosticLogs(logs, "connected", LogSource.APP))
        assertEquals(logs, filterDiagnosticLogs(logs, "", LogSource.ALL))
    }
}

// SPDX-License-Identifier: MIT
package net.dighole.vault

import net.dighole.vaultcore.uniffi.DiagnosticSnapshot
import net.dighole.vaultcore.uniffi.DiagnosticState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DiagnosticsStateTest {
    @Test fun routeProblem() {
        val snapshot = DiagnosticSnapshot(
            sessionId = 1uL, domains = emptyList(), running = false, cancelled = false,
            activeStage = null, state = DiagnosticState.INCOMPLETE, durationMs = 1uL,
            plannedChecks = emptyList(), checks = emptyList(), probes = emptyList(),
            routeIssues = emptyList(), routeUnavailable = emptyList(), domainStates = emptyList()
        )
        val state = DiagnosticsState(snapshot = snapshot)
        assertNull(state.routeProblem)
        snapshot.routeUnavailable = listOf("No live route")
        assertEquals(RouteProblem.UNAVAILABLE, state.routeProblem)
        snapshot.routeIssues = listOf("Unexpected interface")
        assertEquals(RouteProblem.MISMATCH, state.routeProblem)
        assertNull(state.copy(running = true).routeProblem)
        assertNull(state.copy(cancellationRequested = true).routeProblem)
    }
}

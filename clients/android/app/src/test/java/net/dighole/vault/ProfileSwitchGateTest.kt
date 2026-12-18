// SPDX-License-Identifier: MIT
package net.dighole.vault

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ProfileSwitchGateTest {
    @Test
    fun latestRequestWins() {
        val gate = ProfileSwitchGate<String>()
        assertTrue(gate.begin("second"))
        assertFalse(gate.begin("third"))
        assertTrue(gate.closing)
        assertEquals("third", gate.complete(success = true))
        assertFalse(gate.closing)
        assertNull(gate.complete(success = true))
    }

    @Test
    fun disconnectReplacesQueuedSwitch() {
        val gate = ProfileSwitchGate<String>()
        assertTrue(gate.begin("second"))
        assertFalse(gate.begin(null))
        assertTrue(gate.closing)
        assertNull(gate.complete(success = true))
        assertFalse(gate.closing)
    }

    @Test
    fun reconnectWaitsForDisconnect() {
        val gate = ProfileSwitchGate<String>()
        assertTrue(gate.begin(null))
        assertFalse(gate.begin("next"))
        assertEquals("next", gate.complete(success = true))
    }

    @Test
    fun failedCloseDropsLatestSwitch() {
        val gate = ProfileSwitchGate<String>()
        gate.begin("second")
        gate.begin("third")
        assertNull(gate.complete(success = false))
        assertFalse(gate.closing)
        assertNull(gate.complete(success = true))
        assertTrue(gate.begin("retry"))
        assertEquals("retry", gate.complete(success = true))
    }

    @Test
    fun cancelDropsRequest() {
        val gate = ProfileSwitchGate<String>()
        gate.begin("second")
        gate.cancel()
        assertFalse(gate.closing)
        assertNull(gate.complete(success = true))
        assertTrue(gate.begin("third"))
    }
}

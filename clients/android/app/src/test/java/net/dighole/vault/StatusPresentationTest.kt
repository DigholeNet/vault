package net.dighole.vault

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Locale

class StatusPresentationTest {
    @Test fun supportedLanguageTags() {
        assertEquals("zh-Hant", LocaleHelper.supportedTag(Locale.forLanguageTag("zh-HK")))
        assertEquals("zh-Hans", LocaleHelper.supportedTag(Locale.forLanguageTag("zh-Hans-TW")))
        assertEquals("zh-Hant", LocaleHelper.supportedTag(Locale.forLanguageTag("zh-Hant-CN")))
        assertEquals("es", LocaleHelper.supportedTag(Locale.forLanguageTag("es-MX")))
        assertNull(LocaleHelper.supportedTag(Locale.FRENCH))
    }

    @Test fun durationPastOneDay() {
        assertEquals("00:00:00", StatusPresentation.duration(-1))
        assertEquals("00:00:09", StatusPresentation.duration(9999))
        assertEquals("01:01:01", StatusPresentation.duration(3661000))
        assertEquals("25:00:00", StatusPresentation.duration(90000000))
    }

    @Test fun trafficFormatting() {
        assertEquals("0.00 B", StatusPresentation.bytes(0))
        assertEquals("1.00 KB", StatusPresentation.bytes(1024))
        assertEquals("1.50 MB", StatusPresentation.bytes(1572864))
        assertEquals("1.00 TB", StatusPresentation.bytes(1099511627776))
    }

    @Test fun clockAcrossReconnects() {
        val clock = ConnectionClock()
        assertNull(clock.startedAt)
        assertEquals(1000L, clock.connected(1000))
        assertEquals(1000L, clock.connected(9000))
        clock.disconnected()
        assertNull(clock.startedAt)
        assertEquals(10000L, clock.connected(10000))
    }

    private val connected = VpnStatusEvent.Connected("192.0.2.1", "2001:db8::1", "198.51.100.20")

    @Test fun disconnectFeedbackOnlyExtendsSuccessfulCloses() {
        val closing = VpnUiState().applying(connected).applying(VpnStatusEvent.Disconnecting)
        assertTrue(closing.showDisconnecting(VpnStatusEvent.Disconnecting, false))
        val stopped = closing.applying(VpnStatusEvent.Disconnected)
        assertTrue(stopped.showDisconnecting(VpnStatusEvent.Disconnected, true))
        assertFalse(stopped.showDisconnecting(VpnStatusEvent.Disconnected, false))
        assertFalse(stopped.showDisconnecting(VpnStatusEvent.Error("failed"), true))
        assertFalse(stopped.showDisconnecting(VpnStatusEvent.Connecting, true))
    }

    @Test fun disconnectFailureRequiresAcknowledgment() {
        val failed = VpnUiState().applying(connected)
            .applying(VpnStatusEvent.Disconnecting)
            .applying(VpnStatusEvent.DisconnectFailed)
        assertTrue(failed.disconnectFailed)
        assertFalse(failed.isConnected)
        assertFalse(failed.isConnecting)
        assertFalse(failed.isDisconnecting)
        assertEquals(failed, VpnUiState().applying(VpnStatusEvent.DisconnectFailed))
        assertEquals(VpnUiState(), failed.applying(VpnStatusEvent.Disconnected))
        assertFalse(failed.applying(VpnStatusEvent.Error("connection")).disconnectFailed)
    }

    @Test fun connectRequiresSecondTapAfterAcknowledgment() {
        val failure = VpnStatusEvent.DisconnectFailed
        val state = VpnUiState().applying(failure)
        assertEquals(VpnAction.ACKNOWLEDGE, state.toggleAction(failure, true, false))
        val events = mutableListOf<VpnStatusEvent>()
        failure.acknowledgeDisconnectFailure { events.add(it) }
        assertEquals(listOf(VpnStatusEvent.Disconnected), events)
        val idle = state.applying(events.single())
        assertEquals(VpnAction.CONNECT, idle.toggleAction(events.single(), true, false))
        assertEquals(VpnAction.ADD_PROFILE, idle.toggleAction(events.single(), false, false))
    }

    @Test fun recreatedScreenRestoresFailureUntilAcknowledged() {
        val cached = VpnStatusEvent.DisconnectFailed
        assertEquals(VpnAction.NONE, VpnUiState().toggleAction(cached, true, false))
        for (profiles in listOf(null, false, true)) {
            val screen = VpnUiState().applying(cached)
            assertFalse(screen.showDisconnecting(cached, feedbackActive = true))
            assertEquals(VpnAction.ACKNOWLEDGE, screen.toggleAction(cached, profiles, false))
        }
        val restored = VpnUiState().applying(VpnStatusEvent.Disconnected)
        assertFalse(restored.disconnectFailed)
    }

    @Test fun staleAcknowledgmentPreservesNewerSessionOrError() {
        val oldScreen = VpnUiState().applying(VpnStatusEvent.DisconnectFailed)
        for (latest in listOf(connected, VpnStatusEvent.Connecting, VpnStatusEvent.Error("new"), VpnStatusEvent.Disconnected)) {
            assertEquals(VpnAction.ACKNOWLEDGE, oldScreen.toggleAction(latest, true, false))
            latest.acknowledgeDisconnectFailure { error("Unexpected state change to $it") }
        }
    }

    @Test fun acknowledgmentDoesNotReplayQueuedProfile() {
        val gate = ProfileSwitchGate<String>()
        assertTrue(gate.begin("Work"))
        assertFalse(gate.begin("Home"))
        assertNull(gate.complete(success = false))
        VpnStatusEvent.DisconnectFailed.acknowledgeDisconnectFailure {
            assertEquals(VpnStatusEvent.Disconnected, it)
        }
        assertTrue(gate.begin(null))
        assertNull(gate.complete(success = true))
        assertFalse(gate.closing)
    }

    @Test fun connecting() {
        val live = VpnUiState().applying(connected).applying(VpnStatusEvent.Connecting)
        assertEquals(VpnUiState().applying(VpnStatusEvent.Connecting), live)
        assertTrue(live.isConnecting)
        assertFalse(live.isConnected)
        assertEquals("", live.ipv4)
        assertEquals("", live.ipv6)
        assertEquals("", live.publicIp)
        assertEquals(live, live.applying(VpnStatusEvent.TrafficStats(0, 0, 0, 0)))
    }

    @Test fun cancelled() {
        val state = VpnUiState().applying(VpnStatusEvent.Connecting)
        assertEquals(VpnUiState(), state.applying(VpnStatusEvent.Disconnected))
        assertEquals(VpnUiState(), state.applying(VpnStatusEvent.Error("failed")))
    }

    @Test fun stateRestore() {
        val live = VpnUiState(isConnecting = true).applying(connected)
        val restored = VpnUiState().applying(connected)
        assertEquals(restored, live)
        assertTrue(live.isConnected)
        assertFalse(live.isConnecting)
        assertEquals(connected.ipv4, live.ipv4)
        assertEquals(connected.ipv6, live.ipv6)
        assertEquals(connected.publicIp, live.publicIp)
    }

    @Test fun reconnectState() {
        val state = VpnUiState().applying(connected).applying(VpnStatusEvent.Reconnecting)
        assertTrue(state.isConnected)
        assertTrue(state.isConnecting)
        assertEquals(connected.ipv4, state.ipv4)
        assertEquals(connected.ipv6, state.ipv6)
        assertEquals(connected.publicIp, state.publicIp)
        assertEquals(VpnUiState().applying(connected), state.applying(connected))
    }

    @Test fun clearedState() {
        val state = VpnUiState().applying(connected).applying(VpnStatusEvent.Reconnecting)
        assertEquals(VpnUiState(), state.applying(VpnStatusEvent.Disconnected))
        assertEquals(VpnUiState(), state.applying(VpnStatusEvent.Error("failed")))
    }

    @Test fun pendingPermission() {
        val pending = VpnUiState(isConnecting = true)
        assertEquals(pending, pending.applying(VpnStatusEvent.TrafficStats(1, 2, 3, 4)))
    }
}

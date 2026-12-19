// SPDX-License-Identifier: MIT
package net.dighole.vault

/**
 * Sealed class representing VPN status events emitted by [VaultVpnService]
 * and consumed by UI components (e.g. [StatusFragment]).
 */
sealed class VpnStatusEvent {
    data object Connecting : VpnStatusEvent()
    data class Connected(val ipv4: String, val ipv6: String, val publicIp: String) : VpnStatusEvent()
    data object Reconnecting : VpnStatusEvent()
    data object Disconnecting : VpnStatusEvent()
    data object DisconnectFailed : VpnStatusEvent()
    data object Disconnected : VpnStatusEvent()
    data class Error(val message: String?, val messageResId: Int? = null) : VpnStatusEvent()
    data class TrafficStats(
        val bytesSent: Long,
        val bytesReceived: Long,
        val sendSpeed: Long,
        val receiveSpeed: Long,
        val packetsSent: Long = 0,
        val packetsReceived: Long = 0
    ) : VpnStatusEvent()
}

internal val VpnStatusEvent?.blocksProfileSwitch: Boolean
    get() = this == VpnStatusEvent.Connecting ||
        this == VpnStatusEvent.Reconnecting || this == VpnStatusEvent.Disconnecting

// A delayed tap from the previous screen must not overwrite a newer session.
internal fun VpnStatusEvent?.acknowledgeDisconnectFailure(emit: (VpnStatusEvent) -> Unit) {
    if (this == VpnStatusEvent.DisconnectFailed) emit(VpnStatusEvent.Disconnected)
}

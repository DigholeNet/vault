import Combine
import Foundation
import VaultCore

class AppData: ObservableObject {
    static let vpnPermissionError = "System permission is required to connect."

    var needsVPNPermission: Bool {
        vpnStatus == .disconnected && connectionError == Self.vpnPermissionError
    }

    var canToggleConnection: Bool { vpnStatus != .disconnecting || disconnectFailed }
    @Published var vpnStatus: VpnStatus = VpnStatus.disconnected
    /// Set when the user tries to connect without server configuration;
    /// the UI should guide them to the configure page.
    @Published var showConfigureGuide: Bool = false

    @Published var assignedIp = ""
    @Published var publicIp = ""
    @Published var runningProfileName: String?
    @Published var requestedProfileName: String?
    @Published var switchingProfileName: String?
    @Published var connectedSince: Date?

    private enum Failure {
        case connection(String)
        case disconnect
    }

    @Published private var failure: Failure?

    var connectionError: String? {
        get {
            switch failure {
            case .connection(let message): message
            case .disconnect: "Unable to disconnect. Please try again."
            case nil: nil
            }
        }
        set { failure = newValue.map(Failure.connection) }
    }

    var disconnectFailed: Bool {
        if case .disconnect = failure { return true }
        return false
    }

    func reportDisconnectFailure() {
        failure = .disconnect
    }

    @Published var isRecovering = false

    // Packet statistics (total)
    @Published var packetsSent: UInt64 = 0
    @Published var packetsReceived: UInt64 = 0
    @Published var bytesSent: UInt64 = 0
    @Published var bytesReceived: UInt64 = 0

    // Byte rates (per second)
    @Published var bytesSentPerSecond: UInt64 = 0
    @Published var bytesReceivedPerSecond: UInt64 = 0

    private var previousStats: PacketStats.Stats = .zero
    private var providerSession: String?
    /// Accumulates totals from previous provider sessions within one visible
    /// "on" period. The provider zeroes its counters when the extension
    /// restarts (watchdog/crash + On-Demand restart can do this without a
    /// user-visible disconnect); without the base, the displayed totals
    /// would go backwards.
    private var statsBase = (
        packetsSent: UInt64(0), packetsReceived: UInt64(0),
        bytesSent: UInt64(0), bytesReceived: UInt64(0)
    )

    /// Reset the visible connection period; the provider owns raw counters.
    func resetStats() {
        assignedIp = ""
        publicIp = ""
        runningProfileName = nil
        providerSession = nil
        statsBase = (0, 0, 0, 0)
        previousStats = .zero
        // Clear the displayed counters too: the session ended, so showing
        // its final totals as if they were current would mislead.
        packetsSent = 0
        packetsReceived = 0
        bytesSent = 0
        bytesReceived = 0
        bytesSentPerSecond = 0
        bytesReceivedPerSecond = 0
    }

    private func applyProfileStatus(_ status: ProviderStatus) {
        guard let profileName = status.profileName else { return }
        runningProfileName = profileName
        if requestedProfileName == profileName { requestedProfileName = nil }
        if switchingProfileName == profileName { switchingProfileName = nil }
    }

    func applyStatus(_ status: ProviderStatus) {
        if assignedIp != status.ip { assignedIp = status.ip }
        let publicIp = status.publicIp ?? ""
        if self.publicIp != publicIp { self.publicIp = publicIp }
        applyProfileStatus(status)
        let stats = status.stats
        let restarted = providerSession != nil && status.session != nil && providerSession != status.session
        providerSession = status.session
        // Byte rates come straight from the Rust core's own speed calculation.
        if bytesSentPerSecond != stats.bytesSentPerSecond { bytesSentPerSecond = stats.bytesSentPerSecond }
        if bytesReceivedPerSecond != stats.bytesReceivedPerSecond { bytesReceivedPerSecond = stats.bytesReceivedPerSecond }

        // On a counter regression (extension restarted mid-session), fold
        // the lost counts into statsBase so the displayed totals never go
        // backwards while the tunnel stays up.
        if restarted || stats.packetsSent < previousStats.packetsSent {
            statsBase.packetsSent += previousStats.packetsSent
        }
        if restarted || stats.packetsReceived < previousStats.packetsReceived {
            statsBase.packetsReceived += previousStats.packetsReceived
        }
        if restarted || stats.bytesSent < previousStats.bytesSent {
            statsBase.bytesSent += previousStats.bytesSent
        }
        if restarted || stats.bytesReceived < previousStats.bytesReceived {
            statsBase.bytesReceived += previousStats.bytesReceived
        }

        updateTotals(stats)
        previousStats = stats
    }

    private func updateTotals(_ stats: PacketStats.Stats) {
        let nextPacketsSent = statsBase.packetsSent + stats.packetsSent
        let nextPacketsReceived = statsBase.packetsReceived + stats.packetsReceived
        let nextBytesSent = statsBase.bytesSent + stats.bytesSent
        let nextBytesReceived = statsBase.bytesReceived + stats.bytesReceived
        if packetsSent != nextPacketsSent { packetsSent = nextPacketsSent }
        if packetsReceived != nextPacketsReceived { packetsReceived = nextPacketsReceived }
        if bytesSent != nextBytesSent { bytesSent = nextBytesSent }
        if bytesReceived != nextBytesReceived { bytesReceived = nextBytesReceived }
    }
}

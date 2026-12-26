// SPDX-License-Identifier: MIT
import Foundation
import VaultCore

enum ConnectionAction {
    case connect, disconnect, configure

    init(status: VpnStatus, configured: Bool) {
        self = status != .disconnected ? .disconnect : (configured ? .connect : .configure)
    }
}

extension VpnManager {
    func toggleConnection(showConfiguration: () -> Void) {
        guard appData.canToggleConnection else { return }
        // Even a down tunnel can still need its on-demand preferences cleared.
        if appData.disconnectFailed {
            disconnect()
            return
        }
        #if os(macOS)
        let configured = !config.host.isEmpty && !config.password.isEmpty
        #else
        let configured = !config.profiles.isEmpty
        #endif
        switch ConnectionAction(status: vpnStatus, configured: configured) {
        case .disconnect: disconnect()
        case .configure: showConfiguration()
        case .connect: connect()
        }
    }
}

#if os(macOS)
extension AppData {
    var connectionActionTitle: String {
        if disconnectFailed { return "retry_disconnect" }
        switch vpnStatus {
        case .connected: return "status_disconnect"
        case .connecting: return isRecovering ? "status_disconnect" : "status_cancel_connection"
        case .disconnecting: return "status_disconnecting"
        case .disconnected:
            if needsVPNPermission { return "status_authorize" }
            return connectionError == nil ? "status_connect" : "retry"
        }
    }
}
#endif

extension String {
    /// Splits a supernode-assigned address string ("ipv4" or "ipv4/ipv6")
    /// into its parts; empty parts become nil.
    func parsedIPv4AndIPv6() -> (ipv4: String?, ipv6: String?) {
        guard !self.isEmpty else { return (nil, nil) }

        let components = self.split(separator: "/", omittingEmptySubsequences: false)
        let ipv4 = !components.isEmpty ? String(components[0]).trimmingCharacters(in: .whitespaces) : nil
        let ipv6 = components.count > 1 ? String(components[1]).trimmingCharacters(in: .whitespaces) : nil

        return (
            ipv4?.isEmpty == false ? ipv4 : nil,
            ipv6?.isEmpty == false ? ipv6 : nil
        )
    }
}

// SPDX-License-Identifier: MIT
import Foundation

// MARK: - Network settings application

/// Main-queue-owned serialization of asynchronous OS settings applications.
/// Only a successful completion changes the configuration visible to readers.
public struct TunnelSettingsState {
    public struct Update: Equatable, Sendable {
        public let revision: UInt64
        public let pathGeneration: UInt64
        public let configuration: TunnelConfiguration
    }

    private var committed: Update?
    public var applied: TunnelConfiguration? { committed?.configuration }
    public var generation: UInt64 { committed?.revision ?? 0 }
    private var sequence: UInt64 = 0
    private var applying: Update?
    private var invalidatedThrough: UInt64 = 0
    private var pending: (configuration: TunnelConfiguration, pathGeneration: UInt64)?
    public var isApplying: Bool { applying != nil || pending != nil }
    /// The OS call still in progress, including one invalidated by cleanup.
    public var outstanding: Update? { applying }
    /// Only a successful application for this path can confirm transport setup.
    /// A same-path MTU refresh leaves the existing network usable.
    public func readyNetwork(for pathGeneration: UInt64) -> TunnelConfiguration? {
        guard let committed, committed.pathGeneration == pathGeneration else { return nil }
        if let applying, applying.pathGeneration != pathGeneration ||
            !applying.configuration.hasSameNetwork(as: committed.configuration) { return nil }
        return committed.configuration
    }

    public var latestMTU: Int? {
        if let pending { return pending.configuration.mtu }
        if let applying, applying.revision > invalidatedThrough { return applying.configuration.mtu }
        return applied?.mtu
    }

    public init() {}

    /// Identical DNS and routes must be registered again on a new physical path.
    public mutating func enqueue(_ configuration: TunnelConfiguration, pathGeneration: UInt64 = 0) -> Update? {
        if let applying {
            let covered = applying.revision > invalidatedThrough && applying.pathGeneration == pathGeneration
                && applying.configuration == configuration
            pending = covered ? nil : (configuration, pathGeneration)
            return nil
        }
        guard committed?.pathGeneration != pathGeneration || configuration != applied else { return nil }
        sequence &+= 1
        let update = Update(revision: sequence, pathGeneration: pathGeneration, configuration: configuration)
        applying = update
        return update
    }

    /// Restore exclusions before the handshake, even if the server IP did not change.
    public mutating func prepareRoutes(_ addresses: [String], pathGeneration: UInt64, mtu: Int) -> Update? {
        guard let applied, committed?.pathGeneration != pathGeneration ||
            applied.serverCandidates != addresses else { return nil }
        let configuration = TunnelConfiguration(
            ipv4: applied.ipv4, mask: applied.mask, ipv6: applied.ipv6,
            prefix: applied.prefix, mtu: mtu, dns: applied.dns, serverCandidates: addresses
        )
        return enqueue(configuration, pathGeneration: pathGeneration)
    }

    /// Refresh a live tunnel without replacing newer addresses or DNS queued for application.
    public mutating func updateMTU(_ mtu: Int) -> Update? {
        guard let committed else { return nil }
        let current = pending?.configuration ?? applying?.configuration ?? committed.configuration
        let path = pending?.pathGeneration ?? applying?.pathGeneration ?? committed.pathGeneration
        return enqueue(TunnelConfiguration(
            ipv4: current.ipv4, mask: current.mask, ipv6: current.ipv6,
            prefix: current.prefix, mtu: mtu, dns: current.dns, serverCandidates: current.serverCandidates
        ), pathGeneration: path)
    }

    /// Always release the OS request slot, even for a discarded session.
    /// False means callers must not publish the result or handle its error;
    /// they may drain next() for a waiting replacement session.
    public mutating func complete(_ update: Update, succeeded: Bool) -> Bool {
        guard applying == update else { return false }
        applying = nil
        guard update.revision > invalidatedThrough else { return false }
        if succeeded {
            committed = update
        }
        return true
    }

    public mutating func next() -> Update? {
        guard applying == nil, let pending else { return nil }
        self.pending = nil
        return enqueue(pending.configuration, pathGeneration: pending.pathGeneration)
    }

    public mutating func reset() {
        // Reset logical state without pretending the outstanding OS call was
        // cancelled. A replacement must wait for its completion before starting.
        invalidatedThrough = sequence
        pending = nil
        committed = nil
    }
}

/// The resolver and the provider race to finish a single route preparation.
public final class RoutePreparationRequest<Path: Sendable>: @unchecked Sendable {
    public let path: Path
    public let addresses: [String]
    private let semaphore = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var result: Bool?

    public init(path: Path, addresses: [String]) {
        self.path = path
        self.addresses = addresses
    }

    public var isPending: Bool { lock.withLock { result == nil } }

    public func finish(_ succeeded: Bool) {
        lock.withLock {
            guard result == nil else { return }
            result = succeeded
            semaphore.signal()
        }
    }

    public func wait() -> Bool {
        if semaphore.wait(timeout: .now() + 3) == .timedOut {
            finish(false)
        }
        return lock.withLock { result == true }
    }
}

// MARK: - Startup completion ownership

/// Owns the completions for one (possibly repeated) tunnel start. Access only on the provider's main queue.
public final class PendingStart {
    private var completions: [(Error?) -> Void]

    public init(completion: @escaping (Error?) -> Void) {
        self.completions = [completion]
    }

    public var isPending: Bool { !completions.isEmpty }

    @discardableResult
    public func appendCompletion(_ completion: @escaping (Error?) -> Void) -> Bool {
        guard isPending else { return false }
        completions.append(completion)
        return true
    }

    /// Claim completion before performing any success or failure side effects.
    public func takeCompletion() -> ((Error?) -> Void)? {
        guard isPending else { return nil }
        let callbacks = completions
        completions.removeAll()
        return { error in callbacks.forEach { $0(error) } }
    }
}

// MARK: - Traffic session ownership

extension PacketStats {
    /// Owns the identity and counters together. Ending a session invalidates
    /// queued status reads; cancellation tokens never identify traffic totals.
    public struct Session {
        private var id: String?
        private var stats: Stats = .zero

        public init() {}

        public mutating func begin() {
            id = UUID().uuidString
            stats = .zero
        }

        public mutating func end() {
            id = nil
            stats = .zero
        }

        public mutating func update(_ stats: Stats) {
            guard id != nil else { return }
            self.stats = stats
        }

        public func status(ip: String, publicIp: String? = nil, profileName: String? = nil) -> ProviderStatus? {
            guard let id else { return nil }
            return ProviderStatus(
                ip: ip, stats: stats, session: id, publicIp: publicIp, profileName: profileName
            )
        }
    }
}

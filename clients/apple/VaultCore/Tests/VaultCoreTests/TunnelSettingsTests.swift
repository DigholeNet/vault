// SPDX-License-Identifier: MIT
import Testing
@testable import VaultCore

private func configuration(_ ip: String, mtu: Int = 1427, dns: [String] = []) -> TunnelConfiguration {
    TunnelConfiguration(ipv4: ip, mask: "255.255.255.0", ipv6: "fd00::2", prefix: 64, mtu: mtu, dns: dns)
}

@Test func settingsCommit() throws {
    var state = TunnelSettingsState()
    let initial = configuration("10.0.0.2")
    let updateRequest = state.enqueue(initial)
    let update = try #require(updateRequest)
    #expect(state.applied == nil)
    #expect(state.isApplying)
    #expect(state.complete(update, succeeded: true) == true)
    #expect(state.applied == initial)
    #expect(state.generation == update.revision)
    #expect(!state.isApplying)
    #expect(state.enqueue(initial) == nil)
}

@Test func settingsForcedReapply() throws {
    var state = TunnelSettingsState()
    let initial = configuration("10.0.0.2")
    let firstRequest = state.enqueue(initial)
    let first = try #require(firstRequest)
    #expect(state.complete(first, succeeded: true) == true)
    #expect(state.enqueue(initial) == nil)
    // An interface switch reapplies the identical configuration so the OS
    // re-registers DNS and routes, and the tunnel stays ready throughout.
    let forcedRequest = state.enqueue(initial, force: true)
    let forced = try #require(forcedRequest)
    #expect(forced.revision > first.revision)
    #expect(state.readyNetwork == initial)
    #expect(state.complete(forced, succeeded: true) == true)
    #expect(state.applied == initial)
    #expect(state.generation == forced.revision)
    // An identical in-flight update already covers a forced request.
    let thirdRequest = state.enqueue(initial, force: true)
    let third = try #require(thirdRequest)
    #expect(state.enqueue(initial, force: true) == nil)
    #expect(state.next() == nil)
    #expect(state.complete(third, succeeded: true) == true)
}

@Test func settingsFailure() throws {
    var state = TunnelSettingsState()
    let initial = configuration("10.0.0.2")
    let firstRequest = state.enqueue(initial)
    let first = try #require(firstRequest)
    #expect(state.complete(first, succeeded: true) == true)
    let changedRequest = state.enqueue(configuration("10.0.0.3"))
    let changed = try #require(changedRequest)
    #expect(state.readyNetwork == nil)
    #expect(state.complete(changed, succeeded: false) == true)
    #expect(state.applied == initial)
    #expect(state.generation == first.revision)
}

@Test func settingsOrder() throws {
    var state = TunnelSettingsState()
    let firstRequest = state.enqueue(configuration("10.0.0.2"))
    let first = try #require(firstRequest)
    #expect(state.enqueue(configuration("10.0.0.3")) == nil)
    let latest = configuration("10.0.0.4")
    #expect(state.enqueue(latest) == nil)
    #expect(state.next() == nil)
    #expect(state.complete(first, succeeded: true) == true)
    let nextRequest = state.next()
    let next = try #require(nextRequest)
    #expect(next.configuration == latest)
    #expect(state.complete(next, succeeded: true) == true)
    #expect(!state.isApplying)
    #expect(state.applied == latest)
}

@Test func settingsRestart() throws {
    // Both success and failure from the discarded OS request must release
    // the slot without publishing old state or failing the replacement.
    for succeeded in [true, false] {
        var state = TunnelSettingsState()
        let firstRequest = state.enqueue(configuration("10.0.0.2"))
        let first = try #require(firstRequest)
        state.reset()
        #expect(state.isApplying)
        #expect(state.enqueue(configuration("10.0.0.3")) == nil)
        #expect(state.next() == nil)
        #expect(state.complete(first, succeeded: succeeded) == false)
        #expect(state.applied == nil)
        #expect(state.generation == 0)
        let replacementRequest = state.next()
        let replacement = try #require(replacementRequest)
        #expect(replacement.configuration.ipv4 == "10.0.0.3")
        // Duplicate old completions cannot release the replacement's slot.
        #expect(state.complete(first, succeeded: true) == false)
        #expect(state.next() == nil)
        #expect(state.complete(replacement, succeeded: true) == true)
        #expect(state.applied == replacement.configuration)
    }
}

@Test func settingsStoppedReply() throws {
    var state = TunnelSettingsState()
    let firstRequest = state.enqueue(configuration("10.0.0.2"))
    let first = try #require(firstRequest)
    state.reset()
    #expect(state.complete(first, succeeded: true) == false)
    #expect(state.applied == nil)
    #expect(state.next() == nil)
    #expect(!state.isApplying)
}

@Test func settingsSameIpRestart() throws {
    var state = TunnelSettingsState()
    let initial = configuration("10.0.0.2")
    let firstRequest = state.enqueue(initial)
    let first = try #require(firstRequest)
    state.reset()
    // Same IP must still be applied for the new logical session.
    #expect(state.enqueue(initial) == nil)
    #expect(state.complete(first, succeeded: true) == false)
    let nextRequest = state.next()
    let next = try #require(nextRequest)
    #expect(next.revision > first.revision)
    #expect(state.complete(next, succeeded: true) == true)
    #expect(state.applied == initial)
}

@Test func settingsRepeatedReset() throws {
    var state = TunnelSettingsState()
    let firstRequest = state.enqueue(configuration("10.0.0.2"))
    let first = try #require(firstRequest)
    state.reset()
    #expect(state.enqueue(configuration("10.0.0.3")) == nil)
    state.reset()
    #expect(state.enqueue(configuration("10.0.0.4")) == nil)
    #expect(state.complete(first, succeeded: true) == false)
    let nextRequest = state.next()
    let next = try #require(nextRequest)
    #expect(next.configuration.ipv4 == "10.0.0.4")
    #expect(state.complete(next, succeeded: true) == true)
    #expect(state.applied == next.configuration)
}

@Test func settingsHang() throws {
    var state = TunnelSettingsState()
    let request = state.enqueue(configuration("10.0.0.2"))
    let outstanding = try #require(request)
    // Cleanup/retry cannot cancel the OS call. This remains observable so
    // the provider can recycle the process instead of retrying forever.
    for _ in 0 ..< 3 {
        state.reset()
        #expect(state.outstanding == outstanding)
        #expect(state.enqueue(configuration("10.0.0.3")) == nil)
        #expect(state.next() == nil)
    }
    // A late completion removes the reason to recycle the process.
    #expect(state.complete(outstanding, succeeded: false) == false)
    #expect(state.outstanding == nil)
    let replacementRequest = state.next()
    let replacement = try #require(replacementRequest)
    #expect(state.complete(replacement, succeeded: true) == true)
}

@Test func settingsErrorWithPending() throws {
    var state = TunnelSettingsState()
    let request = state.enqueue(configuration("10.0.0.2"))
    let outstanding = try #require(request)
    #expect(state.enqueue(configuration("10.0.0.3")) == nil)
    #expect(state.complete(outstanding, succeeded: false) == true)
    // Queued work alone must not trigger process recycling after an ordinary
    // settings error: there is no unresponsive OS request anymore.
    #expect(state.isApplying)
    #expect(state.outstanding == nil)
}

@Test func dnsRevision() throws {
    var state = TunnelSettingsState()
    let first = TunnelConfiguration(ipv4: "10.0.0.2", mask: "255.255.255.0", ipv6: "", prefix: 0, mtu: 1427, dns: ["1.1.1.1"])
    let second = TunnelConfiguration(ipv4: first.ipv4, mask: first.mask, ipv6: "", prefix: 0, mtu: first.mtu, dns: ["8.8.8.8"])
    #expect(!first.hasSameNetwork(as: second))
    let initialRequest = state.enqueue(first)
    let initial = try #require(initialRequest)
    let committed = state.complete(initial, succeeded: true)
    #expect(committed)
    let updateRequest = state.enqueue(second)
    let update = try #require(updateRequest)
    #expect(state.applied?.dns == first.dns)
    let failed = state.complete(update, succeeded: false)
    #expect(failed)
    #expect(state.applied?.dns == first.dns)
    let retryRequest = state.enqueue(second)
    let retry = try #require(retryRequest)
    let retried = state.complete(retry, succeeded: true)
    #expect(retried)
    #expect(state.applied?.dns == second.dns)
}

@Test func mtuRevision() throws {
    var state = TunnelSettingsState()
    let initialRequest = state.enqueue(configuration("10.0.0.2"))
    let initial = try #require(initialRequest)
    #expect(state.complete(initial, succeeded: true) == true)
    let updateRequest = state.updateMTU(1280)
    let update = try #require(updateRequest)
    #expect(state.applied?.mtu == 1427)
    #expect(state.readyNetwork == initial.configuration)
    #expect(update.configuration == configuration("10.0.0.2", mtu: 1280))
    #expect(state.complete(update, succeeded: true) == true)
    #expect(state.applied?.mtu == 1280)
    #expect(state.updateMTU(1280) == nil)
}

@Test func mtuQueued() throws {
    for hasPending in [false, true] {
        var state = TunnelSettingsState()
        let initialRequest = state.enqueue(configuration("10.0.0.2"))
        let initial = try #require(initialRequest)
        #expect(state.complete(initial, succeeded: true) == true)
        let applyingRequest = state.enqueue(configuration("10.0.0.3", dns: ["1.1.1.1"]))
        let applying = try #require(applyingRequest)
        let latestIP = hasPending ? "10.0.0.4" : "10.0.0.3"
        if hasPending { #expect(state.enqueue(configuration(latestIP, dns: ["1.1.1.1"])) == nil) }
        #expect(state.updateMTU(1280) == nil)
        #expect(state.latestMTU == 1280)
        #expect(state.complete(applying, succeeded: true) == true)
        let nextRequest = state.next()
        let next = try #require(nextRequest)
        #expect(next.configuration == configuration(latestIP, mtu: 1280, dns: ["1.1.1.1"]))
        #expect(applying.configuration.hasSameNetwork(as: next.configuration) == !hasPending)
    }
}

@Test func mtuReset() throws {
    var state = TunnelSettingsState()
    #expect(state.updateMTU(1280) == nil)
    let initialRequest = state.enqueue(configuration("10.0.0.2"))
    let initial = try #require(initialRequest)
    #expect(state.complete(initial, succeeded: true) == true)
    let applyingRequest = state.enqueue(configuration("10.0.0.3"))
    let applying = try #require(applyingRequest)
    state.reset()
    #expect(state.latestMTU == nil)
    #expect(state.updateMTU(1280) == nil)
    #expect(state.complete(applying, succeeded: true) == false)
    #expect(state.next() == nil)
    #expect(state.applied == nil)
}

@Test func candidateRoutes() throws {
    var state = TunnelSettingsState()
    let previous = TunnelConfiguration(
        ipv4: "10.0.0.2", mask: "255.255.255.0", ipv6: "", prefix: 0, mtu: 1427,
        serverCandidates: ["192.0.2.1"]
    )
    let replacement = TunnelConfiguration(
        ipv4: "10.0.0.2", mask: "255.255.255.0", ipv6: "", prefix: 0, mtu: 1427,
        serverCandidates: ["2001:db8::1"]
    )
    let initial = state.enqueue(previous)
    let first = try #require(initial)
    let firstApplied = state.complete(first, succeeded: true)
    #expect(firstApplied)
    let queued = state.enqueue(replacement)
    let change = try #require(queued)
    #expect(state.readyNetwork == nil)
    let replacementApplied = state.complete(change, succeeded: true)
    #expect(replacementApplied)
    #expect(state.readyNetwork == replacement)
    let mtuChange = state.updateMTU(1380)
    let mtu = try #require(mtuChange)
    #expect(mtu.configuration.serverCandidates == replacement.serverCandidates)
}

@Test func routeRetryAfterResolverTimeout() throws {
    var state = TunnelSettingsState()
    let oldRoute = configuration("10.0.0.2")
    let newRoute = TunnelConfiguration(
        ipv4: oldRoute.ipv4, mask: oldRoute.mask, ipv6: oldRoute.ipv6, prefix: oldRoute.prefix,
        mtu: oldRoute.mtu, serverCandidates: ["192.0.2.5"]
    )
    let request = state.enqueue(oldRoute)
    let applying = try #require(request)
    // Let the real resolver deadline expire before the OS callback arrives.
    let first = RoutePreparationRequest(path: 1, addresses: oldRoute.serverCandidates)
    #expect(!first.wait())
    first.finish(true)
    #expect(!first.isPending)
    #expect(!first.wait())
    let second = RoutePreparationRequest(path: 2, addresses: newRoute.serverCandidates)
    #expect(state.enqueue(newRoute) == nil)
    #expect(state.next() == nil)
    #expect(state.complete(applying, succeeded: true) == true)
    let retry = state.next()
    let latest = try #require(retry)
    #expect(state.readyNetwork == nil)
    #expect(state.complete(latest, succeeded: true) == true)
    second.finish(true)
    #expect(second.wait())
    #expect(state.readyNetwork == newRoute)
}

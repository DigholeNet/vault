@testable import Vault
import VaultCore
import XCTest

final class DiagnosticsPresentationTests: XCTestCase {
    private func snapshot() -> DiagnosticSnapshot {
        let request = DiagnosticRequest(
            id: 42,
            sessionId: 7,
            stage: .https,
            scope: .tunnel,
            domain: "example.com",
            deadlineMs: 1000,
            operation: .https(address: "192.0.2.1", port: 443)
        )
        let probe = DiagnosticProbe(
            request: request,
            durationMs: 12,
            succeeded: true,
            errorKind: nil,
            detail: "HTTP/1.1 200 OK",
            tlsDurationMs: 0
        )
        let check = DiagnosticCheck(
            stage: .https,
            passed: 1,
            attempted: 1,
            state: .passed,
            durationMs: 12,
            sampleCount: 1
        )
        return DiagnosticSnapshot(
            sessionId: 7,
            domains: ["example.com"],
            running: false,
            cancelled: false,
            activeStage: nil,
            state: .passed,
            durationMs: 12,
            plannedChecks: [.https],
            checks: [check],
            probes: [probe],
            routeIssues: [],
            routeUnavailable: [],
            domainStates: [DiagnosticDomainState(
                domain: "example.com",
                state: .passed
            )]
        )
    }

    @MainActor
    func testCancellationWaitsForCompletionAndPreservesResults() {
        let model = DiagnosticsViewModel()
        let runner = ControlledDiagnosticsRunner()
        let native = snapshot()

        model.run(using: runner)
        runner.progress?(DiagnosticsResult(snapshot: native))
        model.cancel(using: runner)
        model.cancel(using: runner)
        model.run(using: runner)
        XCTAssertEqual(runner.cancelCalls, 1)
        XCTAssertEqual(runner.runCalls, 1)
        XCTAssertTrue(model.running)
        XCTAssertEqual(model.statusTitle, "Cancelling…")

        runner.progress?(DiagnosticsResult(message: "late progress"))
        XCTAssertEqual(model.result?.checks, native.checks)
        runner.finish?(nil)
        XCTAssertFalse(model.running)
        XCTAssertFalse(model.cancelRequested)
        XCTAssertTrue(model.wasCancelled)
        XCTAssertEqual(model.statusTitle, "Checks cancelled")
        XCTAssertEqual(model.result?.checks, native.checks)

        model.run(using: runner)
        XCTAssertEqual(runner.runCalls, 2)
        XCTAssertFalse(model.wasCancelled)
        runner.finish?(DiagnosticsResult(snapshot: native))
        XCTAssertTrue(model.passed)
    }

    func testNativeSnapshotPresentation() throws {
        let native = snapshot()
        let result = DiagnosticsResult(snapshot: native)
        XCTAssertTrue(DiagnosticsPresentation.passed(result))
        XCTAssertEqual(result.summary, "OK")
        XCTAssertEqual(DiagnosticsPresentation.domainState(result, domain: "example.com"), .passed)
        XCTAssertEqual(result.checks, native.checks)
        XCTAssertEqual(DiagnosticsPresentation.visibleChecks(result), ["https"])
        let probe = try XCTUnwrap(result.probes?.first)
        XCTAssertEqual(probe.id, 42)
        XCTAssertEqual(probe.stage, "https")
        XCTAssertEqual(probe.domain, "example.com")
        XCTAssertEqual(probe.displayDetail, "192.0.2.1:443 · HTTP/1.1 200 OK")
        XCTAssertEqual(probe.tlsDurationMs, 0)
        XCTAssertTrue(result.lines.contains { $0.contains("duration=12ms") })
    }

    func testInvalidatedVerdict() {
        let native = snapshot()
        var result = DiagnosticsResult(snapshot: native)
        result.message = "INCOMPLETE - tunnel session changed; run diagnostics again"
        XCTAssertTrue(DiagnosticsPresentation.incomplete(result))
        XCTAssertFalse(DiagnosticsPresentation.passed(result))
        XCTAssertEqual(result.snapshot, native)
        XCTAssertEqual(result.checks, native.checks)
        XCTAssertEqual(result.probes, native.probes)
        XCTAssertFalse(result.lines.isEmpty)
    }

    func testEngineError() {
        let result = DiagnosticsResult(message: "INCOMPLETE - Rust diagnostics: unavailable")
        XCTAssertTrue(DiagnosticsPresentation.incomplete(result))
        XCTAssertNil(result.snapshot)
        XCTAssertTrue(result.lines.isEmpty)
        XCTAssertTrue(result.summary.contains("unavailable"))
    }

    func testResultSummaries() {
        var native = snapshot()
        native.running = true
        XCTAssertEqual(DiagnosticsResult(snapshot: native).summary, "RUNNING")
        native.cancelled = true
        XCTAssertEqual(DiagnosticsResult(snapshot: native).summary, "INCOMPLETE - diagnostics cancelled or tunnel session changed")
        native.running = false
        native.cancelled = false
        native.state = .failed
        native.routeIssues = ["wrong route"]
        let result = DiagnosticsResult(snapshot: native)
        XCTAssertEqual(result.summary, "PROBLEMS FOUND - wrong route")
        XCTAssertTrue(result.lines.contains("[probe] route: wrong route"))
    }

    func testCheckRows() {
        let idle = DiagnosticsPresentation.checkRow("dns", result: nil, running: false)
        XCTAssertFalse(idle.active)
        XCTAssertEqual(idle.resultText, "Not measured")
        XCTAssertNil(idle.durationMs)
        XCTAssertEqual(DiagnosticsPresentation.checkRow("dns", result: nil, running: true).resultText, "Checking")
        XCTAssertEqual(DiagnosticsPresentation.checkRow("https", result: nil, running: true).resultText, "Waiting")

        var native = snapshot()
        native.activeStage = .https
        var row = DiagnosticsPresentation.checkRow("https", result: DiagnosticsResult(snapshot: native), running: true)
        XCTAssertFalse(row.active, "A completed check is not active even before the next progress update")
        XCTAssertEqual(row.state, .passed)
        XCTAssertEqual(row.resultText, "1/1")
        XCTAssertEqual(row.durationMs, 12)

        native.checks[0].durationMs = 0
        row = DiagnosticsPresentation.checkRow("https", result: DiagnosticsResult(snapshot: native), running: false)
        XCTAssertEqual(row.durationMs, 0, "Zero milliseconds is a measured duration")
        native.checks[0].sampleCount = 0
        row = DiagnosticsPresentation.checkRow("https", result: DiagnosticsResult(snapshot: native), running: false)
        XCTAssertNil(row.durationMs)
        native.checks[0].attempted = 0
        row = DiagnosticsPresentation.checkRow("https", result: DiagnosticsResult(snapshot: native), running: false)
        XCTAssertEqual(row.resultText, "Not measured")
        XCTAssertNil(row.durationMs)
    }

    func testRequiredChecksExcludeInformationalPingAndRespectPlanOrder() {
        var native = snapshot()
        native.plannedChecks = [.dns, .https, .application, .ping, .ping6]
        native.checks[0].state = .failed
        native.probes[0].succeeded = false
        native.probes[0].errorKind = .timeout
        let result = DiagnosticsResult(snapshot: native)
        XCTAssertEqual(DiagnosticsPresentation.requiredChecks(result), ["dns", "https", "application"])
        XCTAssertEqual(DiagnosticsPresentation.firstFailure(result), "https")
        XCTAssertEqual(DiagnosticsPresentation.failureReason(result, stage: "https"), "Timed out")
        native.checks[0].stage = .ping
        XCTAssertNil(DiagnosticsPresentation.firstFailure(DiagnosticsResult(snapshot: native)))
    }

    func testRouteProblem() {
        var native = snapshot()
        XCTAssertNil(DiagnosticsPresentation.routeProblem(DiagnosticsResult(snapshot: native)))
        native.routeUnavailable = ["No live route"]
        XCTAssertEqual(DiagnosticsPresentation.routeProblem(DiagnosticsResult(snapshot: native)), .unavailable)
        native.routeIssues = ["Unexpected interface"]
        XCTAssertEqual(DiagnosticsPresentation.routeProblem(DiagnosticsResult(snapshot: native)), .mismatch)
        native.cancelled = true
        XCTAssertNil(DiagnosticsPresentation.routeProblem(DiagnosticsResult(snapshot: native)))
    }

    func testFailedDomain() {
        var native = snapshot()
        func domain() -> String? {
            DiagnosticsPresentation.failedDomain(DiagnosticsResult(snapshot: native), stage: "https")
        }
        XCTAssertNil(domain())
        native.probes[0].succeeded = false
        native.probes.append(native.probes[0])
        XCTAssertEqual(domain(), "example.com")
        native.probes[1].request.domain = "example.org"
        XCTAssertNil(domain())
    }

    func testResultTitles() {
        var result = DiagnosticsResult(snapshot: snapshot())
        XCTAssertEqual(DiagnosticsPresentation.resultTitle(result, running: false), "Connectivity checks passed")
        result.message = "session changed"
        XCTAssertEqual(DiagnosticsPresentation.resultTitle(result, running: false), "Diagnostics incomplete")
        XCTAssertEqual(DiagnosticsPresentation.resultTitle(result, running: true), "Checking connection…")
        var failed = snapshot()
        failed.state = .failed
        XCTAssertEqual(
            DiagnosticsPresentation.resultTitle(DiagnosticsResult(snapshot: failed), running: false),
            "Connectivity issues found"
        )
    }

    func testSessionClockBounds() {
        XCTAssertEqual(DiagnosticsPresentation.connectionDuration(-5), "00:00:00")
        XCTAssertEqual(DiagnosticsPresentation.connectionDuration(1476.9), "00:24:36")
        XCTAssertEqual(DiagnosticsPresentation.connectionDuration(90061), "25:01:01")
    }

    func testLogSearchFilters() {
        let text = "[app] HTTPS ready\n[ne] DNS ready\n[ne] HTTPS failed"
        XCTAssertEqual(DiagnosticsPresentation.filteredLogs(text, source: "ne", search: "https"), "[ne] HTTPS failed")
        XCTAssertEqual(
            DiagnosticsPresentation.filteredLogs(text, source: "all", search: "ready"),
            "[app] HTTPS ready\n[ne] DNS ready"
        )
        XCTAssertTrue(DiagnosticsPresentation.filteredLogs(text, source: "app", search: "DNS").isEmpty)
    }

    func testTunnelLogFilter() {
        let text = "[app] ready\n[ne] start\n[rust] handshake failed\n[rust] PANIC"
        XCTAssertEqual(
            DiagnosticsPresentation.filteredLogs(text, source: "ne", search: ""),
            "[ne] start\n[rust] handshake failed\n[rust] PANIC"
        )
        XCTAssertEqual(DiagnosticsPresentation.filteredLogs(text, source: "ne", search: "HANDSHAKE"), "[rust] handshake failed")
        XCTAssertEqual(DiagnosticsPresentation.filteredLogs(text, source: "app", search: ""), "[app] ready")
    }
}

extension DiagnosticsPresentationTests {
    func testFormatBytes() {
        XCTAssertEqual(PacketStats.formatBytes(0), "0.00 B")
        XCTAssertEqual(PacketStats.formatBytes(1024), "1.00 KB")
        XCTAssertEqual(PacketStats.formatBytes(1536), "1.50 KB")
    }
}


@MainActor
private final class ControlledDiagnosticsRunner: DiagnosticsRunner {
    var progress: ((DiagnosticsResult) -> Void)?
    var finish: ((DiagnosticsResult?) -> Void)?
    var runCalls = 0
    var cancelCalls = 0

    func requestDiagnostics(onProgress: ((DiagnosticsResult) -> Void)?, completion: @escaping (DiagnosticsResult?) -> Void) {
        runCalls += 1
        progress = onProgress
        finish = completion
    }

    func cancelDiagnostics() {
        cancelCalls += 1
    }
}

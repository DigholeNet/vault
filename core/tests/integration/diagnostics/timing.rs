// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn late_response() {
    let mut engine = Engine::new(config(), 0).unwrap();
    let mut now = 0;
    let mut saw_ipv6 = false;
    while let Some(r) = engine.next_request(now).unwrap() {
        if matches!(r.stage, Stage::Dns | Stage::Tcp | Stage::Https) {
            now = r.deadline_ms;
        } else {
            now += 10;
            saw_ipv6 |= r.stage == Stage::Dns6;
        }
        engine.complete(r.id, success(&r), now).unwrap();
    }
    assert!(saw_ipv6);
    let result = engine.snapshot();
    assert_eq!(result.state, State::Incomplete); // downstream IPv4 stages unmeasured
    assert!(
        result
            .probes
            .iter()
            .filter(|p| p.request.stage == Stage::Dns)
            .all(|p| matches!(
                p.observation,
                Observation::Failed(Failure {
                    kind: ErrorKind::Timeout,
                    ..
                })
            ))
    );
    assert!(
        result
            .checks
            .iter()
            .any(|c| c.stage == Stage::Https6 && c.state == State::Passed)
    );
}

#[test]
fn pending_timeout() {
    let mut engine = Engine::new(config(), 0).unwrap();
    let old = engine.next_request(0).unwrap().unwrap();
    let next = engine.next_request(old.deadline_ms).unwrap().unwrap();
    assert_ne!(next.id, old.id);
    assert_eq!(
        engine.complete(old.id, success(&old), old.deadline_ms),
        Err(EngineError::StaleResponse)
    );
    assert!(!engine.snapshot().routes.unavailable.is_empty());
}

#[test]
fn duration_freezes() {
    let mut engine = Engine::new(config(), 0).unwrap();
    let mut now = 0;
    drive(&mut engine, &mut now, success);
    let duration = engine.snapshot().duration_ms;
    assert!(engine.next_request(now + 1000).unwrap().is_none());
    assert_eq!(engine.snapshot().duration_ms, duration);
}

#[test]
fn ipv6_budget() {
    let mut cfg = config();
    cfg.domains = (0..6).map(|n| format!("target{n}.example")).collect();
    let mut engine = Engine::new(cfg, 0).unwrap();
    let mut now = 0;
    let mut ipv6_start = None;
    while let Some(r) = engine.next_request(now).unwrap() {
        let response = if r.stage == Stage::Dns {
            now = r.deadline_ms;
            failed()
        } else {
            if r.stage == Stage::Dns6 {
                ipv6_start.get_or_insert(now);
            }
            now += 10;
            success(&r)
        };
        engine.complete(r.id, response, now).unwrap();
    }
    assert_eq!(ipv6_start, Some(25_010));
    let snapshot = engine.snapshot();
    assert!(
        snapshot
            .checks
            .iter()
            .any(|c| c.stage == Stage::Dns && c.state == State::Incomplete)
    );
    assert!(
        snapshot
            .checks
            .iter()
            .any(|c| c.stage == Stage::Https6 && c.state == State::Passed && c.passed == 6)
    );
}

#[test]
fn application_budget() {
    let mut cfg = config();
    cfg.domains = (0..6).map(|n| format!("target{n}.example")).collect();
    let mut engine = Engine::new(cfg, 0).unwrap();
    let mut now = 0;
    let mut app_requests = 0;
    let mut ping_requests = 0;
    while let Some(r) = engine.next_request(now).unwrap() {
        if r.stage == Stage::Application {
            app_requests += 1;
            now = r.deadline_ms;
        } else {
            ping_requests += usize::from(matches!(r.stage, Stage::Ping | Stage::Ping6));
            now += 10;
        }
        engine.complete(r.id, success(&r), now).unwrap();
    }
    assert_eq!(app_requests, 3);
    assert_eq!(ping_requests, 4);
    assert_eq!(engine.snapshot().state, State::Incomplete);
}

#[test]
fn retry_timing() {
    let mut engine = Engine::new(config(), 0).unwrap();
    let route = engine.next_request(0).unwrap().unwrap();
    engine.complete(route.id, success(&route), 10).unwrap();
    let first = engine.next_request(10).unwrap().unwrap();
    engine.complete(first.id, failed(), 40).unwrap();
    let second = engine.next_request(40).unwrap().unwrap();
    engine.complete(second.id, success(&second), 110).unwrap();
    engine.next_request(110).unwrap();
    let check = &engine.snapshot().checks[0];
    assert_eq!(
        (
            check.passed,
            check.attempted,
            check.sample_count,
            check.duration_ms
        ),
        (1, 1, 2, 50)
    );
}

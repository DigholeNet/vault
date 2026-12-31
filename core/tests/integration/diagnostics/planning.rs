// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn suite_order() {
    let mut engine = Engine::new(config(), 100).unwrap();
    let requests = drive(&mut engine, &mut 100, success);
    assert_eq!(
        requests.iter().map(|r| r.stage).collect::<Vec<_>>(),
        vec![
            Stage::Route,
            Stage::Dns,
            Stage::Tcp,
            Stage::Https,
            Stage::Dns6,
            Stage::Tcp6,
            Stage::Https6,
            Stage::Gateway,
            Stage::Gateway,
            Stage::Gateway,
            Stage::Gateway,
            Stage::Gateway,
            Stage::Gateway,
            Stage::Application,
            Stage::Ping,
            Stage::Ping,
            Stage::Ping6,
            Stage::Ping6
        ]
    );
    for r in &requests {
        assert_eq!(r.session_id, 42);
        match r.stage {
            Stage::Route | Stage::Application | Stage::Ping | Stage::Ping6 => {
                assert_eq!(r.scope, Scope::Application)
            }
            Stage::Gateway => assert_eq!(r.scope, Scope::HostDefault),
            _ => assert_eq!(r.scope, Scope::Tunnel),
        }
        if matches!(r.stage, Stage::Https | Stage::Https6) {
            assert!(matches!(
                r.operation,
                Operation::Https {
                    address: Some(_),
                    ..
                }
            ));
        }
    }
    let result = engine.snapshot();
    assert!(!result.running);
    assert_eq!(result.state, State::Passed);
    assert_eq!(result.checks.len(), 9);
    assert_eq!(result.domain_states["example.com"], State::Passed);
}

#[test]
fn candidate_fallback() {
    let mut engine = Engine::new(config(), 0).unwrap();
    drive(&mut engine, &mut 0, |r| match r.operation {
        Operation::Dns { server, .. } if server.to_string() == "1.1.1.1" => failed(),
        Operation::Dns { ipv6: false, .. } => Observation::Dns {
            addresses: vec!["192.0.2.1".parse().unwrap(), "192.0.2.2".parse().unwrap()],
        },
        Operation::Tcp { address, .. } if address.to_string() == "192.0.2.1" => failed(),
        _ => success(r),
    });
    let result = engine.snapshot();
    assert_eq!(result.state, State::Passed);
    assert_eq!(result.domain_states["example.com"], State::Passed);
    let tcp = result
        .checks
        .iter()
        .find(|c| c.stage == Stage::Tcp)
        .unwrap();
    assert_eq!((tcp.passed, tcp.attempted, tcp.sample_count), (1, 1, 2));
    assert_eq!(result.probes.iter().filter(|p| !p.succeeded).count(), 3);
}

#[test]
fn ping_reply_average() {
    let mut engine = Engine::new(config(), 0).unwrap();
    drive(&mut engine, &mut 0, |r| {
        if matches!(r.stage, Stage::Ping | Stage::Ping6)
            && matches!(r.operation, Operation::Ping { sequence: 1, .. })
        {
            failed()
        } else {
            success(r)
        }
    });
    let result = engine.snapshot();
    assert_eq!(result.state, State::Passed);
    let ping = result
        .checks
        .iter()
        .find(|c| c.stage == Stage::Ping)
        .unwrap();
    assert_eq!(
        (
            ping.passed,
            ping.attempted,
            ping.sample_count,
            ping.duration_ms
        ),
        (1, 2, 1, 4)
    );
    assert_eq!(ping.state, State::Incomplete);
}

#[test]
fn offline_plan() {
    let mut cfg = config();
    cfg.tunnel_ipv4 = None;
    cfg.tunnel_ipv4_prefix = None;
    cfg.tunnel_ipv6 = None;
    let mut engine = Engine::new(cfg, 0).unwrap();
    let requests = drive(&mut engine, &mut 0, success);
    assert_eq!(
        requests.iter().map(|r| r.stage).collect::<Vec<_>>(),
        vec![
            Stage::Application,
            Stage::Ping,
            Stage::Ping,
            Stage::Ping6,
            Stage::Ping6
        ]
    );
    let result = engine.snapshot();
    assert_eq!(result.state, State::Passed);
    assert!(result.routes.unavailable.is_empty());
    assert_eq!(result.planned_checks.len(), 3);
}

#[test]
fn gateway_baseline() {
    let mut engine = Engine::new(config(), 0).unwrap();
    let requests = drive(&mut engine, &mut 0, |r| {
        if r.stage == Stage::Gateway {
            failed()
        } else {
            success(r)
        }
    });
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.stage == Stage::Gateway)
            .count(),
        2
    );
    assert_eq!(engine.snapshot().state, State::Passed);
}

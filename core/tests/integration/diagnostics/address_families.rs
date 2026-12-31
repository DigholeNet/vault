// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn ipv4_only() {
    let mut cfg = config();
    cfg.tunnel_ipv6 = None;
    let mut engine = Engine::new(cfg, 0).unwrap();
    let requests = drive(&mut engine, &mut 0, |r| {
        if r.stage == Stage::Route {
            Observation::Route {
                ipv4: Some("10.0.0.2".parse().unwrap()),
                ipv6: None,
            }
        } else {
            success(r)
        }
    });
    assert!(
        !requests
            .iter()
            .any(|r| matches!(r.stage, Stage::Dns6 | Stage::Tcp6 | Stage::Https6))
    );
    assert_eq!(engine.snapshot().state, State::Passed);
    assert_eq!(
        engine.snapshot().domain_states["example.com"],
        State::Passed
    );
    assert_eq!(engine.snapshot().checks.len(), 6);
    assert_eq!(engine.snapshot().planned_checks.len(), 6);
}

#[test]
fn no_aaaa_skip() {
    let mut cfg = config();
    cfg.domains.push("other.example".into());
    let mut engine = Engine::new(cfg, 0).unwrap();
    let requests = drive(&mut engine, &mut 0, |r| {
        if r.stage == Stage::Dns6 && r.domain == "example.com" {
            Observation::Dns { addresses: vec![] }
        } else {
            success(r)
        }
    });
    assert!(
        !requests
            .iter()
            .any(|r| r.domain == "example.com" && matches!(r.stage, Stage::Tcp6 | Stage::Https6))
    );
    assert_eq!(engine.snapshot().state, State::Passed);
    assert_eq!(
        engine.snapshot().domain_states["example.com"],
        State::Passed
    );
}

#[test]
fn no_ipv6_targets() {
    let mut engine = Engine::new(config(), 0).unwrap();
    drive(&mut engine, &mut 0, |r| {
        if r.stage == Stage::Dns6 {
            Observation::Dns { addresses: vec![] }
        } else {
            success(r)
        }
    });
    assert_eq!(engine.snapshot().state, State::Incomplete);
    assert_eq!(
        engine.snapshot().domain_states["example.com"],
        State::Passed
    );
}

#[test]
fn ipv6_only() {
    let mut cfg = config();
    cfg.tunnel_ipv4 = None;
    cfg.tunnel_ipv4_prefix = None;
    cfg.dns_servers.clear();
    let mut engine = Engine::new(cfg, 0).unwrap();
    let requests = drive(&mut engine, &mut 0, |r| {
        if r.stage == Stage::Route {
            Observation::Route {
                ipv4: None,
                ipv6: Some("fd00::2".parse().unwrap()),
            }
        } else {
            success(r)
        }
    });
    assert!(!requests.iter().any(|r| matches!(
        r.stage,
        Stage::Dns | Stage::Tcp | Stage::Https | Stage::Gateway
    )));
    assert!(requests.iter().any(
        |r| matches!(r.operation, Operation::Dns { server, ipv6: true }
        if server == "2001:4860:4860::8888".parse::<IpAddr>().unwrap())
    ));
    assert_eq!(engine.snapshot().state, State::Passed);
    assert_eq!(
        engine.snapshot().domain_states["example.com"],
        State::Passed
    );
    assert_eq!(engine.snapshot().checks.len(), 6);
    assert_eq!(engine.snapshot().planned_checks.len(), 6);
}

#[test]
fn single_stack_failures() {
    for ipv6 in [false, true] {
        let mut cfg = config();
        if ipv6 {
            cfg.tunnel_ipv4 = None;
            cfg.tunnel_ipv4_prefix = None;
        } else {
            cfg.tunnel_ipv6 = None;
        }
        for bypass in [false, true] {
            let mut engine = Engine::new(cfg.clone(), 0).unwrap();
            drive(&mut engine, &mut 0, |r| {
                if r.stage == Stage::Route && !bypass {
                    Observation::Route {
                        ipv4: cfg.tunnel_ipv4.map(IpAddr::V4),
                        ipv6: cfg.tunnel_ipv6.map(IpAddr::V6),
                    }
                } else if !bypass && r.stage == if ipv6 { Stage::Https6 } else { Stage::Https } {
                    failed()
                } else {
                    success(r)
                }
            });
            assert_eq!(engine.snapshot().state, State::Failed);
        }
    }
}

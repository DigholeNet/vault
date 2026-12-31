// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn route_bypass() {
    let mut engine = Engine::new(config(), 0).unwrap();
    drive(&mut engine, &mut 0, |r| {
        if r.stage == Stage::Route {
            Observation::Route {
                ipv4: Some("192.168.1.2".parse().unwrap()),
                ipv6: Some("fd00::2".parse().unwrap()),
            }
        } else {
            success(r)
        }
    });
    assert_eq!(engine.snapshot().state, State::Failed);
    let mut cfg = config();
    cfg.tunnel_ipv6 = None;
    assert_eq!(
        assess_routes(
            &cfg,
            Some("10.0.0.2".parse().unwrap()),
            Some("2001:db8::1".parse().unwrap())
        )
        .issues
        .len(),
        1
    );
    cfg.tunnel_ipv4 = None;
    assert!(assess_routes(&cfg, None, None).issues.is_empty());
    assert!(!assess_routes(&cfg, None, None).unavailable.is_empty());
}

#[test]
fn route_metadata() {
    let mut cfg = config();
    let v4 = Some("10.0.0.2".parse().unwrap());
    let v6 = Some("fd00:0:0:0:0:0:0:2".parse().unwrap());
    assert_eq!(assess_routes(&cfg, v4, v6), RouteAssessment::default());
    assert_eq!(assess_routes(&cfg, None, None).unavailable.len(), 2);
    cfg.tunnel_ipv4 = None;
    assert_eq!(assess_routes(&cfg, None, v6), RouteAssessment::default());
    let bypass = assess_routes(&cfg, v4, v6);
    assert_eq!(bypass.issues.len(), 1);
    assert!(bypass.unavailable.is_empty());
    let mismatch = assess_routes(&cfg, v4, Some("fd00::3".parse().unwrap()));
    assert_eq!(mismatch.issues.len(), 2);
    cfg.tunnel_ipv6 = None;
    assert!(!assess_routes(&cfg, v4, v6).unavailable.is_empty());
}

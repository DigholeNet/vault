// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn invalid_responses() {
    let mut engine = Engine::new(config(), 0).unwrap();
    let request = engine.next_request(0).unwrap().unwrap();
    assert_eq!(engine.next_request(0), Err(EngineError::ResponsePending));
    assert_eq!(
        engine.complete(request.id + 1, success(&request), 1),
        Err(EngineError::StaleResponse)
    );
    assert_eq!(
        engine.complete(request.id, Observation::Tcp, 2),
        Err(EngineError::WrongObservation)
    );
    engine.cancel(3).unwrap();
    assert_eq!(
        engine.complete(request.id, success(&request), 4),
        Err(EngineError::StaleResponse)
    );
    assert!(engine.next_request(4).unwrap().is_none());
    assert!(engine.snapshot().probes.is_empty());
    assert!(engine.snapshot().cancelled);
    assert_eq!(engine.snapshot().state, State::Incomplete);
    assert_eq!(engine.next_request(3), Err(EngineError::ClockWentBackwards));
}

#[test]
fn malformed_results() {
    let mut engine = Engine::new(config(), 0).unwrap();
    drive(&mut engine, &mut 0, |r| {
        if r.stage == Stage::Https {
            Observation::Https {
                status_line: "HTTP/1.1 100 Continue".into(),
                received_bytes: 32,
                tls_duration_ms: 1,
                certificate: String::new(),
            }
        } else {
            success(r)
        }
    });
    assert_eq!(engine.snapshot().state, State::Failed);
    let mut engine = Engine::new(config(), 0).unwrap();
    drive(&mut engine, &mut 0, |r| {
        if r.stage == Stage::Dns {
            Observation::Dns {
                addresses: vec!["::1".parse().unwrap()],
            }
        } else {
            success(r)
        }
    });
    assert_ne!(engine.snapshot().state, State::Passed);
}

#[test]
fn config_validation() {
    let mut cfg = config();
    cfg.domains = vec![" EXAMPLE.com. ".into(), "example.com".into()];
    assert_eq!(
        Engine::new(cfg, 0).unwrap().snapshot().domains,
        vec!["example.com"]
    );
    assert_eq!(
        Engine::new(Config::default(), 0)
            .unwrap()
            .snapshot()
            .domains
            .len(),
        3
    );
    for domain in [
        "",
        "https://example.com",
        "a..com",
        "-a.com",
        "a\r\nHost: x",
        "café.com",
    ] {
        let mut cfg = config();
        cfg.domains = vec![domain.into()];
        assert!(Engine::new(cfg, 0).is_err(), "{domain}");
    }
    let mut cfg = config();
    cfg.tunnel_mtu = 1500;
    assert!(Engine::new(cfg, 0).is_err());
}

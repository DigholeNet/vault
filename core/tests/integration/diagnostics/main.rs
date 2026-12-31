// SPDX-License-Identifier: MIT
//! Deterministic public diagnostics tests with simulated observations.

mod address_families;
mod planning;
mod protocol;
mod routes;
mod timing;
mod validation;

use std::net::IpAddr;
use vault_core::diagnostics::{wire::*, *};

fn config() -> Config {
    Config {
        session_id: 42,
        domains: vec!["example.com".into()],
        dns_servers: vec!["1.1.1.1".parse().unwrap(), "8.8.8.8".parse().unwrap()],
        tunnel_ipv4: Some("10.0.0.2".parse().unwrap()),
        tunnel_ipv4_prefix: Some(24),
        tunnel_ipv6: Some("fd00::2".parse().unwrap()),
        ..Config::default()
    }
}

fn success(request: &Request) -> Observation {
    match request.operation {
        Operation::Route => Observation::Route {
            ipv4: Some("10.0.0.2".parse().unwrap()),
            ipv6: Some("fd00::2".parse().unwrap()),
        },
        Operation::Dns { ipv6, .. } => Observation::Dns {
            addresses: vec![
                if ipv6 { "2001:db8::1" } else { "192.0.2.1" }
                    .parse()
                    .unwrap(),
            ],
        },
        Operation::Tcp { .. } => Observation::Tcp,
        Operation::Https { .. } => Observation::Https {
            status_line: "HTTP/1.1 200 OK".into(),
            received_bytes: 128,
            tls_duration_ms: 2,
            certificate: "example certificate".into(),
        },
        Operation::Ping { .. } => Observation::Ping { rtt_ms: 4 },
    }
}

fn failed() -> Observation {
    Observation::Failed(Failure {
        kind: ErrorKind::Timeout,
        detail: "timeout".into(),
    })
}

fn drive(
    engine: &mut Engine,
    now: &mut u64,
    mut observe: impl FnMut(&Request) -> Observation,
) -> Vec<Request> {
    let mut requests = vec![];
    while let Some(request) = engine.next_request(*now).unwrap() {
        let observation = observe(&request);
        *now += 10;
        engine.complete(request.id, observation, *now).unwrap();
        requests.push(request);
        assert!(requests.len() < 200);
    }
    requests
}

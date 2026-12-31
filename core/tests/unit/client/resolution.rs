// SPDX-License-Identifier: MIT
use super::*;

#[test]
fn resolve_literals() {
    let ipv4 = resolve_server_candidates("127.0.0.1", 9527).unwrap();
    assert_eq!(ipv4, vec!["127.0.0.1:9527".parse().unwrap()]);
    let ipv6 = resolve_server_candidates("::1", 9527).unwrap();
    assert_eq!(ipv6, vec!["[::1]:9527".parse().unwrap()]);
}

#[test]
fn candidate_order_preserves_scope_and_port() {
    let v4 = "192.0.2.7:9527".parse().unwrap();
    let a = "[fe80::1%3]:9527".parse().unwrap();
    let b = "[fe80::1%2]:9527".parse().unwrap();
    let c = "[2001:db8::1]:9527".parse().unwrap();
    assert_eq!(
        resolver::normalize(vec![v4, a, b, a, c, v4], 9527).unwrap(),
        vec![a, b, c, v4]
    );
    assert!(resolver::normalize(vec![a], 9528).is_err());
    assert!(resolver::normalize(vec![], 9527).is_err());
    assert!(resolve_server_candidates("", 9527).is_err());
    assert!(resolve_server_candidates("[]", 9527).is_err());
    assert_eq!(
        resolve_server_candidates("[::1]", 0).unwrap(),
        vec!["[::1]:0".parse::<SocketAddr>().unwrap()]
    );
}

#[test]
fn initial_routes_and_resume_use_supplied_addresses() {
    let mut session = idle_session();
    Arc::get_mut(&mut session.inner).unwrap().config.hosts = vec!["bad\0host".into()];
    let first: SocketAddr = "[::1]:1".parse().unwrap();
    let second: SocketAddr = "127.0.0.1:1".parse().unwrap();
    assert!(session.resume_with_candidates(vec![]).is_err());
    assert!(
        session
            .resume_with_candidates(vec!["127.0.0.1:2".parse().unwrap()])
            .is_err()
    );
    session.spawn_run_loop(Some(vec![first, first])).unwrap();
    session.pause_transport().unwrap();
    assert_eq!(
        session
            .inner
            .runtime
            .block_on(session.inner.resolve_candidates())
            .unwrap(),
        vec![first]
    );
    session
        .resume_with_candidates(vec![second, second])
        .unwrap();
    session.pause_transport().unwrap();
    assert_eq!(
        session
            .inner
            .runtime
            .block_on(session.inner.resolve_candidates())
            .unwrap(),
        vec![second]
    );
}

#[test]
fn resolve_host() {
    let addresses = resolve_server_candidates("localhost", 9527).unwrap();
    assert!(!addresses.is_empty());
    assert!(
        addresses
            .iter()
            .all(|address| address.ip().is_loopback() && address.port() == 9527)
    );
    assert!(
        addresses
            .windows(2)
            .all(|pair| !pair[0].is_ipv4() || pair[1].is_ipv4())
    );
    assert!(resolve_server_candidates("bad\0host", 9527).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn resolve_in_runtime() {
    // Linux's synchronous startup callback runs inside app_main's block_on.
    for (host, expected) in [
        ("127.0.0.1", "127.0.0.1:9527"),
        ("::1", "[::1]:9527"),
        ("[::1]", "[::1]:9527"),
    ] {
        assert_eq!(
            resolve_server_candidates(host, 9527).unwrap(),
            vec![expected.parse::<SocketAddr>().unwrap()]
        );
    }
}

#[tokio::test]
async fn resolve_candidates() {
    let invalid = "bad\0host".to_string();
    let hosts = [
        invalid.clone(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
        "127.0.0.1".to_string(),
        "[::1]".to_string(),
    ];
    assert_eq!(
        resolver::resolve_candidates_async(&hosts, 9527)
            .await
            .unwrap(),
        vec![
            "[::1]:9527".parse::<SocketAddr>().unwrap(),
            "127.0.0.1:9527".parse().unwrap(),
        ]
    );
    for hosts in [vec![], vec![invalid]] {
        assert!(matches!(
            resolver::resolve_candidates_async(&hosts, 9527).await,
            Err(ClientError::DnsFailed(_))
        ));
    }
}

#[test]
fn ipv6_resolution_order() {
    let mut session = idle_session();
    Arc::get_mut(&mut session.inner).unwrap().config.hosts =
        vec!["127.0.0.1".into(), "::1".into(), "[::1]".into()];
    let candidates = session
        .inner
        .runtime
        .block_on(session.inner.resolve_candidates())
        .unwrap();
    assert_eq!(
        candidates,
        vec![
            "[::1]:1".parse::<SocketAddr>().unwrap(),
            "127.0.0.1:1".parse().unwrap()
        ]
    );
}

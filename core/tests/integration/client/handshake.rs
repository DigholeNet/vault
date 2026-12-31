// SPDX-License-Identifier: MIT
use super::*;

#[tokio::test]
async fn handshake_heartbeat_data() {
    let password = "test-password";
    let (release_pong, pong_gate) = tokio::sync::oneshot::channel();
    let (server_addr, server_handle) =
        vault_core::test_utils::run_mock_server_with_pong_gate(password, pong_gate).await;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let callbacks: Arc<dyn ClientCallbacks> = Arc::new(TestCallbacks { events: tx });

    let session = ClientSession::start(
        ClientConfig {
            password: password.to_string(),
            hosts: vec!["127.0.0.1".to_string()],
            port: server_addr.port(),
            id: PeerId([1u8; 16]),
            device_name: "test-device".to_string(),
            platform: "linux".to_string(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: None,
        },
        callbacks,
    )
    .expect("start session");

    // Wait for IP assignment from the handshake response.
    let event = timeout(Duration::from_secs(15), rx.recv())
        .await
        .expect("timeout waiting for IP assignment")
        .expect("callback channel closed");

    match event {
        Event::IpAssigned(ipv4, mask, ipv6, prefixlen) => {
            assert_eq!(ipv4, "10.0.0.2");
            assert_eq!(mask, "255.255.255.0");
            assert_eq!(ipv6, "fd00::2");
            assert_eq!(prefixlen, 64);
        }
        Event::Error(e) => panic!("unexpected error: {}", e),
        other => panic!("unexpected event: {:?}", other),
    }

    timeout(Duration::from_secs(1), async {
        while !session.is_active() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("session becomes active after platform setup");
    let status = session.connection_status();
    assert_eq!(status.public_ip, "127.0.0.1");
    assert_eq!(status.network_rtt_ms, None);
    release_pong.send(()).unwrap();

    // Send an encrypted data packet through the tunnel.
    session
        .write_packet(b"hello rust".to_vec())
        .expect("write data");

    // Ensure the mock server saw the heartbeat and completed cleanly.
    timeout(Duration::from_secs(20), server_handle)
        .await
        .expect("server timeout")
        .expect("server task panicked");
    let status = session.connection_status();
    assert!(status.network_rtt_ms.is_some());
    assert_eq!(status.network_rtt_generation, Some(status.generation));

    session.shutdown().expect("shutdown");
    assert!(!session.is_active());
    assert!(session.connection_status().public_ip.is_empty());
}

/// The server only listens on IPv4. An unanswered IPv6 attempt must not
/// delay the fallback until the full handshake timeout.
#[tokio::test]
async fn handshake_race_fallback() {
    check_transport(
        run_mock_server("test-password").await,
        Some(vec!["::1".into(), "127.0.0.1".into()]),
    )
    .await;
}

#[tokio::test]
async fn ipv6_transport() {
    check_transport(
        vault_core::test_utils::run_mock_server_v6("test-password").await,
        Some(vec!["[::1]".into()]),
    )
    .await;
}

#[tokio::test]
async fn pre_routed_ipv6_transport() {
    check_transport(
        vault_core::test_utils::run_mock_server_v6("test-password").await,
        None,
    )
    .await;
}

async fn check_transport(
    (server_addr, server_handle): (std::net::SocketAddr, tokio::task::JoinHandle<()>),
    hosts: Option<Vec<String>>,
) {
    let password = "test-password";

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let callbacks: Arc<dyn ClientCallbacks> = Arc::new(TestCallbacks { events: tx });

    let config = ClientConfig {
        password: password.to_string(),
        hosts: hosts.clone().unwrap_or_else(|| vec!["bad\0host".into()]),
        port: server_addr.port(),
        id: PeerId([4u8; 16]),
        device_name: "test-device".to_string(),
        platform: "test".to_string(),
        managed_transport: false,
        peer_socket_setup: None,
        socket_protect: None,
    };
    let session = if hosts.is_some() {
        ClientSession::start(config, callbacks)
    } else {
        // The original hostname must never be looked up after installing routes.
        ClientSession::start_with_candidates(config, callbacks, vec![server_addr])
    }
    .expect("start session");

    // Well under the 5s single-candidate handshake timeout.
    let event = timeout(Duration::from_secs(4), rx.recv())
        .await
        .expect("timeout waiting for raced handshake")
        .expect("callback channel closed");
    match event {
        Event::IpAssigned(ipv4, ..) => assert_eq!(ipv4, "10.0.0.2"),
        Event::Error(e) => panic!("unexpected error: {}", e),
        other => panic!("unexpected event: {:?}", other),
    }

    timeout(Duration::from_secs(5), server_handle)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(session.connection_status().remote_addr, Some(server_addr));
    session.shutdown().expect("shutdown");
    assert_eq!(session.connection_status().remote_addr, None);
}

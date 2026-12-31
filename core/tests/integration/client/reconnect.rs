// SPDX-License-Identifier: MIT
use super::*;

#[tokio::test]
async fn server_change() {
    let (server, handle) = run_mock_server("password").await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let session = ClientSession::start(
        ClientConfig {
            password: "password".into(),
            hosts: vec!["::1".into()],
            port: server.port(),
            id: PeerId([8; 16]),
            device_name: String::new(),
            platform: "linux".into(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: None,
        },
        Arc::new(TestCallbacks { events: tx }),
    )
    .unwrap();
    session.pause_transport().unwrap();
    assert!(session.resume_with_candidates(vec![]).is_err());
    session.resume_with_candidates(vec![server]).unwrap();
    timeout(Duration::from_secs(5), async {
        while let Some(event) = rx.recv().await {
            if matches!(event, Event::IpAssigned(..)) {
                return;
            }
        }
        panic!("session closed before connecting to replacement server");
    })
    .await
    .unwrap();
    session.shutdown().unwrap();
    handle.abort();
}

#[tokio::test]
async fn reconnect_session() {
    let (server, handle) = vault_core::test_utils::run_mock_server_sessions("password", 3).await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let session = ClientSession::start(
        ClientConfig {
            password: "password".into(),
            hosts: vec!["127.0.0.1".into()],
            port: server.port(),
            id: PeerId([3; 16]),
            device_name: String::new(),
            platform: "test".into(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: None,
        },
        Arc::new(TestCallbacks { events: tx }),
    )
    .unwrap();
    assert!(matches!(
        timeout(Duration::from_secs(5), rx.recv()).await.unwrap(),
        Some(Event::IpAssigned(..))
    ));
    timeout(Duration::from_secs(1), async {
        while !session.is_active() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    session.write_packet(b"before recovery".to_vec()).unwrap();
    timeout(Duration::from_secs(2), async {
        while session.traffic_stats().bytes_sent == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        timeout(Duration::from_secs(5), rx.recv()).await.unwrap(),
        Some(Event::Data)
    ));
    let bytes = session.traffic_stats().bytes_sent;
    let mut generation = session.connection_status().generation;
    assert!(generation > 0);
    session.reconnect().unwrap();
    for pause in [false, true] {
        if pause {
            session.pause_transport().unwrap();
            assert!(!session.is_active());
            assert!(matches!(
                session.write_packet(b"paused".to_vec()),
                Err(vault_core::client::ClientError::NotConnected)
            ));
            session.resume_transport().unwrap();
        }
        // Each authenticated session resumes data without another IP callback.
        assert!(matches!(
            timeout(Duration::from_secs(5), rx.recv()).await.unwrap(),
            Some(Event::Data)
        ));
        let status = session.connection_status();
        assert!(status.connected);
        assert!(status.generation > generation);
        generation = status.generation;
        assert!(session.traffic_stats().bytes_sent >= bytes);
    }
    timeout(Duration::from_secs(5), handle)
        .await
        .unwrap()
        .unwrap();
    session.shutdown().unwrap();
}

/// A real lease change notifies the platform once; transport retries alone do not.
#[tokio::test]
async fn reconnect_reports_changed_lease() {
    let (server, handle) = vault_core::test_utils::run_mock_server_leases(
        "password",
        vec!["10.0.0.2".into(), "10.0.0.3".into(), "10.0.0.3".into()],
    )
    .await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let session = ClientSession::start(
        ClientConfig {
            password: "password".into(),
            hosts: vec!["127.0.0.1".into()],
            port: server.port(),
            id: PeerId([5; 16]),
            device_name: String::new(),
            platform: "test".into(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: None,
        },
        Arc::new(TestCallbacks { events: tx }),
    )
    .unwrap();
    assert!(matches!(
        timeout(Duration::from_secs(5), rx.recv()).await.unwrap(),
        Some(Event::IpAssigned(..))
    ));
    assert!(matches!(
        timeout(Duration::from_secs(5), rx.recv()).await.unwrap(),
        Some(Event::Data)
    ));
    session.reconnect().unwrap();
    match timeout(Duration::from_secs(5), rx.recv()).await.unwrap() {
        Some(Event::IpAssigned(ipv4, ..)) => assert_eq!(ipv4, "10.0.0.3"),
        other => panic!("expected updated lease, got {other:?}"),
    }
    assert!(matches!(
        timeout(Duration::from_secs(5), rx.recv()).await.unwrap(),
        Some(Event::Data)
    ));
    assert!(session.is_active());
    session.reconnect().unwrap();
    // The updated lease is cached too: it must not be reported again.
    assert!(matches!(
        timeout(Duration::from_secs(5), rx.recv()).await.unwrap(),
        Some(Event::Data)
    ));
    session.shutdown().unwrap();
    handle.abort();
    let _ = handle.await;
}

#[tokio::test]
async fn routes_after_reconnect() {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use vault_core::client::{PeerSocket, TransportPath, TransportRoutes};
    use vault_core::test_utils::run_mock_server_sessions;

    struct Platform {
        server: std::net::SocketAddr,
        generation: AtomicU64,
        binds: Arc<AtomicUsize>,
        routes: UnboundedSender<TransportRoutes>,
        data: UnboundedSender<()>,
    }
    impl ClientCallbacks for Platform {
        fn resolve_transport(
            &self,
        ) -> Option<Result<TransportPath, vault_core::client::ClientError>> {
            let binds = self.binds.clone();
            Some(Ok(TransportPath {
                candidates: vec![self.server, self.server],
                generation: self.generation.load(Ordering::Acquire),
                prepare_socket: Arc::new(move |_, _, _| {
                    // Exercise the managed relay-only path on the first binding.
                    if binds.fetch_add(1, Ordering::Relaxed) == 0 {
                        return Ok(None);
                    }
                    Ok(Some(PeerSocket {
                        mtu: Arc::new(AtomicUsize::new(1427)),
                        lan_endpoint: None,
                        allow_lan: Arc::new(|_| false),
                        gateway: None,
                    }))
                }),
            }))
        }

        fn on_transport_assigned(
            &self,
            assignment: vault_core::settings::TunnelAssignment,
            routes: Option<TransportRoutes>,
            setup: Arc<TunnelSetup>,
        ) {
            assert_eq!(assignment.ipv4.unwrap().address.to_string(), "10.0.0.2");
            self.routes.send(routes.unwrap()).unwrap();
            setup.complete(Ok(()));
        }

        fn on_ip_assigned(&self, _: vault_core::settings::TunnelAssignment, _: Arc<TunnelSetup>) {
            panic!("managed transports need route metadata");
        }

        fn on_packets(&self, _: Vec<Vec<u8>>) {
            self.data.send(()).unwrap();
        }

        fn on_error(&self, error: String) {
            panic!("{error}");
        }
    }

    let (server, handle) = run_mock_server_sessions("test-password", 3).await;
    let (routes, mut route_events) = tokio::sync::mpsc::unbounded_channel();
    let (data, mut data_events) = tokio::sync::mpsc::unbounded_channel();
    let platform = Arc::new(Platform {
        server,
        generation: AtomicU64::new(1),
        binds: Arc::new(AtomicUsize::new(0)),
        routes,
        data,
    });
    let session = ClientSession::start(
        ClientConfig {
            password: "test-password".into(),
            hosts: vec!["unresolvable.invalid".into()],
            port: server.port(),
            id: PeerId([4; 16]),
            device_name: String::new(),
            platform: "test".into(),
            managed_transport: true,
            peer_socket_setup: None,
            socket_protect: None,
        },
        platform.clone(),
    )
    .unwrap();
    for generation in [1, 2] {
        if generation == 2 {
            platform.generation.store(generation, Ordering::Release);
            session.reconnect().unwrap();
        }
        let routes = timeout(Duration::from_secs(5), route_events.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(routes.generation, generation);
        assert_eq!(routes.addresses, ["127.0.0.1"]);
        timeout(Duration::from_secs(5), data_events.recv())
            .await
            .unwrap()
            .unwrap();
    }
    // A retry on the same physical generation still binds the replacement
    // socket, while the applied routes can be reused.
    session.reconnect().unwrap();
    timeout(Duration::from_secs(5), data_events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(route_events.try_recv().is_err());
    assert_eq!(platform.binds.load(Ordering::Relaxed), 3);
    session.shutdown().unwrap();
    timeout(Duration::from_secs(5), handle)
        .await
        .unwrap()
        .unwrap();
}

// SPDX-License-Identifier: MIT
use super::*;

struct RejectConfiguration {
    errors: UnboundedSender<String>,
}

struct HoldSetup(UnboundedSender<Arc<TunnelSetup>>);

impl ClientCallbacks for HoldSetup {
    fn on_packets(&self, _: Vec<Vec<u8>>) {
        panic!("data delivered before configuration");
    }

    fn on_ip_assigned(&self, _: vault_core::settings::TunnelAssignment, setup: Arc<TunnelSetup>) {
        self.0.send(setup).unwrap();
    }

    fn on_error(&self, _: String) {}
}

#[tokio::test]
async fn late_setup() {
    let (server, handle) = run_mock_server("password").await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let session = ClientSession::start(
        ClientConfig {
            password: "password".into(),
            hosts: vec!["127.0.0.1".into()],
            port: server.port(),
            id: PeerId([6; 16]),
            device_name: String::new(),
            platform: "test".into(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: None,
        },
        Arc::new(HoldSetup(tx)),
    )
    .unwrap();
    let setup = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(setup.is_pending());
    assert!(!session.is_active());
    session.reconnect().unwrap();
    timeout(Duration::from_secs(2), async {
        while setup.is_pending() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!setup.complete(Ok(())));
    assert!(!session.is_active());
    session.shutdown().unwrap();
    handle.abort();
}

impl ClientCallbacks for RejectConfiguration {
    fn on_packets(&self, _: Vec<Vec<u8>>) {
        panic!("data delivered after rejected configuration");
    }
    fn on_ip_assigned(&self, _: vault_core::settings::TunnelAssignment, setup: Arc<TunnelSetup>) {
        setup.complete(Err("injected route configuration failure".into()));
    }
    fn on_error(&self, error: String) {
        let _ = self.errors.send(error);
    }
}

#[tokio::test]
async fn failed_config_never_activates() {
    let (server, handle) = run_mock_server("password").await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let session = ClientSession::start(
        ClientConfig {
            password: "password".into(),
            hosts: vec!["127.0.0.1".into()],
            port: server.port(),
            id: PeerId([2; 16]),
            device_name: String::new(),
            platform: "linux".into(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: None,
        },
        Arc::new(RejectConfiguration { errors: tx }),
    )
    .unwrap();
    let error = timeout(Duration::from_secs(15), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        error.contains("injected route configuration failure"),
        "{error}"
    );
    assert!(!session.is_active());
    assert_eq!(session.connection_status().network_rtt_ms, None);
    assert!(session.write_packet(vec![1; 20]).is_err());
    tokio::task::spawn_blocking(move || session.shutdown().unwrap())
        .await
        .unwrap();
    handle.abort();
    let _ = handle.await;
}

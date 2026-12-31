// SPDX-License-Identifier: MIT
use super::*;

#[tokio::test]
async fn network_change_shutdown() {
    let (stop_tx, mut stop_rx) = mpsc::channel(1);
    let (change_tx, mut change_rx) = mpsc::channel(1);
    let settling = ClientInner::settle_network_changes(&mut stop_rx, &mut change_rx);
    tokio::pin!(settling);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut settling)
            .await
            .is_err()
    );
    change_tx.send(()).await.unwrap();
    // This would have settled after another 200ms without the new event.
    assert!(
        tokio::time::timeout(Duration::from_millis(250), &mut settling)
            .await
            .is_err()
    );
    stop_tx.send(()).await.unwrap();
    assert!(
        !tokio::time::timeout(Duration::from_millis(100), &mut settling)
            .await
            .unwrap()
    );
}

#[test]
fn reconnect_handshake() {
    let server = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let session = ClientSession::start(
        ClientConfig {
            password: "password".into(),
            hosts: vec!["127.0.0.1".into()],
            port: server.local_addr().unwrap().port(),
            id: PeerId([1; 16]),
            device_name: String::new(),
            platform: String::new(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: None,
        },
        Arc::new(NoCallbacks),
    )
    .unwrap();
    let mut packet = [0u8; 4096];
    let (len, _) = server.recv_from(&mut packet).unwrap();
    let first = packet[..len].to_vec();
    let Handshake::Request(request) = protocol::parse_handshake(&first[1..]).unwrap() else {
        panic!("expected handshake request");
    };
    assert!(request.peer_public_key.is_empty());
    session.reconnect().unwrap();
    let (len, _) = server.recv_from(&mut packet).unwrap();
    assert_eq!(packet[0], protocol::INIT);
    assert_ne!(first, packet[..len]); // Fresh PAKE/key material, no timeout wait.
    session.reconnect().unwrap();
    session.shutdown().unwrap();
    assert!(matches!(
        session.reconnect(),
        Err(ClientError::NotConnected)
    ));
    assert!(!session.is_active());
}

#[cfg(feature = "test")]
#[tokio::test]
async fn receiver_exit() {
    let (server, server_task) = crate::test_utils::run_mock_server_sessions("password", 2).await;
    let session = ClientSession::start(
        ClientConfig {
            password: "password".into(),
            hosts: vec!["127.0.0.1".into()],
            port: server.port(),
            id: PeerId([1; 16]),
            device_name: String::new(),
            platform: String::new(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: None,
        },
        Arc::new(NoCallbacks),
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while session.traffic_stats().packets_received == 0 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("initial session did not receive data");
    let generation = session.connection_status().generation;
    // A receive error ends this task and drops its sole channel sender.
    // Abort the actual receiver to reproduce that state without OS-specific faults.
    session
        .lock_state()
        .unwrap()
        .receive_handle
        .as_ref()
        .unwrap()
        .abort();
    tokio::time::timeout(Duration::from_secs(5), async {
        while session.traffic_stats().packets_received < 2 {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("receiver exit did not reconnect and resume data");
    let status = session.connection_status();
    assert!(status.connected);
    assert!(status.generation > generation);
    session.shutdown().unwrap();
    tokio::time::timeout(Duration::from_secs(5), server_task)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn reconnect_backoff() {
    let (attempt_tx, attempt_rx) = std::sync::mpsc::channel();
    let session = ClientSession::start(
        ClientConfig {
            password: "password".into(),
            hosts: vec!["127.0.0.1".into()],
            port: 1,
            id: PeerId([1; 16]),
            device_name: String::new(),
            platform: String::new(),
            managed_transport: false,
            peer_socket_setup: None,
            socket_protect: Some(Arc::new(move |_| {
                let _ = attempt_tx.send(());
                false
            })),
        },
        Arc::new(NoCallbacks),
    )
    .unwrap();
    attempt_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    attempt_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    // The next ordinary attempt would wait two seconds.
    session.reconnect().unwrap();
    attempt_rx
        .recv_timeout(Duration::from_millis(750))
        .expect("network recovery bypasses backoff");
    session.shutdown().unwrap();
}

#[test]
fn cross_runtime_shutdown() {
    use std::sync::atomic::AtomicBool;
    let session = idle_session();
    let completed = Arc::new(AtomicBool::new(false));
    let done = completed.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let handle = session.inner.runtime.spawn(async move {
        started_tx.send(()).unwrap();
        // Model a synchronous platform callback already executing.
        release_rx.recv().unwrap();
        done.store(true, Ordering::SeqCst);
    });
    session.lock_state().unwrap().lifecycle = Lifecycle::Running(handle);
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let state = session.inner.state.clone();
    let release = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !state.lock().unwrap().lifecycle.closed() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        release_tx.send(()).unwrap();
    });
    let outer = Runtime::new().unwrap();
    outer.block_on(async {
        session.shutdown().unwrap();
    });
    assert!(completed.load(Ordering::SeqCst));
    assert!(!session.is_active());
    release.join().unwrap();
}

#[test]
fn shutdown_wins() {
    let mut phase = Lifecycle::Paused;
    phase.stop(false).unwrap();
    assert!(phase.stop(false).is_err());
    phase.stop(true).unwrap();
    phase.finish_pause();
    assert!(phase.closed());
    assert!(phase.stop(false).is_err());
    assert!(phase.stop(true).unwrap().is_none());
}

#[test]
fn pause_resume() {
    let session = idle_session();
    session.resume_transport().unwrap();
    assert!(matches!(
        session.resume_transport(),
        Err(ClientError::AlreadyConnected)
    ));
    session.pause_transport().unwrap();
    assert!(!session.connection_status().connected);
    session.resume_transport().unwrap();
    session.shutdown().unwrap();
    assert!(matches!(
        session.resume_transport(),
        Err(ClientError::NotConnected)
    ));
}

// SPDX-License-Identifier: MIT
use super::*;

#[tokio::test]
async fn center_queue_reserve() {
    let (sender, mut receiver) = mpsc::channel(DOWNLINK_CENTER_RESERVE + 1);
    let metrics = ReceiveMetrics::new(&sender);
    assert!(try_enqueue_peer(&sender, &metrics, || 1));
    assert!(try_enqueue_peer(&sender, &metrics, || panic!(
        "peer queue full"
    )));
    assert_eq!(sender.capacity(), DOWNLINK_CENTER_RESERVE);
    assert!(enqueue_downlink(&sender, &metrics, 2).await);
    assert_eq!(receiver.recv().await, Some(1));
    assert_eq!(receiver.recv().await, Some(2));
    drop(receiver);
    assert!(!try_enqueue_peer(&sender, &metrics, || 3));
}

#[tokio::test]
async fn queue_backpressure() {
    use std::future::{Future, poll_fn};
    use std::task::Poll;

    let (sender, mut receiver) = mpsc::channel(1);
    let metrics = ReceiveMetrics::new(&sender);
    assert!(enqueue_downlink(&sender, &metrics, vec![1]).await);
    let pending = enqueue_downlink(&sender, &metrics, vec![2, 3, 4]);
    tokio::pin!(pending);
    assert!(poll_fn(|cx| Poll::Ready(pending.as_mut().poll(cx).is_pending())).await);
    // Waiting has started, but completed-wait counters must not increment
    // until channel space is available and the original packet is enqueued.
    assert_eq!(metrics.snapshot().waits, 0);
    assert_eq!(receiver.recv().await, Some(vec![1]));
    assert!(pending.await);
    assert_eq!(receiver.recv().await, Some(vec![2, 3, 4]));

    let report = metrics.snapshot();
    assert_eq!(report.waits, 1);
    assert_eq!(report.queue.peak, 1);
    assert_eq!(report.queue.depth, 0);
    assert_eq!(report.receive_errors, 0);
    assert_eq!(report.wait_max_ms, report.wait_total_ms);
    let next = metrics.snapshot();
    assert_eq!(next.waits, 0);
    assert_eq!(next.wait_total_ms, 0.0);
    assert_eq!(next.wait_max_ms, 0.0);
    assert_eq!(next.queue.peak, 0);

    drop(receiver);
    assert!(!enqueue_downlink(&sender, &metrics, vec![5]).await);
    assert_eq!(metrics.snapshot().receive_errors, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mixed_delivery() {
    let mut data_loop = DataLoop::start().await;

    // A pong must still use the control-packet parser and refresh liveness,
    // without being delivered as IP data by the new in-place data path.
    let before_pong = Instant::now() - Duration::from_secs(1);
    data_loop.inner.state.lock().unwrap().last_pong = before_pong;
    let mut pong = Buffer::new(EXTRA_LEN + 1);
    protocol::build_heartbeat_pong(
        &mut pong,
        &data_loop.sender_crypto,
        &PeerId([3; 16]),
        current_ts(),
        None,
    )
    .unwrap();
    data_loop.send_raw(pong.as_ref()).await;
    tokio::time::timeout(Duration::from_secs(1), async {
        while data_loop.inner.state.lock().unwrap().last_pong == before_pong {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("authenticated pong should refresh liveness");
    assert!(data_loop.delivered.try_recv().is_err());

    // More than a full batch, with distinct lengths and contents. Include
    // empty plaintext to check that trimming the wire header/tag is exact.
    let expected: Vec<_> = (0..=DATA_BATCH_CAPACITY)
        .map(|index| vec![index as u8; index * 13])
        .collect();
    let first = data_loop.data_packet(&expected[0]);
    data_loop.send_raw(&first).await;
    data_loop.send_raw(&first).await; // Replay must not reach the callback.
    data_loop.send_raw(&[protocol::DATA_INTERFACE]).await;

    let genuine = data_loop.data_packet(&expected[1]);
    let mut forged = genuine.clone();
    *forged.last_mut().unwrap() ^= 1;
    data_loop.send_raw(&forged).await;
    // Authentication failure must not consume the genuine packet's nonce.
    data_loop.send_raw(&genuine).await;
    for data in &expected[2..] {
        data_loop.send_raw(&data_loop.data_packet(data)).await;
    }

    let mut delivered = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), async {
        while delivered.len() < expected.len() {
            let batch = data_loop.delivered.recv().await.unwrap();
            assert!(!batch.is_empty() && batch.len() <= DATA_BATCH_CAPACITY);
            delivered.extend(batch);
        }
    })
    .await
    .expect("all authenticated data should be delivered");
    assert_eq!(delivered, expected);

    let reports = data_loop.stop().await;
    let total = |field| {
        reports
            .iter()
            .map(|report| number(report, field))
            .sum::<f64>()
    };
    assert_eq!(total("decrypted_packets"), expected.len() as f64);
    assert_eq!(
        total("payload_bytes"),
        expected.iter().map(Vec::len).sum::<usize>() as f64
    );
    assert_eq!(total("decrypt_failures"), 3.0);
    assert!(
        reports
            .iter()
            .all(|report| number(report, "batch_packets_max") <= DATA_BATCH_CAPACITY as f64)
    );
}

#[tokio::test]
async fn mixed_path_batch() {
    use crate::protocol::{
        FindPeerRequest, PeerInfo, find_peer_message::Data, find_peer_request::Target,
    };

    let local = PeerKeyPair::generate().unwrap();
    let local_public = local.public;
    let local_id = PeerId([3; 16]);
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let endpoint = socket.local_addr().unwrap();
    let mut discovery = Discovery::new(
        crate::settings::TunnelAssignment::new("10.0.0.2", "255.255.255.0", "", 0).unwrap(),
        local_id,
        1,
        local,
        "192.0.2.1:9527".parse().unwrap(),
    );
    discovery.enable_direct(PeerSocket {
        mtu: Arc::new(AtomicUsize::new(1427)),
        lan_endpoint: None,
        allow_lan: Arc::new(|_| false),
        gateway: None,
    });
    discovery.confirm();
    let peer = PeerId([4; 16]);
    let key = PeerKeyPair::generate().unwrap();
    let introduce = |discovery: &mut Discovery, revision: u64, pair: [u8; 16]| {
        let info = PeerInfo {
            pair_id: pair.to_vec(),
            revision,
            local_session_epoch: 1,
            peer_session_epoch: 2,
            peer_id: peer.0.to_vec(),
            peer_public_key: key.public.to_vec(),
            peer_vpn_ips: vec!["10.0.0.3".parse::<std::net::IpAddr>().unwrap().into()],
            observed_endpoint: Some(endpoint.into()),
            valid_for_ms: 60_000,
            ..Default::default()
        };
        assert!(
            discovery
                .receive(
                    Data::Request(FindPeerRequest {
                        request_id: revision,
                        target: Some(Target::Peer(info)),
                        ..Default::default()
                    }),
                    Instant::now()
                )
                .unwrap()
                .is_some()
        );
        let crypto = key
            .derive(pair, (peer, 2), (local_id, 1, local_public))
            .unwrap();
        let mut buffer = Buffer::new(EXTRA_LEN + protocol::REGISTER_HEADER);
        protocol::build_peer_register(
            &mut buffer,
            &crypto,
            &protocol::register_header(peer, local_id),
            protocol::peer_register_message::Data::Request(protocol::PeerRegisterRequest {
                cookie: 1,
            }),
            protocol::REGISTER_MIN,
        )
        .unwrap();
        let mut packet = buffer.as_ref().to_vec();
        discovery.receive_direct(&socket, &mut buffer, endpoint, &mut packet, Instant::now());
    };
    introduce(&mut discovery, 1, [1; 16]);
    let discovery = Arc::new(Mutex::new(discovery));
    let mut state = ClientState::new();
    state.discovery = Some(discovery.clone());
    let packets = vec![vec![1], vec![2, 2], vec![3]];
    let direct = [
        None,
        Some(DirectAuthorization {
            peer,
            pair: [1; 16],
            endpoint,
        }),
        None,
    ];
    let mut batch = packets.clone();
    state.commit_downlink(&mut batch, &direct, Some(&discovery));
    assert_eq!(batch, packets);
    assert_eq!(state.direct_bytes_received.load(Ordering::Relaxed), 2);

    introduce(&mut discovery.lock().unwrap(), 2, [2; 16]);
    state.commit_downlink(&mut batch, &direct, Some(&discovery));
    assert_eq!(batch, [vec![1], vec![3]]);

    let current = [
        None,
        Some(DirectAuthorization {
            peer,
            pair: [2; 16],
            endpoint,
        }),
        None,
    ];
    state.network_changed();
    let mut batch = packets;
    state.commit_downlink(&mut batch, &current, Some(&discovery));
    assert_eq!(batch, [vec![1], vec![3]]);
    assert_eq!(state.direct_bytes_received.load(Ordering::Relaxed), 2);
    assert_eq!(state.bytes_received.load(Ordering::Relaxed), 8);
    assert_eq!(state.packets_received.load(Ordering::Relaxed), 7);
}

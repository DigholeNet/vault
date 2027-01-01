// SPDX-License-Identifier: MIT
use super::*;

use crate::client::downlink::decrypt_packet;

#[test]
fn ipv6_multicast_filter() {
    let session = idle_session();
    let (tx, mut rx) = mpsc::channel(4);
    session.lock_state().unwrap().uplink_tx = Some(tx);
    let mut packet = vec![0; 40];
    packet[0] = 0x60;
    packet[24] = 0xff;
    session.write_packet(packet.clone()).unwrap();
    assert!(rx.try_recv().is_err());
    packet[24] = 0xfd;
    session.write_packet(packet.clone()).unwrap();
    assert_eq!(rx.try_recv().unwrap(), packet);
    packet[0] = 0x45;
    packet[24] = 0xff;
    session.write_packet(packet.clone()).unwrap();
    assert_eq!(rx.try_recv().unwrap(), packet);
}

#[test]
fn unsent_packets() {
    let session = idle_session();
    assert!(matches!(
        session.write_packet(vec![1; 10]),
        Err(ClientError::NotConnected)
    ));
    let (tx, rx) = mpsc::channel(1);
    let queue_metrics = Arc::new(UplinkQueueMetrics::new(&tx));
    session.lock_state().unwrap().uplink_queue_metrics = Some(queue_metrics.clone());
    session.lock_state().unwrap().uplink_tx = Some(tx);
    session.write_packet(vec![1; 10]).unwrap();
    session.write_packet(vec![1; 10]).unwrap();
    let queue = queue_metrics.queue.snapshot();
    assert_eq!((queue.depth, queue.peak, queue.capacity), (1, 1, 1));
    drop(rx);
    assert!(matches!(
        session.write_packet(vec![1; 10]),
        Err(ClientError::NotConnected)
    ));
    let stats = session.traffic_stats();
    assert_eq!((stats.bytes_sent, stats.packets_sent), (0, 0));
    assert_eq!(stats.uplink_queue_drops, 1);
    assert_eq!(session.traffic_stats().uplink_queue_drops, 1);
    assert_eq!(
        session.inner.uplink.not_connected.load(Ordering::Relaxed),
        2
    );
}

fn crypto() -> Arc<CryptoCore> {
    Arc::new(crypto_pair().0)
}

#[test]
fn packet_reuse() {
    let (sender, receiver) = crypto_pair();
    let mut wire = Buffer::new(EXTRA_LEN + 1);
    for len in [0, 1, 64, 1_400, 65_507 - 1 - EXTRA_LEN - crate::TAG_LEN] {
        let expected: Vec<u8> = (0..len).map(|index| index as u8).collect();
        wire.clear();
        wire.write_all(&expected).unwrap();
        protocol::build_data_interface(&mut wire, &sender).unwrap();
        let mut packet = wire.as_ref().to_vec();
        let pointer = packet.as_ptr();
        let capacity = packet.capacity();

        decrypt_packet(&receiver, &mut packet).unwrap();

        assert_eq!(packet, expected);
        assert_eq!(
            packet.as_ptr(),
            pointer,
            "delivery must retain the receive allocation"
        );
        assert_eq!(packet.capacity(), capacity);
    }
    assert!(decrypt_packet(&receiver, &mut Vec::new()).is_err());
}

#[tokio::test]
async fn uplink_accounting() {
    let destination = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let counters = Arc::new(UplinkCounters::default());
    let (tx, rx) = mpsc::channel(2);
    let queue_metrics = Arc::new(UplinkQueueMetrics::new(&tx));
    tx.send(vec![1; 10]).await.unwrap();
    tx.send(vec![1; 65_535]).await.unwrap();
    drop(tx);
    ClientInner::run_uplink_loop(
        socket,
        crypto(),
        destination.local_addr().unwrap(),
        rx,
        counters.clone(),
        queue_metrics,
        1,
        None,
    )
    .await;
    let mut buf = [0; 128];
    tokio::time::timeout(Duration::from_secs(1), destination.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(counters.bytes_sent.load(Ordering::Relaxed), 10);
    assert_eq!(counters.packets_sent.load(Ordering::Relaxed), 1);
    assert_eq!(counters.build_failures.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn udp_send_failure() {
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let counters = Arc::new(UplinkCounters::default());
    let (tx, rx) = mpsc::channel(1);
    let queue_metrics = Arc::new(UplinkQueueMetrics::new(&tx));
    tx.send(vec![1; 10]).await.unwrap();
    drop(tx);
    // IPv6 destination on an IPv4 socket fails without external traffic.
    ClientInner::run_uplink_loop(
        socket,
        crypto(),
        "[::1]:1".parse().unwrap(),
        rx,
        counters.clone(),
        queue_metrics,
        1,
        None,
    )
    .await;
    assert_eq!(counters.bytes_sent.load(Ordering::Relaxed), 0);
    assert_eq!(counters.packets_sent.load(Ordering::Relaxed), 0);
    assert_eq!(counters.send_failures.load(Ordering::Relaxed), 1);
}

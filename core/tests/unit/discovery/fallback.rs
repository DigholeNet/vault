// SPDX-License-Identifier: MIT
use super::*;

fn receive_pending(
    discovery: &mut Discovery,
    socket: &UdpSocket,
    buffer: &mut Buffer,
    now: Instant,
    delivered: &mut Vec<Vec<u8>>,
) {
    let mut wire = [0; protocol::REGISTER_MAX];
    loop {
        match socket.try_recv_from(&mut wire) {
            Ok((len, from)) => {
                let mut packet = wire[..len].to_vec();
                if let Some(authorization) =
                    discovery.receive_direct(socket, buffer, from, &mut packet, now)
                {
                    assert!(discovery.authorizes(authorization));
                    delivered.push(packet);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("peer receive failed: {error}"),
        }
    }
}

#[tokio::test]
async fn direct_fallback() {
    use crate::client::PeerSocket;
    use std::sync::{Arc, atomic::AtomicUsize};

    let a_id = PeerId([1; 16]);
    let b_id = PeerId([2; 16]);
    let a_vpn = Ipv4Addr::new(10, 0, 0, 2);
    let b_vpn = Ipv4Addr::new(10, 0, 0, 3);
    let a_key = PeerKeyPair::generate().unwrap();
    let b_key = PeerKeyPair::generate().unwrap();
    let a_public = a_key.public;
    let b_public = b_key.public;
    let supernode = "192.0.2.1:9527".parse().unwrap();
    let mut a = Discovery::new(
        TunnelAssignment::new("10.0.0.2", "255.255.255.0", "", 0).unwrap(),
        a_id,
        1,
        a_key,
        supernode,
    );
    let mut b = Discovery::new(
        TunnelAssignment::new("10.0.0.3", "255.255.255.0", "", 0).unwrap(),
        b_id,
        2,
        b_key,
        supernode,
    );
    a.clock = test_clock;
    b.clock = test_clock;
    let a_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let b_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let a_endpoint = a_socket.local_addr().unwrap();
    let b_endpoint = b_socket.local_addr().unwrap();
    for discovery in [&mut a, &mut b] {
        discovery.enable_direct(PeerSocket {
            mtu: Arc::new(AtomicUsize::new(1427)),
            lan_endpoint: None,
            allow_lan: Arc::new(|_| false),
            gateway: None,
        });
        discovery.confirm();
    }

    fn introduction(
        local_epoch: u64,
        peer_epoch: u64,
        peer: PeerId,
        public: [u8; 32],
        ip: Ipv4Addr,
        endpoint: SocketAddr,
    ) -> PeerInfo {
        PeerInfo {
            pair_id: vec![5; 16],
            revision: 1,
            local_session_epoch: local_epoch,
            peer_session_epoch: peer_epoch,
            peer_id: peer.0.to_vec(),
            peer_public_key: public.to_vec(),
            peer_vpn_ips: vec![IpAddr::V4(ip).into()],
            observed_endpoint: Some(endpoint.into()),
            lan_endpoint: None,
            valid_for_ms: 10_000,
            ..Default::default()
        }
    }
    let now = Instant::now();
    assert!(
        a.install(
            introduction(1, 2, b_id, b_public, b_vpn, b_endpoint),
            Some(IpAddr::V4(b_vpn)),
            now,
        )
        .unwrap()
    );
    assert!(
        b.install(
            introduction(2, 1, a_id, a_public, a_vpn, a_endpoint),
            Some(IpAddr::V4(a_vpn)),
            now,
        )
        .unwrap()
    );

    let mut a_buffer = Buffer::new(crate::EXTRA_LEN + protocol::REGISTER_HEADER);
    let mut b_buffer = Buffer::new(crate::EXTRA_LEN + protocol::REGISTER_HEADER);
    let mut a_packets = Vec::new();
    let mut b_packets = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let now = Instant::now();
            a.poll_paths(&a_socket, &mut a_buffer, now);
            b.poll_paths(&b_socket, &mut b_buffer, now);
            receive_pending(&mut a, &a_socket, &mut a_buffer, now, &mut a_packets);
            receive_pending(&mut b, &b_socket, &mut b_buffer, now, &mut b_packets);
            if a.known[&b_id].path.as_ref().unwrap().selected.is_some()
                && b.known[&a_id].path.as_ref().unwrap().selected.is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("peers did not validate full-size direct paths");

    let packet = |source: Ipv4Addr, destination: Ipv4Addr| {
        let mut packet = vec![source.octets()[3]; 1427];
        packet[0] = 0x45;
        let size = packet.len() as u16;
        packet[2..4].copy_from_slice(&size.to_be_bytes());
        packet[12..16].copy_from_slice(&source.octets());
        packet[16..20].copy_from_slice(&destination.octets());
        packet
    };
    let a_to_b = packet(a_vpn, b_vpn);
    assert_eq!(
        a.send_direct(
            &a_socket,
            &mut a_buffer,
            &a_to_b,
            IpAddr::V4(b_vpn),
            Instant::now(),
        ),
        DirectSend::Sent
    );
    tokio::time::timeout(Duration::from_secs(1), async {
        while b_packets.is_empty() {
            receive_pending(
                &mut b,
                &b_socket,
                &mut b_buffer,
                Instant::now(),
                &mut b_packets,
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("direct A-to-B packet was not delivered");
    assert_eq!(b_packets, std::slice::from_ref(&a_to_b));

    let b_to_a = packet(b_vpn, a_vpn);
    assert_eq!(
        b.send_direct(
            &b_socket,
            &mut b_buffer,
            &b_to_a,
            IpAddr::V4(a_vpn),
            Instant::now(),
        ),
        DirectSend::Sent
    );
    tokio::time::timeout(Duration::from_secs(1), async {
        while a_packets.is_empty() {
            receive_pending(
                &mut a,
                &a_socket,
                &mut a_buffer,
                Instant::now(),
                &mut a_packets,
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("direct B-to-A packet was not delivered");
    assert_eq!(a_packets, [b_to_a]);

    a.fallbacks.push(Fallback::Discard(IpAddr::V4(b_vpn)));
    assert_eq!(
        a.send_direct(
            &a_socket,
            &mut a_buffer,
            &a_to_b,
            IpAddr::V4(b_vpn),
            Instant::now(),
        ),
        DirectSend::Discard
    );
    a.take_fallbacks();

    drop(b_socket);
    let failed_at = Instant::now();
    for step in 1..=4 {
        let tick = failed_at + Duration::from_secs(2 * step);
        a.observe(IpAddr::V4(b_vpn), tick);
        a.poll_paths(&a_socket, &mut a_buffer, tick);
        if step == 2 {
            assert_eq!(
                a.send_direct(&a_socket, &mut a_buffer, &a_to_b, IpAddr::V4(b_vpn), tick,),
                DirectSend::Suspend
            );
        }
    }
    assert!(a.known[&b_id].path.as_ref().unwrap().selected.is_none());
    assert_eq!(
        a.send_direct(
            &a_socket,
            &mut a_buffer,
            &a_to_b,
            IpAddr::V4(b_vpn),
            failed_at + Duration::from_secs(8),
        ),
        DirectSend::Relay
    );
    assert!(
        a.take_fallbacks()
            .contains(&Fallback::Replay(IpAddr::V4(b_vpn)))
    );
}

// SPDX-License-Identifier: MIT
use super::*;

#[tokio::test]
async fn direct_receive() {
    use crate::client::PeerSocket;
    use std::io::Write;
    use std::sync::{Arc, atomic::AtomicUsize};

    let (mut discovery, mut peer) = setup();
    let remote = PeerKeyPair::generate().unwrap();
    peer.peer_public_key = remote.public.to_vec();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let remote_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let remote_address = remote_socket.local_addr().unwrap();
    peer.lan_endpoint = Some(remote_address.into());
    let now = Instant::now();
    discovery.enable_direct(PeerSocket {
        mtu: Arc::new(AtomicUsize::new(1280)),
        lan_endpoint: Some(socket.local_addr().unwrap()),
        allow_lan: Arc::new(move |address| address == remote_address),
        gateway: None,
    });
    assert!(discovery.install(peer, None, now).unwrap());
    let sender = PeerId([2; 16]);
    assert!(discovery.known[&sender].path.as_ref().unwrap().is_lan(1));
    let receiver = PeerId([1; 16]);
    let remote_crypto = remote
        .derive([5; 16], (sender, 2), (receiver, 1, discovery.key.public))
        .unwrap();
    let header = protocol::register_header(sender, receiver);
    let mut buffer = Buffer::new(crate::EXTRA_LEN + protocol::REGISTER_HEADER);
    let mut receive = Buffer::new(crate::EXTRA_LEN + protocol::REGISTER_HEADER);
    let request = Register::Request(protocol::PeerRegisterRequest { cookie: 7 });
    protocol::build_peer_register(&mut buffer, &remote_crypto, &header, request, 1452).unwrap();
    let wrong_source = SocketAddr::from(([127, 0, 0, 2], remote_address.port()));
    assert!(
        discovery
            .receive_direct(
                &socket,
                &mut receive,
                wrong_source,
                &mut buffer.as_ref().to_vec(),
                now
            )
            .is_none()
    );
    assert!(discovery.by_endpoint.is_empty());

    socket.writable().await.unwrap();
    assert!(
        discovery
            .receive_direct(
                &socket,
                &mut receive,
                remote_address,
                &mut buffer.as_ref().to_vec(),
                now
            )
            .is_none()
    );
    assert_eq!(discovery.by_endpoint.get(&remote_address), Some(&sender));
    let mut ack = [0; protocol::REGISTER_MIN];
    let (len, from) =
        tokio::time::timeout(Duration::from_secs(2), remote_socket.recv_from(&mut ack))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(from, socket.local_addr().unwrap());
    assert_eq!(
        protocol::parse_peer_register(&mut ack[..len], &remote_crypto).unwrap(),
        Register::Response(PeerRegisterResponse { cookie: 7 })
    );

    let wire_packet = |buffer: &mut Buffer, source: u8, destination: u8| {
        let mut ip = [0; 1427];
        ip[0] = 0x45;
        let size = ip.len() as u16;
        ip[2..4].copy_from_slice(&size.to_be_bytes());
        ip[12..16].copy_from_slice(&[10, 0, 0, source]);
        ip[16..20].copy_from_slice(&[10, 0, 0, destination]);
        buffer.clear();
        buffer.write_all(&ip).unwrap();
        protocol::build_data_interface(buffer, &remote_crypto).unwrap();
        (buffer.as_ref().to_vec(), ip)
    };
    for (src, dst) in [(8, 2), (3, 4)] {
        let (mut packet, _) = wire_packet(&mut buffer, src, dst);
        assert!(
            discovery
                .receive_direct(&socket, &mut receive, remote_address, &mut packet, now)
                .is_none()
        );
    }
    let (mut packet, ip) = wire_packet(&mut buffer, 3, 2);
    let authorization = discovery
        .receive_direct(&socket, &mut receive, remote_address, &mut packet, now)
        .unwrap();
    assert_eq!(packet, ip);
    assert!(discovery.authorizes(authorization));
    discovery.clock = || Some(11_000_000_000);
    assert!(!discovery.authorizes(authorization));
    let (mut packet, _) = wire_packet(&mut buffer, 3, 2);
    assert!(
        discovery
            .receive_direct(&socket, &mut receive, remote_address, &mut packet, now)
            .is_none()
    );
    assert!(discovery.by_endpoint.is_empty());
}

#[tokio::test]
async fn validation_slots() {
    use crate::client::PeerSocket;
    use std::sync::{Arc, atomic::AtomicUsize};

    let (mut discovery, template) = setup();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    discovery.enable_direct(PeerSocket {
        mtu: Arc::new(AtomicUsize::new(1427)),
        lan_endpoint: None,
        allow_lan: Arc::new(|_| false),
        gateway: None,
    });
    let now = Instant::now();
    for host in 3..=11 {
        let mut peer = template.clone();
        peer.peer_id = vec![host; 16];
        peer.peer_vpn_ips = vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, host)).into()];
        assert!(discovery.install(peer, None, now).unwrap());
    }
    let mut buffer = Buffer::new(crate::EXTRA_LEN + protocol::REGISTER_HEADER);
    discovery.poll_paths(&socket, &mut buffer, now);
    let (active, waiting): (Vec<_>, Vec<_>) = discovery
        .known
        .iter()
        .partition(|(_, entry)| entry.path.as_ref().unwrap().validating(now));
    assert_eq!(active.len(), MAX_PENDING);
    assert_eq!(waiting.len(), 1);
    let (&id, entry) = waiting[0];
    let later = now + Duration::from_secs(5);
    discovery.observe(entry.ips[0], later);
    discovery.poll_paths(&socket, &mut buffer, later);
    assert!(
        discovery.known[&id]
            .path
            .as_ref()
            .unwrap()
            .validating(later)
    );
}

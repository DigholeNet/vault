// SPDX-License-Identifier: MIT
use super::*;

#[tokio::test]
async fn rebind_peer_port() {
    use crate::client::PeerSocket;
    use std::sync::{Arc, atomic::AtomicUsize};

    let (mut discovery, mut peer) = setup();
    let remote = PeerKeyPair::generate().unwrap();
    peer.peer_public_key = remote.public.to_vec();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let advertised = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let actual = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let old = advertised.local_addr().unwrap();
    let new = actual.local_addr().unwrap();
    peer.observed_endpoint = Some(old.into());
    let now = Instant::now();
    discovery.enable_direct(PeerSocket {
        mtu: Arc::new(AtomicUsize::new(1427)),
        lan_endpoint: None,
        allow_lan: Arc::new(|_| false),
        gateway: None,
    });
    assert!(discovery.install(peer, None, now).unwrap());
    let id = PeerId([2; 16]);
    let remote_crypto = remote
        .derive(
            [5; 16],
            (id, 2),
            (discovery.local_id, 1, discovery.key.public),
        )
        .unwrap();
    let header = protocol::register_header(id, discovery.local_id);
    let mut outgoing = Buffer::new(crate::EXTRA_LEN + protocol::REGISTER_HEADER);
    let mut incoming = Buffer::new(crate::EXTRA_LEN + protocol::REGISTER_HEADER);
    let mut register = |message| {
        protocol::build_peer_register(
            &mut incoming,
            &remote_crypto,
            &header,
            message,
            protocol::REGISTER_MIN,
        )
        .unwrap();
        incoming.as_ref().to_vec()
    };
    let mut delayed = register(Register::Request(protocol::PeerRegisterRequest {
        cookie: 7,
    }));
    let mut request = register(Register::Request(protocol::PeerRegisterRequest {
        cookie: 8,
    }));
    let last = request.len() - 1;
    request[last] ^= 1;
    assert!(discovery.admit(new, &request));
    discovery.receive_direct(&socket, &mut outgoing, new, &mut request, now);
    assert_eq!(
        discovery.known[&id].path.as_ref().unwrap().candidates[0].endpoint,
        old
    );
    assert!(discovery.by_endpoint.is_empty());

    socket.writable().await.unwrap();
    let mut request = register(Register::Request(protocol::PeerRegisterRequest {
        cookie: 9,
    }));
    discovery.receive_direct(&socket, &mut outgoing, new, &mut request, now);
    assert_eq!(discovery.by_endpoint.get(&new), Some(&id));
    assert!(!discovery.by_endpoint.contains_key(&old));
    let mut wire = [0; protocol::REGISTER_MAX];
    let (len, _) = tokio::time::timeout(Duration::from_secs(2), actual.recv_from(&mut wire))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        protocol::parse_peer_register(&mut wire[..len], &remote_crypto).unwrap(),
        Register::Response(PeerRegisterResponse { cookie: 9 })
    );

    discovery.receive_direct(&socket, &mut outgoing, old, &mut delayed, now);
    assert!(!discovery.by_endpoint.contains_key(&old));

    discovery.observe("10.0.0.3".parse().unwrap(), now);
    for size in [protocol::REGISTER_MIN, 1452] {
        assert_eq!(discovery.known[&id].path.as_ref().unwrap().selected, None);
        let punches = discovery.poll_paths(&socket, &mut outgoing, now);
        if size == protocol::REGISTER_MIN {
            assert_eq!(
                punches,
                [Data::Punch(PeerPunch {
                    peer_id: id.0.to_vec(),
                    pair_id: vec![5; 16],
                })]
            );
        } else {
            assert!(punches.is_empty());
        }
        let (len, _) = tokio::time::timeout(Duration::from_secs(2), actual.recv_from(&mut wire))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(len, size);
        let Register::Request(probe) =
            protocol::parse_peer_register(&mut wire[..len], &remote_crypto).unwrap()
        else {
            panic!("expected registration probe");
        };
        let mut ack = register(Register::Response(PeerRegisterResponse {
            cookie: probe.cookie,
        }));
        discovery.receive_direct(&socket, &mut outgoing, new, &mut ack, now);
    }
    let path = discovery.known[&id].path.as_ref().unwrap();
    assert_eq!(path.selected, Some(0));
    assert_eq!(path.candidates[0].endpoint, new);

    let keepalive = now + Duration::from_secs(2);
    discovery.observe("10.0.0.3".parse().unwrap(), keepalive);
    assert!(
        discovery
            .poll_paths(&socket, &mut outgoing, keepalive)
            .is_empty()
    );
    let (len, _) = tokio::time::timeout(Duration::from_secs(2), actual.recv_from(&mut wire))
        .await
        .unwrap()
        .unwrap();
    let Register::Request(probe) =
        protocol::parse_peer_register(&mut wire[..len], &remote_crypto).unwrap()
    else {
        panic!("expected registration probe");
    };
    let wrong_cookie = if probe.cookie == 1 { 2 } else { 1 };
    let mut wrong_ack = register(Register::Response(PeerRegisterResponse {
        cookie: wrong_cookie,
    }));
    discovery.receive_direct(&socket, &mut outgoing, old, &mut wrong_ack, keepalive);
    let path = discovery.known[&id].path.as_ref().unwrap();
    assert_eq!(path.candidates[0].endpoint, new);
    assert_eq!(path.selected, Some(0));

    let mut moved_ack = register(Register::Response(PeerRegisterResponse {
        cookie: probe.cookie,
    }));
    discovery.receive_direct(&socket, &mut outgoing, old, &mut moved_ack, keepalive);
    let path = discovery.known[&id].path.as_ref().unwrap();
    assert_eq!(path.candidates[0].endpoint, old);
    assert_eq!(path.selected, None);
    assert!(discovery.by_endpoint.is_empty());
}

#[tokio::test]
async fn mapping_renewal() {
    use crate::client::PeerSocket;
    use std::io::Write;
    use std::sync::{Arc, atomic::AtomicUsize};

    let (mut discovery, mut peer) = setup();
    let remote = PeerKeyPair::generate().unwrap();
    peer.peer_public_key = remote.public.to_vec();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let observed = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mapped = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let rebound = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let rebound_address = rebound.local_addr().unwrap();
    let mapped_address = mapped.local_addr().unwrap();
    let observed_address = observed.local_addr().unwrap();
    peer.observed_endpoint = Some(observed.local_addr().unwrap().into());
    discovery.enable_direct(PeerSocket {
        mtu: Arc::new(AtomicUsize::new(1427)),
        lan_endpoint: None,
        allow_lan: Arc::new(|_| false),
        gateway: None,
    });
    let now = Instant::now();
    let id = PeerId([2; 16]);
    assert!(discovery.install(peer.clone(), None, now).unwrap());
    peer.revision = 2;
    peer.mapped_port = mapped_address.port().into();
    peer.mapped_valid_for_ms = 1_000;
    assert!(discovery.install(peer.clone(), None, now).unwrap());
    socket.writable().await.unwrap();
    let mut buffer = Buffer::new(crate::EXTRA_LEN + protocol::REGISTER_HEADER);
    discovery.poll_paths(&socket, &mut buffer, now);
    let mut packet = [0; protocol::REGISTER_MIN];
    for receiver in [observed, mapped] {
        let len = tokio::time::timeout(Duration::from_secs(1), receiver.recv(&mut packet))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(len, protocol::REGISTER_MIN);
        assert_eq!(packet[0], protocol::PEER_REGISTER);
    }
    let crypto = remote
        .derive(
            [5; 16],
            (id, 2),
            (discovery.local_id, 1, discovery.key.public),
        )
        .unwrap();
    let header = protocol::register_header(id, discovery.local_id);
    for size in [protocol::REGISTER_MIN, protocol::REGISTER_MIN, 1452] {
        discovery.poll_paths(&socket, &mut buffer, now);
        let probe = discovery.known[&id].path.as_ref().unwrap().candidates[1]
            .waiting
            .as_ref()
            .unwrap();
        assert_eq!(probe.size, size);
        let response = Register::Response(PeerRegisterResponse {
            cookie: probe.cookie,
        });
        protocol::build_peer_register(
            &mut buffer,
            &crypto,
            &header,
            response,
            protocol::REGISTER_MIN,
        )
        .unwrap();
        let mut ack = buffer.as_ref().to_vec();
        discovery.receive_direct(&socket, &mut buffer, rebound_address, &mut ack, now);
    }

    discovery.clock = || Some(1_500_000_000);
    peer.revision = 3;
    assert!(discovery.install(peer, None, now).unwrap());
    let path = discovery.known[&id].path.as_ref().unwrap();
    assert_eq!(path.selected, Some(1));
    assert_eq!(path.candidates[0].endpoint, observed_address);
    assert_eq!(path.candidates[1].endpoint, rebound_address);

    let make_packet = |buffer: &mut Buffer| {
        let mut ip = [0; 20];
        ip[..4].copy_from_slice(&[0x45, 0, 0, 20]);
        ip[12..20].copy_from_slice(&[10, 0, 0, 3, 10, 0, 0, 2]);
        buffer.clear();
        buffer.write_all(&ip).unwrap();
        protocol::build_data_interface(buffer, &crypto).unwrap();
        buffer.as_ref().to_vec()
    };
    // The original lease has expired, while the renewed one is still valid.
    discovery.clock = || Some(2_000_000_000);
    let mut packet = make_packet(&mut buffer);
    let authorization = discovery
        .receive_direct(&socket, &mut buffer, rebound_address, &mut packet, now)
        .unwrap();
    assert!(discovery.authorizes(authorization));
    packet[12..20].copy_from_slice(&[10, 0, 0, 2, 10, 0, 0, 3]);
    let destination = "10.0.0.3".parse().unwrap();
    assert_eq!(
        discovery.send_direct(&socket, &mut buffer, &packet, destination, now),
        DirectSend::Sent
    );

    // Advance only the lease clock, as when the device wakes from sleep.
    discovery.clock = || Some(2_500_000_000);
    assert!(!discovery.authorizes(authorization));
    assert_eq!(
        discovery.send_direct(&socket, &mut buffer, &packet, destination, now),
        DirectSend::Relay
    );
    let mut packet = make_packet(&mut buffer);
    assert!(
        discovery
            .receive_direct(&socket, &mut buffer, rebound_address, &mut packet, now)
            .is_none()
    );
    discovery.poll_paths(&socket, &mut buffer, now);
    assert!(!discovery.by_endpoint.contains_key(&rebound_address));
    assert_eq!(
        discovery.known[&id].path.as_ref().unwrap().candidates.len(),
        1
    );

    for from in [mapped_address, rebound_address] {
        protocol::build_peer_register(
            &mut buffer,
            &crypto,
            &header,
            Register::Request(protocol::PeerRegisterRequest { cookie: 7 }),
            protocol::REGISTER_MIN,
        )
        .unwrap();
        let mut late_register = buffer.as_ref().to_vec();
        discovery.receive_direct(&socket, &mut buffer, from, &mut late_register, now);
        assert!(!discovery.by_endpoint.contains_key(&from));
        assert_eq!(
            discovery.known[&id].path.as_ref().unwrap().candidates[0].endpoint,
            observed_address
        );
    }
}

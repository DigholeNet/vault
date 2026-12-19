// SPDX-License-Identifier: MIT
//! Peer discovery, introduction and direct-path tests.

use super::*;

fn test_clock() -> Option<u64> {
    Some(1_000_000_000)
}

fn setup() -> (Discovery, PeerInfo) {
    let local = PeerKeyPair::generate().unwrap();
    let remote = PeerKeyPair::generate().unwrap();
    let supernode = "192.0.2.1:9527".parse().unwrap();
    let mut discovery = Discovery::new(
        TunnelAssignment::new("10.0.0.2", "255.255.255.0", "", 0).unwrap(),
        PeerId([1; 16]),
        1,
        local,
        supernode,
    );
    discovery.clock = test_clock;
    let peer = PeerInfo {
        pair_id: vec![5; 16],
        revision: 1,
        local_session_epoch: 1,
        peer_session_epoch: 2,
        peer_id: vec![2; 16],
        peer_public_key: remote.public.to_vec(),
        peer_vpn_ips: vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 3)).into()],
        observed_endpoint: Some(SocketAddr::from(([192, 0, 2, 1], 5000)).into()),
        lan_endpoint: None,
        valid_for_ms: 10_000,
        ..Default::default()
    };
    (discovery, peer)
}

#[test]
fn stale_ip_owner() {
    let (mut discovery, mut older) = setup();
    let now = Instant::now();
    let mut current = older.clone();
    current.peer_id = vec![3; 16];
    current.pair_id = vec![6; 16];
    current.revision = 2;
    let ip = IpAddr::try_from(&current.peer_vpn_ips[0]).unwrap();

    assert!(discovery.install(current, Some(ip), now).unwrap());
    assert!(!discovery.install(older.clone(), None, now).unwrap());
    assert_eq!(discovery.by_ip[&ip], PeerId([3; 16]));
    assert!(!discovery.known[&PeerId([3; 16])].retired);

    older.revision = 3;
    assert!(discovery.install(older, Some(ip), now).unwrap());
    assert_eq!(discovery.by_ip[&ip], PeerId([2; 16]));
    assert!(discovery.known[&PeerId([3; 16])].retired);
    assert_eq!(discovery.take_fallbacks(), [Fallback::Discard(ip)]);
}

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

#[test]
fn retired_capacity() {
    let (mut discovery, template) = setup();
    let now = Instant::now();
    let peer = |host: u8| PeerInfo {
        peer_id: vec![host; 16],
        pair_id: vec![host; 16],
        revision: u64::from(host),
        peer_vpn_ips: vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, host)).into()],
        ..template.clone()
    };
    for host in 3..=66 {
        assert!(discovery.install(peer(host), None, now).unwrap());
    }
    assert!(!discovery.install(peer(100), None, now).unwrap());

    let first = PeerId([3; 16]);
    discovery.known.get_mut(&first).unwrap().expires = 0;
    discovery.expire(now);
    assert!(discovery.install(peer(100), None, now).unwrap());
    let extra = PeerId([100; 16]);
    discovery.known.get_mut(&extra).unwrap().expires = 0;
    discovery.expire(now + Duration::from_millis(1));

    for host in 101..=170 {
        let tick = now + Duration::from_millis(u64::from(host));
        assert!(discovery.install(peer(host), None, tick).unwrap());
        let id = PeerId([host; 16]);
        discovery.known.get_mut(&id).unwrap().expires = 0;
        discovery.expire(tick);
    }
    assert!(discovery.known.len() <= MAX_KNOWN + MAX_RETIRED);
    assert!(
        discovery
            .known
            .values()
            .filter(|entry| entry.retired)
            .count()
            <= MAX_RETIRED
    );
    assert!(!discovery.known.contains_key(&first));
    assert!(!discovery.by_ip.contains_key(&"10.0.0.3".parse().unwrap()));

    let latest = PeerId([170; 16]);
    let latest_ip = "10.0.0.170".parse().unwrap();
    discovery.observe(latest_ip, now);
    assert!(matches!(
        discovery.pending.get(&latest_ip).map(|query| query.kind),
        Some(QueryKind::Replace(pair)) if pair == [170; 16]
    ));
    assert!(discovery.known.contains_key(&latest));
}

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

#[test]
fn discover_from_relay() {
    use crate::client::PeerSocket;
    use std::sync::{Arc, atomic::AtomicUsize};

    let (mut discovery, _) = setup();
    discovery.enable_direct(PeerSocket {
        mtu: Arc::new(AtomicUsize::new(1427)),
        lan_endpoint: None,
        allow_lan: Arc::new(|_| false),
        gateway: None,
    });
    let now = Instant::now();
    let mut packet = [0; 20];
    packet[0] = 0x45;
    packet[12..16].copy_from_slice(&[192, 0, 2, 8]);
    packet[16..20].copy_from_slice(&[10, 0, 0, 2]);
    discovery.observe_relayed(&packet, now);
    assert!(discovery.pending.is_empty());

    packet[12..16].copy_from_slice(&[10, 0, 0, 3]);
    discovery.observe_relayed(&packet, now);
    discovery.observe_relayed(&packet, now);
    assert_eq!(discovery.pending.len(), 1);
    assert!(
        discovery
            .pending
            .contains_key(&"10.0.0.3".parse::<IpAddr>().unwrap())
    );
}

#[test]
fn independent_request_ids() {
    let (mut discovery, peer) = setup();
    let now = Instant::now();
    for ip in [
        "10.0.0.0",
        "10.0.0.2",
        "10.0.0.3",
        "10.0.0.255",
        "192.0.2.5",
    ] {
        discovery.observe(ip.parse().unwrap(), now);
    }
    assert_eq!(discovery.pending.len(), 1);
    assert!(discovery.due_queries(now).is_empty());
    discovery.confirm();
    let queries = discovery.due_queries(now);
    let [Data::Request(query)] = queries.as_slice() else {
        panic!("expected one query")
    };
    let intro = Data::Request(FindPeerRequest {
        request_id: query.request_id,
        target: Some(Target::Peer(peer.clone())),
        ..Default::default()
    });
    let ack = Data::Response(FindPeerResponse {
        request_id: query.request_id,
        peer: None,
    });
    assert_eq!(
        discovery.receive(intro.clone(), now).unwrap(),
        Some(ack.clone())
    );
    assert_eq!(
        discovery
            .receive(intro, now + Duration::from_secs(1))
            .unwrap(),
        Some(ack)
    );
    assert_eq!(discovery.pending.len(), 1);
    assert_eq!(discovery.due_queries(now + RETRIES[1]), queries);
    discovery
        .receive(
            Data::Response(FindPeerResponse {
                request_id: query.request_id,
                peer: Some(peer),
            }),
            now + RETRIES[1],
        )
        .unwrap();
    assert!(discovery.pending.is_empty());
    let latest = &discovery.known[&PeerId([2; 16])];
    assert_eq!(latest.expires, 11_000_000_000);
}

#[test]
fn reject_expired_pair() {
    let (mut discovery, mut peer) = setup();
    let now = Instant::now();
    assert!(discovery.install(peer.clone(), None, now).unwrap());
    let expired = now + Duration::from_secs(10);
    discovery.clock = || Some(11_000_000_000);
    peer.revision = 2;
    assert!(!discovery.install(peer.clone(), None, expired).unwrap());
    peer.pair_id = vec![6; 16];
    assert!(discovery.install(peer, None, expired).unwrap());
}

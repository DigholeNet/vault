// SPDX-License-Identifier: MIT
use super::*;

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

// SPDX-License-Identifier: MIT
//! Peer discovery, introduction and direct-path tests.

mod direct;
mod endpoints;
mod fallback;
mod peers;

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

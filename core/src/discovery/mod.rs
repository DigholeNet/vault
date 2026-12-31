// SPDX-License-Identifier: MIT
//! Peer discovery queries, lease expiry and fallback policy.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use tokio::net::UdpSocket;
use tracing::{debug, info};

use crate::{
    Buffer, PeerId,
    crypto::PeerKeyPair,
    peer_path::{PeerPath, canonical, lease_clock, wire_endpoint},
    protocol::{
        self, FindPeerRequest, FindPeerResponse, PeerInfo, PeerPunch, PeerRegisterResponse,
        find_peer_message::Data, find_peer_request::Target,
        peer_register_message::Data as Register,
    },
    settings::TunnelAssignment,
};

mod direct;
mod introductions;

use introductions::{note_fallback, remove_endpoint};

const MAX_PENDING: usize = 8;
const MAX_KNOWN: usize = 64;
const MAX_RETIRED: usize = 64;
const MAX_NEGATIVE: usize = 64;
const RETRIES: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_millis(400),
    Duration::from_secs(1),
];
const QUERY_TIMEOUT: Duration = Duration::from_secs(2);
const NEGATIVE_TTL: Duration = Duration::from_secs(60);
const MAX_LEASE_MS: u32 = 60_000;

#[derive(Clone, Copy)]
pub(crate) struct DirectAuthorization {
    pub peer: PeerId,
    pub pair: [u8; 16],
    pub endpoint: SocketAddr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DirectSend {
    Sent,
    Suspend,
    Relay,
    Discard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fallback {
    Replay(IpAddr),
    Discard(IpAddr),
}

pub(crate) struct Discovery {
    assignment: TunnelAssignment,
    local_id: PeerId,
    local_epoch: u64,
    key: PeerKeyPair,
    supernode: SocketAddr,
    confirmed: bool,
    accepts_mapping: bool,
    pending: HashMap<IpAddr, Query>,
    known: HashMap<PeerId, Introduction>,
    by_ip: HashMap<IpAddr, PeerId>,
    by_endpoint: HashMap<SocketAddr, PeerId>,
    negative: HashMap<IpAddr, Instant>,
    fallbacks: Vec<Fallback>,
    next_id: u64,
    socket: Option<crate::client::PeerSocket>,
    wire_size: usize,
    enabled: bool,
    clock: fn() -> Option<u64>,
}

struct Query {
    id: u64,
    started: Option<Instant>,
    sent: usize,
    kind: QueryKind,
}

#[derive(Clone, Copy)]
enum QueryKind {
    New,
    Renew([u8; 16]),
    Replace([u8; 16]),
}

struct Introduction {
    info: PeerInfo,
    ips: Vec<IpAddr>,
    expires: u64,
    refresh_at: Instant,
    path: Option<PeerPath>,
    retired: bool,
    retired_at: Option<Instant>,
    last_uplink: Option<Instant>,
    punch_sent: bool,
}

impl Discovery {
    pub fn new(
        assignment: TunnelAssignment,
        local_id: PeerId,
        local_epoch: u64,
        key: PeerKeyPair,
        supernode: SocketAddr,
    ) -> Self {
        Self {
            assignment,
            local_id,
            local_epoch,
            key,
            supernode,
            confirmed: false,
            accepts_mapping: false,
            pending: HashMap::new(),
            known: HashMap::new(),
            by_ip: HashMap::new(),
            by_endpoint: HashMap::new(),
            negative: HashMap::new(),
            fallbacks: Vec::new(),
            next_id: 0,
            socket: None,
            wire_size: 0,
            enabled: true,
            clock: lease_clock,
        }
    }

    pub fn enable_direct(&mut self, socket: crate::client::PeerSocket) {
        self.socket = Some(socket);
        self.update_mtu(Instant::now());
    }

    pub fn disable(&mut self) {
        self.enabled = false;
        self.known.clear();
        self.by_ip.clear();
        self.by_endpoint.clear();
        self.pending.clear();
        self.fallbacks.clear();
    }

    pub fn take_fallbacks(&mut self) -> Vec<Fallback> {
        std::mem::take(&mut self.fallbacks)
    }

    fn update_mtu(&mut self, now: Instant) {
        let Some(socket) = &self.socket else {
            return;
        };
        let size = socket
            .mtu
            .load(Ordering::Acquire)
            .saturating_add(protocol::DATA_OVERHEAD);
        if size != self.wire_size {
            let increased = size > self.wire_size;
            self.wire_size = size;
            for entry in self.known.values_mut() {
                if let Some(path) = &mut entry.path {
                    let selected = path.selected.is_some();
                    path.update_mtu(size, increased, now);
                    if selected && path.selected.is_none() {
                        note_fallback(&mut self.fallbacks, &entry.ips);
                    }
                }
            }
        }
    }

    fn expire(&mut self, now: Instant) -> Option<u64> {
        let clock = (self.clock)();
        for (&id, entry) in &mut self.known {
            if !entry.retired && clock.is_none_or(|clock| clock >= entry.expires) {
                entry.retire(id, &mut self.by_endpoint, &mut self.fallbacks, now);
            }
        }
        self.prune_retired();
        clock
    }

    fn prune_retired(&mut self) {
        let mut retired: Vec<_> = self
            .known
            .iter()
            .filter_map(|(&id, entry)| entry.retired_at.map(|at| (id, at)))
            .collect();
        let excess = retired.len().saturating_sub(MAX_RETIRED);
        if excess == 0 {
            return;
        }
        retired.sort_unstable_by_key(|(_, at)| *at);
        let mut removed = 0;
        for (id, _) in retired {
            if removed == excess {
                break;
            }
            if self
                .known
                .get(&id)
                .is_some_and(|entry| entry.ips.iter().any(|ip| self.pending.contains_key(ip)))
            {
                continue;
            }
            if let Some(entry) = self.known.remove(&id) {
                for ip in entry.ips {
                    if self.by_ip.get(&ip) == Some(&id) {
                        self.by_ip.remove(&ip);
                    }
                }
                removed += 1;
            }
        }
    }

    pub fn confirm(&mut self) {
        self.confirmed = true;
    }

    pub fn mapping_needed(&self, now: Instant) -> bool {
        self.confirmed
            && self.enabled
            && self.known.values().any(|peer| {
                peer.path
                    .as_ref()
                    .is_some_and(|path| path.selected.is_none() && path.uplink_active(now))
            })
    }

    pub fn accepts_mapping(&self) -> bool {
        self.accepts_mapping
    }

    pub fn observe(&mut self, ip: IpAddr, now: Instant) {
        if !self.enabled || !self.pool_contains(ip) {
            return;
        }
        let mut kind = QueryKind::New;
        if let Some(entry) = self.by_ip.get(&ip).and_then(|id| self.known.get_mut(id)) {
            entry.last_uplink = Some(now);
            if let Some(path) = &mut entry.path {
                path.observe(now);
            }
            let id = entry.pair_id();
            if entry.retired {
                kind = QueryKind::Replace(id);
            } else if self.socket.is_some() && now >= entry.refresh_at {
                kind = QueryKind::Renew(id);
            } else {
                return;
            }
        }
        self.queue(ip, kind, now);
    }

    pub fn observe_relayed(&mut self, packet: &[u8], now: Instant) {
        if !self.enabled
            || self.socket.is_none()
            || !destination(packet).is_some_and(|ip| self.is_local(ip))
        {
            return;
        }
        let Some(ip) = source(packet).filter(|&ip| self.pool_contains(ip)) else {
            return;
        };
        let kind = match self.by_ip.get(&ip).and_then(|id| self.known.get(id)) {
            Some(entry) if entry.retired => QueryKind::Replace(entry.pair_id()),
            Some(_) => return,
            None => QueryKind::New,
        };
        self.queue(ip, kind, now);
    }

    fn queue(&mut self, ip: IpAddr, kind: QueryKind, now: Instant) {
        if self.pending.len() >= MAX_PENDING
            || self.pending.contains_key(&ip)
            || self.negative.get(&ip).is_some_and(|expires| now < *expires)
        {
            return;
        }
        let Some(id) = self.next_id.checked_add(1) else {
            return;
        };
        self.next_id = id;
        self.pending.insert(
            ip,
            Query {
                id,
                started: None,
                sent: 0,
                kind,
            },
        );
    }

    fn in_vpn_pool(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(ip) => self.assignment.ipv4.as_ref().is_some_and(|a| {
                let mask = u32::from(a.netmask);
                u32::from(ip) & mask == u32::from(a.address) & mask
            }),
            IpAddr::V6(ip) => self.assignment.ipv6.as_ref().is_some_and(|a| {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(a.prefix_len))
                    .unwrap_or(0);
                u128::from(ip) & mask == u128::from(a.address) & mask
            }),
        }
    }

    fn pool_contains(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_multicast() && !ip.is_loopback() => {
                self.assignment.ipv4.as_ref().is_some_and(|assignment| {
                    let mask = u32::from(assignment.netmask);
                    let network = u32::from(assignment.address) & mask;
                    let address = u32::from(ip);
                    ip != assignment.address
                        && address & mask == network
                        && (assignment.prefix_len >= 31
                            || (address != network && address != (network | !mask)))
                })
            }
            IpAddr::V6(ip) if !ip.is_unspecified() && !ip.is_multicast() && !ip.is_loopback() => {
                self.assignment.ipv6.as_ref().is_some_and(|assignment| {
                    let mask = u128::MAX
                        .checked_shl(128 - u32::from(assignment.prefix_len))
                        .unwrap_or(0);
                    ip != assignment.address
                        && u128::from(ip) & mask == u128::from(assignment.address) & mask
                })
            }
            _ => false,
        }
    }

    pub fn due_queries(&mut self, now: Instant) -> Vec<Data> {
        if !self.confirmed || !self.enabled {
            return Vec::new();
        }
        self.expire(now);
        self.negative.retain(|_, expires| now < *expires);
        let mut due = Vec::new();
        let mut expired = Vec::new();
        for (&ip, query) in &mut self.pending {
            let started = *query.started.get_or_insert(now);
            let elapsed = now - started;
            if elapsed >= QUERY_TIMEOUT {
                expired.push(ip);
            } else if RETRIES
                .get(query.sent)
                .is_some_and(|delay| elapsed >= *delay)
            {
                due.push(Data::Request(FindPeerRequest {
                    request_id: query.id,
                    target: Some(Target::TargetVpnIp(ip.into())),
                    renew_pair_id: match query.kind {
                        QueryKind::Renew(id) => id.to_vec(),
                        _ => Vec::new(),
                    },
                    replace_pair_id: match query.kind {
                        QueryKind::Replace(id) => id.to_vec(),
                        _ => Vec::new(),
                    },
                }));
                query.sent += 1;
            }
        }
        for ip in expired {
            if self
                .pending
                .remove(&ip)
                .is_some_and(|query| !matches!(query.kind, QueryKind::Renew(_)))
            {
                self.deny(ip, now);
            }
        }
        due
    }

    fn deny(&mut self, ip: IpAddr, now: Instant) {
        self.negative.retain(|_, expires| now < *expires);
        if self.negative.len() < MAX_NEGATIVE {
            self.negative.insert(ip, now + NEGATIVE_TTL);
        }
    }

    pub fn receive(&mut self, data: Data, now: Instant) -> anyhow::Result<Option<Data>> {
        if !self.confirmed || !self.enabled {
            return Ok(None);
        }
        match data {
            Data::Request(FindPeerRequest {
                request_id,
                target: Some(Target::Peer(info)),
                renew_pair_id,
                replace_pair_id,
            }) if request_id != 0 && renew_pair_id.is_empty() && replace_pair_id.is_empty() => {
                if self.install(info, None, now)? {
                    return Ok(Some(Data::Response(FindPeerResponse {
                        request_id,
                        peer: None,
                    })));
                }
            }
            Data::Response(FindPeerResponse { request_id, peer }) => {
                let Some((&ip, query)) = self.pending.iter().find(|(_, query)| {
                    query.id == request_id
                        && query
                            .started
                            .is_some_and(|start| now - start < QUERY_TIMEOUT)
                }) else {
                    return Ok(None);
                };
                let kind = query.kind;
                if let Some(info) = peer {
                    if self.install(info, Some(ip), now)? {
                        self.pending.remove(&ip);
                    }
                } else {
                    self.pending.remove(&ip);
                    if let QueryKind::Renew(id) = kind {
                        for (&peer, entry) in self
                            .known
                            .iter_mut()
                            .filter(|(_, entry)| entry.pair_id() == id)
                        {
                            entry.retire(peer, &mut self.by_endpoint, &mut self.fallbacks, now);
                        }
                    } else {
                        self.deny(ip, now);
                    }
                }
            }
            Data::PunchPeer(info) => {
                let peer = PeerId::try_from(info.peer_id.clone())?;
                if self.install(info, None, now)?
                    && let Some(path) = self
                        .known
                        .get_mut(&peer)
                        .and_then(|entry| entry.path.as_mut())
                {
                    debug!(%peer, "Received relayed punch notice");
                    path.on_punch_notice(now);
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn is_local(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(ip) => self
                .assignment
                .ipv4
                .as_ref()
                .is_some_and(|a| a.address == ip),
            IpAddr::V6(ip) => self
                .assignment
                .ipv6
                .as_ref()
                .is_some_and(|a| a.address == ip),
        }
    }
}

fn source(packet: &[u8]) -> Option<IpAddr> {
    address(packet, 12, 8)
}

/// Inspect an outbound TUN packet without allocating or parsing transport headers.
pub(crate) fn destination(packet: &[u8]) -> Option<IpAddr> {
    address(packet, 16, 24)
}

fn address(packet: &[u8], v4: usize, v6: usize) -> Option<IpAddr> {
    match packet.first()? >> 4 {
        4 => {
            let octets: [u8; 4] = packet.get(v4..v4 + 4)?.try_into().ok()?;
            Some(Ipv4Addr::from(octets).into())
        }
        6 => {
            let octets: [u8; 16] = packet.get(v6..v6 + 16)?.try_into().ok()?;
            Some(Ipv6Addr::from(octets).into())
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/discovery/mod.rs"]
mod tests;

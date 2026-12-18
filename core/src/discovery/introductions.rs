// SPDX-License-Identifier: MIT
//! Install peer introductions and retire stale endpoint ownership.

use super::*;

impl Discovery {
    pub(super) fn install(
        &mut self,
        info: PeerInfo,
        target: Option<IpAddr>,
        now: Instant,
    ) -> anyhow::Result<bool> {
        anyhow::ensure!(
            info.pair_id.len() == 16
                && info.revision != 0
                && info.local_session_epoch == self.local_epoch
                && info.peer_session_epoch != 0
                && (1..=MAX_LEASE_MS).contains(&info.valid_for_ms),
            "invalid peer authorization"
        );
        let lease_now = self
            .expire(now)
            .ok_or_else(|| anyhow::anyhow!("peer lease clock unavailable"))?;
        let expires = lease_now
            .checked_add(u64::from(info.valid_for_ms) * 1_000_000)
            .ok_or_else(|| anyhow::anyhow!("peer lease clock unavailable"))?;
        let refresh_at = now + Duration::from_millis(u64::from(info.valid_for_ms / 2));
        let peer_id = PeerId::try_from(info.peer_id.clone())?;
        anyhow::ensure!(peer_id != self.local_id, "self-introduction");
        let observation = info
            .observed_endpoint
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing observed endpoint"))?;
        let observed = SocketAddr::try_from(observation)?;
        anyhow::ensure!(
            observed.is_ipv4() == self.supernode.ip().to_canonical().is_ipv4()
                && observed
                    != SocketAddr::new(self.supernode.ip().to_canonical(), self.supernode.port())
                && !observed.ip().is_unspecified()
                && !observed.ip().is_multicast(),
            "invalid observed endpoint"
        );
        if let Some(lan) = &info.lan_endpoint {
            anyhow::ensure!(
                SocketAddr::try_from(lan)?.is_ipv4() == observed.is_ipv4(),
                "invalid LAN address family"
            );
        }
        let mapping = match (info.mapped_port, info.mapped_valid_for_ms) {
            (0, 0) => None,
            (port, ttl)
                if observed.is_ipv4()
                    && port != 0
                    && port <= u16::MAX.into()
                    && (1..=info.valid_for_ms).contains(&ttl) =>
            {
                let endpoint = SocketAddr::new(observed.ip(), port as u16);
                anyhow::ensure!(
                    endpoint != canonical(self.supernode),
                    "invalid mapped endpoint"
                );
                // The mapping lifetime is validated to fit inside the pair lease.
                Some((endpoint, lease_now + u64::from(ttl) * 1_000_000))
            }
            _ => anyhow::bail!("invalid mapped endpoint"),
        };

        let mut ips = Vec::with_capacity(2);
        for ip in &info.peer_vpn_ips {
            let ip = IpAddr::try_from(ip)?;
            anyhow::ensure!(
                self.pool_contains(ip)
                    && !ips
                        .iter()
                        .any(|other: &IpAddr| other.is_ipv4() == ip.is_ipv4()),
                "invalid peer VPN addresses"
            );
            ips.push(ip);
        }
        anyhow::ensure!(
            !ips.is_empty() && target.is_none_or(|target| ips.contains(&target)),
            "introduction does not match target VPN IP"
        );
        if ips.iter().any(|ip| {
            self.by_ip
                .get(ip)
                .filter(|&&owner| owner != peer_id)
                .and_then(|owner| self.known.get(owner))
                .is_some_and(|owner| owner.info.revision >= info.revision)
        }) {
            return Ok(false);
        }

        if self
            .known
            .get(&peer_id)
            .is_none_or(|previous| previous.retired)
            && self.known.values().filter(|entry| !entry.retired).count() >= MAX_KNOWN
        {
            return Ok(false);
        }
        if let Some(previous) = self.known.get_mut(&peer_id) {
            if info.revision < previous.info.revision {
                return Ok(false);
            }
            if info.pair_id == previous.info.pair_id {
                let mut repeated = info.clone();
                repeated.revision = previous.info.revision;
                repeated.valid_for_ms = previous.info.valid_for_ms;
                if info.revision > previous.info.revision {
                    repeated.mapped_port = previous.info.mapped_port;
                }
                repeated.mapped_valid_for_ms = previous.info.mapped_valid_for_ms;
                if repeated != previous.info || previous.retired {
                    return Ok(false);
                }
                self.accepts_mapping |= info.accepts_mapping;
                if info.revision > previous.info.revision {
                    if let Some(path) = &mut previous.path
                        && let Some(removed) = path.set_mapping(mapping, now, lease_now)
                    {
                        remove_endpoint(&mut self.by_endpoint, removed, peer_id);
                    }
                    previous.info = info;
                    previous.expires = expires;
                    previous.refresh_at = refresh_at;
                }
                return Ok(true);
            } else if info.revision == previous.info.revision {
                return Ok(false);
            }
        }

        let key = info.peer_public_key.as_slice().try_into()?;
        let pair = info.pair_id.as_slice().try_into()?;
        let crypto = self.key.derive(
            pair,
            (self.local_id, self.local_epoch),
            (peer_id, info.peer_session_epoch, key),
        )?;
        self.accepts_mapping |= info.accepts_mapping;
        let path = self.socket.as_ref().map(|socket| {
            let lan = info
                .lan_endpoint
                .as_ref()
                .and_then(|endpoint| SocketAddr::try_from(endpoint).ok())
                .filter(|endpoint| {
                    !self.in_vpn_pool(endpoint.ip())
                        && canonical(*endpoint) != canonical(self.supernode)
                        && (socket.allow_lan)(*endpoint)
                });
            let mut path = PeerPath::new(crypto, canonical(observed), lan, now);
            path.set_mapping(mapping, now, lease_now);
            if target.is_some() {
                path.observe(now);
            }
            path
        });
        debug!(%peer_id, revision = info.revision, "Accepted peer introduction");
        if let Some(previous) = self.known.get_mut(&peer_id) {
            previous.retire(peer_id, &mut self.by_endpoint, &mut self.fallbacks, now);
            for ip in &previous.ips {
                if self.by_ip.get(ip) == Some(&peer_id) {
                    self.by_ip.remove(ip);
                }
            }
        }
        for &ip in &ips {
            if let Some(old_id) = self.by_ip.insert(ip, peer_id)
                && let Some(previous) = self.known.get_mut(&old_id)
            {
                previous.discard(old_id, &mut self.by_endpoint, &mut self.fallbacks, now);
            }
        }
        self.known.insert(
            peer_id,
            Introduction {
                info,
                ips,
                expires,
                refresh_at,
                path,
                retired: false,
                retired_at: None,
                last_uplink: target.map(|_| now),
                punch_sent: false,
            },
        );
        Ok(true)
    }
}
impl Introduction {
    pub(super) fn pair_id(&self) -> [u8; 16] {
        self.info.pair_id.as_slice().try_into().unwrap()
    }

    pub(super) fn retire(
        &mut self,
        id: PeerId,
        endpoints: &mut HashMap<SocketAddr, PeerId>,
        fallbacks: &mut Vec<Fallback>,
        now: Instant,
    ) {
        if self.retired {
            return;
        }
        note_fallback(fallbacks, &self.ips);
        self.retire_inner(id, endpoints, now);
    }

    fn discard(
        &mut self,
        id: PeerId,
        endpoints: &mut HashMap<SocketAddr, PeerId>,
        fallbacks: &mut Vec<Fallback>,
        now: Instant,
    ) {
        for &ip in &self.ips {
            let event = Fallback::Discard(ip);
            if !fallbacks.contains(&event) {
                fallbacks.push(event);
            }
        }
        self.retire_inner(id, endpoints, now);
    }

    fn retire_inner(
        &mut self,
        id: PeerId,
        endpoints: &mut HashMap<SocketAddr, PeerId>,
        now: Instant,
    ) {
        if self.retired {
            return;
        }
        self.retired = true;
        self.retired_at = Some(now);
        if let Some(path) = self.path.take() {
            for candidate in path.candidates {
                remove_endpoint(endpoints, candidate.endpoint, id);
            }
        }
    }
}

pub(super) fn note_fallback(fallbacks: &mut Vec<Fallback>, ips: &[IpAddr]) {
    for &ip in ips {
        let event = Fallback::Replay(ip);
        if !fallbacks.contains(&event) {
            fallbacks.push(event);
        }
    }
}

pub(super) fn remove_endpoint(
    index: &mut HashMap<SocketAddr, PeerId>,
    endpoint: SocketAddr,
    id: PeerId,
) {
    if index.get(&endpoint) == Some(&id) {
        index.remove(&endpoint);
    }
}

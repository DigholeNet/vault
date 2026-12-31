// SPDX-License-Identifier: MIT
//! Direct-path probes, packet admission and authenticated delivery.

use super::*;

impl Discovery {
    pub fn poll_paths(
        &mut self,
        socket: &UdpSocket,
        buffer: &mut Buffer,
        now: Instant,
    ) -> Vec<Data> {
        if !self.enabled || self.socket.is_none() {
            return Vec::new();
        }
        let Some(lease_now) = self.expire(now) else {
            return Vec::new();
        };
        self.update_mtu(now);
        let allow_lan = self.socket.as_ref().map(|socket| &socket.allow_lan);
        let mut active = self
            .known
            .values()
            .filter_map(|entry| entry.path.as_ref())
            .filter(|path| path.validating(now))
            .count();
        let mut rediscover = Vec::new();
        let mut punches = Vec::new();
        for (&id, entry) in &mut self.known {
            if let Some(path) = &mut entry.path {
                let was_validating = path.validating(now);
                if let Some(removed) = path.expire_mapping(now, lease_now) {
                    remove_endpoint(&mut self.by_endpoint, removed, id);
                }
                let can_validate = was_validating || active < MAX_PENDING;
                let selected = path.selected.is_some();
                if (selected || can_validate)
                    && path.lan_check_due(now)
                    && allow_lan.is_some_and(|allow| !allow(path.candidates[1].endpoint))
                {
                    let removed = path.candidates[1].endpoint;
                    remove_endpoint(&mut self.by_endpoint, removed, id);
                    path.remove_lan(now, self.wire_size);
                }
                let observed = path.candidates[0].endpoint;
                let mut sent_probe = false;
                let header = protocol::register_header(self.local_id, id);
                let keep = path.poll(
                    now,
                    self.wire_size,
                    can_validate,
                    |crypto, endpoint, data, size| {
                        if self
                            .by_endpoint
                            .get(&endpoint)
                            .is_none_or(|other| *other == id)
                            && protocol::build_peer_register(buffer, crypto, &header, data, size)
                                .is_ok()
                        {
                            let sent = socket
                                .try_send_to(
                                    buffer.as_ref(),
                                    wire_endpoint(endpoint, self.supernode),
                                )
                                .is_ok();
                            sent_probe |=
                                sent && endpoint == observed && size == protocol::REGISTER_MIN;
                        }
                    },
                );
                active = active - usize::from(was_validating)
                    + usize::from(keep && path.validating(now));
                if !keep {
                    entry.retire(id, &mut self.by_endpoint, &mut self.fallbacks, now);
                } else if selected && path.selected.is_none() {
                    note_fallback(&mut self.fallbacks, &entry.ips);
                    info!(peer = %id, "Peer path timed out, relaying");
                }
                if sent_probe
                    && !selected
                    && !entry.punch_sent
                    && entry
                        .last_uplink
                        .is_some_and(|last| now - last < crate::peer_path::UPLINK_ACTIVE)
                {
                    entry.punch_sent = true;
                    punches.push(Data::Punch(PeerPunch {
                        peer_id: id.0.to_vec(),
                        pair_id: entry.info.pair_id.clone(),
                    }));
                }
            }
            if entry.retired
                && entry
                    .last_uplink
                    .is_some_and(|last| now - last < crate::peer_path::UPLINK_ACTIVE)
                && let Some(&ip) = entry.ips.iter().find(|ip| self.by_ip.get(*ip) == Some(&id))
            {
                rediscover.push((ip, entry.pair_id()));
            }
        }
        self.by_endpoint.retain(|endpoint, id| {
            self.known.get(id).is_some_and(|entry| {
                entry.path.as_ref().is_some_and(|path| {
                    path.candidates
                        .iter()
                        .any(|candidate| candidate.registered && candidate.endpoint == *endpoint)
                })
            })
        });
        for (ip, pair) in rediscover {
            self.queue(ip, QueryKind::Replace(pair), now);
        }
        punches
    }

    pub fn send_direct(
        &mut self,
        socket: &UdpSocket,
        buffer: &mut Buffer,
        packet: &[u8],
        ip: IpAddr,
        now: Instant,
    ) -> DirectSend {
        if self.fallbacks.contains(&Fallback::Discard(ip)) {
            return DirectSend::Discard;
        }
        if !self.enabled || self.socket.is_none() {
            return DirectSend::Relay;
        }
        self.update_mtu(now);
        let wire_size = packet.len().saturating_add(protocol::DATA_OVERHEAD);
        if wire_size > self.wire_size
            || self.wire_size > protocol::REGISTER_MAX
            || !source(packet).is_some_and(|ip| self.is_local(ip))
        {
            return DirectSend::Relay;
        }
        let Some(&id) = self.by_ip.get(&ip) else {
            return DirectSend::Relay;
        };
        let Some(entry) = self.known.get_mut(&id) else {
            return DirectSend::Relay;
        };
        if (self.clock)().is_none_or(|time| time >= entry.expires) {
            entry.retire(id, &mut self.by_endpoint, &mut self.fallbacks, now);
            return DirectSend::Relay;
        }
        let Some(path) = &mut entry.path else {
            return DirectSend::Relay;
        };
        let Some(index) = path.selected else {
            return DirectSend::Relay;
        };
        if path.suspending() {
            return DirectSend::Suspend;
        }
        buffer.clear();
        use std::io::Write;
        if buffer.write_all(packet).is_err()
            || protocol::build_data_interface(buffer, &path.crypto).is_err()
        {
            return DirectSend::Relay;
        }
        let endpoint = path.candidates[index].endpoint;
        if (self.clock)()
            .is_none_or(|time| time >= entry.expires || path.mapping_expired(endpoint, time))
        {
            return DirectSend::Relay;
        }
        let endpoint = wire_endpoint(endpoint, self.supernode);
        match socket.try_send_to(buffer.as_ref(), endpoint) {
            Ok(_) => {
                path.on_direct_traffic(now, wire_size);
                DirectSend::Sent
            }
            Err(error) => {
                if error.kind() != std::io::ErrorKind::WouldBlock {
                    let mtu_failure = (error.raw_os_error()
                        == Some(crate::metrics::MESSAGE_TOO_LARGE))
                    .then_some(self.wire_size);
                    path.fallback(now, mtu_failure);
                    note_fallback(&mut self.fallbacks, &entry.ips);
                    info!(peer = %id, %error, "Peer send failed, relaying");
                }
                DirectSend::Relay
            }
        }
    }

    pub fn admit(&self, source: SocketAddr, packet: &[u8]) -> bool {
        if !self.enabled || self.socket.is_none() {
            return false;
        }
        let source = canonical(source);
        match packet.first() {
            Some(&protocol::PEER_REGISTER)
                if (protocol::REGISTER_MIN..=protocol::REGISTER_MAX).contains(&packet.len())
                    && packet[17..33] == self.local_id.0
                    && source.port() != 0
                    && source != canonical(self.supernode) =>
            {
                let id = PeerId(packet[1..17].try_into().unwrap());
                self.known.get(&id).is_some_and(|e| {
                    e.path.as_ref().is_some_and(|path| {
                        path.candidates
                            .iter()
                            .any(|candidate| candidate.endpoint.ip() == source.ip())
                    })
                })
            }
            Some(&protocol::DATA_INTERFACE)
                if (protocol::DATA_OVERHEAD..=protocol::REGISTER_MAX).contains(&packet.len()) =>
            {
                self.by_endpoint.contains_key(&source)
            }
            _ => false,
        }
    }

    pub fn receive_direct(
        &mut self,
        socket: &UdpSocket,
        buffer: &mut Buffer,
        from: SocketAddr,
        packet: &mut Vec<u8>,
        now: Instant,
    ) -> Option<DirectAuthorization> {
        self.update_mtu(now);
        if !self.admit(from, packet) {
            return None;
        }
        let from = canonical(from);
        if packet[0] == protocol::PEER_REGISTER {
            let id = PeerId(packet[1..17].try_into().unwrap());
            if self
                .by_endpoint
                .get(&from)
                .is_some_and(|other| *other != id)
            {
                return None;
            }
            let entry = self.known.get_mut(&id).unwrap();
            if (self.clock)().is_none_or(|time| time >= entry.expires) {
                entry.retire(id, &mut self.by_endpoint, &mut self.fallbacks, now);
                return None;
            }
            let path = entry.path.as_mut().unwrap();
            let Ok(message) = protocol::parse_peer_register(packet, &path.crypto) else {
                return None;
            };
            let index = match &message {
                Register::Request(_) => path.registration_candidate(from),
                Register::Response(response) => path.ack_candidate(from, response.cookie, now),
            }?;
            if (self.clock)().is_none_or(|time| {
                time >= entry.expires || path.mapping_expired(path.candidates[index].endpoint, time)
            }) {
                return None;
            }
            if path.is_lan(index)
                && self
                    .socket
                    .as_ref()
                    .is_some_and(|socket| !(socket.allow_lan)(from))
            {
                remove_endpoint(&mut self.by_endpoint, path.candidates[index].endpoint, id);
                path.remove_lan(now, self.wire_size);
                return None;
            }
            let start = protocol::REGISTER_HEADER;
            let counter =
                u64::from_le_bytes(packet[start..start + crate::EXTRA_LEN].try_into().unwrap());
            let candidate = &path.candidates[index];
            let rebound = candidate.endpoint != from;
            if rebound {
                if candidate
                    .latest_registration
                    .is_some_and(|seen| counter <= seen)
                {
                    return None;
                }
                let previous = candidate.endpoint;
                remove_endpoint(&mut self.by_endpoint, previous, id);
                note_fallback(&mut self.fallbacks, &entry.ips);
                path.rebind(index, from, now);
                debug!(peer = %id, %previous, endpoint = %from, "Learned peer UDP endpoint");
            }
            let candidate = &mut path.candidates[index];
            candidate.latest_registration = Some(
                candidate
                    .latest_registration
                    .map_or(counter, |seen| seen.max(counter)),
            );
            match message {
                Register::Request(request) => {
                    path.candidates[index].registered = true;
                    self.by_endpoint.insert(from, id);
                    let header = protocol::register_header(self.local_id, id);
                    let reply = Register::Response(PeerRegisterResponse {
                        cookie: request.cookie,
                    });
                    if protocol::build_peer_register(
                        buffer,
                        &path.crypto,
                        &header,
                        reply,
                        protocol::REGISTER_MIN,
                    )
                    .is_ok()
                    {
                        let _ = socket
                            .try_send_to(buffer.as_ref(), wire_endpoint(from, self.supernode));
                    }
                }
                Register::Response(response) => {
                    // An ACK from a changed port can discover that port. A
                    // probe addressed to the new port must validate it.
                    if rebound {
                        return None;
                    }
                    if path.acknowledge(index, response.cookie, self.wire_size, now) {
                        info!(peer = %id, endpoint = %from, "Peer path verified");
                    }
                    if path.candidates[index].registered {
                        self.by_endpoint.insert(from, id);
                    }
                }
            }
            return None;
        }
        let &id = self.by_endpoint.get(&from)?;
        let entry = self.known.get_mut(&id)?;
        let Some(lease_now) = (self.clock)().filter(|&time| time < entry.expires) else {
            entry.retire(id, &mut self.by_endpoint, &mut self.fallbacks, now);
            return None;
        };
        let path = entry.path.as_mut().unwrap();
        if path.mapping_expired(from, lease_now) {
            return None;
        }
        let Ok(plain) = path
            .crypto
            .decrypt_slice(&mut packet[1..], protocol::DATA_INTERFACE)
        else {
            return None;
        };
        if !source(plain).is_some_and(|ip| entry.ips.contains(&ip)) {
            return None;
        }
        let destination = destination(plain);
        let len = plain.len();
        let Some(lease_now) = (self.clock)().filter(|&time| time < entry.expires) else {
            entry.retire(id, &mut self.by_endpoint, &mut self.fallbacks, now);
            return None;
        };
        if path.mapping_expired(from, lease_now) {
            return None;
        }
        path.on_direct_traffic(now, 0);
        let pair = entry.pair_id();
        if !destination.is_some_and(|ip| self.is_local(ip)) {
            return None;
        }
        packet.copy_within(1 + crate::EXTRA_LEN..1 + crate::EXTRA_LEN + len, 0);
        packet.truncate(len);
        Some(DirectAuthorization {
            peer: id,
            pair,
            endpoint: from,
        })
    }

    pub fn authorizes(&self, authorization: DirectAuthorization) -> bool {
        self.enabled
            && self.by_endpoint.get(&authorization.endpoint) == Some(&authorization.peer)
            && self.known.get(&authorization.peer).is_some_and(|entry| {
                entry.pair_id() == authorization.pair
                    && (self.clock)().is_some_and(|now| {
                        now < entry.expires
                            && entry.path.as_ref().is_some_and(|path| {
                                !path.mapping_expired(authorization.endpoint, now)
                            })
                    })
            })
    }
}

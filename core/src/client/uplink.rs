// SPDX-License-Identifier: MIT
//! Bounded peer queues, relay replay and the uplink sender.

use super::*;

const PEER_BUFFER_BYTES: usize = 256 * 1024;
const TOTAL_BUFFER_BYTES: usize = 2 * 1024 * 1024;
const PEER_BUFFER_PACKETS: usize = 256;
const TOTAL_BUFFER_PACKETS: usize = 2048;
const RECENT_DIRECT: Duration = Duration::from_secs(6);
const SUSPEND_TIMEOUT: Duration = Duration::from_secs(8);

struct BufferedPacket {
    data: Vec<u8>,
    at: Instant,
}

#[derive(Default)]
struct PeerBuffers {
    pending: VecDeque<BufferedPacket>,
    recent: VecDeque<BufferedPacket>,
    bytes: usize,
    packets: usize,
}

impl PeerBuffers {
    fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.recent.is_empty()
    }
}

#[derive(Default)]
struct PathBuffers {
    peers: HashMap<IpAddr, PeerBuffers>,
    relay: VecDeque<BufferedPacket>,
    bytes: usize,
    packets: usize,
}

impl PathBuffers {
    fn fits(&self, ip: IpAddr, len: usize) -> bool {
        let peer = self.peers.get(&ip);
        self.bytes + len <= TOTAL_BUFFER_BYTES
            && self.packets < TOTAL_BUFFER_PACKETS
            && peer.is_none_or(|peer| {
                peer.bytes + len <= PEER_BUFFER_BYTES && peer.packets < PEER_BUFFER_PACKETS
            })
    }

    fn suspend(&mut self, ip: IpAddr, data: Vec<u8>, now: Instant) -> Result<(), Vec<u8>> {
        if !self.fits(ip, data.len()) {
            return Err(data);
        }
        self.bytes += data.len();
        self.packets += 1;
        let peer = self.peers.entry(ip).or_default();
        peer.bytes += data.len();
        peer.packets += 1;
        peer.pending.push_back(BufferedPacket { data, at: now });
        Ok(())
    }

    fn evict_recent(&mut self, ip: IpAddr, len: usize) {
        while !self.fits(ip, len) {
            let per_peer_full = self.peers.get(&ip).is_some_and(|peer| {
                peer.bytes + len > PEER_BUFFER_BYTES || peer.packets >= PEER_BUFFER_PACKETS
            });
            let oldest = if per_peer_full {
                Some(ip)
            } else {
                self.peers
                    .iter()
                    .filter_map(|(&ip, peer)| peer.recent.front().map(|packet| (ip, packet.at)))
                    .min_by_key(|(_, at)| *at)
                    .map(|(ip, _)| ip)
            };
            let Some(oldest) = oldest else {
                break;
            };
            let Some(packet) = self
                .peers
                .get_mut(&oldest)
                .and_then(|peer| peer.recent.pop_front())
            else {
                break;
            };
            self.bytes -= packet.data.len();
            self.packets -= 1;
            let peer = self.peers.get_mut(&oldest).unwrap();
            peer.bytes -= packet.data.len();
            peer.packets -= 1;
            if peer.is_empty() {
                self.peers.remove(&oldest);
            }
        }
    }

    fn record_direct(&mut self, ip: IpAddr, data: Vec<u8>, now: Instant) {
        self.evict_recent(ip, data.len());
        if !self.fits(ip, data.len()) {
            return;
        }
        self.bytes += data.len();
        self.packets += 1;
        let peer = self.peers.entry(ip).or_default();
        peer.bytes += data.len();
        peer.packets += 1;
        peer.recent.push_back(BufferedPacket { data, at: now });
    }

    fn has_pending(&self, ip: IpAddr) -> bool {
        self.peers
            .get(&ip)
            .is_some_and(|peer| !peer.pending.is_empty())
    }

    fn pending_ips(&self) -> Vec<IpAddr> {
        self.peers
            .iter()
            .filter(|(_, peer)| !peer.pending.is_empty())
            .map(|(&ip, _)| ip)
            .collect()
    }

    fn pop_pending(&mut self, ip: IpAddr) -> Option<BufferedPacket> {
        let peer = self.peers.get_mut(&ip)?;
        let packet = peer.pending.pop_front()?;
        self.bytes -= packet.data.len();
        self.packets -= 1;
        peer.bytes -= packet.data.len();
        peer.packets -= 1;
        if peer.is_empty() {
            self.peers.remove(&ip);
        }
        Some(packet)
    }

    fn push_pending_front(&mut self, ip: IpAddr, packet: BufferedPacket) {
        self.bytes += packet.data.len();
        self.packets += 1;
        let peer = self.peers.entry(ip).or_default();
        peer.bytes += packet.data.len();
        peer.packets += 1;
        peer.pending.push_front(packet);
    }

    fn fallback(&mut self, ip: IpAddr, now: Instant) {
        if let Some(peer) = self.peers.remove(&ip) {
            // Fallback can run before the periodic prune. Only replay fresh
            // direct packets. Pending packets have never been sent.
            for packet in peer.recent {
                if now.saturating_duration_since(packet.at) < RECENT_DIRECT {
                    self.relay.push_back(packet);
                } else {
                    self.bytes -= packet.data.len();
                    self.packets -= 1;
                }
            }
            self.relay.extend(peer.pending);
        }
    }

    fn discard(&mut self, ip: IpAddr) {
        if let Some(peer) = self.peers.remove(&ip) {
            self.bytes -= peer.bytes;
            self.packets -= peer.packets;
        }
        let mut bytes = 0;
        let mut packets = 0;
        self.relay.retain(|packet| {
            if destination(&packet.data) == Some(ip) {
                bytes += packet.data.len();
                packets += 1;
                false
            } else {
                true
            }
        });
        self.bytes -= bytes;
        self.packets -= packets;
    }

    fn push_relay(&mut self, packet: BufferedPacket) {
        self.bytes += packet.data.len();
        self.packets += 1;
        self.relay.push_back(packet);
    }

    fn pop_relay(&mut self) -> Option<BufferedPacket> {
        let packet = self.relay.pop_front()?;
        self.bytes -= packet.data.len();
        self.packets -= 1;
        Some(packet)
    }

    fn prune(&mut self, now: Instant) {
        for peer in self.peers.values_mut() {
            while peer
                .recent
                .front()
                .is_some_and(|packet| now.saturating_duration_since(packet.at) >= RECENT_DIRECT)
            {
                let packet = peer.recent.pop_front().unwrap();
                self.bytes -= packet.data.len();
                self.packets -= 1;
                peer.bytes -= packet.data.len();
                peer.packets -= 1;
            }
            while peer
                .pending
                .front()
                .is_some_and(|packet| now.saturating_duration_since(packet.at) >= SUSPEND_TIMEOUT)
            {
                let packet = peer.pending.pop_front().unwrap();
                peer.bytes -= packet.data.len();
                peer.packets -= 1;
                self.relay.push_back(packet);
            }
        }
        self.peers.retain(|_, peer| !peer.is_empty());
    }
}

fn apply_fallbacks(discovery: &SharedDiscovery, buffers: &mut PathBuffers) -> bool {
    let fallbacks = discovery
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take_fallbacks();
    let changed = !fallbacks.is_empty();
    for event in fallbacks {
        match event {
            Fallback::Replay(ip) => buffers.fallback(ip, Instant::now()),
            Fallback::Discard(ip) => buffers.discard(ip),
        }
    }
    changed
}

#[allow(clippy::too_many_arguments)]
async fn relay_packet(
    socket: &UdpSocket,
    crypto: &CryptoCore,
    remote_addr: SocketAddr,
    counters: &UplinkCounters,
    report: &mut UplinkReport,
    discovery: Option<&SharedDiscovery>,
    buf: &mut Buffer,
    data: Vec<u8>,
) {
    buf.clear();
    if data.len() > 65_507 - EXTRA_LEN - 1 - crate::TAG_LEN
        || buf.write_all(&data).is_err()
        || protocol::build_data_interface(buf, crypto).is_err()
    {
        counters.build_failures.fetch_add(1, Ordering::Relaxed);
        report.build_failure();
        return;
    }
    match socket.send_to(buf.as_ref(), remote_addr).await {
        Ok(_) => {
            counters
                .bytes_sent
                .fetch_add(data.len() as u64, Ordering::Relaxed);
            counters.packets_sent.fetch_add(1, Ordering::Relaxed);
            report.sent(data.len());
            if let Some(discovery) = discovery
                && let Some(ip) = destination(&data)
            {
                discovery
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .observe(ip, Instant::now());
            }
        }
        Err(error) => {
            counters.send_failures.fetch_add(1, Ordering::Relaxed);
            report.send_error(&error);
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn flush_buffers(
    socket: &UdpSocket,
    crypto: &CryptoCore,
    remote_addr: SocketAddr,
    counters: &UplinkCounters,
    report: &mut UplinkReport,
    discovery: &SharedDiscovery,
    buffers: &mut PathBuffers,
    buf: &mut Buffer,
) {
    apply_fallbacks(discovery, buffers);
    buffers.prune(Instant::now());
    for ip in buffers.pending_ips() {
        while let Some(packet) = buffers.pop_pending(ip) {
            let now = Instant::now();
            let result = discovery
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send_direct(socket, buf, &packet.data, ip, now);
            match result {
                DirectSend::Sent => {
                    discovery
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .observe(ip, now);
                    counters
                        .bytes_sent
                        .fetch_add(packet.data.len() as u64, Ordering::Relaxed);
                    counters
                        .direct_bytes_sent
                        .fetch_add(packet.data.len() as u64, Ordering::Relaxed);
                    counters.packets_sent.fetch_add(1, Ordering::Relaxed);
                    report.sent(packet.data.len());
                    buffers.record_direct(ip, packet.data, now);
                }
                DirectSend::Suspend => {
                    buffers.push_pending_front(ip, packet);
                    break;
                }
                DirectSend::Relay => {
                    apply_fallbacks(discovery, buffers);
                    buffers.push_relay(packet);
                }
                DirectSend::Discard => {}
            }
        }
    }
    apply_fallbacks(discovery, buffers);
    while let Some(packet) = buffers.pop_relay() {
        relay_packet(
            socket,
            crypto,
            remote_addr,
            counters,
            report,
            Some(discovery),
            buf,
            packet.data,
        )
        .await;
    }
}

impl ClientInner {
    /// Drains the uplink queue: encrypts each queued packet and sends it to
    /// the peer. Reuses a single Buffer across packets so the hot path does
    /// not allocate/zero 64KB per packet.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_uplink_loop(
        socket: Arc<UdpSocket>,
        crypto: Arc<CryptoCore>,
        remote_addr: SocketAddr,
        mut rx: mpsc::Receiver<Vec<u8>>,
        counters: Arc<UplinkCounters>,
        queue_metrics: Arc<UplinkQueueMetrics>,
        generation: u64,
        discovery: Option<SharedDiscovery>,
    ) {
        let mut buf = Buffer::new(EXTRA_LEN + 1);
        let mut report = UplinkReport::new(queue_metrics.clone(), remote_addr, generation);
        let mut buffers = PathBuffers::default();
        let mut flush_tick = interval(Duration::from_millis(100));
        let mut ticker = maintenance_interval();
        loop {
            tokio::select! {
                packet = rx.recv() => {
                    let Some(mut data) = packet else { break; };
                    queue_metrics.queue.observe(rx.len().saturating_add(1));
                    if let Some(discovery) = &discovery
                        && let Some(ip) = destination(&data)
                    {
                        let now = Instant::now();
                        if apply_fallbacks(discovery, &mut buffers) {
                            flush_buffers(
                                &socket,
                                &crypto,
                                remote_addr,
                                &counters,
                                &mut report,
                                discovery,
                                &mut buffers,
                                &mut buf,
                            )
                            .await;
                        }
                        if buffers.has_pending(ip) {
                            match buffers.suspend(ip, data, now) {
                                Ok(()) => continue,
                                Err(returned) => data = returned,
                            }
                        } else {
                            let result = discovery
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .send_direct(&socket, &mut buf, &data, ip, now);
                            match result {
                                DirectSend::Sent => {
                                    discovery
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .observe(ip, now);
                                    counters.bytes_sent.fetch_add(data.len() as u64, Ordering::Relaxed);
                                    counters.direct_bytes_sent.fetch_add(data.len() as u64, Ordering::Relaxed);
                                    counters.packets_sent.fetch_add(1, Ordering::Relaxed);
                                    report.sent(data.len());
                                    buffers.record_direct(ip, data, now);
                                    continue;
                                }
                                DirectSend::Suspend => {
                                    match buffers.suspend(ip, data, now) {
                                        Ok(()) => continue,
                                        Err(returned) => data = returned,
                                    }
                                }
                                DirectSend::Relay => {}
                                DirectSend::Discard => continue,
                            }
                        }
                        flush_buffers(
                            &socket,
                            &crypto,
                            remote_addr,
                            &counters,
                            &mut report,
                            discovery,
                            &mut buffers,
                            &mut buf,
                        )
                        .await;
                        relay_packet(
                            &socket,
                            &crypto,
                            remote_addr,
                            &counters,
                            &mut report,
                            Some(discovery),
                            &mut buf,
                            data,
                        )
                        .await;
                        continue;
                    }
                    relay_packet(
                        &socket,
                        &crypto,
                        remote_addr,
                        &counters,
                        &mut report,
                        discovery.as_ref(),
                        &mut buf,
                        data,
                    )
                    .await;
                }
                _ = flush_tick.tick(), if discovery.is_some() => {
                    if let Some(discovery) = &discovery {
                        flush_buffers(
                            &socket,
                            &crypto,
                            remote_addr,
                            &counters,
                            &mut report,
                            discovery,
                            &mut buffers,
                            &mut buf,
                        )
                        .await;
                    }
                }
                _ = ticker.tick() => {
                    report.report_if_due();
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/client/uplink.rs"]
mod tests;

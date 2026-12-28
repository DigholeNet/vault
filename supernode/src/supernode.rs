// SPDX-License-Identifier: MIT
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    sync::Arc,
    time::Instant,
};
use tracing::{debug, error, info, warn};
use vault_core::device::{Address, DeviceType, Ipv4, Ipv6, parse};
use vault_core::metrics::forwarding::{ForwardingMetrics, IoEvent, PeerEvent};
use vault_core::{
    Algorithm, Buffer, CryptoCore, Handshake, PROTOCOL_VERSION, Peer, PeerId, Peers, Role,
    SysSignal, SystemTimeSource, Time, TimeSource, WaitImpl, WaitResult, create_ecdh_keypair,
    device::{self, TunTapDevice},
    pake, protocol, select_algorithm, supported_algorithms,
};

use crate::config::SuperNodeConfig;
use crate::handshake::{
    HandshakeReplay, PendingHandshake, decrypt_preserving_packet, expire_pending,
};
use crate::ip::{IpManager, Ipv4Cidr, Ipv4Pool, Ipv6Cidr, Ipv6Pool};
use crate::limiter::InitLimiter;
use crate::network::{
    NetworkSetup, SystemBackend, configure_udp_buffers, recv_batch, udp_socket_sample,
};
use crate::p2p::Directory;

/// Peers idle longer than this are dropped from the routing tables; the IP
/// lease (300s) survives so a reconnecting peer reuses its old address.
const PEER_IDLE_TIMEOUT_SECS: Time = 60;
/// Unconfirmed handshakes older than this release their own temporary
/// reservations; borrowed established leases are never revoked.
const PENDING_HANDSHAKE_TIMEOUT_SECS: Time = 15;
/// Max concurrent unconfirmed handshakes. Each holds a reservation, so the
/// cap bounds how much of the address pool unauthenticated INIT spam can
/// tie up between sweeps.
const MAX_PENDING_HANDSHAKES: usize = 32;
/// Decrypt failures tolerated before a pending handshake is dropped, so a
/// single spoofed or corrupted packet cannot kill a legitimate handshake.
const MAX_PENDING_DECRYPT_FAILURES: u8 = 3;

/// Quote and bound client-reported labels before placing them in a log record.
/// These labels remain untrusted even after session authentication.
fn client_label(value: &str) -> String {
    if value.is_empty() {
        return "-".into();
    }
    let mut chars = value.chars();
    let label: String = chars.by_ref().take(128).collect();
    let suffix = if chars.next().is_some() { "…" } else { "" };
    format!("{label:?}{suffix}")
}

pub struct SuperNode<TS: TimeSource> {
    config: SuperNodeConfig,
    signal: Arc<SysSignal>,
    socket: Arc<UdpSocket>,
    /// RAII cleanup also rolls back a partially failed startup.
    _network: NetworkSetup<SystemBackend>,
    device: Arc<TunTapDevice>,
    ip_manager: IpManager<TS>,
    peers: Peers<TS>,
    directory: Directory,
    /// Handshakes answered but not yet confirmed by an encrypted client
    /// packet, keyed by source address.
    pending: HashMap<SocketAddr, PendingHandshake>,
    /// Per-source-IP INIT rate limiting and failure-based banning.
    init_limiter: InitLimiter<TS>,
    replay: HandshakeReplay,
    supported_algorithms: Vec<Algorithm>,
    id: PeerId,
    metrics: ForwardingMetrics,
    socket_inode: Option<u64>,
}

fn init_ipv4_pool(ipv4: &Ipv4Cidr) -> anyhow::Result<Ipv4Pool> {
    let pool = Ipv4Pool::new(*ipv4);
    Ok(pool)
}

fn init_ipv6_pool(ipv6: &Ipv6Cidr) -> anyhow::Result<Ipv6Pool> {
    let pool = Ipv6Pool::new(*ipv6);
    Ok(pool)
}

fn is_would_block(err: &anyhow::Error) -> bool {
    err.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
}

fn bind_socket(port: u16) -> std::io::Result<UdpSocket> {
    let ipv6 = (|| -> std::io::Result<UdpSocket> {
        let socket = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
        // Override bindv6only for this listener, without changing host settings.
        socket.set_only_v6(false)?;
        socket.bind(&SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port).into())?;
        Ok(socket.into())
    })();
    match ipv6 {
        Ok(socket) => Ok(socket),
        Err(error) => {
            warn!("IPv6 socket setup failed ({error}), falling back to IPv4");
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))
        }
    }
}

impl<TS: TimeSource> SuperNode<TS> {
    pub fn new(config: SuperNodeConfig, signal: Arc<SysSignal>) -> anyhow::Result<Self> {
        let socket = bind_socket(config.get_port())?;
        configure_udp_buffers(&socket)?;
        // Non-blocking: a full send buffer must not stall every client.
        socket
            .set_nonblocking(true)
            .map_err(|e| anyhow::anyhow!("Failed to set socket non-blocking: {}", e))?;
        let socket = Arc::new(socket);

        let mut ipv4_pool = config.get_ipv4().as_ref().and_then(|ipv4| {
            let r = init_ipv4_pool(ipv4);
            if let Ok(r) = r {
                info!(
                    "init ipv4 pool: {} network: {} netmask: {} broadcast: {}",
                    r.cidr_string(),
                    r.network(),
                    r.netmask(),
                    r.broadcast()
                );
                Some(r)
            } else {
                error!("init ipv4 range error.");
                None
            }
        });

        let mut ipv6_pool = config.get_ipv6().as_ref().and_then(|ipv6| {
            let r = init_ipv6_pool(ipv6);
            if let Ok(r) = r {
                info!(
                    "init ipv6 pool: {} network: {} last: {}",
                    r.cidr_string(),
                    r.network(),
                    r.last_addr()
                );
                Some(r)
            } else {
                error!("init ipv6 range error.");
                None
            }
        });

        // Reserve local interface addresses that fall inside the pools so they
        // are never assigned to clients (e.g. when the server's real IPv6
        // overlaps with the TUN subnet).
        for i in &pnet_datalink::interfaces() {
            if i.is_loopback() {
                continue;
            }
            for ip_net in &i.ips {
                match ip_net.ip() {
                    IpAddr::V4(ip) => {
                        if let Some(p) = ipv4_pool.as_mut()
                            && p.reserve(ip)
                        {
                            info!("reserve interface ipv4: {} ({})", ip, i.name);
                        }
                    }
                    IpAddr::V6(ip) => {
                        if let Some(p) = ipv6_pool.as_mut()
                            && p.reserve(ip)
                        {
                            info!("reserve interface ipv6: {} ({})", ip, i.name);
                        }
                    }
                }
            }
        }

        let ipv4 = ipv4_pool.as_mut().and_then(|p| {
            p.allocate().ok().map(|ip| Ipv4 {
                ip,
                netmask: p.netmask(),
            })
        });
        let ipv6 = ipv6_pool.as_mut().and_then(|p| {
            p.allocate().ok().map(|ip| Ipv6 {
                ip,
                prefix_len: p.prefix_len(),
            })
        });

        if ipv4.is_none() && ipv6.is_none() {
            return Err(anyhow::anyhow!("Failed to allocate IP for TUN device"));
        }

        let device = device::setup_device(config.get_iface(), &device::DeviceType::Tun)?;
        // Non-blocking: a stalled TUN queue must not stall every client.
        device
            .set_nonblocking()
            .map_err(|e| anyhow::anyhow!("Failed to set device non-blocking: {}", e))?;
        let device = Arc::new(device);
        device
            .set_ip(ipv4.as_ref(), ipv6.as_ref())
            .map_err(|e| anyhow::anyhow!("Failed to set device address: {}", e))?;

        let ip_manager = IpManager::<TS>::new(ipv4_pool, ipv6_pool)?;

        // Route ownership, not hardware type, determines a usable exit.
        // This includes container veth, bridges, bonds and VLAN interfaces.
        let interfaces = crate::network::route_interfaces(
            device.get_ifname(),
            config.get_ipv4().is_some(),
            config.get_ipv6().is_some(),
        )?;

        let mut network = NetworkSetup::new(SystemBackend);
        let ipv4_cidr = config.get_ipv4().map(ToString::to_string);
        let ipv6_cidr = config.get_ipv6().map(ToString::to_string);
        network.configure(
            device.get_ifname(),
            ipv4_cidr.as_deref(),
            ipv6_cidr.as_deref(),
            &interfaces,
        )?;

        let socket_inode = std::fs::metadata(format!("/proc/self/fd/{}", socket.as_raw_fd()))
            .ok()
            .map(|metadata| metadata.ino());
        let metrics = ForwardingMetrics::new(socket_inode.and_then(udp_socket_sample));

        let directory = Directory::new();
        Ok(Self {
            config,
            signal,
            socket,
            device,
            ip_manager,
            peers: Default::default(),
            directory,
            pending: HashMap::new(),
            init_limiter: InitLimiter::default(),
            replay: HandshakeReplay::default(),
            _network: network,
            supported_algorithms: supported_algorithms(),
            id: PeerId::default(),
            metrics,
            socket_inode,
        })
    }

    pub fn run(mut self) -> anyhow::Result<()> {
        let poll_ms = 100;
        let waiter = WaitImpl::new(self.socket.as_raw_fd(), self.device.as_raw_fd(), poll_ms)
            .map_err(|e| anyhow::anyhow!("Failed to setup poll: {}", e))?;

        let mut buffer = Buffer::new(128);
        let mut next_introduction_check = Instant::now();
        let mut next_maintenance = Instant::now();
        for evt in waiter {
            // Shutdown must not wait for maintenance or for wall time to catch up.
            if self.signal.is_exited() {
                break;
            }
            // HOT PATH
            match evt {
                WaitResult::Error(err) => {
                    self.metrics.observe(IoEvent::PollError);
                    debug!("Poll wait failed: {}, retrying...", err);
                }
                WaitResult::Timeout => {}
                WaitResult::Socket => {
                    self.handle_net_data(&mut buffer);
                }
                WaitResult::Device => {
                    let started = Instant::now();
                    self.handle_device_data(&mut buffer);
                    self.metrics.handled(started.elapsed());
                }
            }

            let started = Instant::now();
            if started >= next_maintenance {
                next_maintenance = started + std::time::Duration::from_secs(1);
                // Replay records share the clock used to validate wire timestamps.
                self.replay.sweep(SystemTimeSource::now());
                // Unconfirmed attempts may be cancelled Happy-Eyeballs losers
                // or lost responses. Reclaim them without banning the NAT IP.
                expire_pending(
                    &mut self.pending,
                    &mut self.ip_manager,
                    TS::now() - PENDING_HANDSHAKE_TIMEOUT_SECS,
                );
                // Drop stale rate-limit/ban entries.
                self.init_limiter.sweep();
                // Peer routing entries expire fast; IP leases last 300s.
                for peer in self.peers.remove_inactive_peers(PEER_IDLE_TIMEOUT_SECS) {
                    self.directory.remove(*peer.id());
                    self.metrics.remove(peer.id());
                    info!(
                        target: "client",
                        "{}, {},{}, Peer idle timeout, removed. {:?}/{:?}",
                        hex::encode(peer.id().0),
                        client_label(peer.platform()),
                        client_label(peer.device_name()),
                        peer.get_ipv4(),
                        peer.get_ipv6()
                    );
                }
                if let Err(e) = self.ip_manager.clean_expired_items(&self.peers) {
                    error!("{:?}", e)
                }
                let inode = self.socket_inode;
                self.metrics
                    .report_if_due(|| inode.and_then(udp_socket_sample));
                // Include sampling/reporting; if the report reset the window,
                // this completed maintenance cycle belongs to the next one.
                self.metrics.maintained(started.elapsed());
            }
            let now = Instant::now();
            if now >= next_introduction_check {
                next_introduction_check = now + std::time::Duration::from_millis(poll_ms as u64);
                self.send_introductions(&mut buffer, now);
            }
        }
        self.metrics
            .finish(self.socket_inode.and_then(udp_socket_sample));
        info!("Shutting down...");
        Ok(())
    }

    fn handle_net_data(&mut self, buffer: &mut Buffer) {
        let socket = Arc::clone(&self.socket);
        let result = recv_batch(&socket, buffer, |buffer, addr, started| {
            self.metrics.observe(IoEvent::UdpReceived(buffer.len()));
            // Empty datagrams must not reach take_prefix(), which would read
            // stale bytes. Invalid packets do not interrupt the receive batch.
            if buffer.is_empty() {
                self.metrics.observe(IoEvent::InvalidNetPacket);
            } else {
                if let Err(e) = self.do_handle_net_data(buffer, addr) {
                    self.metrics.observe(IoEvent::NetError(&e));
                    debug!("Handle net data error., {} : {}", addr, e);
                }
            }
            self.metrics.handled(started.elapsed());
        });
        if let Err(e) = result {
            self.metrics.observe(IoEvent::UdpReceiveError(&e));
            debug!("Receive net data error. {}", e);
        }
    }

    fn do_handle_net_data(&mut self, buffer: &mut Buffer, addr: SocketAddr) -> anyhow::Result<()> {
        let r#type = buffer.take_prefix();

        match r#type {
            protocol::INIT => {
                debug!("Receive init request:{}, {:?}", addr, buffer.len());
                // Wide per-IP attempt guard (CPU only). The counter does
                // not distinguish success from failure, so after a server
                // restart a burst of legitimate clients sharing a NAT egress
                // IP can still exceed it and get dropped. The limiter logs
                // the cause and retry window without flooding per-packet logs.
                if !self.init_limiter.check_init_allowed(addr.ip()) {
                    debug!("INIT from {} blocked (banned or over attempt limit)", addr);
                    return Ok(());
                }
                let handshake = protocol::parse_handshake(buffer.as_ref())?;
                match handshake {
                    Handshake::Request(r) => {
                        if r.version != PROTOCOL_VERSION {
                            anyhow::bail!(
                                "Unsupported protocol version {} from {}",
                                r.version,
                                addr
                            );
                        }
                        let request_key: [u8; 32] = r
                            .public_key_data
                            .as_slice()
                            .try_into()
                            .map_err(|_| anyhow::anyhow!("invalid request public key"))?;
                        self.replay.check(
                            r.id,
                            request_key,
                            r.timestamp,
                            SystemTimeSource::now(),
                        )?;
                        if self.pending.len() >= MAX_PENDING_HANDSHAKES
                            && !self.pending.contains_key(&addr)
                        {
                            warn!("Too many pending handshakes, dropping INIT from {}", addr);
                            return Ok(());
                        }
                        // Complete the PAKE exchange. finish() succeeds even
                        // on a password mismatch (the two sides just derive
                        // different keys); confirmation happens implicitly
                        // when the client's first encrypted packet decrypts.
                        let (pake_state, pake_message) =
                            pake::start_server(self.config.get_password().as_bytes(), &r.id.0);
                        let pake_key = pake_state.finish(&r.pake_message)?;
                        let algorithm =
                            select_algorithm(&self.supported_algorithms, &r.algorithms)?;
                        if let Some(algorithm) = algorithm {
                            let (private_key, ecdh_public_key) = create_ecdh_keypair()?;
                            let crypto = CryptoCore::new(
                                private_key,
                                &algorithm.algorithm_type,
                                &r.public_key_data,
                                Role::Responder,
                                &pake_key,
                            )?;

                            let registration = self.directory.registration(&r, addr);
                            let epoch = registration.as_ref().map_or(0, |r| r.epoch);
                            let reservation = self.ip_manager.reserve(&r.id)?;
                            let (ipv4, ipv6) = (reservation.ipv4, reservation.ipv6);
                            let response = protocol::build_handshake_response(
                                &self.id,
                                &pake_message,
                                &algorithm,
                                ecdh_public_key.bytes(),
                                ipv4.map_or("".to_string(), |ip| ip.to_string()),
                                self.config
                                    .get_ipv4()
                                    .as_ref()
                                    .map_or("".to_string(), |ip| ip.netmask().to_string()),
                                ipv6.map_or("".to_string(), |ip| ip.to_string()),
                                self.config
                                    .get_ipv6()
                                    .as_ref()
                                    .map_or(0, |ip| ip.prefix_len() as i32),
                                addr.ip(),
                                epoch,
                                SystemTimeSource::now(),
                                &r.public_key_data,
                                &pake_key,
                                buffer.as_ref(),
                            );
                            let response = match response {
                                Ok(response) => response,
                                Err(e) => {
                                    self.ip_manager.cancel(reservation)?;
                                    return Err(e);
                                }
                            };

                            match self.socket.send_to(response.as_ref(), addr) {
                                Ok(_) => {
                                    if let Some(old) = self.pending.remove(&addr)
                                        && let Err(e) = self.ip_manager.cancel(old.reservation)
                                    {
                                        error!("Cancel IP reservation error: {:?}", e);
                                    }
                                    let mut pending = PendingHandshake::new(
                                        &r,
                                        request_key,
                                        crypto,
                                        reservation,
                                        TS::now(),
                                    );
                                    pending.registration = registration;
                                    self.pending.insert(addr, pending);
                                    info!(
                                        target: "client",
                                        "{},{},{}, Handshake response sent; client not yet authenticated. {:?}/{:?}",
                                        hex::encode(r.id.0),
                                        client_label(&r.platform),
                                        client_label(&r.device_name),
                                        ipv4,
                                        ipv6
                                    );
                                    // Connection metadata (ephemeral public
                                    // keys) is only useful when debugging.
                                    debug!(
                                        target: "client",
                                        "{}, Handshake peer public key: {}, local public key: {}",
                                        hex::encode(r.id.0),
                                        hex::encode(&r.public_key_data),
                                        hex::encode(ecdh_public_key.bytes())
                                    );
                                }
                                Err(e) => {
                                    error!("Failed to send handshake response to {}: {}", addr, e);
                                    if let Err(e) = self.ip_manager.cancel(reservation) {
                                        error!("Cancel IP reservation error: {:?}", e);
                                    }
                                }
                            }
                        }
                    }
                    Handshake::Response(_) => {
                        error!(
                            "Unexpected handshake response from {} - should not receive response on server",
                            addr
                        );
                    }
                }
            }
            protocol::HEARTBEAT => {
                let Some(peer) = self
                    .receive_authenticated(&addr, buffer, r#type)
                    .inspect_err(|_| {
                        self.metrics.observe(IoEvent::AuthenticationFailure);
                    })?
                else {
                    self.metrics.observe(IoEvent::UnknownPeer);
                    protocol::build_rejected(buffer);
                    self.socket.send_to(buffer.as_ref(), addr)?;
                    return Ok(());
                };
                let ping = protocol::decode_ping(buffer)?;
                peer.update_active_time();
                if let Some(metrics) = self.metrics.peer(peer.id()) {
                    metrics.heartbeat();
                }
                protocol::build_heartbeat_pong(
                    buffer,
                    peer.crypto(),
                    &self.id,
                    SystemTimeSource::now(),
                    Some(ping.ts),
                )?;
                self.socket.send_to(buffer.as_ref(), addr)?;
                if let Err(e) = self.ip_manager.update(peer.id()) {
                    error!("Update ip error: {:?}", e)
                }
                debug!(
                    target: "client",
                    "{},{},{}, Received ping: {}, timestamp: {}",
                    hex::encode(peer.id().0),
                    client_label(peer.platform()),
                    client_label(peer.device_name()),
                    addr,
                    ping.ts
                );
            }
            protocol::DATA_INTERFACE => {
                let peer = self
                    .receive_authenticated(&addr, buffer, r#type)
                    .inspect_err(|_| {
                        self.metrics.observe(IoEvent::AuthenticationFailure);
                    })?;
                if let Some(peer) = peer {
                    peer.update_active_time();

                    if let Some(metrics) = self.metrics.peer(peer.id()) {
                        metrics.decrypted(buffer.len());
                    }

                    let p = parse(&DeviceType::Tun, buffer.as_ref()).inspect_err(|_| {
                        if let Some(metrics) = self.metrics.peer(peer.id()) {
                            metrics.observe(PeerEvent::InvalidPacket);
                        }
                    })?;
                    let (src, dst) = p.address;

                    // The tunnel source address must be the assigned one.
                    if let Address::Ip(src_ip) = src {
                        let valid = match src_ip {
                            IpAddr::V4(ip) => peer.get_ipv4().as_ref() == Some(&ip),
                            IpAddr::V6(ip) => peer.get_ipv6().as_ref() == Some(&ip),
                        };
                        if !valid {
                            if let Some(metrics) = self.metrics.peer(peer.id()) {
                                metrics.observe(PeerEvent::SpoofedSource);
                            }
                            debug!(
                                target: "client",
                                "{},{},{},{}, Dropping packet with spoofed source {} (assigned {:?}/{:?})",
                                hex::encode(peer.id().0),
                                client_label(peer.platform()),
                                client_label(peer.device_name()),
                                addr,
                                src_ip,
                                peer.get_ipv4(),
                                peer.get_ipv6()
                            );
                            return Ok(());
                        }
                    }

                    let written = self.device.write(buffer.as_ref());
                    if let Some(metrics) = self.metrics.peer(peer.id()) {
                        metrics.tun_write(buffer.len(), &written);
                    }
                    // Preserve nonblocking drop behavior; report losses in bounded windows.
                    if let Err(e) = written {
                        debug!(peer = %addr, "TUN write failed: {e}");
                    }

                    if let (Address::Ip(src), Address::Ip(dst)) = (src, dst) {
                        debug!(
                            "{}, Writing data to device: src: {}, dst: {} {} bytes",
                            hex::encode(peer.id().0),
                            src,
                            dst,
                            buffer.len()
                        );
                    }
                } else {
                    self.metrics.observe(IoEvent::UnknownPeer);
                    protocol::build_rejected(buffer);
                    self.socket.send_to(buffer.as_ref(), addr)?;
                    debug!("Peer not found: {}, must be reinitialized.", addr);
                }
            }
            protocol::FIND_PEER => {
                if let Some(peer) = self.peers.find_peer_by_socket(&addr) {
                    match protocol::parse_find_peer(buffer, peer.crypto())? {
                        protocol::find_peer_message::Data::Request(request) => {
                            let response = self.directory.query(
                                *peer.id(),
                                request,
                                |ip| {
                                    let target = self.peers.find_peer_by_ip(&ip)?;
                                    let remaining = self
                                        .ip_manager
                                        .remaining_lease(peer.id())
                                        .min(self.ip_manager.remaining_lease(target.id()));
                                    Some((*target.id(), remaining))
                                },
                                Instant::now(),
                            )?;
                            if let Some(response) = response {
                                protocol::build_find_peer(buffer, peer.crypto(), response)?;
                                peer.send_to(buffer.as_ref())?;
                            }
                        }
                        protocol::find_peer_message::Data::Response(response) => {
                            self.directory.acknowledge(*peer.id(), response);
                        }
                        protocol::find_peer_message::Data::Punch(notice) => {
                            if let Some((recipient, notice)) =
                                self.directory.punch(*peer.id(), notice, Instant::now())
                                && let Some(target) = self.peers.find_peer_by_socket(&recipient)
                            {
                                protocol::build_find_peer(buffer, target.crypto(), notice)?;
                                target.send_to(buffer.as_ref())?;
                            }
                        }
                        protocol::find_peer_message::Data::PunchPeer(_) => {}
                        protocol::find_peer_message::Data::Mapping(mapping) => {
                            self.directory
                                .update_mapping(*peer.id(), mapping, Instant::now());
                        }
                    }
                }
            }
            protocol::CLOSE => {
                if let Some(peer) = self.peers.find_peer_by_socket(&addr) {
                    // Only trust CLOSE if it decrypts with the peer's key
                    // and carries its own id.
                    match protocol::parse_close(buffer, peer.crypto()) {
                        Ok(id) if id == *peer.id() => {
                            info!(
                                target: "client",
                                "{},{},{} Received close from {}, peer removed",
                                hex::encode(id.0),
                                client_label(peer.platform()),
                                client_label(peer.device_name()),
                                addr
                            );
                            self.directory.remove(*peer.id());
                            self.metrics.remove(peer.id());
                            self.peers.remove_peer_by_socket(&addr);
                        }
                        Ok(id) => {
                            warn!(
                                target: "client",
                                "CLOSE id mismatch from {}: {} != {}",
                                addr,
                                hex::encode(id.0),
                                hex::encode(peer.id().0)
                            );
                        }
                        Err(e) => {
                            warn!("Invalid CLOSE from {}: {}", addr, e);
                        }
                    }
                } else {
                    debug!("CLOSE from unknown peer: {}", addr);
                }
            }
            _ => {
                self.metrics.observe(IoEvent::InvalidNetPacket);
                debug!("Type {} not supported.", r#type);
            }
        }

        Ok(())
    }

    /// Try the established key first; a fresh handshake may reuse the same
    /// public UDP endpoint. Keep the old peer until the pending key confirms.
    fn receive_authenticated(
        &mut self,
        addr: &SocketAddr,
        buffer: &mut Buffer,
        packet_type: u8,
    ) -> anyhow::Result<Option<Arc<Peer<TS>>>> {
        if let Some(peer) = self.peers.find_peer_by_socket(addr) {
            if !self.pending.contains_key(addr) {
                peer.crypto().decrypt(buffer, packet_type)?;
                return Ok(Some(peer));
            }
            match decrypt_preserving_packet(peer.crypto(), buffer, packet_type) {
                Ok(()) => return Ok(Some(peer)),
                Err(error) => {
                    return match self.promote_pending(addr, buffer, packet_type) {
                        Some(promoted) => Ok(Some(promoted)),
                        None => Err(error),
                    };
                }
            }
        }
        Ok(self.promote_pending(addr, buffer, packet_type))
    }

    /// Try to promote a pending (password-unconfirmed) handshake to a full
    /// peer by decrypting its first encrypted packet. On success the buffer
    /// is already decrypted and the new peer is returned. A few decrypt
    /// failures are tolerated so a single spoofed packet cannot kill a
    /// legitimate handshake; beyond that the entry and its owned reservation are
    /// dropped and the failure counted against the source IP.
    fn promote_pending(
        &mut self,
        addr: &SocketAddr,
        buffer: &mut Buffer,
        packet_type: u8,
    ) -> Option<Arc<Peer<TS>>> {
        let pending = self.pending.get_mut(addr)?;
        if pending.authenticate(buffer, packet_type).is_err() {
            pending.failed_decrypts += 1;
            if pending.failed_decrypts < MAX_PENDING_DECRYPT_FAILURES {
                debug!(
                    "{}, Pending handshake from {} failed decryption ({}/{})",
                    addr,
                    hex::encode(pending.id.0),
                    pending.failed_decrypts,
                    MAX_PENDING_DECRYPT_FAILURES
                );
                return None;
            }
            let pending = self.pending.remove(addr).expect("presence checked above");
            debug!(
                "{}, Pending handshake from {} failed confirmation, dropped",
                hex::encode(pending.id.0),
                addr
            );
            self.init_limiter.record_init_failure(addr.ip());
            if let Err(e) = self.ip_manager.cancel(pending.reservation) {
                error!("Cancel IP reservation error: {:?}", e);
            }
            return None;
        }
        let mut pending = self.pending.remove(addr).expect("presence checked above");
        if let Err(e) = pending.commit(
            &mut self.ip_manager,
            &mut self.replay,
            SystemTimeSource::now(),
        ) {
            warn!("Pending handshake from {} could not commit: {}", addr, e);
            if let Err(e) = self.ip_manager.cancel(pending.reservation) {
                error!("Cancel IP reservation error: {:?}", e);
            }
            return None;
        }
        self.init_limiter.record_init_success(addr.ip());
        info!(
            target: "client",
            "{},{},{} Client authenticated; peer promoted. {:?}/{:?}",
            hex::encode(pending.id.0),
            client_label(&pending.platform),
            client_label(&pending.device_name),
            pending.reservation.ipv4,
            pending.reservation.ipv6
        );
        // create_peer also replaces a different device id reusing this endpoint.
        if let Some(previous) = self.peers.find_peer_by_socket(addr) {
            self.directory.remove(*previous.id());
            self.metrics.remove(previous.id());
        }
        self.directory.confirm(
            pending.id,
            *addr,
            [
                pending.reservation.ipv4.map(Into::into),
                pending.reservation.ipv6.map(Into::into),
            ],
            pending.registration,
            Instant::now(),
        );
        self.metrics.register(pending.id, *addr);
        self.peers.create_peer(
            pending.id,
            pending.crypto,
            *addr,
            self.socket.clone(),
            pending.reservation.ipv4,
            pending.reservation.ipv6,
            false,
            pending.device_name,
            pending.platform,
        );
        self.peers.find_peer_by_socket(addr)
    }

    fn send_introductions(&mut self, buffer: &mut Buffer, now: Instant) {
        for (addr, data) in self.directory.due_introductions(now) {
            if let Some(peer) = self.peers.find_peer_by_socket(&addr)
                && let Err(error) = protocol::build_find_peer(buffer, peer.crypto(), data)
                    .and_then(|()| peer.send_to(buffer.as_ref()).map_err(Into::into))
            {
                debug!("Could not send P2P introduction to {addr}: {error}");
            }
        }
    }

    fn handle_device_data(&mut self, buffer: &mut Buffer) {
        match self.device.read(buffer) {
            Ok(_) => {
                self.metrics.observe(IoEvent::TunRead(buffer.len()));
                if let Err(e) = self.do_handle_device_data(buffer) {
                    debug!("Handle device data error. {}", e);
                }
            }
            // Non-blocking fd: a spurious readiness event is not an error.
            Err(e) if is_would_block(&e) => {}
            Err(e) => {
                self.metrics.observe(IoEvent::TunReadError(&e));
                debug!("Receive device data error. {}", e);
            }
        }
    }

    fn do_handle_device_data(&mut self, buffer: &mut Buffer) -> anyhow::Result<()> {
        let p = parse(&DeviceType::Tun, buffer.as_ref()).inspect_err(|_| {
            self.metrics.observe(IoEvent::InvalidTunPacket);
        })?;
        let (src, dst) = p.address;
        debug!(
            "Received device data, src: {}, dst: {} {} bytes",
            src,
            dst,
            buffer.len()
        );
        if let (Address::Ip(src), Address::Ip(dst)) = (src, dst) {
            if let Some(peer) = self.peers.find_peer_by_ip(&dst) {
                let payload_len = buffer.len();
                if let Some(metrics) = self.metrics.peer(peer.id()) {
                    metrics.tun_read(payload_len);
                }
                protocol::build_data_interface(buffer, peer.crypto()).inspect_err(|_| {
                    if let Some(metrics) = self.metrics.peer(peer.id()) {
                        metrics.observe(PeerEvent::BuildFailure);
                    }
                })?;
                let sent = peer.send_to(buffer.as_ref());
                if let Some(metrics) = self.metrics.peer(peer.id()) {
                    metrics.udp_send(payload_len, buffer.len(), &sent);
                }
                if let Err(e) = sent {
                    debug!("Failed to send to {}: {}", peer.get_address(), e);
                }
                debug!(
                    "Writing data to peer: src: {}, dst: {} {} bytes",
                    src,
                    dst,
                    buffer.len()
                );
            } else {
                self.metrics.observe(IoEvent::UnknownDestination);
                debug!("Destination {} not found.", dst);
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_stack() {
        let socket = bind_socket(0).unwrap();
        let port = socket.local_addr().unwrap().port();
        let timeout = Some(std::time::Duration::from_secs(2));
        socket.set_read_timeout(timeout).unwrap();
        assert!(!socket2::SockRef::from(&socket).only_v6().unwrap());

        for host in [
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
        ] {
            let client = UdpSocket::bind((host, 0)).unwrap();
            client.set_read_timeout(timeout).unwrap();
            client.send_to(b"ping", (host, port)).unwrap();
            let mut buffer = [0; 4];
            let (received, peer) = socket.recv_from(&mut buffer).unwrap();
            assert_eq!(&buffer[..received], b"ping");
            socket.send_to(b"pong", peer).unwrap();
            let received = client.recv(&mut buffer).unwrap();
            assert_eq!(&buffer[..received], b"pong");
        }
    }

    #[test]
    fn labels_cannot_inject_records_or_terminal_controls() {
        let label = client_label("phone,\"quoted\"\r\n[INFO] fake\t\x1b[31m\u{2028}\u{202e}");
        assert!(!label.chars().any(char::is_control));
        assert!(!label.contains('\u{2028}'));
        assert!(!label.contains('\u{202e}'));
        assert!(label.contains("\\r\\n"));
        assert!(label.contains("\\\"quoted\\\""));
    }

    #[test]
    fn labels_are_bounded_without_breaking_unicode() {
        assert_eq!(client_label(""), "-");
        assert_eq!(client_label("☎☎"), "\"☎☎\"");
        assert_eq!(
            client_label(&"☎".repeat(128)),
            format!("\"{}\"", "☎".repeat(128))
        );
        assert_eq!(
            client_label(&"☎".repeat(10000)),
            format!("\"{}\"…", "☎".repeat(128))
        );
    }
}

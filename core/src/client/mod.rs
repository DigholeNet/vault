// SPDX-License-Identifier: MIT
//! Platform-independent VPN client session.
//!
//! Implements the edge/client side of the vault protocol: handshake,
//! heartbeat, exponential-backoff reconnect and the packet data pump.
//! Platform bindings (Android `vaultcore`, Apple `VaultCore`; both going
//! through the shared `vault-bridge` Rust layer) wrap this
//! module and only provide platform glue (TUN fd handling, FFI, logging).
//!
//! Hot-path properties (measured on Android):
//! - a single uplink sender task with a bounded queue (no per-packet spawn);
//! - a single reused `Buffer` on both directions (no per-packet 64KB alloc);
//! - downlink packets are delivered in opportunistic batches (drain without
//!   waiting, so no latency is added) to amortize FFI callback costs.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{interval, sleep};
use tracing::{debug, info, warn};

mod connection;
mod downlink;
mod handshake;
mod mapping;
mod resolver;
mod uplink;

use handshake::{HandshakeAttempts, HandshakeTransport};
use mapping::run_gateway_mapping;
pub use resolver::{normalize as normalize_server_candidates, resolve_server_candidates};

pub use crate::gateway::Gateway;
use crate::{
    crypto::PeerKeyPair,
    discovery::{DirectAuthorization, DirectSend, Discovery, Fallback, destination},
};

use crate::metrics::transport::{
    DownlinkReport, ReceiveMetrics, UplinkQueueMetrics, UplinkReport, maintenance_interval,
};

use crate::{
    Algorithm, Buffer, CryptoCore, EXTRA_LEN, Handshake, HandshakeResponse, PeerId, Role,
    create_ecdh_keypair, pake, protocol, supported_algorithms,
};

pub const HANDSHAKE_TIMEOUT_SECS: u64 = 5;
pub const DNS_TIMEOUT_SECS: u64 = 5;
/// Delay between launching racing handshake attempts (RFC 8305 style Happy
/// Eyeballs): the preferred candidate gets this much of a head start.
pub const HANDSHAKE_RACE_STAGGER_MS: u64 = 300;
pub const HEARTBEAT_INTERVAL_SECS: u64 = 10;
pub const HEARTBEAT_TIMEOUT_MS: u64 = 30_000;
pub const INITIAL_RECONNECT_DELAY_MS: u64 = 1_000;
/// Coalesce bursts of OS path notifications before opening another socket.
pub const NETWORK_CHANGE_DEBOUNCE_MS: u64 = 300;
pub const MAX_RECONNECT_DELAY_MS: u64 = 60_000;
/// Max packets delivered per `on_packets` callback. Bigger batches amortize
/// the (expensive) FFI callback; the bound keeps latency flat.
pub const DATA_BATCH_CAPACITY: usize = 32;
/// Bounded uplink queue; packets are dropped when full (UDP semantics).
pub const UPLINK_QUEUE_CAPACITY: usize = 1024;
pub const DOWNLINK_QUEUE_CAPACITY: usize = 256;
const DOWNLINK_CENTER_RESERVE: usize = DATA_BATCH_CAPACITY;
const UDP_RECEIVE_BUFFER_BYTES: usize = 2 * 1024 * 1024;

fn configure_udp_receive_buffer(socket: &UdpSocket) {
    let socket = socket2::SockRef::from(socket);
    // Linux/Android report twice the requested size; Apple reports it directly.
    let target_bytes = UDP_RECEIVE_BUFFER_BYTES
        * if cfg!(any(target_os = "linux", target_os = "android")) {
            2
        } else {
            1
        };
    let set_error = if socket
        .recv_buffer_size()
        .is_ok_and(|bytes| bytes >= target_bytes)
    {
        None
    } else {
        socket.set_recv_buffer_size(UDP_RECEIVE_BUFFER_BYTES).err()
    };
    // Buffer tuning must not prevent a connection on a constrained device.
    // Read back even after a failed set so the log shows the retained capacity.
    match socket.recv_buffer_size() {
        Ok(recv_bytes) if set_error.is_none() && recv_bytes >= target_bytes => info!(
            requested_bytes = UDP_RECEIVE_BUFFER_BYTES,
            recv_bytes, "VPN UDP receive buffer configured"
        ),
        Ok(recv_bytes) => warn!(
            requested_bytes = UDP_RECEIVE_BUFFER_BYTES,
            recv_bytes,
            error = ?set_error,
            "VPN UDP receive buffer limited; continuing with effective capacity"
        ),
        Err(error) => warn!(
            requested_bytes = UDP_RECEIVE_BUFFER_BYTES,
            set_error = ?set_error,
            %error,
            "Cannot read VPN UDP receive buffer; continuing connection"
        ),
    }
}

#[derive(Debug)]
pub enum ClientError {
    AlreadyConnected,
    NotConnected,
    DnsFailed(String),
    BindFailed(String),
    ProtectFailed,
    HandshakeFailed(String),
    IoError(String),
    InternalError(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::AlreadyConnected => write!(f, "Already connected"),
            ClientError::NotConnected => write!(f, "Not connected"),
            ClientError::DnsFailed(e) => write!(f, "DNS resolution failed: {e}"),
            ClientError::BindFailed(e) => write!(f, "Socket bind failed: {e}"),
            ClientError::ProtectFailed => write!(f, "Socket protect failed"),
            ClientError::HandshakeFailed(e) => write!(f, "Handshake failed: {e}"),
            ClientError::IoError(e) => write!(f, "IO error: {e}"),
            ClientError::InternalError(e) => write!(f, "Internal error: {e}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<anyhow::Error> for ClientError {
    fn from(e: anyhow::Error) -> Self {
        ClientError::InternalError(e.to_string())
    }
}

/// Managed transports must bind successfully even in relay-only mode.
/// Ok(None) selects relay only. An error rejects this candidate before sending.
pub type TransportSetup = Arc<
    dyn Fn(&UdpSocket, SocketAddr, SocketAddr) -> std::io::Result<Option<PeerSocket>> + Send + Sync,
>;

/// A candidate list resolved on a specific physical network.
pub struct TransportPath {
    pub candidates: Vec<SocketAddr>,
    pub generation: u64,
    pub prepare_socket: TransportSetup,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TransportRoutes {
    pub addresses: Vec<String>,
    pub generation: u64,
}

/// Client-side callbacks delivered by the session. All callbacks fire on
/// internal worker threads; implementations must be cheap and non-blocking.
pub trait ClientCallbacks: Send + Sync {
    /// A batch of decrypted IP packets from the tunnel.
    fn on_packets(&self, packets: Vec<Vec<u8>>);
    /// Apply the platform tunnel, routes and DNS, then complete `setup`.
    /// Reconnects reuse a previously confirmed address, mask and prefix.
    fn on_ip_assigned(
        &self,
        assignment: crate::settings::TunnelAssignment,
        setup: Arc<TunnelSetup>,
    );
    /// Invoked on a blocking worker for platforms with a network-aware resolver.
    fn resolve_transport(&self) -> Option<Result<TransportPath, ClientError>> {
        None
    }

    fn on_transport_assigned(
        &self,
        assignment: crate::settings::TunnelAssignment,
        _routes: Option<TransportRoutes>,
        setup: Arc<TunnelSetup>,
    ) {
        self.on_ip_assigned(assignment, setup);
    }

    /// Runtime error notification. The session keeps retrying reconnects on
    /// its own; this is informational (e.g. for UI status updates).
    fn on_error(&self, error: String);
}

/// One completion for the connection attempt that requested OS configuration.
#[derive(Debug)]
pub struct TunnelSetup(Mutex<Option<oneshot::Sender<Result<(), String>>>>);

impl TunnelSetup {
    pub fn is_pending(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|sender| !sender.is_closed())
    }

    pub fn complete(&self, result: Result<(), String>) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .is_some_and(|sender| sender.send(result).is_ok())
    }
}

pub struct PeerSocket {
    pub mtu: Arc<AtomicUsize>,
    pub lan_endpoint: Option<SocketAddr>,
    pub allow_lan: Arc<dyn Fn(SocketAddr) -> bool + Send + Sync>,
    pub gateway: Option<Gateway>,
}

pub type PeerSocketSetup =
    Arc<dyn Fn(i32, SocketAddr, SocketAddr) -> Option<PeerSocket> + Send + Sync>;
type SharedDiscovery = Arc<Mutex<Discovery>>;

pub struct ClientConfig {
    pub password: String,
    /// Supernode hosts for sessions without managed or pre-routed addresses.
    /// Every (re)connect prefers IPv6
    /// and races candidates Happy-Eyeballs style: each candidate's
    /// handshake starts HANDSHAKE_RACE_STAGGER_MS after the previous one
    /// and the first to complete wins. Must not be empty.
    pub hosts: Vec<String>,
    pub port: u16,
    pub id: PeerId,
    /// Client-reported device name, sent in the handshake. May be empty.
    pub device_name: String,
    /// Client platform (android/ios/macos/linux/windows), sent in the handshake.
    pub platform: String,
    /// Resolve and bind each transport attempt using the platform callbacks.
    pub managed_transport: bool,
    /// Prepare a socket whose outer traffic can reach arbitrary peers.
    pub peer_socket_setup: Option<PeerSocketSetup>,
    /// Optional platform hook called once per (re)connect with the UDP socket
    /// fd. Android uses it to call `VpnService.protect(fd)`; iOS/macOS pass a
    /// hook that just returns true (the system manages the tunnel socket).
    pub socket_protect: Option<Arc<dyn Fn(i32) -> bool + Send + Sync>>,
}

/// Atomic snapshot of transport readiness and its attempt generation.
#[derive(Debug, Clone, Default)]
pub struct ConnectionStatus {
    pub connected: bool,
    pub generation: u64,
    /// Server-observed outer source IP from the current authenticated handshake.
    pub public_ip: String,
    /// Actual winning UDP endpoint, independent of the assigned tunnel addresses.
    pub remote_addr: Option<SocketAddr>,
    /// First measured heartbeat after peer confirmation, retained until replaced.
    pub network_rtt_ms: Option<u64>,
    /// The transport responsible for this sample, even while reconnecting.
    pub network_rtt_generation: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TrafficStats {
    /// Packets discarded because the session uplink queue was full.
    pub uplink_queue_drops: u64,
    /// Payload bytes accepted by the UDP socket (not peer delivery acknowledgements).
    pub bytes_sent: i64,
    pub bytes_received: i64,
    pub direct_bytes_sent: u64,
    pub direct_bytes_received: u64,
    pub packets_sent: i64,
    pub packets_received: i64,
    pub send_speed: i64,
    pub receive_speed: i64,
}

#[derive(Default)]
struct UplinkCounters {
    bytes_sent: AtomicU64,
    direct_bytes_sent: AtomicU64,
    packets_sent: AtomicU64,
    queue_drops: AtomicU64,
    not_connected: AtomicU64,
    build_failures: AtomicU64,
    send_failures: AtomicU64,
}

impl UplinkCounters {
    fn failures(&self) -> [u64; 4] {
        [
            self.queue_drops.load(Ordering::Relaxed),
            self.not_connected.load(Ordering::Relaxed),
            self.build_failures.load(Ordering::Relaxed),
            self.send_failures.load(Ordering::Relaxed),
        ]
    }
}

/// One owner of the run loop across all platform bindings. Pausing keeps
/// resume out until the old callbacks have drained. Closed is terminal.
enum Lifecycle {
    Paused,
    Running(JoinHandle<()>),
    Pausing,
    Closed,
}

impl Lifecycle {
    fn closed(&self) -> bool {
        matches!(self, Self::Closed)
    }

    fn stop(&mut self, closing: bool) -> Result<Option<JoinHandle<()>>, ClientError> {
        if !closing && matches!(self, Self::Pausing | Self::Closed) {
            return Err(ClientError::NotConnected);
        }
        let next = if closing { Self::Closed } else { Self::Pausing };
        Ok(match std::mem::replace(self, next) {
            Self::Running(handle) => Some(handle),
            _ => None,
        })
    }

    fn finish_pause(&mut self) {
        // A concurrent shutdown may have won while the caller joined the loop.
        if matches!(self, Self::Pausing) {
            *self = Self::Paused;
        }
    }
}

struct ClientState {
    routed_candidates: Option<Vec<SocketAddr>>,
    lifecycle: Lifecycle,
    connection_generation: u64,
    network_generation: u64,
    assigned_addresses: Option<crate::settings::TunnelAssignment>,
    transport_routes: Option<TransportRoutes>,
    public_ip: String,
    remote_addr: Option<SocketAddr>,
    network_rtt: Option<(u64, u64)>,
    last_pong: Instant,
    receive_handle: Option<JoinHandle<()>>,
    discovery: Option<SharedDiscovery>,
    heartbeat_handle: Option<JoinHandle<()>>,
    uplink_handle: Option<JoinHandle<()>>,
    uplink_tx: Option<mpsc::Sender<Vec<u8>>>,
    uplink_queue_metrics: Option<Arc<UplinkQueueMetrics>>,
    shutdown_tx: Option<mpsc::Sender<()>>,
    reconnect_tx: Option<mpsc::Sender<()>>,
    bytes_received: AtomicU64,
    direct_bytes_received: AtomicU64,
    packets_received: AtomicU64,
    decrypt_failures: AtomicU64,
    last_bytes_sent: AtomicU64,
    last_bytes_received: AtomicU64,
    last_stats_time: Mutex<Instant>,
}

struct ClientInner {
    uplink: Arc<UplinkCounters>,
    config: ClientConfig,
    resolving_transport: Arc<AtomicBool>,
    callbacks: Arc<dyn ClientCallbacks>,
    runtime: Arc<SessionRuntime>,
    algorithms: Vec<Algorithm>,
    state: Arc<Mutex<ClientState>>,
}

/// The last owner can be dropped from a platform callback or a foreign
/// async runtime. Tokio's ordinary Runtime destructor would panic there.
struct SessionRuntime(Option<Runtime>);

impl SessionRuntime {
    fn new() -> std::io::Result<Self> {
        Ok(Self(Some(Runtime::new()?)))
    }
}

impl std::ops::Deref for SessionRuntime {
    type Target = Runtime;
    fn deref(&self) -> &Runtime {
        self.0
            .as_ref()
            .expect("session runtime is alive until drop")
    }
}

impl Drop for SessionRuntime {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

/// A running VPN client session. Owns the tokio runtime and all tasks;
/// dropping the session shuts everything down.
pub struct ClientSession {
    inner: Arc<ClientInner>,
}

impl ClientSession {
    /// Creates the session and starts the connection loop in the background.
    /// IP assignment is reported via `ClientCallbacks::on_ip_assigned` once
    /// the handshake completes.
    pub fn start(
        config: ClientConfig,
        callbacks: Arc<dyn ClientCallbacks>,
    ) -> Result<Self, ClientError> {
        Self::start_inner(config, callbacks, None)
    }

    /// Start after the platform has installed bypass routes for these candidates.
    pub fn start_with_candidates(
        config: ClientConfig,
        callbacks: Arc<dyn ClientCallbacks>,
        candidates: Vec<SocketAddr>,
    ) -> Result<Self, ClientError> {
        Self::start_inner(config, callbacks, Some(candidates))
    }

    fn start_inner(
        config: ClientConfig,
        callbacks: Arc<dyn ClientCallbacks>,
        candidates: Option<Vec<SocketAddr>>,
    ) -> Result<Self, ClientError> {
        let runtime =
            Arc::new(SessionRuntime::new().map_err(|e| ClientError::InternalError(e.to_string()))?);

        let inner = Arc::new(ClientInner {
            uplink: Arc::new(UplinkCounters::default()),
            config,
            resolving_transport: Arc::new(AtomicBool::new(false)),
            callbacks,
            runtime,
            algorithms: supported_algorithms(),
            state: Arc::new(Mutex::new(ClientState::new())),
        });

        let session = Self { inner };
        session.spawn_run_loop(candidates)?;
        Ok(session)
    }

    fn spawn_run_loop(&self, candidates: Option<Vec<SocketAddr>>) -> Result<(), ClientError> {
        let mut state = self.lock_state()?;

        if state.lifecycle.closed() {
            return Err(ClientError::NotConnected);
        }
        if !matches!(state.lifecycle, Lifecycle::Paused) {
            return Err(ClientError::AlreadyConnected);
        }

        if let Some(addresses) = candidates {
            if self.inner.config.managed_transport {
                return Err(ClientError::DnsFailed(
                    "managed transport supplies its own candidates".into(),
                ));
            }
            state.routed_candidates = Some(resolver::normalize(addresses, self.inner.config.port)?);
        }
        let (shutdown_tx, shutdown_rx) = mpsc::channel(1);
        let (reconnect_tx, reconnect_rx) = mpsc::channel(1);
        state.reconnect_tx = Some(reconnect_tx);
        state.shutdown_tx = Some(shutdown_tx);

        let inner = self.inner.clone();
        let handle = self.inner.runtime.spawn(async move {
            if let Err(e) = inner.run(shutdown_rx, reconnect_rx).await {
                warn!("Client run loop failed: {e}");
                inner.callbacks.on_error(e.to_string());
            }
        });

        state.lifecycle = Lifecycle::Running(handle);
        Ok(())
    }

    /// Queues an outgoing packet for the uplink sender task.
    ///
    /// Never spawns per-packet work: a single task with a reused buffer
    /// drains the queue, encrypts and sends. When the queue is full the
    /// packet is dropped (UDP semantics) instead of growing memory.
    pub fn write_packet(&self, data: Vec<u8>) -> Result<(), ClientError> {
        // This unicast VPN does not carry IPv6 multicast control traffic.
        // Apply the same policy for every platform before queueing packets.
        if data.len() >= 40 && data[0] >> 4 == 6 && data[24] == 0xff {
            return Ok(());
        }
        let state = self.lock_state()?;

        let counters = &self.inner.uplink;
        let Some(tx) = state.uplink_tx.as_ref() else {
            counters.not_connected.fetch_add(1, Ordering::Relaxed);
            return Err(ClientError::NotConnected);
        };
        let result = tx.try_send(data);
        if let Some(metrics) = &state.uplink_queue_metrics {
            let depth = if matches!(&result, Err(mpsc::error::TrySendError::Full(_))) {
                tx.max_capacity()
            } else {
                tx.max_capacity() - tx.capacity()
            };
            metrics.queue.observe(depth);
        }
        match result {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                counters.queue_drops.fetch_add(1, Ordering::Relaxed);
                if let Some(metrics) = &state.uplink_queue_metrics {
                    metrics.full_drops.fetch_add(1, Ordering::Relaxed);
                }
                Ok(())
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                counters.not_connected.fetch_add(1, Ordering::Relaxed);
                if let Some(metrics) = &state.uplink_queue_metrics {
                    metrics.closed_drops.fetch_add(1, Ordering::Relaxed);
                }
                Err(ClientError::NotConnected)
            }
        }
    }

    pub fn traffic_stats(&self) -> TrafficStats {
        let state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let bytes_sent = self.inner.uplink.bytes_sent.load(Ordering::Relaxed);
        let bytes_received = state.bytes_received.load(Ordering::Relaxed);
        let last_bytes_sent = state.last_bytes_sent.load(Ordering::Relaxed);
        let last_bytes_received = state.last_bytes_received.load(Ordering::Relaxed);

        let now = Instant::now();
        let mut last_time = state
            .last_stats_time
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let elapsed_secs = now.duration_since(*last_time).as_secs_f64().max(1e-6);
        let send_speed = ((bytes_sent - last_bytes_sent) as f64 / elapsed_secs) as i64;
        let receive_speed = ((bytes_received - last_bytes_received) as f64 / elapsed_secs) as i64;

        state.last_bytes_sent.store(bytes_sent, Ordering::Relaxed);
        state
            .last_bytes_received
            .store(bytes_received, Ordering::Relaxed);
        *last_time = now;

        TrafficStats {
            uplink_queue_drops: self.inner.uplink.queue_drops.load(Ordering::Relaxed),
            bytes_sent: bytes_sent as i64,
            bytes_received: bytes_received as i64,
            direct_bytes_sent: self.inner.uplink.direct_bytes_sent.load(Ordering::Relaxed),
            direct_bytes_received: state.direct_bytes_received.load(Ordering::Relaxed),
            packets_sent: self.inner.uplink.packets_sent.load(Ordering::Relaxed) as i64,
            packets_received: state.packets_received.load(Ordering::Relaxed) as i64,
            send_speed,
            receive_speed,
        }
    }

    pub fn connection_status(&self) -> ConnectionStatus {
        let state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        ConnectionStatus {
            connected: state.uplink_tx.is_some(),
            generation: state.connection_generation,
            public_ip: state.public_ip.clone(),
            remote_addr: state.remote_addr,
            network_rtt_ms: state.network_rtt.map(|(_, milliseconds)| milliseconds),
            network_rtt_generation: state.network_rtt.map(|(generation, _)| generation),
        }
    }

    pub fn is_active(&self) -> bool {
        self.connection_status().connected
    }

    /// Wake the existing connection loop after an underlying network change.
    /// A bounded channel coalesces requests; shutdown always takes priority.
    pub fn reconnect(&self) -> Result<(), ClientError> {
        let mut state = self.lock_state()?;
        if state.lifecycle.closed() {
            return Err(ClientError::NotConnected);
        }
        state.network_changed();
        let tx = state
            .reconnect_tx
            .as_ref()
            .ok_or(ClientError::NotConnected)?;
        match tx.try_send(()) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(ClientError::NotConnected),
        }
    }

    pub fn shutdown(&self) -> Result<(), ClientError> {
        self.stop_transport(true)
    }

    /// Stop and join all transport work before the platform changes routing.
    /// Call from outside the session's own runtime.
    pub fn pause_transport(&self) -> Result<(), ClientError> {
        self.stop_transport(false)
    }

    /// Restart a paused transport, retaining the configured tunnel and counters.
    pub fn resume_transport(&self) -> Result<(), ClientError> {
        self.spawn_run_loop(None)
    }

    /// Resume only after the platform has installed bypass routes for these
    /// candidates. Keep them across retries until the next physical path change.
    pub fn resume_with_candidates(&self, addresses: Vec<SocketAddr>) -> Result<(), ClientError> {
        self.spawn_run_loop(Some(addresses))
    }

    fn stop_transport(&self, closing: bool) -> Result<(), ClientError> {
        let current = tokio::runtime::Handle::try_current().ok();
        let on_own_runtime = current
            .as_ref()
            .is_some_and(|handle| handle.id() == self.inner.runtime.handle().id());
        let (handle, report_totals) = {
            let mut state = self.lock_state()?;

            if !closing && on_own_runtime {
                return Err(ClientError::NotConnected);
            }
            let report_totals = closing && !state.lifecycle.closed();
            let handle = state.lifecycle.stop(closing)?;
            state.network_changed();
            state.reconnect_tx = None;

            if let Some(tx) = state.shutdown_tx.take() {
                let _ = tx.try_send(());
            }
            state.clear_uplink();
            (handle, report_totals)
        };

        // Finish callbacks before platform guards restore DNS/routes. A
        // different runtime (e.g. app_main's runtime) does not prevent us
        // joining these tasks, but block_on must then run on a helper thread.
        let joined = if !on_own_runtime && let Some(handle) = handle {
            let rt = self.inner.runtime.clone();
            let wait = move || {
                rt.block_on(async move {
                    let _ = handle.await;
                });
            };
            if current.is_some() {
                std::thread::scope(|scope| scope.spawn(wait).join())
                    .map_err(|_| ClientError::InternalError("shutdown waiter panicked".into()))
            } else {
                wait();
                Ok(())
            }
        } else {
            Ok(())
        };
        if !closing {
            self.lock_state()?.lifecycle.finish_pause();
        }
        joined?;

        if report_totals {
            let failures = self.inner.uplink.failures();
            info!(
                target: "metrics",
                workers_joined = !on_own_runtime,
                queue_full_drops = failures[0],
                not_connected = failures[1],
                build_failures = failures[2],
                send_failures = failures[3],
                "VPN session uplink failure totals"
            );
        }
        Ok(())
    }

    fn lock_state(&self) -> Result<std::sync::MutexGuard<'_, ClientState>, ClientError> {
        self.inner
            .state
            .lock()
            .map_err(|_| ClientError::InternalError("lock poisoned".to_string()))
    }
}

impl Drop for ClientSession {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

impl ClientState {
    // Publish readiness and queue availability under the same lock.
    fn clear_uplink(&mut self) {
        self.uplink_tx = None;
        self.uplink_queue_metrics = None;
        self.public_ip.clear();
        self.remote_addr = None;
    }

    fn commit_downlink(
        &self,
        batch: &mut Vec<Vec<u8>>,
        direct: &[Option<DirectAuthorization>],
        discovery: Option<&SharedDiscovery>,
    ) {
        // A network change removes the discovery session before the next batch
        // can commit. Keep the original order of all packets still deliverable.
        let current = discovery
            .filter(|session| {
                !self.lifecycle.closed()
                    && direct.iter().any(Option::is_some)
                    && self
                        .discovery
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, session))
            })
            .map(|session| session.lock().unwrap_or_else(|e| e.into_inner()));
        let mut authorizations = direct.iter().copied();
        let mut bytes = 0;
        let mut direct_bytes = 0;
        batch.retain(|packet| {
            let size = packet.len() as u64;
            if let Some(authorization) = authorizations.next().unwrap() {
                if !current
                    .as_ref()
                    .is_some_and(|session| session.authorizes(authorization))
                {
                    return false;
                }
                direct_bytes += size;
            }
            bytes += size;
            true
        });
        self.bytes_received.fetch_add(bytes, Ordering::Relaxed);
        self.direct_bytes_received
            .fetch_add(direct_bytes, Ordering::Relaxed);
        self.packets_received
            .fetch_add(batch.len() as u64, Ordering::Relaxed);
    }

    fn network_changed(&mut self) {
        self.network_generation = self.network_generation.saturating_add(1);
        if let Some(discovery) = self.discovery.take() {
            discovery
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .disable();
        }
    }

    fn new() -> Self {
        Self {
            routed_candidates: None,
            lifecycle: Lifecycle::Paused,
            connection_generation: 0,
            network_generation: 0,
            assigned_addresses: None,
            transport_routes: None,
            public_ip: String::new(),
            remote_addr: None,
            network_rtt: None,
            last_pong: Instant::now(),
            receive_handle: None,
            discovery: None,
            heartbeat_handle: None,
            uplink_handle: None,
            uplink_tx: None,
            uplink_queue_metrics: None,
            shutdown_tx: None,
            reconnect_tx: None,
            bytes_received: AtomicU64::new(0),
            direct_bytes_received: AtomicU64::new(0),
            packets_received: AtomicU64::new(0),
            decrypt_failures: AtomicU64::new(0),
            last_bytes_sent: AtomicU64::new(0),
            last_bytes_received: AtomicU64::new(0),
            last_stats_time: Mutex::new(Instant::now()),
        }
    }
}

fn send_find_peer(
    buffer: &mut Buffer,
    crypto: &CryptoCore,
    socket: &UdpSocket,
    remote_addr: SocketAddr,
    data: protocol::find_peer_message::Data,
) {
    if let Err(error) = protocol::build_find_peer(buffer, crypto, data).and_then(|()| {
        socket
            .try_send_to(buffer.as_ref(), remote_addr)
            .map_err(Into::into)
    }) {
        debug!("Could not send FIND_PEER to {remote_addr}: {error}");
    }
}

fn current_ts() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn current_ts_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "../../tests/unit/client/mod.rs"]
mod tests;

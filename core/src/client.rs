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

#[cfg(test)]
#[path = "../tests/client/mod.rs"]
mod tests;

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

/// A candidate list resolved on a specific physical network.
pub struct TransportPath {
    pub hosts: Vec<String>,
    pub generation: u64,
    pub prepare_socket: PeerSocketSetup,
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
    /// Candidate supernode addresses (usually literal IPs resolved by the
    /// platform before the tunnel comes up). Every (re)connect prefers IPv6
    /// and races candidates Happy-Eyeballs style: each candidate's
    /// handshake starts HANDSHAKE_RACE_STAGGER_MS after the previous one
    /// and the first to complete wins. Must not be empty.
    pub hosts: Vec<String>,
    pub port: u16,
    pub id: PeerId,
    /// Client-reported device name, sent in the handshake. May be empty.
    pub device_name: String,
    /// Client platform (android/ios/macos/linux), sent in the handshake.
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
    /// First measured heartbeat after peer confirmation, retained until replaced.
    pub network_rtt_ms: Option<u64>,
    /// The transport responsible for this sample, even while reconnecting.
    pub network_rtt_generation: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TrafficStats {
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

/// Resolve and order server candidates before a platform tunnel is enabled.
/// Uses the blocking OS resolver; platform callers must use a worker thread.
/// Does not create a runtime, so Linux's synchronous startup callback can also
/// call this while entered into its application runtime.
pub fn resolve_server_candidates(host: &str, port: u16) -> Result<Vec<SocketAddr>, ClientError> {
    use socket2::{SockAddr, SockAddrStorage};
    use std::ffi::{CStr, CString};

    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = CString::new(host).map_err(|error| ClientError::DnsFailed(error.to_string()))?;
    let service = CString::new(port.to_string()).expect("numeric port has no NUL");
    // Let the OS handle literals too, including NAT64 synthesis where supported.
    // Explicit flags also avoid Darwin's implicit AI_ADDRCONFIG for zero flags.
    let hints = libc::addrinfo {
        ai_flags: libc::AI_NUMERICSERV,
        ai_family: libc::AF_UNSPEC,
        ai_socktype: libc::SOCK_DGRAM,
        // SAFETY: remaining addrinfo fields accept zero/null for lookup hints.
        ..unsafe { std::mem::zeroed() }
    };
    let mut result = std::ptr::null_mut();
    // SAFETY: strings and hints stay live; getaddrinfo initializes result on success.
    let status = unsafe { libc::getaddrinfo(host.as_ptr(), service.as_ptr(), &hints, &mut result) };
    if status != 0 {
        // SAFETY: gai_strerror returns a static NUL-terminated error description.
        let error = unsafe { CStr::from_ptr(libc::gai_strerror(status)) };
        return Err(ClientError::DnsFailed(error.to_string_lossy().into_owned()));
    }

    let mut candidates = Vec::new();
    let mut cursor = result;
    while !cursor.is_null() {
        // SAFETY: the list and its sockaddr allocations remain live until freeaddrinfo.
        let info = unsafe { &*cursor };
        let mut storage = SockAddrStorage::zeroed();
        if !info.ai_addr.is_null() && info.ai_addrlen <= storage.size_of() {
            // SAFETY: getaddrinfo supplies a valid sockaddr and its matching length;
            // the separate, zeroed destination is large enough for the copy.
            let address = unsafe {
                std::ptr::copy_nonoverlapping(
                    info.ai_addr.cast::<u8>(),
                    (&raw mut storage).cast::<u8>(),
                    info.ai_addrlen as usize,
                );
                SockAddr::new(storage, info.ai_addrlen)
            };
            if let Some(address) = address.as_socket()
                && !candidates.contains(&address)
            {
                candidates.push(address);
            }
        }
        cursor = info.ai_next;
    }
    // SAFETY: result is the successful getaddrinfo allocation and is freed once.
    unsafe { libc::freeaddrinfo(result) };
    if candidates.is_empty() {
        return Err(ClientError::DnsFailed("no addresses".to_string()));
    }
    candidates.sort_by_key(SocketAddr::is_ipv4);
    Ok(candidates)
}

async fn resolve_candidates_async(
    hosts: &[String],
    port: u16,
) -> Result<Vec<SocketAddr>, ClientError> {
    let mut candidates: Vec<SocketAddr> = Vec::new();
    let mut last_error = ClientError::DnsFailed("no addresses".to_string());
    for host in hosts {
        let lookup = tokio::time::timeout(Duration::from_secs(DNS_TIMEOUT_SECS), async {
            let host = host.clone();
            tokio::task::spawn_blocking(move || resolve_server_candidates(&host, port))
                .await
                .unwrap_or_else(|error| Err(ClientError::InternalError(error.to_string())))
        })
        .await;
        match lookup {
            Ok(Ok(addrs)) => {
                for addr in addrs {
                    if !candidates.contains(&addr) {
                        candidates.push(addr);
                    }
                }
            }
            Ok(Err(e)) => {
                warn!("Resolving {host} failed: {e}");
                last_error = e;
            }
            Err(_) => {
                warn!("Resolving {host} timed out");
                last_error = ClientError::DnsFailed("timeout".to_string());
            }
        }
    }
    if candidates.is_empty() {
        return Err(last_error);
    }
    // Address-family preference belongs to the client, not platform glue.
    candidates.sort_by_key(SocketAddr::is_ipv4);
    Ok(candidates)
}

struct ClientState {
    routed_candidates: Option<Vec<SocketAddr>>,
    is_active: bool,
    connection_generation: u64,
    network_generation: u64,
    assigned_addresses: Option<crate::settings::TunnelAssignment>,
    transport_routes: Option<TransportRoutes>,
    public_ip: String,
    network_rtt: Option<(u64, u64)>,
    is_closing: bool,
    pausing: bool,
    last_pong: Instant,
    receive_handle: Option<JoinHandle<()>>,
    discovery: Option<SharedDiscovery>,
    heartbeat_handle: Option<JoinHandle<()>>,
    uplink_handle: Option<JoinHandle<()>>,
    uplink_tx: Option<mpsc::Sender<Vec<u8>>>,
    uplink_queue_metrics: Option<Arc<UplinkQueueMetrics>>,
    run_handle: Option<JoinHandle<()>>,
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
        session.spawn_run_loop(None)?;
        Ok(session)
    }

    fn spawn_run_loop(&self, candidates: Option<Vec<SocketAddr>>) -> Result<(), ClientError> {
        let mut state = self.lock_state()?;

        if state.is_closing {
            return Err(ClientError::NotConnected);
        }
        if state.run_handle.is_some() || state.pausing {
            return Err(ClientError::AlreadyConnected);
        }

        if let Some(addresses) = candidates {
            state.routed_candidates = Some(addresses);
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

        state.run_handle = Some(handle);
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
            connected: state.is_active,
            generation: state.connection_generation,
            public_ip: state.public_ip.clone(),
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
        if state.is_closing {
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
    pub fn resume_with_candidates(
        &self,
        mut addresses: Vec<SocketAddr>,
    ) -> Result<(), ClientError> {
        if self.inner.config.managed_transport
            || addresses.is_empty()
            || addresses.iter().any(|a| a.port() != self.inner.config.port)
        {
            return Err(ClientError::DnsFailed("invalid routed candidates".into()));
        }
        addresses.sort_by_key(SocketAddr::is_ipv4);
        self.spawn_run_loop(Some(addresses))
    }

    fn stop_transport(&self, closing: bool) -> Result<(), ClientError> {
        let current = tokio::runtime::Handle::try_current().ok();
        let on_own_runtime = current
            .as_ref()
            .is_some_and(|handle| handle.id() == self.inner.runtime.handle().id());
        let (handle, report_totals) = {
            let mut state = self.lock_state()?;

            if !closing && (on_own_runtime || state.pausing || state.is_closing) {
                return Err(ClientError::NotConnected);
            }
            let report_totals = closing && !state.is_closing;
            state.is_closing |= closing;
            state.pausing |= !closing;
            state.network_changed();
            state.reconnect_tx = None;

            if let Some(tx) = state.shutdown_tx.take() {
                let _ = tx.try_send(());
            }
            state.uplink_tx = None;
            state.uplink_queue_metrics = None;
            state.is_active = false;
            state.public_ip.clear();
            (state.run_handle.take(), report_totals)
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
            self.lock_state()?.pausing = false;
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
                !self.is_closing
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
            is_active: false,
            connection_generation: 0,
            network_generation: 0,
            assigned_addresses: None,
            transport_routes: None,
            public_ip: String::new(),
            network_rtt: None,
            is_closing: false,
            pausing: false,
            last_pong: Instant::now(),
            receive_handle: None,
            discovery: None,
            heartbeat_handle: None,
            uplink_handle: None,
            uplink_tx: None,
            uplink_queue_metrics: None,
            run_handle: None,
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

    fn fallback(&mut self, ip: IpAddr) {
        if let Some(peer) = self.peers.remove(&ip) {
            self.relay.extend(peer.recent);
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

struct HandshakeTransport {
    socket: Arc<UdpSocket>,
    crypto: Arc<CryptoCore>,
    remote_addr: SocketAddr,
    response: HandshakeResponse,
    peer_key: Option<PeerKeyPair>,
    peer_socket: Option<PeerSocket>,
}

type HandshakeAttempts = JoinSet<(usize, SocketAddr, Result<HandshakeTransport, ClientError>)>;

fn apply_fallbacks(discovery: &SharedDiscovery, buffers: &mut PathBuffers) -> bool {
    let fallbacks = discovery
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take_fallbacks();
    let changed = !fallbacks.is_empty();
    for event in fallbacks {
        match event {
            Fallback::Replay(ip) => buffers.fallback(ip),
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
    async fn run(
        self: &Arc<Self>,
        mut shutdown_rx: mpsc::Receiver<()>,
        mut reconnect_rx: mpsc::Receiver<()>,
    ) -> Result<(), ClientError> {
        let mut reconnect_delay = INITIAL_RECONNECT_DELAY_MS;
        let mut attempts = HandshakeAttempts::new();
        loop {
            let result = tokio::select! {
                biased;
                _ = shutdown_rx.recv() => break,
                _ = reconnect_rx.recv() => {
                    info!("Underlying network changed, reconnecting");
                    reconnect_delay = INITIAL_RECONNECT_DELAY_MS;
                    None
                }
                result = self.try_connect(&mut attempts) => Some(result),
            };
            // try_connect may have been cancelled with live data-pump tasks.
            // Tear them down before opening another socket; keep statistics.
            attempts.shutdown().await;
            self.clear_connection().await;
            if self
                .state
                .lock()
                .map_err(|_| ClientError::InternalError("lock poisoned".into()))?
                .is_closing
            {
                break;
            }
            if result.is_none()
                && !Self::settle_network_changes(&mut shutdown_rx, &mut reconnect_rx).await
            {
                break;
            }
            match result {
                Some(Err(e)) => {
                    warn!("Connection attempt failed: {e}; retrying in {reconnect_delay}ms");
                    self.callbacks.on_error(e.to_string());
                    tokio::select! {
                        biased;
                        _ = shutdown_rx.recv() => break,
                        _ = reconnect_rx.recv() => {
                            reconnect_delay = INITIAL_RECONNECT_DELAY_MS;
                            if !Self::settle_network_changes(&mut shutdown_rx, &mut reconnect_rx).await {
                                break;
                            }
                            continue;
                        }
                        _ = sleep(Duration::from_millis(reconnect_delay)) => {}
                    }
                    reconnect_delay = (reconnect_delay * 2).min(MAX_RECONNECT_DELAY_MS);
                }
                _ => reconnect_delay = INITIAL_RECONNECT_DELAY_MS,
            }
        }
        attempts.shutdown().await;
        self.clear_connection().await;
        Ok(())
    }

    /// OS bridges only report events; coalescing and transport restart stay here.
    async fn settle_network_changes(
        shutdown_rx: &mut mpsc::Receiver<()>,
        reconnect_rx: &mut mpsc::Receiver<()>,
    ) -> bool {
        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.recv() => return false,
                _ = reconnect_rx.recv() => continue,
                _ = sleep(Duration::from_millis(NETWORK_CHANGE_DEBOUNCE_MS)) => return true,
            }
        }
    }

    async fn clear_connection(&self) {
        let handles = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(discovery) = state.discovery.take() {
                discovery
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .disable();
            }
            state.uplink_tx = None;
            state.uplink_queue_metrics = None;
            state.is_active = false;
            state.public_ip.clear();
            [
                state.receive_handle.take(),
                state.heartbeat_handle.take(),
                state.uplink_handle.take(),
            ]
        };
        for handle in handles.iter().flatten() {
            handle.abort();
        }
        for handle in handles.into_iter().flatten() {
            let _ = handle.await;
        }
    }

    async fn try_connect(
        self: &Arc<Self>,
        attempts: &mut HandshakeAttempts,
    ) -> Result<(), ClientError> {
        let (generation, network_generation) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            // A generation identifies an attempt even when it fails or keeps
            // the same IP. Consumers must not infer transport identity from IP.
            state.connection_generation = state.connection_generation.saturating_add(1);
            (state.connection_generation, state.network_generation)
        };
        let transport = self.resolve_transport().await?;
        let candidates = match transport.as_ref() {
            Some(path) => resolve_candidates_async(&path.hosts, self.config.port).await?,
            None => self.resolve_candidates().await?,
        };
        let transport_routes = transport.as_ref().map(|path| TransportRoutes {
            addresses: candidates
                .iter()
                .map(|addr| addr.ip().to_string())
                .collect(),
            generation: path.generation,
        });
        info!(
            "Racing {} supernode candidate(s): {candidates:?}",
            candidates.len()
        );
        let HandshakeTransport {
            socket,
            crypto,
            remote_addr,
            response,
            peer_key,
            peer_socket,
        } = self
            .race_handshakes(
                attempts,
                candidates,
                transport.map(|path| path.prepare_socket),
            )
            .await?;
        info!("Handshake race won by {remote_addr}");

        let addresses = crate::settings::TunnelAssignment::new(
            &response.ipv4,
            &response.ipv4_mask,
            &response.ipv6,
            response.ipv6_prefixlen,
        )
        .map_err(ClientError::HandshakeFailed)?;
        let needs_setup = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.network_generation != network_generation || state.is_closing {
                return Err(ClientError::NotConnected);
            }
            let changed = state.assigned_addresses.as_ref() != Some(&addresses)
                || state.transport_routes != transport_routes;
            if changed {
                // The OS may have replaced the previous tunnel even if the
                // new configuration fails or the attempt is cancelled.
                state.assigned_addresses = None;
            }
            changed
        };
        if needs_setup {
            let (complete, ready) = oneshot::channel();
            self.callbacks.on_transport_assigned(
                addresses.clone(),
                transport_routes.clone(),
                Arc::new(TunnelSetup(Mutex::new(Some(complete)))),
            );
            // The server holds the unconfirmed handshake for 15 seconds.
            tokio::time::timeout(Duration::from_secs(10), ready)
                .await
                .map_err(|_| ClientError::InternalError("platform configuration timed out".into()))?
                .map_err(|_| {
                    ClientError::InternalError("platform configuration was abandoned".into())
                })?
                .map_err(|error| {
                    ClientError::InternalError(format!("platform configuration failed: {error}"))
                })?;
        }

        let mut peer_socket = peer_socket;
        let gateway = peer_socket.as_mut().and_then(|peer| peer.gateway.take());
        let discovery = peer_key
            .filter(|_| response.peer_session_epoch != 0)
            .map(|key| {
                let mut discovery = Discovery::new(
                    addresses.clone(),
                    self.config.id,
                    response.peer_session_epoch,
                    key,
                    remote_addr,
                );
                if let Some(socket) = peer_socket {
                    discovery.enable_direct(socket);
                }
                Arc::new(Mutex::new(discovery))
            });
        let public_v4 = response.public_ip.parse::<std::net::Ipv4Addr>().ok();

        let (uplink_tx, uplink_rx) = mpsc::channel::<Vec<u8>>(UPLINK_QUEUE_CAPACITY);
        let queue_metrics = Arc::new(UplinkQueueMetrics::new(&uplink_tx));
        {
            let mut state = self
                .state
                .lock()
                .map_err(|_| ClientError::InternalError("lock poisoned".to_string()))?;
            if state.is_closing || state.network_generation != network_generation {
                return Err(ClientError::NotConnected);
            }
            let uplink_handle = self.runtime.spawn(Self::run_uplink_loop(
                socket.clone(),
                crypto.clone(),
                remote_addr,
                uplink_rx,
                self.uplink.clone(),
                queue_metrics.clone(),
                generation,
                discovery.clone(),
            ));
            state.discovery = discovery.clone();
            state.last_pong = Instant::now();
            state.uplink_tx = Some(uplink_tx);
            state.uplink_queue_metrics = Some(queue_metrics);
            state.uplink_handle = Some(uplink_handle);
            state.assigned_addresses = Some(addresses);
            state.transport_routes = transport_routes;
            state.public_ip = response.public_ip;
            state.is_active = true;
        }

        info!(
            "Transport ready: generation={generation} peer={remote_addr} outer_ip={} uplink_capacity={UPLINK_QUEUE_CAPACITY} downlink_capacity={DOWNLINK_QUEUE_CAPACITY} session_not_connected_total={}",
            if remote_addr.ip().to_canonical().is_ipv4() {
                "IPv4"
            } else {
                "IPv6"
            },
            self.uplink.not_connected.load(Ordering::Relaxed)
        );

        let data = self.run_data_loop(
            socket.clone(),
            crypto.clone(),
            remote_addr,
            generation,
            discovery.clone(),
        );
        if let (Some(gateway), Some(discovery), Some(public_ip)) = (gateway, discovery, public_v4)
            && remote_addr.is_ipv4()
            && let Ok(local) = socket.local_addr()
        {
            tokio::select! {
                () = data => {}
                () = run_gateway_mapping(gateway, local.port(), public_ip, discovery, &socket, &crypto, remote_addr) => {}
            }
        } else {
            data.await;
        }

        Ok(())
    }

    async fn resolve_transport(&self) -> Result<Option<TransportPath>, ClientError> {
        if !self.config.managed_transport {
            return Ok(None);
        }
        let callbacks = self.callbacks.clone();
        let resolving = self.resolving_transport.clone();
        let worker = tokio::task::spawn_blocking(move || {
            if resolving.swap(true, Ordering::AcqRel) {
                return Err(ClientError::DnsFailed(
                    "platform resolution still pending".into(),
                ));
            }
            struct Resolution(Arc<AtomicBool>);
            impl Drop for Resolution {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            let _resolution = Resolution(resolving);
            callbacks.resolve_transport().unwrap_or_else(|| {
                Err(ClientError::DnsFailed(
                    "physical network unavailable".into(),
                ))
            })
        });
        tokio::time::timeout(Duration::from_secs(DNS_TIMEOUT_SECS), worker)
            .await
            .map_err(|_| ClientError::DnsFailed("platform resolution timed out".into()))?
            .map_err(|error| ClientError::DnsFailed(error.to_string()))?
            .map(Some)
    }

    /// Resolve every configured host and concatenate the addresses in
    /// preference order, deduplicated. Hosts are usually IP literals (the
    /// platform resolves before the tunnel comes up); a lookup failure for
    /// one host does not discard the others.
    async fn resolve_candidates(&self) -> Result<Vec<SocketAddr>, ClientError> {
        if let Some(addresses) = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .routed_candidates
            .clone()
        {
            return Ok(addresses);
        }
        resolve_candidates_async(&self.config.hosts, self.config.port).await
    }

    /// Race the candidates Happy-Eyeballs style: each attempt starts
    /// HANDSHAKE_RACE_STAGGER_MS after the previous one and the first
    /// completed handshake wins. Losing attempts are aborted during the
    /// handshake phase — before they have sent a single encrypted packet —
    /// so the supernode never promotes (and therefore never evicts) a
    /// losing session. When every attempt fails, the most preferred
    /// candidate's error is returned.
    async fn race_handshakes(
        self: &Arc<Self>,
        attempts: &mut HandshakeAttempts,
        candidates: Vec<SocketAddr>,
        prepare_socket: Option<PeerSocketSetup>,
    ) -> Result<HandshakeTransport, ClientError> {
        let mut errors: Vec<Option<ClientError>> = (0..candidates.len()).map(|_| None).collect();
        for (index, addr) in candidates.into_iter().enumerate() {
            let inner = Arc::clone(self);
            let prepare_socket = prepare_socket.clone();
            attempts.spawn(async move {
                if index > 0 {
                    sleep(Duration::from_millis(
                        HANDSHAKE_RACE_STAGGER_MS * index as u64,
                    ))
                    .await;
                }
                (
                    index,
                    addr,
                    inner.handshake_attempt(addr, prepare_socket.as_ref()).await,
                )
            });
        }
        while let Some(joined) = attempts.join_next().await {
            let (index, remote_addr, result) = match joined {
                Ok(v) => v,
                // A panicked attempt must not take down the whole race.
                Err(e) => {
                    warn!("Handshake attempt task failed: {e}");
                    continue;
                }
            };
            match result {
                Ok(winner) => {
                    attempts.shutdown().await;
                    return Ok(winner);
                }
                Err(e) => {
                    warn!("Handshake attempt #{index} to {remote_addr} failed: {e}");
                    errors[index] = Some(e);
                }
            }
        }
        Err(errors
            .into_iter()
            .flatten()
            .next()
            .unwrap_or_else(|| ClientError::HandshakeFailed("all candidates failed".to_string())))
    }

    /// One racing attempt: bind a socket matching the address family and
    /// run the full SPAKE2/X25519 handshake against a single candidate.
    /// Cancellation-safe: the attempt owns no shared state, so aborting it
    /// mid-handshake is a plain drop of its socket.
    async fn handshake_attempt(
        &self,
        remote_addr: SocketAddr,
        prepare_socket: Option<&PeerSocketSetup>,
    ) -> Result<HandshakeTransport, ClientError> {
        info!("Connecting to {remote_addr}");

        let (private_key, public_key) =
            create_ecdh_keypair().map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;
        let public_key_bytes = public_key.as_ref().to_vec();

        let bind_addr: SocketAddr = if remote_addr.is_ipv6() {
            "[::]:0".parse().unwrap()
        } else {
            "0.0.0.0:0".parse().unwrap()
        };
        let socket = UdpSocket::bind(bind_addr)
            .await
            .map_err(|e| ClientError::BindFailed(e.to_string()))?;
        configure_udp_receive_buffer(&socket);

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            if let Some(protect) = &self.config.socket_protect
                && !protect(socket.as_raw_fd())
            {
                return Err(ClientError::ProtectFailed);
            }
        }

        #[cfg(unix)]
        let peer_socket = {
            use std::os::unix::io::AsRawFd;
            let setup = prepare_socket.or(self.config.peer_socket_setup.as_ref());
            let prepared = setup.and_then(|setup| {
                setup(socket.as_raw_fd(), remote_addr, socket.local_addr().ok()?)
            });
            if prepare_socket.is_some() && prepared.is_none() {
                return Err(ClientError::BindFailed(
                    "could not bind to the resolved physical network".into(),
                ));
            }
            prepared
        };
        #[cfg(not(unix))]
        let peer_socket = None;

        let socket = Arc::new(socket);
        let mut recv_buf = vec![0u8; 65535];

        // SPAKE2 authenticates the shared password without putting any
        // password-derived verifier on the wire: a passive observer cannot
        // verify password guesses offline, and an active attacker gets one
        // guess per handshake.
        let (pake_state, pake_message) =
            pake::start_client(self.config.password.as_bytes(), &self.config.id.0);

        let peer_key = if peer_socket.is_some() {
            match PeerKeyPair::generate() {
                Ok(key) => Some(key),
                Err(error) => {
                    warn!("Could not enable peer discovery for this session: {error}");
                    None
                }
            }
        } else {
            None
        };
        let handshake_buf = protocol::build_handshake_request(
            &self.config.id,
            &pake_message,
            &self.algorithms,
            &public_key_bytes,
            current_ts_secs(),
            &self.config.device_name,
            &self.config.platform,
            peer_key.as_ref().map(|key| {
                (
                    key.public,
                    peer_socket
                        .as_ref()
                        .and_then(|s| s.lan_endpoint.map(Into::into)),
                )
            }),
        )
        .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;

        socket
            .send_to(handshake_buf.as_ref(), remote_addr)
            .await
            .map_err(|e| ClientError::IoError(e.to_string()))?;

        // Wait for the handshake response, ignoring packets from other
        // senders and duplicate/stray packets from the server itself.
        let len = tokio::time::timeout(Duration::from_secs(HANDSHAKE_TIMEOUT_SECS), async {
            loop {
                let (len, from) = socket
                    .recv_from(&mut recv_buf)
                    .await
                    .map_err(|e| ClientError::IoError(e.to_string()))?;
                if from == remote_addr && len > 0 && recv_buf[0] == protocol::INIT {
                    break Ok::<usize, ClientError>(len);
                }
                debug!("Ignoring handshake-phase packet from {from}");
            }
        })
        .await
        .map_err(|_| ClientError::HandshakeFailed("handshake response timeout".to_string()))??;

        recv_buf.truncate(len);

        let handshake = protocol::parse_handshake(&recv_buf[1..])
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;

        let response = match handshake {
            Handshake::Response(r) => r,
            Handshake::Request(_) => {
                return Err(ClientError::HandshakeFailed(
                    "received request instead of response".to_string(),
                ));
            }
        };

        // The server's confirmation MAC proves it holds the same password
        // (and that the response was not tampered with) before we send any
        // traffic.
        let pake_key = pake_state
            .finish(&response.pake_message)
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;
        protocol::verify_response_confirm(&response, &pake_key, &handshake_buf.as_ref()[1..])
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;

        // Freshness + binding: the timestamp must be near our clock, and
        // the response must echo this attempt's ephemeral public key, so
        // captured responses cannot be replayed into a later session.
        protocol::check_handshake_ts(response.timestamp, current_ts_secs())
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;
        if response.request_public_key != public_key_bytes {
            return Err(ClientError::HandshakeFailed(
                "response not bound to this handshake request".to_string(),
            ));
        }

        let algorithm_type = response.algorithm.algorithm_type;

        // The session key is bound to the PAKE exchange via the HKDF salt.
        let crypto = Arc::new(
            CryptoCore::new(
                private_key,
                &algorithm_type,
                &response.public_key_data,
                Role::Initiator,
                &pake_key,
            )
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?,
        );

        Ok(HandshakeTransport {
            socket,
            crypto,
            remote_addr,
            response,
            peer_key,
            peer_socket,
        })
    }

    /// Drains the uplink queue: encrypts each queued packet and sends it to
    /// the peer. Reuses a single Buffer across packets so the hot path does
    /// not allocate/zero 64KB per packet.
    #[allow(clippy::too_many_arguments)]
    async fn run_uplink_loop(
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

    async fn run_data_loop(
        &self,
        socket: Arc<UdpSocket>,
        crypto: Arc<CryptoCore>,
        remote_addr: SocketAddr,
        generation: u64,
        discovery: Option<SharedDiscovery>,
    ) {
        info!("Data loop started for {remote_addr}");
        let (packet_tx, mut packet_rx) =
            mpsc::channel::<(SocketAddr, Vec<u8>, Option<Instant>)>(DOWNLINK_QUEUE_CAPACITY);
        let heartbeat_sample = Arc::new(Mutex::new(HeartbeatSampling::default()));
        let receive_metrics = Arc::new(ReceiveMetrics::new(&packet_tx));

        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.is_closing {
                return;
            }
            let receive_socket = socket.clone();
            let metrics = receive_metrics.clone();
            let peer_filter = discovery.clone();
            let receive_handle = tokio::spawn(async move {
                let mut buf = vec![0u8; 65535];
                loop {
                    match receive_socket.recv_from(&mut buf).await {
                        Ok((len, from)) => {
                            if from == remote_addr {
                                let received_at =
                                    (len > 0 && buf[0] == protocol::HEARTBEAT).then(Instant::now);
                                if !enqueue_downlink(
                                    &packet_tx,
                                    &metrics,
                                    (from, buf[..len].to_vec(), received_at),
                                )
                                .await
                                {
                                    break;
                                }
                            } else if peer_filter.as_ref().is_some_and(|filter| {
                                filter
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .admit(from, &buf[..len])
                            }) && !try_enqueue_peer(&packet_tx, &metrics, || {
                                (from, buf[..len].to_vec(), None)
                            }) {
                                break;
                            }
                        }
                        Err(e) => {
                            metrics.record_receive_error(&e);
                            warn!("Receive error: {e}");
                            break;
                        }
                    }
                }
            });

            let heartbeat_socket = socket.clone();
            let heartbeat_crypto = crypto.clone();
            let heartbeat_id = self.config.id;
            let sample = heartbeat_sample.clone();
            let heartbeat_handle = tokio::spawn(async move {
                let mut ticker = interval(Duration::from_secs(HEARTBEAT_INTERVAL_SECS));
                info!("Heartbeat loop started (interval={HEARTBEAT_INTERVAL_SECS}s)");
                loop {
                    ticker.tick().await;
                    let ping_ts = sample
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .next_timestamp();
                    let mut buf = Buffer::new(EXTRA_LEN + 1);
                    if let Err(e) = protocol::build_heartbeat_ping(
                        &mut buf,
                        &heartbeat_crypto,
                        &heartbeat_id,
                        ping_ts,
                    ) {
                        warn!("Failed to build ping: {e}");
                        continue;
                    }
                    sample
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .sent_regular_ping(ping_ts, Instant::now());
                    match heartbeat_socket.send_to(buf.as_ref(), remote_addr).await {
                        Ok(bytes) => {
                            debug!("Heartbeat ping sent ({bytes} bytes to {remote_addr})")
                        }
                        Err(e) => warn!("Failed to send heartbeat: {e}"),
                    }
                }
            });

            state.receive_handle = Some(receive_handle);
            state.heartbeat_handle = Some(heartbeat_handle);
        }

        let mut last_pong = Instant::now();
        let timeout = Duration::from_millis(HEARTBEAT_TIMEOUT_MS);

        // Reused for heartbeat parsing. Data packets decrypt in their own Vec.
        let mut heartbeat_buf = Buffer::new(0);
        // Raw-packet staging is reused. Delivery transfers ownership of batch,
        // so reserve its next allocation once, when the first data packet arrives.
        let mut pending = Vec::with_capacity(DATA_BATCH_CAPACITY);
        let mut batch: Vec<Vec<u8>> = Vec::new();

        // Keep the timer outside select: recreating sleep(1s) per packet
        // postpones maintenance indefinitely while traffic keeps arriving.
        let mut report = DownlinkReport::new(receive_metrics.clone(), remote_addr, generation);
        let mut ticker = maintenance_interval();
        // Counts packets that are neither HEARTBEAT nor DATA_INTERFACE
        // (e.g. REJECTED after a NAT mapping change, or random internet
        // noise hitting this ephemeral port). Throttled to avoid log spam.
        let mut discovery_tick = interval(Duration::from_millis(100));
        let mut discovery_buf = discovery
            .as_ref()
            .map(|_| Buffer::new(EXTRA_LEN + protocol::REGISTER_HEADER));
        let mut unknown_packets: u64 = 0;
        // REJECTED is a single unauthenticated byte, so anyone on the path
        // can forge it. Instead of tearing the session down immediately we
        // probe the server with a ping and only reconnect if no
        // authenticated packet arrives within a few seconds.
        let mut rejected_since: Option<Instant> = None;

        loop {
            tokio::select! {
                packet = packet_rx.recv() => {
                    let Some(first) = packet else {
                        warn!("Receiver ended for {remote_addr}, exiting data loop");
                        break;
                    };
                    receive_metrics.queue.observe(packet_rx.len().saturating_add(1));
                    // Opportunistically drain queued packets (non-blocking) so a
                    // burst is processed and delivered with a single callback.
                    pending.clear();
                    pending.push(first);
                    while pending.len() < DATA_BATCH_CAPACITY {
                        match packet_rx.try_recv() {
                            Ok(p) => pending.push(p),
                            Err(_) => break,
                        }
                    }

                    batch.clear();
                    let mut direct = [None; DATA_BATCH_CAPACITY];
                    let pending_packets = pending.len();
                    for (from, mut packet, received_at) in pending.drain(..) {
                        if from != remote_addr {
                            if let (Some(discovery), Some(buffer)) = (&discovery, &mut discovery_buf) {
                                let authorization = discovery.lock().unwrap_or_else(|e| e.into_inner())
                                    .receive_direct(&socket, buffer, from, &mut packet, Instant::now());
                                if authorization.is_some() {
                                    if batch.is_empty() {
                                        batch.reserve_exact(pending_packets);
                                    }
                                    direct[batch.len()] = authorization;
                                    batch.push(packet);
                                }
                            }
                            continue;
                        }
                        if packet.is_empty() {
                            continue;
                        }
                        let packet_type = packet[0];

                        match packet_type {
                            protocol::HEARTBEAT => {
                                heartbeat_buf.clear();
                                if heartbeat_buf.write_all(&packet[1..]).is_ok() {
                                    match protocol::parse_pong(&mut heartbeat_buf, &crypto) {
                                        Ok(pong) => {
                                            if let Some(discovery) = &discovery {
                                                discovery.lock().unwrap_or_else(|e| e.into_inner()).confirm();
                                            }
                                            debug!("Pong received from {remote_addr}");
                                            last_pong = Instant::now();
                                            rejected_since = None;
                                            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                                            state.last_pong = last_pong;
                                            if let Some(rtt) = received_at.and_then(|at| {
                                                heartbeat_sample.lock().unwrap_or_else(|e| e.into_inner())
                                                    .received_pong(pong.ping_ts, at)
                                            }) && state.connection_generation == generation
                                            {
                                                state.network_rtt = Some((generation, rtt.as_millis() as u64));
                                            }
                                        }
                                        Err(e) => {
                                            warn!("Pong parse failed: {e}");
                                        }
                                    }
                                }
                            }
                            protocol::DATA_INTERFACE => {
                                if decrypt_packet(&crypto, &mut packet).is_ok() {
                                    if let Some(discovery) = &discovery {
                                        let mut discovery = discovery.lock().unwrap_or_else(|e| e.into_inner());
                                        discovery.confirm();
                                        discovery.observe_relayed(&packet, Instant::now());
                                    }
                                    // Any successfully authenticated
                                    // packet proves the session is alive;
                                    // refresh the liveness timestamp so
                                    // lost pongs during active traffic do
                                    // not cause a spurious reconnect.
                                    last_pong = Instant::now();
                                    rejected_since = None;
                                    self.state.lock().unwrap_or_else(|e| e.into_inner()).last_pong = last_pong;
                                    if batch.is_empty() {
                                        batch.reserve_exact(pending_packets);
                                    }
                                    batch.push(packet);
                                } else {
                                    report.decrypt_failure();
                                    {
                                        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                                        state.decrypt_failures.fetch_add(1, Ordering::Relaxed);
                                    }
                                    debug!("Downlink packet decrypt failed");
                                }
                            }
                            protocol::FIND_PEER => {
                                if let Some(discovery) = &discovery
                                    && let Some(buffer) = &mut discovery_buf
                                    && packet.len() <= protocol::MAX_FIND_PEER_PLAINTEXT + EXTRA_LEN + crate::TAG_LEN + 1
                                {
                                    buffer.clear();
                                    let reply = buffer.write_all(&packet[1..]).map_err(Into::into)
                                        .and_then(|()| protocol::parse_find_peer(buffer, &crypto))
                                        .and_then(|data| {
                                            let now = Instant::now();
                                            let mut discovery = discovery.lock().unwrap_or_else(|e| e.into_inner());
                                            let reply = discovery.receive(data, now)?;
                                            let punches = discovery.poll_paths(&socket, buffer, now);
                                            Ok((reply, punches))
                                        });
                                    match reply {
                                        Ok((reply, punches)) => {
                                            for data in reply.into_iter().chain(punches) {
                                                send_find_peer(buffer, &crypto, &socket, remote_addr, data);
                                            }
                                        }
                                        Err(error) => debug!("Dropping FIND_PEER from {remote_addr}: {error}"),
                                    }
                                }
                            }
                            protocol::REJECTED => {
                                // The supernode claims it no longer recognizes
                                // this socket address (NAT mapping changed, or
                                // the server restarted). REJECTED itself is
                                // unauthenticated, so confirm with a ping
                                // before reconnecting.
                                if rejected_since.is_none() {
                                    rejected_since = Some(Instant::now());
                                    let ping_ts = {
                                        let mut sample = heartbeat_sample.lock().unwrap_or_else(|e| e.into_inner());
                                        sample.sent_liveness_ping();
                                        sample.next_timestamp()
                                    };
                                    warn!(
                                        "REJECTED received from {remote_addr}, probing session liveness"
                                    );
                                    let mut buf = Buffer::new(EXTRA_LEN + 1);
                                    match protocol::build_heartbeat_ping(
                                        &mut buf,
                                        &crypto,
                                        &self.config.id,
                                        ping_ts,
                                    ) {
                                        Ok(()) => {
                                            if let Err(e) =
                                                socket.send_to(buf.as_ref(), remote_addr).await
                                            {
                                                warn!("Failed to send liveness ping: {e}");
                                            }
                                        }
                                        Err(e) => warn!("Failed to build liveness ping: {e}"),
                                    }
                                }
                            }
                            _ => {
                                unknown_packets += 1;
                                if unknown_packets <= 10 || unknown_packets.is_multiple_of(100) {
                                    warn!(
                                        "Unknown packet type 0x{packet_type:02x} ({} bytes) from {remote_addr}; total={unknown_packets}",
                                        packet.len()
                                    );
                                }
                            }
                        }
                    }

                    if !batch.is_empty() {
                        self.state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .commit_downlink(&mut batch, &direct, discovery.as_ref());
                    }
                    if !batch.is_empty() {
                        let packet_count = batch.len();
                        for packet in &batch {
                            report.packet(packet.len());
                        }
                        let callback_started = Instant::now();
                        self.callbacks.on_packets(std::mem::take(&mut batch));
                        report.batch(packet_count, callback_started.elapsed());
                    }
                }
                _ = discovery_tick.tick(), if discovery.is_some() => {
                    if let (Some(discovery), Some(buffer)) = (&discovery, &mut discovery_buf) {
                        let now = Instant::now();
                        let mut discovery = discovery.lock().unwrap_or_else(|e| e.into_inner());
                        let punches = discovery.poll_paths(&socket, buffer, now);
                        for query in punches.into_iter().chain(discovery.due_queries(now)) {
                            send_find_peer(buffer, &crypto, &socket, remote_addr, query);
                        }
                    }
                }

                _ = ticker.tick() => {
                    report.report_if_due();
                }
            }
            // Check after either event so sustained incoming traffic cannot
            // postpone liveness decisions until the maintenance tick.
            if let Some(since) = rejected_since
                && since.elapsed() > Duration::from_secs(3)
            {
                warn!("Session still rejected by {remote_addr} after liveness probe, reconnecting");
                self.callbacks
                    .on_error("session rejected by server".to_string());
                break;
            }
            if last_pong.elapsed() > timeout {
                warn!("Heartbeat timeout for {remote_addr}, exiting data loop");
                self.callbacks.on_error("heartbeat timeout".to_string());
                break;
            }
        }

        info!("Data loop ended for {remote_addr}");
    }
}

#[derive(Default)]
struct HeartbeatSampling {
    state: HeartbeatSample,
    last_ping_ts: i64,
}

#[derive(Clone, Copy)]
enum HeartbeatSample {
    Confirming(u8),
    Ready {
        echo: bool,
    },
    Sent {
        ping_ts: i64,
        at: Instant,
        echo: bool,
    },
    Done,
}

impl Default for HeartbeatSample {
    fn default() -> Self {
        Self::Confirming(0)
    }
}

impl HeartbeatSampling {
    fn next_timestamp(&mut self) -> i64 {
        self.last_ping_ts = current_ts().max(self.last_ping_ts.saturating_add(1));
        self.last_ping_ts
    }

    fn sent_regular_ping(&mut self, ping_ts: i64, at: Instant) {
        self.state = match self.state {
            HeartbeatSample::Confirming(sent) => {
                HeartbeatSample::Confirming(sent.saturating_add(1))
            }
            HeartbeatSample::Ready { echo } => HeartbeatSample::Sent { ping_ts, at, echo },
            HeartbeatSample::Sent { echo: true, .. } => HeartbeatSample::Sent {
                ping_ts,
                at,
                echo: true,
            },
            HeartbeatSample::Sent { echo: false, .. } | HeartbeatSample::Done => {
                HeartbeatSample::Done
            }
        };
    }

    fn sent_liveness_ping(&mut self) {
        self.state = match self.state {
            // Old servers cannot distinguish an extra ping from the initial or
            // measured regular ping. Servers that echo can still match it.
            HeartbeatSample::Confirming(_) => HeartbeatSample::Confirming(u8::MAX),
            HeartbeatSample::Ready { echo: false } | HeartbeatSample::Sent { echo: false, .. } => {
                HeartbeatSample::Done
            }
            state => state,
        };
    }

    fn received_pong(&mut self, echoed_ts: Option<i64>, received_at: Instant) -> Option<Duration> {
        match self.state {
            HeartbeatSample::Confirming(sent) => {
                self.state = match echoed_ts {
                    Some(_) => HeartbeatSample::Ready { echo: true },
                    None if sent == 1 => HeartbeatSample::Ready { echo: false },
                    None => HeartbeatSample::Done,
                };
                None
            }
            HeartbeatSample::Sent { ping_ts, at, echo } if echoed_ts == echo.then_some(ping_ts) => {
                let rtt = received_at.checked_duration_since(at)?;
                if rtt >= Duration::from_secs(HEARTBEAT_INTERVAL_SECS) {
                    return None;
                }
                self.state = HeartbeatSample::Done;
                Some(rtt)
            }
            _ => None,
        }
    }
}

const MAPPING_IDLE: Duration = Duration::from_secs(30);
const MAPPING_WITHDRAWALS: u8 = 3;

#[derive(Default)]
struct MappingState {
    needed_since: Option<tokio::time::Instant>,
    idle_since: Option<tokio::time::Instant>,
    revision: u64,
    announced: bool,
    withdrawals_left: u8,
}

impl MappingState {
    fn update(&mut self, needed: bool, now: tokio::time::Instant) {
        if needed {
            self.needed_since.get_or_insert(now);
            self.idle_since = None;
        } else {
            self.needed_since = None;
            self.idle_since.get_or_insert(now);
        }
    }

    fn acquire_due(&self, now: tokio::time::Instant, retry_at: tokio::time::Instant) -> bool {
        now >= retry_at
            && self
                .needed_since
                .is_some_and(|since| now - since >= Duration::from_secs(2))
    }

    fn release_due(&self, now: tokio::time::Instant) -> bool {
        self.idle_since
            .is_some_and(|since| now - since >= MAPPING_IDLE)
    }

    fn withdraw(&mut self) {
        if self.announced && self.withdrawals_left == 0 {
            self.withdrawals_left = MAPPING_WITHDRAWALS;
        }
    }

    fn should_announce(&self, mapped: bool) -> bool {
        mapped || self.withdrawals_left > 0
    }

    fn record_announcement(&mut self, port: u16) {
        if port == 0 {
            self.announced = false;
            self.withdrawals_left = self.withdrawals_left.saturating_sub(1);
        } else {
            self.announced = true;
            self.withdrawals_left = 0;
        }
    }
}

async fn run_gateway_mapping(
    gateway: Gateway,
    local_port: u16,
    public_ip: std::net::Ipv4Addr,
    discovery: SharedDiscovery,
    socket: &UdpSocket,
    crypto: &CryptoCore,
    remote: SocketAddr,
) {
    use protocol::{PeerMapping, find_peer_message::Data};

    let mut tick = interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut lease: Option<crate::gateway::Lease> = None;
    let mut retry_at = tokio::time::Instant::now();
    let mut state = MappingState::default();
    let mut next_announcement = retry_at;
    let mut renew_at = retry_at;
    let mut buffer = Buffer::new(EXTRA_LEN + 1);
    loop {
        tick.tick().await;
        let now = tokio::time::Instant::now();
        let (needed, can_announce) = {
            let discovery = discovery.lock().unwrap_or_else(|e| e.into_inner());
            (
                discovery.mapping_needed(Instant::now()),
                discovery.accepts_mapping(),
            )
        };
        state.update(needed, now);
        if lease.is_none() && state.acquire_due(now, retry_at) {
            match gateway.map(local_port, public_ip).await {
                Ok(mapped) => {
                    info!(local_port, endpoint = ?mapped.advertised(), "Acquired gateway UDP mapping");
                    renew_at = tokio::time::Instant::now() + mapped.renew_after();
                    lease = Some(mapped);
                    next_announcement = now;
                }
                Err(error) => {
                    debug!(%error, "Gateway UDP mapping unavailable");
                    retry_at = now + Duration::from_secs(60);
                }
            }
        }
        if needed
            && let Some(mapped) = lease.as_mut()
            && now >= renew_at
        {
            if mapped.renew().await.is_ok() {
                renew_at = tokio::time::Instant::now() + mapped.renew_after();
                next_announcement = now;
            } else {
                debug!("Gateway UDP mapping renewal failed");
                lease = None;
                retry_at = now + Duration::from_secs(30);
                state.withdraw();
                next_announcement = now;
            }
        }
        if state.release_due(now) && (lease.is_some() || state.announced) {
            lease = None;
            state.withdraw();
            next_announcement = now;
        }
        let advertised = lease.as_ref().and_then(|mapped| mapped.advertised());
        if can_announce && now >= next_announcement && state.should_announce(advertised.is_some()) {
            let (port, lifetime_ms) = advertised.unwrap_or_default();
            state.revision += 1;
            send_find_peer(
                &mut buffer,
                crypto,
                socket,
                remote,
                Data::Mapping(PeerMapping {
                    revision: state.revision,
                    port: u32::from(port),
                    lifetime_ms,
                }),
            );
            state.record_announcement(port);
            next_announcement = now + Duration::from_secs(10);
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

/// Keep the received allocation through delivery. Compact only after AEAD
/// authentication and replay checks succeed; the header/tag stay out of FFI.
fn decrypt_packet(crypto: &CryptoCore, packet: &mut Vec<u8>) -> anyhow::Result<()> {
    let (packet_type, payload) = packet
        .split_first_mut()
        .ok_or_else(|| anyhow::anyhow!("empty packet"))?;
    let plaintext_len = crypto.decrypt_slice(payload, *packet_type)?.len();
    let plaintext_start = 1 + EXTRA_LEN;
    packet.copy_within(plaintext_start..plaintext_start + plaintext_len, 0);
    packet.truncate(plaintext_len);
    Ok(())
}

async fn enqueue_downlink<T>(
    sender: &mpsc::Sender<T>,
    metrics: &ReceiveMetrics,
    packet: T,
) -> bool {
    match sender.try_send(packet) {
        Ok(()) => {
            metrics
                .queue
                .observe(sender.max_capacity() - sender.capacity());
            true
        }
        Err(mpsc::error::TrySendError::Full(packet)) => {
            metrics.queue.observe(sender.max_capacity());
            let started = Instant::now();
            let result = sender.send(packet).await;
            // The packet is retained while waiting for space. This measures
            // completed backpressure, not packet loss or kernel UDP overflow.
            metrics.record_wait(started.elapsed());
            result.is_ok()
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

fn try_enqueue_peer<T>(
    sender: &mpsc::Sender<T>,
    metrics: &ReceiveMetrics,
    packet: impl FnOnce() -> T,
) -> bool {
    // The socket reader is the sole producer. Reserve room for center traffic
    // and drop peer frames at the limit, before allocating their buffers.
    if sender.capacity() > DOWNLINK_CENTER_RESERVE {
        match sender.try_reserve() {
            Ok(permit) => {
                permit.send(packet());
                metrics
                    .queue
                    .observe(sender.max_capacity() - sender.capacity());
            }
            Err(mpsc::error::TrySendError::Full(())) => {}
            Err(mpsc::error::TrySendError::Closed(())) => return false,
        }
    }
    !sender.is_closed()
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

// SPDX-License-Identifier: MIT
//! One worker owns Wintun and all changes to the network.
use crate::{
    network::{self, Exit},
    wintun::Tunnel,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};
use vault_core::{
    PeerId,
    client::{
        ClientCallbacks, ClientConfig, ClientError, ClientSession, DOWNLINK_QUEUE_CAPACITY,
        TransportPath, TunnelSetup, resolve_server_candidates,
    },
    settings::{TunnelAssignment, ValidatedEdgeSettings},
};

// Core callbacks currently carry display text. Match only known failures and
// never forward free-form errors, server responses or addresses over IPC.
pub fn failure_stage(error: &anyhow::Error) -> &'static str {
    let detail = error.to_string();
    match detail.as_str() {
        "Handshake failed: invalid handshake confirmation MAC (wrong password?)" => {
            "authentication"
        }
        "Handshake failed: handshake response timeout" => "timeout",
        "no reachable Supernode candidates" => "route",
        "create Wintun adapter" => "wintun",
        "configure tunnel" => match error.chain().nth(1).map(ToString::to_string).as_deref() {
            Some("set tunnel MTU") => "tunnelMtu",
            Some(
                "assign tunnel address"
                | "query tunnel address"
                | "tunnel address readiness timeout"
                | "duplicate tunnel address",
            ) => "tunnelAddress",
            Some("set tunnel DNS") => "tunnelDns",
            Some("create tunnel route") => "tunnelRoute",
            _ => "network",
        },
        "resolve Supernode" => "dns",
        "heartbeat timeout" => "heartbeat",
        "session rejected by server" => "rejected",
        s if s.starts_with("Handshake failed: handshake timestamp out of tolerance:") => "clock",
        s if s.starts_with("Handshake failed:") => "handshake",
        s if s.starts_with("Socket bind failed:") => "socket",
        _ => "connection",
    }
}

enum Event {
    Setup(TunnelAssignment, Arc<TunnelSetup>),
    Failed(String),
}

struct Platform {
    exits: Arc<HashMap<SocketAddr, Exit>>,
    candidates: Vec<SocketAddr>,
    packets: mpsc::Sender<Vec<u8>>,
    events: mpsc::UnboundedSender<Event>,
    drops: AtomicU64,
}

impl ClientCallbacks for Platform {
    fn resolve_transport(&self) -> Option<Result<TransportPath, ClientError>> {
        let exits = self.exits.clone();
        Some(Ok(TransportPath {
            candidates: self.candidates.clone(),
            generation: 1,
            prepare_socket: Arc::new(move |socket, addr, _| {
                let exit = exits.get(&addr).ok_or(io::ErrorKind::NetworkUnreachable)?;
                exit.bind(socket, addr.is_ipv6())?;
                Ok(None)
            }),
        }))
    }

    fn on_packets(&self, packets: Vec<Vec<u8>>) {
        for packet in packets {
            if self.packets.try_send(packet).is_err() {
                self.drops.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    fn on_ip_assigned(&self, assignment: TunnelAssignment, setup: Arc<TunnelSetup>) {
        let _ = self.events.send(Event::Setup(assignment, setup));
    }
    fn on_error(&self, message: String) {
        let _ = self.events.send(Event::Failed(message));
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    connected: bool,
    outer_ipv6: Option<bool>,
    rtt_ms: Option<u64>,
    sent: i64,
    received: i64,
    drops: u64,
    endpoint: String,
    elapsed_seconds: u64,
    public_ip: String,
    tunnel_ipv4: Option<std::net::Ipv4Addr>,
    tunnel_ipv6: Option<std::net::Ipv6Addr>,
    mtu: u16,
}

pub fn run(
    mut settings: ValidatedEdgeSettings,
    id: PeerId,
    cancel: Arc<AtomicBool>,
    status: watch::Sender<Status>,
) -> Result<()> {
    let mut exits = HashMap::new();
    let mut candidates = Vec::new();
    tracing::info!("Resolving Supernode and looking up physical routes");
    for addr in
        resolve_server_candidates(&settings.host, settings.port).context("resolve Supernode")?
    {
        let family = if addr.is_ipv6() { "IPv6" } else { "IPv4" };
        if let Ok(exit) = Exit::lookup(addr) {
            tracing::info!("{family} physical route available, link MTU {}", exit.mtu);
            candidates.push(addr);
            exits.insert(addr, exit);
        } else {
            tracing::warn!("{family} candidate skipped: no physical route");
        }
    }
    let mtu = exits
        .values()
        .map(|exit| exit.mtu)
        .min()
        .context("no reachable Supernode candidates")?;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let (tx, mut packets) = mpsc::channel(DOWNLINK_QUEUE_CAPACITY);
    let (events, mut rx) = mpsc::unbounded_channel();
    let platform = Arc::new(Platform {
        exits: Arc::new(exits),
        candidates,
        packets: tx,
        events,
        drops: AtomicU64::new(0),
    });
    let config = ClientConfig {
        hosts: vec![settings.host.clone()],
        port: settings.port,
        password: std::mem::take(&mut settings.password),
        id,
        platform: "windows".into(),
        device_name: "Vault Windows".into(),
        managed_transport: true,
        peer_socket_setup: None,
        socket_protect: None,
    };
    tracing::info!(
        "Starting UDP transport with {} candidates",
        platform.candidates.len()
    );
    let session = ClientSession::start(config, platform.clone())?;
    let mut tunnel: Option<Tunnel> = None;
    let mut assigned: Option<TunnelAssignment> = None;
    let mut connected_since = None;
    let result = (|| -> Result<()> {
        let mut next_sample = Instant::now();
        let mut next_summary = Instant::now();
        while !cancel.load(Ordering::Acquire) {
            if Instant::now() >= next_sample {
                let state = session.connection_status();
                let stats = session.traffic_stats();
                if !state.connected {
                    connected_since = None;
                }
                let elapsed_seconds = if state.connected {
                    connected_since
                        .get_or_insert_with(Instant::now)
                        .elapsed()
                        .as_secs()
                } else {
                    0
                };
                if state.connected
                    && (elapsed_seconds == 0 && !status.borrow().connected
                        || Instant::now() >= next_summary)
                {
                    tracing::info!(elapsed_seconds, rtt_ms = ?state.network_rtt_ms, sent = stats.bytes_sent, received = stats.bytes_received, drops = platform.drops.load(Ordering::Relaxed), "Tunnel sample");
                    next_summary = Instant::now() + Duration::from_secs(10);
                }
                status.send_replace(Status {
                    endpoint: state.remote_addr.map(|a| a.to_string()).unwrap_or_default(),
                    elapsed_seconds,
                    public_ip: state.public_ip,
                    tunnel_ipv4: assigned
                        .as_ref()
                        .and_then(|a| a.ipv4.as_ref().map(|v| v.address)),
                    tunnel_ipv6: assigned
                        .as_ref()
                        .and_then(|a| a.ipv6.as_ref().map(|v| v.address)),
                    mtu: vault_core::settings::tunnel_mtu(Some(mtu), settings.mtu_cap),
                    connected: state.connected,
                    outer_ipv6: state.remote_addr.map(|addr| addr.is_ipv6()),
                    rtt_ms: state
                        .network_rtt_ms
                        .filter(|_| state.network_rtt_generation == Some(state.generation)),
                    sent: stats.bytes_sent,
                    received: stats.bytes_received,
                    drops: platform.drops.load(Ordering::Relaxed),
                });
                next_sample = Instant::now() + Duration::from_millis(250);
            }
            match rx.try_recv() {
                Ok(Event::Failed(message)) => bail!("{message}"),
                Ok(Event::Setup(assignment, setup)) => {
                    ensure!(tunnel.is_none() && setup.is_pending(), "stale setup");
                    tracing::info!("Tunnel assignment received, opening Wintun");
                    // Stay inside core's ten-second setup deadline, shared by both families.
                    let deadline = Instant::now() + Duration::from_secs(8);
                    let result = Tunnel::open()
                        .context("create Wintun adapter")
                        .and_then(|tun| {
                            tracing::info!("Wintun adapter and session opened");
                            network::apply(tun.luid, &assignment, &settings, mtu, deadline)
                                .context("configure tunnel")?;
                            Ok(tun)
                        });
                    match result {
                        Ok(tun) => {
                            if cancel.load(Ordering::Acquire) {
                                break;
                            }
                            ensure!(setup.complete(Ok(())), "setup expired");
                            tracing::info!("Wintun ready, tunnel settings applied");
                            assigned = Some(assignment);
                            tunnel = Some(tun);
                        }
                        Err(error) => {
                            // These contexts come only from local IP Helper/Wintun calls.
                            // Do not send Windows error text or addresses to the UI over IPC.
                            let operation = error
                                .chain()
                                .nth(1)
                                .filter(|e| !e.is::<io::Error>())
                                .map(ToString::to_string)
                                .unwrap_or_else(|| error.to_string());
                            let code = error
                                .downcast_ref::<io::Error>()
                                .and_then(io::Error::raw_os_error);
                            tracing::error!(
                                "Tunnel setup failed: {operation}, Windows error {code:?}"
                            );
                            setup.complete(Err(error.to_string()));
                            return Err(error);
                        }
                    }
                }
                Err(mpsc::error::TryRecvError::Disconnected) => bail!("session ended"),
                Err(mpsc::error::TryRecvError::Empty) => {}
            }
            if let Some(tun) = &tunnel
                && session.is_active()
            {
                let mut idle = true;
                for _ in 0..32 {
                    let Ok(packet) = packets.try_recv() else {
                        break;
                    };
                    idle = false;
                    if !tun.send(&packet)? {
                        platform.drops.fetch_add(1, Ordering::Relaxed);
                    }
                }
                for _ in 0..32 {
                    let Some(packet) = tun.receive()? else { break };
                    idle = false;
                    session.write_packet(packet)?;
                }
                if idle {
                    tun.wait()?;
                }
            } else {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        Ok(())
    })();
    let stopped = session.shutdown();
    drop(tunnel);
    tracing::info!("Transport closed, Wintun adapter released");
    result?;
    stopped?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_failures_retain_the_stage_but_not_os_error_text() {
        for (step, expected) in [
            ("assign tunnel address", "tunnelAddress"),
            ("set tunnel DNS", "tunnelDns"),
            ("set tunnel MTU", "tunnelMtu"),
            ("create tunnel route", "tunnelRoute"),
            ("unknown", "network"),
        ] {
            let err = anyhow::Error::new(io::Error::from_raw_os_error(5))
                .context(step)
                .context("configure tunnel");
            assert_eq!(failure_stage(&err), expected);
        }
    }

    #[test]
    fn classify_only_known_authentication_errors() {
        for (detail, expected) in [
            (
                "invalid handshake confirmation MAC (wrong password?)",
                "authentication",
            ),
            ("handshake response timeout", "timeout"),
            (
                "handshake timestamp out of tolerance: 1 vs local 2",
                "clock",
            ),
            ("invalid message", "handshake"),
        ] {
            let reason = ClientError::HandshakeFailed(detail.into());
            assert_eq!(failure_stage(&anyhow::Error::new(reason)), expected);
        }
        assert_eq!(
            failure_stage(&anyhow::anyhow!("private detail")),
            "connection"
        );
    }

    #[test]
    fn desktop_status_keeps_outer_and_tunnel_families_separate() {
        let status = Status {
            connected: true,
            endpoint: "[2001:db8::1]:9527".into(),
            outer_ipv6: Some(true),
            tunnel_ipv4: Some("10.8.0.4".parse().unwrap()),
            elapsed_seconds: 42,
            public_ip: "2001:db8::18".into(),
            mtu: 1400,
            ..Default::default()
        };
        let json = serde_json::to_value(status).unwrap();
        assert_eq!(json["outerIpv6"], true);
        assert_eq!(json["tunnelIpv4"], "10.8.0.4");
        assert!(json.get("tunnelIpv6").unwrap().is_null());
        assert_eq!(json["publicIp"], "2001:db8::18");
        assert_eq!(json["elapsedSeconds"], 42);
        assert_eq!(json["mtu"], 1400);
    }
}

// SPDX-License-Identifier: MIT
//! One worker owns Wintun and all changes to the network.
use crate::network::{self, Tunnel};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};
use vault_core::{
    PeerId,
    client::{ClientConfig, ClientError, ClientSession, DOWNLINK_QUEUE_CAPACITY},
    settings::{TunnelAssignment, ValidatedEdgeSettings},
};

mod transport;
use transport::{Event, Platform};

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    connected: bool,
    transport_generation: u64,
    reconnecting: bool,
    outer_ipv6: Option<bool>,
    rtt_ms: Option<u64>,
    sent: i64,
    received: i64,
    drops: u64,
    uplink_drops: u64,
    downlink_drops: u64,
    wintun_drops: u64,
    endpoint: String,
    elapsed_seconds: u64,
    public_ip: String,
    tunnel_ipv4: Option<std::net::Ipv4Addr>,
    tunnel_ipv6: Option<std::net::Ipv6Addr>,
    mtu: u16,
}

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
        "recover tunnel settings" => "cleanup",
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
        "Socket bind failed: no reachable Supernode candidates" => "route",
        s if s.starts_with("DNS resolution failed:") => "dns",
        "resolve Supernode" => "dns",
        "heartbeat timeout" => "heartbeat",
        "session rejected by server" => "rejected",
        s if s.starts_with("Handshake failed: handshake timestamp out of tolerance:") => "clock",
        s if s.starts_with("Handshake failed:") => "handshake",
        s if s.starts_with("Socket bind failed:") => "socket",
        _ => "connection",
    }
}

// Core owns backoff. Only credential and clock errors need user intervention.
// A lost server session requires a fresh handshake, not a new profile.
fn should_retry(message: &str) -> bool {
    !matches!(
        failure_stage(&anyhow::anyhow!(message.to_owned())),
        "authentication" | "clock"
    )
}

pub fn run(
    mut settings: ValidatedEdgeSettings,
    id: PeerId,
    cancel: Arc<AtomicBool>,
    status: watch::Sender<Status>,
) -> Result<()> {
    network::recover()?;
    let mut monitor = network::path::Monitor::start()?;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let (tx, mut packets) = mpsc::channel(DOWNLINK_QUEUE_CAPACITY);
    let (events, mut rx) = mpsc::unbounded_channel();
    let platform = Arc::new(Platform {
        host: settings.host.clone(),
        port: settings.port,
        mtu: Default::default(),
        packets: tx,
        events,
        downlink_drops: AtomicU64::new(0),
    });
    let mut wintun_drops = 0u64;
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
    let mut generation = 0u64;
    let mut established = false;
    let mut retrying = false;
    let session = ClientSession::start(config, platform.clone())?;
    let mut tunnel: Option<Tunnel> = None;
    let mut assigned: Option<TunnelAssignment> = None;
    let mut connected_since = None;
    let result = (|| -> Result<()> {
        let mut next_sample = Instant::now();
        let mut next_summary = Instant::now();
        while !cancel.load(Ordering::Acquire) {
            if monitor.refresh(tunnel.as_ref().map(|tun| tun.luid)) {
                tracing::info!("Physical path changed or system resumed, refreshing transport");
                generation += 1;
                session.reconnect()?;
                tunnel = None;
                assigned = None;
                connected_since = None;
                status.send_replace(Status {
                    reconnecting: established,
                    ..Default::default()
                });
            }
            let mtu = platform.mtu.load(Ordering::Acquire);
            if Instant::now() >= next_sample {
                let mut state = session.connection_status();
                state.connected &= tunnel.is_some();
                established |= state.connected;
                if state.connected {
                    retrying = false;
                }
                let stats = session.traffic_stats();
                let uplink_drops = stats.uplink_queue_drops;
                let downlink_drops = platform.downlink_drops.load(Ordering::Relaxed);
                let drops = uplink_drops
                    .saturating_add(downlink_drops)
                    .saturating_add(wintun_drops);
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
                    tracing::info!(elapsed_seconds, rtt_ms = ?state.network_rtt_ms, sent = stats.bytes_sent, received = stats.bytes_received, drops, uplink_drops, downlink_drops, wintun_drops, "Tunnel sample");
                    next_summary = Instant::now() + Duration::from_secs(10);
                }
                status.send_replace(Status {
                    reconnecting: (established || retrying) && !state.connected,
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
                    transport_generation: state.generation,
                    outer_ipv6: state.remote_addr.map(|addr| addr.is_ipv6()),
                    rtt_ms: state
                        .network_rtt_ms
                        .filter(|_| state.network_rtt_generation == Some(state.generation)),
                    sent: stats.bytes_sent,
                    received: stats.bytes_received,
                    drops,
                    uplink_drops,
                    downlink_drops,
                    wintun_drops,
                });
                next_sample = Instant::now() + Duration::from_millis(250);
            }
            match rx.try_recv() {
                Ok(Event::Prepare(ready)) => {
                    generation += 1;
                    tunnel = None;
                    assigned = None;
                    connected_since = None;
                    while packets.try_recv().is_ok() {}
                    network::recover()?;
                    let _ = ready.send(generation);
                }
                Ok(Event::Failed(message)) => {
                    if !should_retry(&message) {
                        bail!("{message}");
                    }
                    tunnel = None;
                    assigned = None;
                    retrying = true;
                    tracing::warn!("Transport lost, waiting for core retry");
                }
                Ok(Event::Setup(attempt, assignment, setup)) => {
                    if attempt != generation || !setup.is_pending() {
                        continue;
                    }
                    ensure!(tunnel.is_none(), "overlapping tunnel setup");
                    tracing::info!("Tunnel assignment received, opening Wintun");
                    // Stay inside core's ten-second setup deadline, shared by both families.
                    let deadline = Instant::now() + Duration::from_secs(8);
                    let result = Tunnel::open()
                        .context("create Wintun adapter")
                        .and_then(|tun| {
                            tracing::info!("Wintun adapter and session opened");
                            network::apply(tun.luid, &assignment, &settings, mtu, deadline, || {
                                ensure!(
                                    !cancel.load(Ordering::Acquire) && setup.is_pending(),
                                    "setup cancelled"
                                );
                                ensure!(Instant::now() < deadline, "setup expired");
                                Ok(())
                            })
                            .context("configure tunnel")?;
                            Ok(tun)
                        });
                    if cancel.load(Ordering::Acquire) {
                        break;
                    }
                    if monitor.refresh(result.as_ref().ok().map(|t| t.luid)) {
                        generation += 1;
                        session.reconnect()?;
                        continue;
                    }
                    if !setup.is_pending() {
                        continue;
                    }
                    match result {
                        Ok(tun) => {
                            if !setup.complete(Ok(())) {
                                continue;
                            }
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
                            if !established {
                                return Err(error);
                            }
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
                        wintun_drops += 1;
                    }
                }
                for _ in 0..32 {
                    let Some(packet) = tun.receive()? else { break };
                    idle = false;
                    match session.write_packet(packet) {
                        Ok(()) => (),
                        Err(ClientError::NotConnected) => break,
                        Err(e) => return Err(e.into()),
                    }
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
    drop(rx);
    let stopped = session.shutdown();
    drop(tunnel);
    network::recover()?;
    tracing::info!("Transport closed, Wintun adapter released");
    result?;
    stopped?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnel_error_stages() {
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
    fn handshake_errors() {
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
    fn retry_policy() {
        assert!(should_retry("Handshake failed: handshake response timeout"));
        assert!(should_retry("heartbeat timeout"));
        assert!(should_retry("DNS resolution failed: offline"));
        assert!(should_retry("session rejected by server"));
        assert!(!should_retry(
            "Handshake failed: invalid handshake confirmation MAC (wrong password?)"
        ));
    }

    #[test]
    fn status_address_families() {
        let status = Status {
            connected: true,
            transport_generation: 7,
            endpoint: "[2001:db8::1]:9527".into(),
            outer_ipv6: Some(true),
            tunnel_ipv4: Some("10.8.0.4".parse().unwrap()),
            elapsed_seconds: 42,
            public_ip: "2001:db8::18".into(),
            mtu: 1400,
            ..Default::default()
        };
        let json = serde_json::to_value(status).unwrap();
        assert_eq!(json["transportGeneration"], 7);
        assert_eq!(json["outerIpv6"], true);
        assert_eq!(json["tunnelIpv4"], "10.8.0.4");
        assert!(json.get("tunnelIpv6").unwrap().is_null());
        assert_eq!(json["publicIp"], "2001:db8::18");
        assert_eq!(json["elapsedSeconds"], 42);
        assert_eq!(json["mtu"], 1400);
    }
}

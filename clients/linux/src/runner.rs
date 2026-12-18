// SPDX-License-Identifier: MIT
use std::{
    io,
    net::{IpAddr, SocketAddr},
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr as UnixSocketAddr, UnixDatagram},
    },
    process::Command,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use anyhow::Context;
use dashmap::DashMap;
use tracing::{error, info, warn};
use vault_core::{
    SysSignal, app_main_with_profiles,
    device::{self, Ipv4, Ipv6, TunTapDevice},
    logger::rolling::{LoggerGuard, cli_log_levels, init_logger},
    util,
};

use crate::config::SelectedEdgeConfig;
use crate::dns::{DnsGuard, ResolverFile, ResolverViewChanged};
use crate::edge::Edge;
use crate::interface::{self, PhysicalExits};
use crate::peer_routes::PeerRouting;
use crate::routes::{RouteGuard, RouteState};

/// Hold from before the first network mutation until all route/DNS cleanup ends.
/// The abstract socket name is local to the network namespace and disappears
/// when its last fd closes, including on SIGKILL. No messages are processed.
struct NetworkLock {
    _socket: UnixDatagram,
}

impl NetworkLock {
    fn acquire() -> anyhow::Result<Self> {
        Self::bind(b"vault.edge.routes")
    }

    fn bind(name: &[u8]) -> anyhow::Result<Self> {
        let address =
            UnixSocketAddr::from_abstract_name(name).context("create Edge lock address")?;
        let socket = UnixDatagram::bind_addr(&address).map_err(|error| {
            if error.kind() == io::ErrorKind::AddrInUse {
                anyhow::anyhow!("another process already owns the Edge network namespace lock")
            } else {
                anyhow::Error::new(error).context("bind Edge network namespace lock")
            }
        })?;
        Ok(Self { _socket: socket })
    }
}

pub fn run() -> anyhow::Result<()> {
    app_main_with_profiles(
        "edge",
        logger_init,
        |signal, config: SelectedEdgeConfig| {
            // Log errors explicitly: in daemon mode stderr is /dev/null, so an
            // error returned from here would otherwise be lost.
            if let Err(e) = run_inner(signal, config) {
                error!("edge exited with error: {:#}", e);
                return Err(e);
            }
            Ok(())
        },
        SelectedEdgeConfig::select,
    )
}

fn run_inner(signal: Arc<SysSignal>, config: SelectedEdgeConfig) -> anyhow::Result<()> {
    // Keep the netns lease until DNS/routes/TUN have all been cleaned up.
    // Unlike the control-file lock, this also covers private /run mounts.
    let _network_lock = NetworkLock::acquire()?;
    crate::peer_routes::recover();
    let resolver = ResolverFile::system(config.get_storage())?;
    resolver.check_view()?;
    resolver
        .restore()
        .context("recover DNS before resolving the server")?;
    // Resolve name templates before configuring routes or DNS.
    let device = Arc::new(device::setup_device(
        config.get_iface(),
        &device::DeviceType::Tun,
    )?);
    let tun = device.get_ifname().to_string();
    let mut dns = DnsGuard::setup_for_interface(resolver, &tun);
    let server_addr = format!("{}:{}", config.get_host(), config.get_port());
    info!(profile = config.get_profile(), "Selected Edge profile");
    info!("Resolving server address: {}", server_addr);
    let mut hosts =
        vault_core::client::resolve_server_candidates(config.get_host(), config.get_port())
            .inspect_err(|error| {
                warn!(host = config.get_host(), latency = "- ms", %error, "Server host latency");
            })?;
    let mut refresh = crate::refresh::Refresh::new();
    let mut physical_exits = probe_exits(&hosts, &tun)?;
    let routes = RouteGuard::new(&tun, hosts.iter().map(|addr| addr.ip()).collect());
    let route_state = routes.shared();
    // The server must bypass the VPN before the first handshake and after
    // every physical exit change.
    set_server_routes(&physical_exits, &mut route_state.lock().unwrap())?;

    let peer_routes = PeerRouting::new();
    peer_routes.set_mtu(device.mtu().unwrap_or(0));
    peer_routes.update(Some(&physical_exits), &physical_exits.reachable(&hosts));
    let (assignments, requests) = mpsc::channel();
    let mut edge = Edge::new(
        &config,
        device.clone(),
        &physical_exits.reachable(&hosts),
        assignments,
        peer_routes.socket_setup(),
    )?;
    let host = config.get_host().to_owned();
    let candidates = physical_exits.reachable(&hosts);
    let latency_probe = std::thread::Builder::new()
        .name("vault-host-latency".into())
        .spawn(
            move || match vault_core::diagnostics::transport::host_latency_ms(&candidates) {
                Some(ms) => info!(host, latency = %format_args!("{ms} ms"), "Server host latency"),
                None => warn!(host, latency = "- ms", "Server host latency"),
            },
        )
        .inspect_err(|error| {
            warn!(host = config.get_host(), latency = "- ms", %error, "Server host latency");
        });

    // Wait for the quit signal; log traffic stats periodically. The
    // session reconnects itself with exponential backoff on failures.
    let mut last_stats = Instant::now();
    let mut last_network_check = Instant::now();
    let mut suspend_offset = suspended_time();
    let mut network_available = true;
    let mut last_route_error = None;
    let mut last_handshake_generation = 0;
    let mut configured = false;
    let result = (|| -> anyhow::Result<()> {
        while !signal.is_exited() {
            edge.check_reader()?;
            match requests.recv_timeout(Duration::from_millis(500)) {
                Ok((assignment, setup)) if setup.is_pending() => {
                    let ipv4 = assignment.ipv4.map(|address| Ipv4 {
                        ip: address.address,
                        netmask: address.netmask,
                    });
                    let ipv6 = assignment.ipv6.map(|address| Ipv6 {
                        ip: address.address,
                        prefix_len: address.prefix_len,
                    });
                    let result = (|| -> anyhow::Result<()> {
                        on_ip_assigned(
                            &physical_exits,
                            &device,
                            ipv4.as_ref(),
                            ipv6.as_ref(),
                            &mut route_state.lock().unwrap(),
                        )
                        .context("apply assigned VPN addresses and routes")?;
                        dns.set_servers(&config.dns_for(ipv4.is_some(), ipv6.is_some()))?;
                        if dns.ensure_applied().context("apply assigned VPN DNS")? {
                            info!("VPN interface DNS configuration applied");
                        }
                        Ok(())
                    })();
                    let applied = result.is_ok();
                    let accepted = setup.complete(
                        result
                            .as_ref()
                            .copied()
                            .map_err(|error| format!("{error:#}")),
                    );
                    if let Err(error) = result
                        && (error.is::<ResolverViewChanged>() || (accepted && !configured))
                    {
                        return Err(error);
                    }
                    if applied && accepted {
                        configured = true;
                    } else {
                        // Roll back DNS and tunnel routes, keeping the server route for retries.
                        let dns_result = dns.restore().context("roll back VPN DNS");
                        let route_result = route_state
                            .lock()
                            .unwrap()
                            .clear_tunnel_defaults()
                            .and_then(|()| required_command("ip", &["addr", "flush", "dev", &tun]))
                            .context("roll back VPN routes");
                        dns_result.and(route_result)?;
                    }
                }
                Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(error) => return Err(error).context("receive VPN assignment"),
            }
            peer_routes.set_mtu(device.mtu().unwrap_or(0));
            let connection = edge.connection_status();
            if connection.connected && connection.generation != last_handshake_generation {
                if connection.public_ip.is_empty() {
                    info!("Handshake succeeded: generation={}", connection.generation);
                } else {
                    info!(
                        "Handshake succeeded: generation={} public_ip={}",
                        connection.generation, connection.public_ip
                    );
                }
                last_handshake_generation = connection.generation;
            }
            // Reuse the runner instead of adding a netlink thread/dependency.
            // A two-second snapshot naturally coalesces network event bursts.
            let offset = suspended_time();
            let resumed = offset.zip(suspend_offset).is_some_and(|(now, previous)| {
                now.saturating_sub(previous) >= Duration::from_millis(100)
            });
            suspend_offset = offset;
            if resumed {
                edge.pause_transport()?;
            }
            if resumed || last_network_check.elapsed() >= Duration::from_secs(2) {
                last_network_check = Instant::now();
                dns.check_view()?;
                let refreshed = refresh.poll(
                    config.get_host(),
                    config.get_port(),
                    &tun,
                    &dns,
                    connection.connected,
                );
                let probing_existing = refreshed.is_none();
                let proposed = refreshed.as_deref().unwrap_or(&hosts);
                let probe = probe_exits(proposed, &tun);
                // An unusable DNS answer must not strand an otherwise viable transport.
                let probe = if refreshed.is_some() && probe.is_err() {
                    probe_exits(&hosts, &tun)
                } else {
                    if let Some(new) = refreshed {
                        hosts = new;
                    }
                    probe
                };
                match probe {
                    Ok(current) => {
                        if resumed || !network_available || physical_exits != current {
                            if network_available && !resumed {
                                edge.pause_transport()?;
                            }
                            if resumed || network_available && probing_existing {
                                refresh.invalidate();
                            }
                            peer_routes.update(Some(&current), &current.reachable(&hosts));
                            let result =
                                set_server_routes(&current, &mut route_state.lock().unwrap());
                            match result {
                                Ok(()) => {
                                    info!(
                                        "Physical exit restored/changed: {:?} -> {:?}",
                                        physical_exits, current
                                    );
                                    physical_exits = current;
                                    network_available = true;
                                    last_route_error = None;
                                    edge.resume_transport(physical_exits.reachable(&hosts))?;
                                }
                                Err(e) => {
                                    peer_routes.update(None, &hosts);
                                    // A conflict may first appear after an offline
                                    // period. Report it even when availability was
                                    // already false, without repeating every poll.
                                    let message = format!("{e:#}");
                                    if last_route_error.as_ref() != Some(&message) {
                                        warn!("Could not update server route: {message}");
                                        last_route_error = Some(message);
                                    }
                                    network_available = false;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        if network_available || resumed {
                            if !resumed {
                                edge.pause_transport()?;
                            }
                            peer_routes.update(None, &hosts);
                            refresh.invalidate();
                            info!("Waiting for physical network: {e:#}");
                        }
                        network_available = false;
                    }
                }
                // Reapply this link's DNS if resolved loses it during reconnect.
                if network_available && edge.is_active() {
                    match dns.ensure_applied() {
                        Ok(true) => info!("VPN interface DNS configuration applied"),
                        Ok(false) => {}
                        Err(e) if e.is::<ResolverViewChanged>() => return Err(e),
                        Err(e) => warn!("Could not restore VPN DNS configuration: {e:#}"),
                    }
                }
            }
            if last_stats.elapsed() >= Duration::from_secs(10) {
                let s = edge.traffic_stats();
                info!(
                    "Traffic: active={} sent={}B ({}B/s) recv={}B ({}B/s) pkts={}/{}",
                    edge.is_active(),
                    s.bytes_sent,
                    s.send_speed,
                    s.bytes_received,
                    s.receive_speed,
                    s.packets_sent,
                    s.packets_received
                );
                info!(
                    direct_up_bytes = s.direct_bytes_sent,
                    direct_down_bytes = s.direct_bytes_received,
                    relay_up_bytes = (s.bytes_sent as u64).saturating_sub(s.direct_bytes_sent),
                    relay_down_bytes =
                        (s.bytes_received as u64).saturating_sub(s.direct_bytes_received),
                    "VPN path traffic totals"
                );
                last_stats = Instant::now();
            }
        }
        Ok(())
    })();

    edge.shutdown();
    if let Ok(probe) = latency_probe {
        let _ = probe.join();
    }
    let dns_result = dns.restore();
    drop(edge);
    drop(peer_routes);
    let route_result = routes.restore();
    result.and(dns_result).and(route_result)
}

/// CLOCK_BOOTTIME includes suspension and CLOCK_MONOTONIC excludes it.
/// Their difference detects resume even when the physical route is unchanged.
fn suspended_time() -> Option<Duration> {
    let read = |clock| {
        let mut value = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: value points to writable storage for one timespec.
        if unsafe { libc::clock_gettime(clock, &mut value) } != 0 {
            return None;
        }
        Some(Duration::new(
            value.tv_sec.try_into().ok()?,
            value.tv_nsec.try_into().ok()?,
        ))
    };
    let monotonic = read(libc::CLOCK_MONOTONIC)?;
    Some(read(libc::CLOCK_BOOTTIME)?.saturating_sub(monotonic))
}

fn required_command(program: &str, args: &[&str]) -> anyhow::Result<()> {
    util::checked_output(Command::new(program).args(args))?;
    Ok(())
}

fn probe_exits(hosts: &[SocketAddr], tun: &str) -> anyhow::Result<PhysicalExits> {
    let mut exits = PhysicalExits::default();
    let mut errors = Vec::new();
    for server in hosts {
        match interface::physical_interface(server.ip(), tun) {
            Ok(path) => {
                exits.0.insert(server.ip(), path);
            }
            Err(e) => errors.push(format!("{e:#}")),
        }
    }
    anyhow::ensure!(
        !exits.0.is_empty(),
        "no physical route: {}",
        errors.join("; ")
    );
    Ok(exits)
}

fn set_server_routes(exits: &PhysicalExits, routes: &mut RouteState) -> anyhow::Result<()> {
    routes.update_hosts(exits.0.keys().copied().collect(), |server| {
        exits
            .0
            .get(&server)
            .filter(|iface| !iface.external)
            .map(|iface| (iface.name(), iface.gateway))
    })
}

fn on_ip_assigned(
    exits: &PhysicalExits,
    device: &TunTapDevice,
    ipv4: Option<&Ipv4>,
    ipv6: Option<&Ipv6>,
    routes: &mut RouteState,
) -> anyhow::Result<()> {
    set_server_routes(exits, routes)?;
    info!("TUN device {} opened successfully", device.get_ifname());
    util::run_command("ip", &["route", "flush", "cache"]);

    if ipv4.is_some() {
        // Loose validation accommodates asymmetric VPN routing. Linux uses
        // max(all, interface), so 0 would still be strict on hosts with all=1.
        // Change only our exclusively created TUN; slash notation also handles
        // interface names containing dots.
        let key = format!("net/ipv4/conf/{}/rp_filter=2", device.get_ifname());
        required_command("sysctl", &["-w", &key])?;
    }
    routes.clear_tunnel_defaults()?;
    required_command("ip", &["addr", "flush", "dev", device.get_ifname()])?;
    device.set_ip(ipv4, ipv6)?;
    if let Some(ipv4) = ipv4 {
        routes.set_default(IpAddr::V4(ipv4.ip))?;
    }
    if let Some(ipv6) = ipv6 {
        routes.set_default(IpAddr::V6(ipv6.ip))?;
    }
    Ok(())
}

fn logger_init(
    verbose: bool,
    quiet: bool,
    log_dir: Option<&String>,
) -> anyhow::Result<LoggerGuard> {
    let targets = DashMap::new();
    targets.insert("metrics", "metrics");
    Ok(init_logger(
        log_dir.map_or("/var/log/vault/", |d| d),
        targets,
        cli_log_levels(verbose, quiet),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::path::Path;
    use std::process::Stdio;
    use vault_core::device::{DeviceType, setup_device};

    #[test]
    fn lock_busy() {
        // Ordinary unit tests never occupy the production lock name.
        let name = format!("vault.edge.busy.{}", std::process::id());
        let owner = NetworkLock::bind(name.as_bytes()).unwrap();
        let error = NetworkLock::bind(name.as_bytes()).err().unwrap();
        assert!(error.to_string().contains("already owns"));
        drop(owner);
        assert!(NetworkLock::bind(name.as_bytes()).is_ok());
    }

    #[test]
    fn lock_child() {
        let Ok(name) = std::env::var("VAULT_EDGE_LOCK_CHILD") else {
            return;
        };
        let _owner = NetworkLock::bind(name.as_bytes()).unwrap();
        println!("\nREADY");
        std::io::stdout().flush().unwrap();
        // Dropping the parent's stdin also ends the child after a test failure.
        let _ = std::io::stdin().read_exact(&mut [0]);
    }

    #[test]
    fn lock_killed() {
        let name = format!("vault.edge.killed.{}", std::process::id());
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "runner::tests::lock_child", "--nocapture"])
            .env("VAULT_EDGE_LOCK_CHILD", &name)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        loop {
            let mut line = String::new();
            assert!(
                output.read_line(&mut line).unwrap() > 0,
                "lock child exited"
            );
            if line.trim() == "READY" {
                break;
            }
        }
        child.stdout = Some(output.into_inner());
        assert!(NetworkLock::bind(name.as_bytes()).is_err());
        child.kill().unwrap();
        use std::os::unix::process::ExitStatusExt;
        // Child::kill sends SIGKILL (9) on Linux.
        assert_eq!(child.wait().unwrap().signal(), Some(9));
        assert!(NetworkLock::bind(name.as_bytes()).is_ok());
    }

    #[test]
    #[ignore = "requires disposable Linux namespaces and CAP_SYS_ADMIN"]
    fn netns_lock() {
        assert_eq!(
            std::env::var("VAULT_EDGE_LOCK_TEST_NAMESPACE").as_deref(),
            Ok("1")
        );
        assert_ne!(
            std::fs::read_link("/proc/self/ns/net").unwrap(),
            std::fs::read_link("/proc/1/ns/net").unwrap()
        );
        match std::env::var("VAULT_EDGE_LOCK_TEST_MODE").as_deref() {
            Ok("busy") => {
                let error = NetworkLock::acquire().err().unwrap();
                assert!(error.to_string().contains("already owns"));
                return;
            }
            Ok("free") => {
                let _owner = NetworkLock::acquire().unwrap();
                return;
            }
            _ => {}
        }

        let _owner = NetworkLock::acquire().unwrap();
        let executable = std::env::current_exe().unwrap();
        let args = ["--exact", "runner::tests::netns_lock", "--ignored"];
        // A separate mount namespace with a fresh /run must not bypass the
        // lock. Make mounts private before mounting so nothing reaches the host.
        let status = Command::new("unshare")
            .args([
                "--mount",
                "--propagation",
                "private",
                "--",
                "sh",
                "-c",
                "mount -t tmpfs tmpfs /run && exec \"$@\"",
                "_",
            ])
            .arg(&executable)
            .args(args)
            .env("VAULT_EDGE_LOCK_TEST_MODE", "busy")
            .status()
            .unwrap();
        assert!(status.success());

        // A genuinely separate network namespace has separate routes and lock.
        let status = Command::new("unshare")
            .args(["--net", "--"])
            .arg(&executable)
            .args(args)
            .env("VAULT_EDGE_LOCK_TEST_MODE", "free")
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "requires a fresh Linux network namespace; run scripts/test-network-namespace.sh"]
    fn rpf_policy() {
        assert_eq!(
            std::env::var("VAULT_NETWORK_TEST_NAMESPACE").as_deref(),
            Ok("1")
        );
        assert_ne!(
            std::fs::read_link("/proc/self/ns/net").unwrap(),
            std::fs::read_link("/proc/1/ns/net").unwrap()
        );
        fn rpf(interface: &str) -> String {
            std::fs::read_to_string(format!("/proc/sys/net/ipv4/conf/{interface}/rp_filter"))
                .unwrap()
        }
        required_command("ip", &["link", "set", "lo", "up"]).unwrap();
        required_command("ip", &["link", "add", "vault-exit", "type", "dummy"]).unwrap();
        required_command("ip", &["link", "set", "vault-exit", "up"]).unwrap();
        required_command("ip", &["route", "add", "default", "dev", "vault-exit"]).unwrap();
        required_command(
            "sysctl",
            &[
                "-w",
                "net/ipv4/conf/default/rp_filter=1",
                "net/ipv4/conf/vault-exit/rp_filter=0",
            ],
        )
        .unwrap();
        let host_values = || ["all", "default", "vault-exit"].map(rpf);
        let ipv4 = Ipv4 {
            ip: "10.70.0.2".parse().unwrap(),
            netmask: "255.255.255.0".parse().unwrap(),
        };
        let ipv6 = Ipv6 {
            ip: "fd70::2".parse().unwrap(),
            prefix_len: 64,
        };
        for global in 0..=2 {
            required_command(
                "sysctl",
                &["-w", &format!("net/ipv4/conf/all/rp_filter={global}")],
            )
            .unwrap();
            for v4 in [true, false] {
                let before = host_values();
                // Exercise a dotted template name and inherited strict RPF.
                let device = setup_device("vault.test%d", &DeviceType::Tun).unwrap();
                let tun = device.get_ifname().to_string();
                assert!(!tun.contains('%'));
                assert_eq!(rpf(device.get_ifname()).trim(), "1");
                let routes = RouteGuard::new(device.get_ifname(), vec![]);
                on_ip_assigned(
                    &PhysicalExits::default(),
                    &device,
                    v4.then_some(&ipv4),
                    (!v4).then_some(&ipv6),
                    &mut routes.shared().lock().unwrap(),
                )
                .unwrap();
                assert_eq!(rpf(device.get_ifname()).trim(), if v4 { "2" } else { "1" });
                assert_eq!(host_values(), before);
                routes.restore().unwrap();
                drop(routes);
                drop(device);
                // /proc follows this network namespace; an inherited sysfs
                // mount can still show the host namespace's interfaces.
                let local_rpf = format!("/proc/sys/net/ipv4/conf/{tun}/rp_filter");
                let deadline = Instant::now() + Duration::from_secs(2);
                while Path::new(&local_rpf).exists() {
                    assert!(Instant::now() < deadline, "owned TUN survived fd close");
                    std::thread::sleep(Duration::from_millis(20));
                }
                assert_eq!(host_values(), before);
            }
        }
    }
}

// SPDX-License-Identifier: MIT
//! Re-resolve a disconnected Edge without withdrawing its TUN routes or DNS.
//! Only the configured server name is queried on the physical network.
use crate::{dns::DnsGuard, interface};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use vault_core::diagnostics::{Observation, Operation, transport};

struct Device(String);

impl transport::NetworkBinding for Device {
    fn bind(&self, fd: i32, _: bool) -> io::Result<()> {
        let name = std::ffi::CString::new(self.0.as_str())?;
        // SAFETY: fd is borrowed for setsockopt, and name lives through the call.
        let result = unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_BINDTODEVICE,
                name.as_ptr().cast(),
                name.as_bytes_with_nul().len() as libc::socklen_t,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

fn lookup(
    host: &str,
    port: u16,
    tun: &str,
    resolvers: Vec<IpAddr>,
    cancellation: &transport::Cancellation,
) -> Vec<SocketAddr> {
    // Prefer the normal resolver (including /etc/hosts and local NSS policy).
    if let Ok(addresses) = vault_core::client::resolve_server_candidates(host, port)
        && !addresses.is_empty()
    {
        return addresses;
    }
    let domain = host.trim_end_matches('.');
    let mut addresses = Vec::new();
    if !domain.contains('.') {
        return addresses;
    }
    for server in resolvers.into_iter().take(3) {
        if cancellation.is_cancelled() {
            break;
        }
        let Ok(path) = interface::physical_interface(server, tun) else {
            continue;
        };
        let device = Device(path.name().to_owned());
        for ipv6 in [true, false] {
            if let Observation::Dns { addresses: ips } = transport::execute(
                &Operation::Dns { server, ipv6 },
                domain,
                Duration::from_secs(2),
                &device,
                cancellation,
            ) {
                addresses.extend(ips.into_iter().map(|ip| SocketAddr::new(ip, port)));
            }
        }
        if !addresses.is_empty() {
            break;
        }
    }
    addresses
}

pub struct Refresh {
    next: Instant,
    worker: Option<JoinHandle<Vec<SocketAddr>>>,
    cancellation: Arc<transport::Cancellation>,
}

impl Refresh {
    pub fn new() -> Self {
        Self {
            next: Instant::now() + Duration::from_secs(10),
            worker: None,
            cancellation: Arc::default(),
        }
    }

    pub fn invalidate(&mut self) {
        self.cancellation.cancel();
        self.next = Instant::now();
    }

    pub fn poll(
        &mut self,
        host: &str,
        port: u16,
        tun: &str,
        dns: &DnsGuard,
        connected: bool,
    ) -> Option<Vec<SocketAddr>> {
        if host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
            return None;
        }
        if connected {
            self.cancellation.cancel();
            self.next = Instant::now() + Duration::from_secs(10);
        }
        // A blocking OS resolver cannot be interrupted. Never spawn a second
        // worker while the first is still running or let it mutate routes.
        if let Some(worker) = &self.worker {
            if !worker.is_finished() {
                return None;
            }
            let result = self.worker.take().unwrap().join().unwrap_or_default();
            if !self.cancellation.is_cancelled() {
                if !result.is_empty() {
                    return Some(result);
                }
                tracing::warn!("Server DNS refresh failed, retaining previous candidates");
            }
        }
        if !connected && Instant::now() >= self.next {
            self.next = Instant::now() + Duration::from_secs(30);
            self.cancellation = Arc::default();
            let cancellation = self.cancellation.clone();
            let host = host.to_owned();
            let tun = tun.to_owned();
            let servers = dns.physical_resolvers();
            self.worker = std::thread::Builder::new()
                .name("edge-dns-refresh".into())
                .spawn(move || lookup(&host, port, &tun, servers, &cancellation))
                .inspect_err(|e| tracing::warn!("Could not start resolver: {e}"))
                .ok();
        }
        None
    }
}

impl Drop for Refresh {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

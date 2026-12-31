// SPDX-License-Identifier: MIT
//! Resolve a server once on its physical network. Keep routing and handshake
//! candidates as socket addresses, including the IPv6 scope ID.

use super::*;
#[cfg(unix)]
use libc::addrinfo as AddrInfo;
use socket2::{SockAddr, SockAddrStorage};
use std::collections::HashSet;
#[cfg(windows)]
use windows_sys::Win32::Networking::WinSock::{self as ws, ADDRINFOW as AddrInfo};

/// Blocking OS lookup for callers preparing physical routes before starting a tunnel.
/// Does not start a runtime. Use a worker thread when calling from an async context.
pub fn resolve_server_candidates(host: &str, port: u16) -> Result<Vec<SocketAddr>, ClientError> {
    normalize(lookup(host, port)?, port)
}

/// Prefer IPv6 without reordering answers within either address family.
pub(super) fn normalize(
    mut addresses: Vec<SocketAddr>,
    port: u16,
) -> Result<Vec<SocketAddr>, ClientError> {
    if addresses.is_empty() {
        return Err(ClientError::DnsFailed("no addresses".into()));
    }
    if addresses.iter().any(|addr| addr.port() != port) {
        return Err(ClientError::DnsFailed("unexpected candidate port".into()));
    }
    let mut seen = HashSet::new();
    addresses.retain(|addr| seen.insert(*addr));
    addresses.sort_by_key(SocketAddr::is_ipv4);
    Ok(addresses)
}

fn lookup(host: &str, port: u16) -> Result<Vec<SocketAddr>, ClientError> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() || host.contains('\0') {
        return Err(ClientError::DnsFailed("invalid host".into()));
    }
    let result = system_lookup(host, port)?;
    let mut candidates = Vec::new();
    let mut cursor = result.0;
    while !cursor.is_null() {
        // SAFETY: the OS list belongs to result until its destructor runs.
        let info = unsafe { &*cursor };
        #[cfg(unix)]
        let len = info.ai_addrlen as usize;
        #[cfg(windows)]
        let len = info.ai_addrlen;
        let mut storage = SockAddrStorage::zeroed();
        if !info.ai_addr.is_null() && len <= storage.size_of() as usize {
            // SAFETY: getaddrinfo supplies a valid sockaddr of the given size.
            // The capacity check also bounds the conversion to socket2's socklen_t.
            let address = unsafe {
                std::ptr::copy_nonoverlapping(
                    info.ai_addr.cast::<u8>(),
                    (&raw mut storage).cast::<u8>(),
                    len,
                );
                SockAddr::new(storage, len as _)
            };
            if let Some(address) = address.as_socket() {
                candidates.push(address);
            }
        }
        cursor = info.ai_next;
    }
    Ok(candidates)
}

struct AddressList(*mut AddrInfo);

impl Drop for AddressList {
    fn drop(&mut self) {
        // SAFETY: each successful lookup transfers one list to this owner.
        unsafe {
            if !self.0.is_null() {
                #[cfg(unix)]
                libc::freeaddrinfo(self.0);
                #[cfg(windows)]
                ws::FreeAddrInfoW(self.0);
            }
            #[cfg(windows)]
            ws::WSACleanup();
        }
    }
}

#[cfg(unix)]
fn system_lookup(host: &str, port: u16) -> Result<AddressList, ClientError> {
    use std::ffi::{CStr, CString};
    let host = CString::new(host).map_err(|error| ClientError::DnsFailed(error.to_string()))?;
    let service = CString::new(port.to_string()).expect("numeric port has no NUL");
    // Let the OS handle literals too, including NAT64 synthesis where supported.
    // Explicit flags also avoid Darwin's implicit AI_ADDRCONFIG for zero flags.
    let hints = AddrInfo {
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
    Ok(AddressList(result))
}

#[cfg(windows)]
fn system_lookup(host: &str, port: u16) -> Result<AddressList, ClientError> {
    let host: Vec<_> = host.encode_utf16().chain([0]).collect();
    let service: Vec<_> = port.to_string().encode_utf16().chain([0]).collect();
    let hints = AddrInfo {
        ai_flags: ws::AI_NUMERICSERV as i32,
        ai_family: ws::AF_UNSPEC.into(),
        ai_socktype: ws::SOCK_DGRAM,
        ..Default::default()
    };
    let failure =
        |code| ClientError::DnsFailed(std::io::Error::from_raw_os_error(code).to_string());
    // The service can resolve before std::net has initialized Winsock.
    // SAFETY: WSAStartup initializes the output. AddressList balances it on
    // both success and failure, after releasing the native result if any.
    let status = unsafe { ws::WSAStartup(0x0202, &mut ws::WSADATA::default()) };
    if status != 0 {
        return Err(failure(status));
    }
    let mut list = AddressList(std::ptr::null_mut());
    let mut result = std::ptr::null_mut();
    // SAFETY: both UTF-16 strings are NUL terminated and live through the call.
    let status = unsafe { ws::GetAddrInfoW(host.as_ptr(), service.as_ptr(), &hints, &mut result) };
    if status != 0 {
        return Err(failure(status));
    }
    list.0 = result;
    Ok(list)
}

pub(super) async fn resolve_candidates_async(
    hosts: &[String],
    port: u16,
) -> Result<Vec<SocketAddr>, ClientError> {
    let mut candidates: Vec<SocketAddr> = Vec::new();
    let mut last_error = ClientError::DnsFailed("no addresses".to_string());
    for host in hosts {
        let lookup = tokio::time::timeout(Duration::from_secs(DNS_TIMEOUT_SECS), async {
            let host = host.clone();
            tokio::task::spawn_blocking(move || lookup(&host, port))
                .await
                .unwrap_or_else(|error| Err(ClientError::InternalError(error.to_string())))
        })
        .await;
        match lookup {
            Ok(Ok(addrs)) => candidates.extend(addrs),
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
    normalize(candidates, port)
}

impl ClientInner {
    pub(super) async fn resolve_transport(&self) -> Result<Option<TransportPath>, ClientError> {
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

    /// Retain routed addresses across retries. Other sessions can refresh DNS.
    pub(super) async fn resolve_candidates(&self) -> Result<Vec<SocketAddr>, ClientError> {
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
}

// SPDX-License-Identifier: MIT
//! Observe physical paths only. Wintun adds split defaults, never a /0.
use super::{check, destination, interface};
use std::{
    ffi::c_void,
    io,
    net::SocketAddr,
    os::windows::io::AsRawSocket,
    ptr,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, HANDLE},
    NetworkManagement::{
        IpHelper::*,
        Ndis::{IfOperStatusUp, NET_LUID_LH},
    },
    Networking::WinSock::*,
};

#[derive(Clone, Copy)]
pub struct Exit {
    index: u32,
    pub mtu: u32,
}
impl Exit {
    pub fn lookup(addr: SocketAddr) -> io::Result<Self> {
        let mut route = MIB_IPFORWARD_ROW2::default();
        let mut source = SOCKADDR_INET::default();
        // SAFETY: output records live for the call. Capture before installing routes.
        check(unsafe {
            GetBestRoute2(
                ptr::null(),
                0,
                ptr::null(),
                &destination(addr),
                0,
                &mut route,
                &mut source,
            )
        })?;
        let row = interface(route.InterfaceLuid, addr.is_ipv6())?;
        if !row.Connected || row.InterfaceIndex == 0 || row.NlMtu == 0 {
            return Err(io::ErrorKind::NetworkUnreachable.into());
        }
        Ok(Self {
            index: row.InterfaceIndex,
            mtu: row.NlMtu,
        })
    }

    pub fn bind(self, socket: &tokio::net::UdpSocket, v6: bool) -> io::Result<()> {
        // Winsock requires network byte order for IPv4 and host order for IPv6.
        let (level, option, index) = if v6 {
            (IPPROTO_IPV6, IPV6_UNICAST_IF, self.index)
        } else {
            (IPPROTO_IP, IP_UNICAST_IF, self.index.to_be())
        };
        // SAFETY: borrowed socket, DWORD-sized value. Never narrow SOCKET to i32.
        if unsafe {
            setsockopt(
                socket.as_raw_socket() as _,
                level,
                option,
                (&index as *const u32).cast(),
                4,
            )
        } != 0
        {
            return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
        }
        Ok(())
    }
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn changed() {
    GENERATION.fetch_add(1, Ordering::Release);
}

unsafe extern "system" fn route_changed(
    _: *const c_void,
    row: *const MIB_IPFORWARD_ROW2,
    _: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: the notification row is borrowed only for this callback.
    if !row.is_null() && unsafe { (*row).DestinationPrefix.PrefixLength == 0 } {
        changed();
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Adapter {
    luid: u64,
    mtu: u32,
    metric: (u32, u32),
    addresses: Vec<(Vec<u8>, u8)>,
    dns: Vec<Vec<u8>>,
    gateways: Vec<Vec<u8>>,
}

fn snapshot(exclude: Option<u64>) -> io::Result<Vec<Adapter>> {
    let mut bytes = 16384u32;
    for _ in 0..3 {
        // The linked list and socket addresses all live inside this aligned buffer.
        let mut storage = vec![0u64; (bytes as usize).div_ceil(8)];
        let mut next = storage.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: GetAdaptersAddresses checks the supplied byte count. Follow
        // its pointers only on success, without modifying or moving storage.
        unsafe {
            let code = GetAdaptersAddresses(
                AF_UNSPEC.into(),
                GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST,
                ptr::null(),
                next,
                &mut bytes,
            );
            match code {
                ERROR_BUFFER_OVERFLOW => continue,
                ERROR_NO_DATA => return Ok(Vec::new()),
                0 => (),
                _ => return Err(io::Error::from_raw_os_error(code as i32)),
            }
            let mut adapters = Vec::new();
            let address = |a: SOCKET_ADDRESS| {
                if a.lpSockaddr.is_null() || a.iSockaddrLength <= 0 {
                    return vec![];
                }
                std::slice::from_raw_parts(a.lpSockaddr.cast::<u8>(), a.iSockaddrLength as usize)
                    .to_vec()
            };
            while let Some(row) = next.as_ref() {
                next = row.Next;
                let luid = row.Luid.Value;
                if Some(luid) == exclude || row.OperStatus != IfOperStatusUp {
                    continue;
                }
                let mut item = Adapter {
                    luid,
                    mtu: row.Mtu,
                    metric: (row.Ipv4Metric, row.Ipv6Metric),
                    addresses: vec![],
                    dns: vec![],
                    gateways: vec![],
                };
                let mut ip = row.FirstUnicastAddress;
                while let Some(a) = ip.as_ref() {
                    if a.DadState == IpDadStatePreferred {
                        item.addresses
                            .push((address(a.Address), a.OnLinkPrefixLength));
                    }
                    ip = a.Next;
                }
                let mut dns = row.FirstDnsServerAddress;
                while let Some(d) = dns.as_ref() {
                    item.dns.push(address(d.Address));
                    dns = d.Next;
                }
                let mut gateway = row.FirstGatewayAddress;
                while let Some(g) = gateway.as_ref() {
                    item.gateways.push(address(g.Address));
                    gateway = g.Next;
                }
                item.addresses.sort();
                item.gateways.sort();
                adapters.push(item);
            }
            adapters.sort();
            return Ok(adapters);
        }
    }
    Err(io::ErrorKind::Interrupted.into())
}

pub struct Monitor {
    handle: HANDLE,
    previous: Option<Vec<Adapter>>,
    generation: u64,
    next: Instant,
}
impl Monitor {
    pub fn start() -> io::Result<Self> {
        let mut handle = ptr::null_mut();
        let generation = GENERATION.load(Ordering::Acquire);
        // SAFETY: the callback uses only static state. Drop cancels registration.
        let rc = unsafe {
            NotifyRouteChange2(
                AF_UNSPEC,
                Some(route_changed),
                ptr::null(),
                false,
                &mut handle,
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        Ok(Self {
            handle,
            previous: snapshot(None).ok(),
            generation,
            next: Instant::now(),
        })
    }

    pub fn refresh(&mut self, tunnel: Option<NET_LUID_LH>) -> bool {
        let generation = GENERATION.load(Ordering::Acquire);
        let signaled = generation != self.generation;
        if !signaled && Instant::now() < self.next {
            return false;
        }
        self.generation = generation;
        self.next = Instant::now() + Duration::from_secs(2);
        // SAFETY: Value is the full 64-bit representation of a LUID.
        if let Ok(now) = snapshot(tunnel.map(|id| unsafe { id.Value })) {
            let different = self.previous.as_ref().is_some_and(|old| old != &now);
            self.previous = Some(now);
            return signaled || different;
        }
        signaled
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: only the worker owns this registration.
        unsafe {
            CancelMibChangeNotify2(self.handle);
        }
    }
}

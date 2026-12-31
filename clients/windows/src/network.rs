// SPDX-License-Identifier: MIT
//! All mutations target the fresh Wintun LUID. Closing that adapter also removes
//! its addresses and routes, including after partially completed configuration.
use anyhow::{Context, Result, ensure};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    os::windows::io::AsRawSocket,
    ptr, thread,
    time::{Duration, Instant},
};
use vault_core::settings::{TunnelAssignment, ValidatedEdgeSettings, tunnel_mtu};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND},
    NetworkManagement::{IpHelper::*, Ndis::NET_LUID_LH},
    Networking::WinSock::*,
};

fn check(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

fn inet(ip: IpAddr) -> SOCKADDR_INET {
    match ip {
        IpAddr::V4(v4) => {
            let mut addr = SOCKADDR_IN {
                sin_family: AF_INET,
                ..Default::default()
            };
            addr.sin_addr.S_un.S_addr = u32::from_ne_bytes(v4.octets());
            SOCKADDR_INET { Ipv4: addr }
        }
        IpAddr::V6(v6) => {
            let mut addr = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                ..Default::default()
            };
            addr.sin6_addr.u.Byte = v6.octets();
            SOCKADDR_INET { Ipv6: addr }
        }
    }
}

fn destination(addr: SocketAddr) -> SOCKADDR_INET {
    let mut target = inet(addr.ip());
    if let SocketAddr::V6(v6) = addr {
        target.Ipv6.Anonymous.sin6_scope_id = v6.scope_id();
    }
    target
}

fn interface(luid: NET_LUID_LH, v6: bool) -> io::Result<MIB_IPINTERFACE_ROW> {
    let mut row = MIB_IPINTERFACE_ROW {
        InterfaceLuid: luid,
        Family: if v6 { AF_INET6 } else { AF_INET },
        ..Default::default()
    };
    // SAFETY: the family and LUID identify the requested row.
    check(unsafe { GetIpInterfaceEntry(&mut row) })?;
    Ok(row)
}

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
        if row.InterfaceIndex == 0 || row.NlMtu == 0 {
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

// IP Helper can lag behind WintunCreateAdapter. Retry only read-only queries
// that report a missing row on this new LUID, never failed mutations.
fn wait_for_row<T>(deadline: Instant, mut read: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match read() {
            Err(e)
                if matches!(
                    e.raw_os_error().map(|n| n as u32),
                    Some(ERROR_NOT_FOUND | ERROR_FILE_NOT_FOUND)
                ) && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

pub fn apply(
    luid: NET_LUID_LH,
    assignment: &TunnelAssignment,
    config: &ValidatedEdgeSettings,
    link_mtu: u32,
    deadline: Instant,
) -> Result<()> {
    let mtu = tunnel_mtu(Some(link_mtu), config.mtu_cap);
    let dns = assignment.mobile_dns(&config.dns_ipv4, &config.dns_ipv6);
    let families = [
        assignment
            .ipv4
            .as_ref()
            .map(|v| (IpAddr::V4(v.address), v.prefix_len)),
        assignment
            .ipv6
            .as_ref()
            .map(|v| (IpAddr::V6(v.address), v.prefix_len)),
    ];
    let mut guid = windows_sys::core::GUID::default();
    // SAFETY: all IP Helper calls borrow initialized stack rows and buffers only
    // during the call. The caller owns this adapter throughout configuration.
    unsafe {
        wait_for_row(deadline, || {
            check(ConvertInterfaceLuidToGuid(&luid, &mut guid))
        })
        .context("get tunnel GUID")?;
        for (ip, prefix) in families.into_iter().flatten() {
            let v6 = ip.is_ipv6();
            let family = if v6 { "IPv6" } else { "IPv4" };
            tracing::info!("Configuring {family} interface, prefix /{prefix}, MTU {mtu}");
            let mut row =
                wait_for_row(deadline, || interface(luid, v6)).context("get tunnel interface")?;
            row.NlMtu = mtu.into();
            row.UseAutomaticMetric = false;
            row.Metric = 1;
            row.SitePrefixLength = 0;
            check(SetIpInterfaceEntry(&mut row)).context("set tunnel MTU")?;
            let mut address = MIB_UNICASTIPADDRESS_ROW::default();
            InitializeUnicastIpAddressEntry(&mut address);
            address.InterfaceLuid = luid;
            address.Address = inet(ip);
            address.OnLinkPrefixLength = prefix;
            // The Supernode owns this point-to-point assignment. Only mark
            // the new L3 adapter address preferred, never modify physical DAD.
            address.DadState = IpDadStatePreferred;
            check(CreateUnicastIpAddressEntry(&address)).context("assign tunnel address")?;
            tracing::info!("{family} address assigned, checking readiness");
            loop {
                wait_for_row(deadline, || check(GetUnicastIpAddressEntry(&mut address)))
                    .context("query tunnel address")?;
                if address.DadState == IpDadStatePreferred {
                    break;
                }
                ensure!(
                    address.DadState != IpDadStateDuplicate,
                    "duplicate tunnel address"
                );
                ensure!(
                    Instant::now() < deadline,
                    "tunnel address readiness timeout"
                );
                thread::sleep(Duration::from_millis(50));
            }
            tracing::info!("{family} address ready, prefix /{prefix}, MTU {mtu}");
            let servers = dns
                .iter()
                .filter(|item| item.is_ipv6() == v6)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let mut wide: Vec<_> = servers.encode_utf16().chain([0]).collect();
            let settings = DNS_INTERFACE_SETTINGS {
                Version: DNS_INTERFACE_SETTINGS_VERSION1,
                Flags: (DNS_SETTING_NAMESERVER | if v6 { DNS_SETTING_IPV6 } else { 0 }).into(),
                NameServer: wide.as_mut_ptr(),
                ..Default::default()
            };
            check(SetInterfaceDnsSettings(guid, &settings)).context("set tunnel DNS")?;
            tracing::info!(
                "{family} DNS applied, {} servers",
                dns.iter().filter(|ip| ip.is_ipv6() == v6).count()
            );
        }
        // Split defaults preserve the original gateway. The UDP transport is
        // already pinned to the pre-tunnel interface for its address family.
        for (ip, _) in families.into_iter().flatten() {
            let prefixes = if ip.is_ipv6() {
                ["::", "8000::"]
            } else {
                ["0.0.0.0", "128.0.0.0"]
            };
            for prefix in prefixes {
                let mut route = MIB_IPFORWARD_ROW2::default();
                InitializeIpForwardEntry(&mut route);
                route.InterfaceLuid = luid;
                route.DestinationPrefix.Prefix = inet(prefix.parse()?);
                route.DestinationPrefix.PrefixLength = 1;
                route.NextHop = inet(prefixes[0].parse()?);
                route.Metric = 0;
                check(CreateIpForwardEntry2(&route)).context("create tunnel route")?;
                tracing::info!("Installed Wintun route {prefix}/1");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_queries_retry_only_transient_missing_rows() {
        let mut calls = 0;
        let result = wait_for_row(Instant::now() + Duration::from_secs(1), || {
            calls += 1;
            if calls == 1 {
                check(ERROR_NOT_FOUND)
            } else {
                Ok(())
            }
        });
        assert!(result.is_ok());
        assert_eq!(calls, 2);
        let mut attempts = 0;
        assert!(
            wait_for_row(Instant::now() + Duration::from_secs(1), || {
                attempts += 1;
                check(5)
            })
            .is_err()
        );
        assert_eq!(attempts, 1);
        assert!(wait_for_row(Instant::now(), || check(ERROR_NOT_FOUND)).is_err());
    }

    #[test]
    fn sockaddr_preserves_wire_bytes() {
        let scoped = destination("[fe80::1%7]:9527".parse().unwrap());
        // SAFETY: the literal is IPv6.
        assert_eq!(unsafe { scoped.Ipv6.Anonymous.sin6_scope_id }, 7);
        let v4 = inet("192.0.2.42".parse().unwrap());
        let v6 = inet("2001:db8::1234".parse().unwrap());
        // SAFETY: each variant is read using the family passed to inet.
        unsafe {
            assert_eq!(v4.Ipv4.sin_family, AF_INET);
            assert_eq!(v4.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes(), [192, 0, 2, 42]);
            assert_eq!(v6.Ipv6.sin6_family, AF_INET6);
            assert_eq!(
                v6.Ipv6.sin6_addr.u.Byte,
                "2001:db8::1234"
                    .parse::<std::net::Ipv6Addr>()
                    .unwrap()
                    .octets()
            );
        }
    }
}

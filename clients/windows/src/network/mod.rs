// SPDX-License-Identifier: MIT
//! All mutations target the fresh Wintun LUID. Closing that adapter also removes
//! its addresses and routes, including after partially completed configuration.
mod dns;
pub(crate) mod path;
mod recovery;
mod wintun;
use anyhow::{Context, Result, ensure};
pub use dns::resolve;
pub use path::Exit;
pub use recovery::{recover, recover_idle};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    ptr, thread,
    time::{Duration, Instant},
};
use vault_core::settings::{TunnelAssignment, ValidatedEdgeSettings, tunnel_mtu};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND},
    NetworkManagement::{IpHelper::*, Ndis::NET_LUID_LH},
    Networking::WinSock::*,
};
pub use wintun::Tunnel;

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

fn split_routes(luid: NET_LUID_LH, v6: bool) -> [MIB_IPFORWARD_ROW2; 2] {
    let prefixes = if v6 {
        [
            IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
            IpAddr::V6((1u128 << 127).into()),
        ]
    } else {
        [
            IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
            IpAddr::V4((1u32 << 31).into()),
        ]
    };
    prefixes.map(|prefix| {
        let mut route = MIB_IPFORWARD_ROW2::default();
        // SAFETY: initialize an owned stack record.
        unsafe {
            InitializeIpForwardEntry(&mut route);
        }
        route.InterfaceLuid = luid;
        route.DestinationPrefix.Prefix = inet(prefix);
        route.DestinationPrefix.PrefixLength = 1;
        route.NextHop = inet(prefixes[0]);
        route.Metric = 0;
        route.Protocol = MIB_IPPROTO_NETMGMT;
        route
    })
}

pub fn apply(
    luid: NET_LUID_LH,
    assignment: &TunnelAssignment,
    config: &ValidatedEdgeSettings,
    link_mtu: u32,
    deadline: Instant,
    mut checkpoint: impl FnMut() -> Result<()>,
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
        let mut changes = Vec::new();
        for (ip, prefix) in families.into_iter().flatten() {
            let v6 = ip.is_ipv6();
            let servers = dns
                .iter()
                .filter(|item| item.is_ipv6() == v6)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let row =
                wait_for_row(deadline, || interface(luid, v6)).context("get tunnel interface")?;
            changes.push(
                wait_for_row(deadline, || {
                    recovery::Family::capture(guid, &row, ip, prefix, servers.clone())
                })
                .context("read tunnel DNS")?,
            );
        }
        let changes = recovery::save(guid, luid, mtu.into(), changes)?;
        for family_settings in &changes {
            let ip = family_settings.ip;
            let prefix = family_settings.prefix;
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
            checkpoint()?;
            let mut address = MIB_UNICASTIPADDRESS_ROW::default();
            InitializeUnicastIpAddressEntry(&mut address);
            address.InterfaceLuid = luid;
            address.Address = inet(ip);
            address.OnLinkPrefixLength = prefix;
            // The Supernode owns this point-to-point assignment. Only mark
            // the new L3 adapter address preferred, never modify physical DAD.
            address.DadState = IpDadStatePreferred;
            check(CreateUnicastIpAddressEntry(&address)).context("assign tunnel address")?;
            checkpoint()?;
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
            dns::write(guid, v6, &family_settings.servers).context("set tunnel DNS")?;
            checkpoint()?;
            tracing::info!(
                "{family} DNS applied, {} servers",
                dns.iter().filter(|ip| ip.is_ipv6() == v6).count()
            );
        }
        // Split defaults preserve the original gateway. The UDP transport is
        // already pinned to the pre-tunnel interface for its address family.
        for (ip, _) in families.into_iter().flatten() {
            for route in split_routes(luid, ip.is_ipv6()) {
                check(CreateIpForwardEntry2(&route)).context("create tunnel route")?;
                checkpoint()?;
                tracing::info!(
                    "Installed Wintun split route for {}",
                    if ip.is_ipv6() { "IPv6" } else { "IPv4" }
                );
            }
        }
        for change in &changes {
            verify_applied(luid, guid, change, mtu.into())?;
        }
    }
    Ok(())
}

fn verify_applied(
    luid: NET_LUID_LH,
    guid: windows_sys::core::GUID,
    family: &recovery::Family,
    mtu: u32,
) -> Result<()> {
    let v6 = family.ip.is_ipv6();
    let row = interface(luid, v6).context("get tunnel interface")?;
    ensure!(
        row.NlMtu == mtu && !row.UseAutomaticMetric && row.Metric == 1,
        "set tunnel MTU"
    );
    let servers = dns::read(guid, v6).context("set tunnel DNS")?;
    ensure!(
        dns::same_servers(&servers, &family.servers),
        "set tunnel DNS"
    );
    // SAFETY: all queries use owned rows with the adapter LUID and exact keys.
    unsafe {
        let mut address = MIB_UNICASTIPADDRESS_ROW::default();
        InitializeUnicastIpAddressEntry(&mut address);
        address.InterfaceLuid = luid;
        address.Address = inet(family.ip);
        check(GetUnicastIpAddressEntry(&mut address)).context("query tunnel address")?;
        ensure!(
            address.OnLinkPrefixLength == family.prefix && address.DadState == IpDadStatePreferred,
            "query tunnel address"
        );
        for mut route in split_routes(luid, v6) {
            check(GetIpForwardEntry2(&mut route)).context("create tunnel route")?;
            ensure!(
                route.Metric == 0
                    && route.Protocol == MIB_IPPROTO_NETMGMT
                    && route.InterfaceIndex == row.InterfaceIndex,
                "create tunnel route"
            );
        }
        // Verify both halves without sending packets. More specific routes
        // belong to the host and take precedence over the split defaults.
        let targets = if v6 {
            [
                IpAddr::from(0x20010db8000000000000000000000001u128.to_be_bytes()),
                IpAddr::from(0xfd000000000000000000000000000001u128.to_be_bytes()),
            ]
        } else {
            [IpAddr::from([64, 0, 0, 1]), IpAddr::from([192, 0, 2, 1])]
        };
        for target in targets {
            let mut best = MIB_IPFORWARD_ROW2::default();
            let mut source = SOCKADDR_INET::default();
            check(GetBestRoute2(
                ptr::null(),
                0,
                ptr::null(),
                &inet(target),
                0,
                &mut best,
                &mut source,
            ))
            .context("create tunnel route")?;
            ensure!(
                best.InterfaceIndex == row.InterfaceIndex
                    || best.DestinationPrefix.PrefixLength > 1,
                "create tunnel route"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_retry() {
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
    fn sockaddr_bytes() {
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

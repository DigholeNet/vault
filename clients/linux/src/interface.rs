// SPDX-License-Identifier: MIT
use std::net::IpAddr;
#[cfg(target_os = "linux")]
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    process::Command,
};

use serde::Deserialize;

/// Physical exit snapshot, including addresses so DHCP renewals trigger recovery.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
pub struct Interface {
    name: String,
    addresses: Vec<IpAddr>,
    prefixes: Vec<String>,
    ipv4_direct: bool,
    pub gateway: Option<IpAddr>,
    pub external: bool,
}
#[cfg(target_os = "linux")]
impl Interface {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn addresses(&self) -> &[IpAddr] {
        &self.addresses
    }

    pub fn prefixes(&self) -> &[String] {
        &self.prefixes
    }

    pub fn ipv4_direct(&self) -> bool {
        self.ipv4_direct
    }

    pub fn gateway_ipv4(&self) -> Option<Ipv4Addr> {
        match self.gateway {
            Some(IpAddr::V4(ip)) => Some(ip),
            _ => None,
        }
    }
    pub fn gateway_ipv6(&self) -> Option<Ipv6Addr> {
        match self.gateway {
            Some(IpAddr::V6(ip)) => Some(ip),
            _ => None,
        }
    }
}

/// Different A/AAAA records can use different next hops, even in the same family.
#[cfg(target_os = "linux")]
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PhysicalExits(pub std::collections::BTreeMap<IpAddr, Interface>);

#[cfg(target_os = "linux")]
impl PhysicalExits {
    pub fn reachable(&self, hosts: &[std::net::SocketAddr]) -> Vec<std::net::SocketAddr> {
        hosts
            .iter()
            .copied()
            .filter(|a| self.0.contains_key(&a.ip()))
            .collect()
    }

    // The marked peer table has one default per family. Never let its mark
    // override a different physical path for another candidate.
    pub fn shared_exit(&self, ipv6: bool) -> Option<&Interface> {
        let mut paths = self
            .0
            .iter()
            .filter(|(ip, _)| ip.is_ipv6() == ipv6)
            .map(|(_, i)| i);
        let first = paths.next()?;
        (!first.external && paths.all(|i| i == first)).then_some(first)
    }
}

#[derive(Deserialize)]
struct Route {
    dev: Option<String>,
    dst: Option<String>,
    gateway: Option<IpAddr>,
    #[serde(default)]
    metric: u64,
    #[serde(default)]
    flags: Vec<String>,
    #[serde(default)]
    protocol: serde_json::Value,
    #[serde(rename = "type")]
    #[serde(default)]
    kind: serde_json::Value,
    #[cfg(target_os = "linux")]
    #[serde(default)]
    table: serde_json::Value,
}

fn select_route<'a>(
    routes: &'a [Route],
    server: IpAddr,
    tun: &str,
    running: &[String],
) -> Option<&'a Route> {
    let (_, _, route) = routes
        .iter()
        .filter_map(|route| {
            // Ignore Edge's own host pins or they would hide a new gateway forever.
            if route.dev.as_deref() == Some(tun)
                || (route.metric == 1 && (route.protocol == 242 || route.protocol == "242"))
                || route
                    .flags
                    .iter()
                    .any(|flag| flag == "linkdown" || flag == "dead")
                || route.dev.as_ref().is_some_and(|dev| !running.contains(dev))
            {
                return None;
            }
            let prefix = match route.dst.as_deref() {
                None | Some("default") => 0,
                Some(dst) => {
                    let network = dst.parse::<ipnetwork::IpNetwork>().ok()?;
                    if !network.contains(server) {
                        return None;
                    }
                    network.prefix()
                }
            };
            Some((std::cmp::Reverse(prefix), route.metric, route))
        })
        .min_by_key(|(prefix, metric, _)| (*prefix, *metric))?;
    // A more specific negative or unsupported route must not fall through
    // to an unrelated default gateway.
    (route.dev.is_some()
        && (route.kind.is_null()
            || route.kind == "unicast"
            || route.kind == "1"
            || route.kind == 1))
        .then_some(route)
}

#[cfg(target_os = "linux")]
pub fn physical_interface(server: IpAddr, tun: &str) -> anyhow::Result<Interface> {
    let family = if server.is_ipv6() { "-6" } else { "-4" };
    let address = server.to_string();
    let query = |args: &[&str]| -> anyhow::Result<Vec<Route>> {
        let output = vault_core::util::checked_output(
            Command::new("ip")
                .args(["-j", "-N", family, "route"])
                .args(args),
        )?;
        Ok(serde_json::from_slice(&output.stdout)?)
    };
    // Preserve a policy rule selecting a different table. Do not copy that
    // gateway into main or mark the socket for the separate peer table.
    let selected = query(&["get", &address]).unwrap_or_default();
    let policy = selected.first().is_some_and(|route| {
        !route.table.is_null()
            && route.table != 254
            && route.table != "254"
            && route.table != "main"
            && route.dev.as_deref() != Some(tun)
    });
    let routes = if policy {
        selected
    } else {
        query(&["show", "table", "main", "match", &address])?
    };
    let interfaces = pnet_datalink::interfaces();
    let running: Vec<_> = interfaces
        .iter()
        .filter(|iface| iface.is_running() && !iface.is_loopback())
        .map(|iface| iface.name.clone())
        .collect();
    let route = select_route(&routes, server, tun, &running)
        .ok_or_else(|| anyhow::anyhow!("no usable physical route for {server}"))?;
    let iface = interfaces
        .iter()
        .find(|iface| Some(&iface.name) == route.dev.as_ref())
        .unwrap();
    let mut addresses: Vec<_> = iface.ips.iter().map(|ip| ip.ip()).collect();
    addresses.sort();
    let mut prefixes: Vec<_> = iface
        .ips
        .iter()
        .filter(|net| net.ip().is_ipv4() == server.is_ipv4())
        .map(|net| format!("{}/{}", net.network(), net.prefix()))
        .collect();
    prefixes.sort_unstable();
    prefixes.dedup();
    let rp_filter = |name| -> Option<u8> {
        std::fs::read_to_string(format!("/proc/sys/net/ipv4/conf/{name}/rp_filter"))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    let ipv4_direct = server.is_ipv4()
        && rp_filter("all")
            .zip(rp_filter(&iface.name))
            .is_some_and(|(all, iface)| matches!(all.max(iface), 0 | 2));
    Ok(Interface {
        name: iface.name.clone(),
        addresses,
        prefixes,
        ipv4_direct,
        gateway: route.gateway,
        external: policy
            || route.dst.as_deref().is_some_and(|dst| {
                dst.parse::<ipnetwork::IpNetwork>()
                    .is_ok_and(|net| net.prefix() == if server.is_ipv6() { 128 } else { 32 })
            }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_route() {
        let routes: Vec<Route> = serde_json::from_str(
            r#"[
            {"dev":"vpn","metric":1},
            {"dev":"wlan0","gateway":"192.0.2.1","metric":100},
            {"dev":"eth0","gateway":"198.51.100.1","metric":10},
            {"dev":"eth1","metric":2,"flags":["linkdown"]},
            {"dev":"removed","metric":0}
        ]"#,
        )
        .unwrap();
        let running = vec!["vpn".into(), "wlan0".into(), "eth0".into(), "eth1".into()];
        assert_eq!(
            select_route(&routes, "203.0.113.5".parse().unwrap(), "vpn", &running)
                .unwrap()
                .dev
                .as_deref(),
            Some("eth0")
        );
        assert!(
            select_route(
                &routes,
                "203.0.113.5".parse().unwrap(),
                "vpn",
                &["vpn".into()]
            )
            .is_none()
        );
    }

    #[test]
    fn route_priority() {
        let routes: Vec<Route> = serde_json::from_str(
            r#"[
            {"dst":"default","dev":"wan","gateway":"192.0.2.1"},
            {"dst":"0.0.0.0/1","dev":"vpn"},
            {"dst":"10.0.0.0/8","dev":"lan","metric":500},
            {"dst":"10.0.1.0/24","dev":"lan","gateway":"10.0.0.1"},
            {"dst":"10.0.1.5","dev":"wan","protocol":242,"metric":1},
            {"dst":"10.0.2.0/24","type":"unreachable"}
        ]"#,
        )
        .unwrap();
        let running = vec!["lan".into(), "wan".into(), "vpn".into()];
        let pick = |ip: &str| select_route(&routes, ip.parse().unwrap(), "vpn", &running);
        assert_eq!(
            pick("10.0.1.5").unwrap().gateway,
            Some("10.0.0.1".parse().unwrap())
        );
        assert_eq!(pick("10.0.3.5").unwrap().gateway, None);
        assert!(pick("10.0.2.5").is_none());
        assert_eq!(pick("203.0.113.1").unwrap().dev.as_deref(), Some("wan"));
    }

    #[test]
    fn ipv6_route() {
        let routes: Vec<Route> = serde_json::from_str(
            r#"[
            {"dev":"eth0","gateway":"fe80::1","metric":100},
            {"dev":"wwan0","metric":10}
        ]"#,
        )
        .unwrap();
        let selected = select_route(
            &routes,
            "2001:db8::1".parse().unwrap(),
            "vpn",
            &["eth0".into(), "wwan0".into()],
        )
        .unwrap();
        assert_eq!(selected.dev.as_deref(), Some("wwan0"));
        assert_eq!(selected.gateway, None);
    }
}

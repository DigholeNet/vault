// SPDX-License-Identifier: MIT
//! Uplink DNS queries and Wintun DNS settings.
use super::*;
use vault_core::client::{ClientError, normalize_server_candidates, resolve_server_candidates};
use windows_sys::Win32::NetworkManagement::Dns::*;
use windows_sys::core::GUID;

fn interfaces() -> io::Result<Vec<u32>> {
    let mut table = ptr::null_mut();
    let mut routes = Vec::new();
    // SAFETY: IP Helper owns the variable-length array until FreeMibTable.
    unsafe {
        check(GetIpForwardTable2(AF_UNSPEC, &mut table))?;
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for route in rows {
            if route.DestinationPrefix.PrefixLength != 0 || route.InterfaceIndex == 0 {
                continue;
            }
            let v6 = route.DestinationPrefix.Prefix.si_family == AF_INET6;
            if let Ok(row) = interface(route.InterfaceLuid, v6)
                && row.Connected
            {
                routes.push((
                    route.Metric.saturating_add(row.Metric),
                    route.InterfaceIndex,
                ));
            }
        }
        FreeMibTable(table.cast());
    }
    routes.sort_unstable();
    let mut ids = Vec::new();
    for (_, index) in routes {
        if !ids.contains(&index) {
            ids.push(index);
        }
    }
    Ok(ids)
}

fn query(name: &[u16], index: u32, kind: u16, port: u16) -> Vec<SocketAddr> {
    let request = DNS_QUERY_REQUEST {
        Version: DNS_QUERY_REQUEST_VERSION1,
        QueryName: name.as_ptr(),
        QueryType: kind,
        InterfaceIndex: index,
        QueryOptions: DNS_QUERY_BYPASS_CACHE.into(),
        ..Default::default()
    };
    let mut result = DNS_QUERY_RESULT {
        Version: DNS_QUERY_RESULTS_VERSION1,
        ..Default::default()
    };
    let mut answers = Vec::new();
    // SAFETY: no callback means synchronous completion. Read only the
    // requested answer union before freeing the complete record list once.
    unsafe {
        let code = DnsQueryEx(&request, &mut result, ptr::null_mut());
        if code == 0 && result.QueryStatus == 0 {
            let mut cursor = result.pQueryRecords;
            while let Some(record) = cursor.as_ref() {
                cursor = record.pNext;
                if record.wType != kind || record.Flags.DW & 3 != DnsSectionAnswer as u32 {
                    continue;
                }
                let ip = match kind {
                    DNS_TYPE_A => IpAddr::from(record.Data.A.IpAddress.to_ne_bytes()),
                    DNS_TYPE_AAAA => IpAddr::from(record.Data.AAAA.Ip6Address.IP6Byte),
                    _ => continue,
                };
                answers.push(SocketAddr::new(ip, port));
            }
        }
        if !result.pQueryRecords.is_null() {
            DnsFree(result.pQueryRecords.cast(), DnsFreeRecordList);
        }
    }
    answers
}

// DNS calls are synchronous. Bound both outstanding OS calls across retries
// and the total wait, leaving room for Prepare inside Core's 5s deadline.
fn answers(
    indices: Vec<u32>,
    budget: Duration,
    query: impl Fn(u32, u16) -> Vec<SocketAddr> + Send + Sync + 'static,
) -> Vec<SocketAddr> {
    use std::sync::{Arc, Mutex, mpsc};
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    let deadline = Instant::now() + budget;
    let count = indices.len() * 2;
    let jobs = indices
        .into_iter()
        .flat_map(|index| [DNS_TYPE_AAAA, DNS_TYPE_A].map(|kind| (index, kind)))
        .enumerate();
    let jobs = Arc::new(Mutex::new(jobs));
    let query = Arc::new(query);
    let (tx, rx) = mpsc::channel();
    for _ in 0..count.min(8) {
        let Ok(slot) = SLOTS.try_acquire() else { break };
        let (jobs, query, tx) = (jobs.clone(), query.clone(), tx.clone());
        if thread::Builder::new()
            .spawn(move || {
                let _slot = slot;
                while Instant::now() < deadline {
                    let Some((order, (index, kind))) = jobs.lock().unwrap().next() else {
                        break;
                    };
                    let records = query(index, kind);
                    if tx.send((order, records)).is_err() {
                        break;
                    }
                }
            })
            .is_err()
        {
            break;
        }
    }
    drop(tx);
    let mut results = Vec::new();
    while let Ok(result) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        results.push(result);
    }
    results.sort_unstable_by_key(|(order, _)| *order);
    results
        .into_iter()
        .flat_map(|(_, records)| records)
        .collect()
}

fn routed<T>(
    addresses: Vec<SocketAddr>,
    port: u16,
    mut lookup: impl FnMut(SocketAddr) -> io::Result<T>,
) -> Result<Vec<(SocketAddr, T)>, ClientError> {
    let routes: Vec<_> = normalize_server_candidates(addresses, port)?
        .into_iter()
        .filter_map(|addr| lookup(addr).ok().map(|exit| (addr, exit)))
        .collect();
    if routes.is_empty() {
        return Err(ClientError::BindFailed(
            "no reachable Supernode candidates".into(),
        ));
    }
    Ok(routes)
}

pub fn resolve(host: &str, port: u16) -> Result<Vec<(SocketAddr, Exit)>, ClientError> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() || host.contains('\0') {
        return Err(ClientError::DnsFailed("invalid host".into()));
    }
    if host.contains(':') || host.parse::<IpAddr>().is_ok() {
        return routed(resolve_server_candidates(host, port)?, port, Exit::lookup);
    }
    let name: Vec<_> = host.encode_utf16().chain([0]).collect();
    let indices = interfaces().map_err(|e| ClientError::DnsFailed(e.to_string()))?;
    let records = answers(indices, Duration::from_millis(2500), move |index, kind| {
        let records = query(&name, index, kind, port);
        tracing::info!(index, kind, count = records.len(), "Uplink DNS answers");
        records
    });
    routed(records, port, Exit::lookup)
}

pub(super) fn read(guid: GUID, v6: bool) -> io::Result<String> {
    let mut row = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: if v6 { DNS_SETTING_IPV6.into() } else { 0 },
        ..Default::default()
    };
    // SAFETY: IP Helper owns the returned terminated string until Free.
    unsafe {
        check(GetInterfaceDnsSettings(guid, &mut row))?;
        let mut len = 0;
        if !row.NameServer.is_null() {
            while *row.NameServer.add(len) != 0 {
                len += 1;
            }
        }
        let result = if len == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(std::slice::from_raw_parts(row.NameServer, len))
        };
        FreeInterfaceDnsSettings(&mut row);
        Ok(result)
    }
}

pub(super) fn write(guid: GUID, v6: bool, servers: &str) -> io::Result<()> {
    let mut wide: Vec<_> = servers.encode_utf16().chain([0]).collect();
    let settings = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: (DNS_SETTING_NAMESERVER | if v6 { DNS_SETTING_IPV6 } else { 0 }).into(),
        NameServer: wide.as_mut_ptr(),
        ..Default::default()
    };
    // SAFETY: the UTF-16 buffer remains valid for the call.
    check(unsafe { SetInterfaceDnsSettings(guid, &settings) })
}

pub(super) fn same_servers(left: &str, right: &str) -> bool {
    fn parse(list: &str) -> Option<Vec<IpAddr>> {
        list.split([',', ';', ' ', '\t'])
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().ok())
            .collect()
    }
    parse(left).is_some_and(|addresses| Some(addresses) == parse(right))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uplink_fallback() {
        let v6 = "[2001:db8::1]:9527".parse().unwrap();
        let other = "[2001:db8::2]:9527".parse().unwrap();
        let v4 = "192.0.2.1:9527".parse().unwrap();
        let batches = answers(
            vec![1, 2, 3],
            Duration::from_secs(1),
            move |index, kind| match (index, kind) {
                (1, DNS_TYPE_AAAA) => vec![v6, other],
                (2, DNS_TYPE_A) => vec![v4],
                (3, DNS_TYPE_AAAA) => vec![other],
                _ => vec![],
            },
        );
        let mut calls = 0;
        let routes = routed(batches, 9527, |addr| {
            calls += 1;
            if addr == v6 {
                Err(io::ErrorKind::NetworkUnreachable.into())
            } else {
                Ok(if addr.is_ipv6() { 1400 } else { 1500 })
            }
        })
        .unwrap();
        assert_eq!(routes, [(other, 1400), (v4, 1500)]);
        assert_eq!(calls, 3);
        assert!(matches!(
            routed(vec![v6], 9527, |_| Err::<(), _>(
                io::ErrorKind::NotFound.into()
            )),
            Err(ClientError::BindFailed(_))
        ));
        assert!(matches!(
            routed(vec![], 9527, |_| Ok(())),
            Err(ClientError::DnsFailed(_))
        ));
    }

    #[test]
    fn slow_dns() {
        let v4 = "192.0.2.1:9527".parse().unwrap();
        let records = answers(vec![1, 2], Duration::from_millis(250), move |index, _| {
            if index == 1 {
                thread::sleep(Duration::from_millis(500));
                return vec!["192.0.2.2:9527".parse().unwrap()];
            }
            vec![v4]
        });
        assert_eq!(records, [v4, v4]);
    }

    #[test]
    fn dns_order() {
        assert!(same_servers("::1, ::2", "0:0:0:0:0:0:0:1 ::2"));
        assert!(!same_servers("::1,::2", "::2,::1"));
        assert!(!same_servers("bad", "bad"));
    }
}

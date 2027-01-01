// SPDX-License-Identifier: MIT
//! Write intent before touching a fresh adapter. The normal close removes it.
//! Replay only if both its GUID and LUID still match after a process failure.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use windows_sys::core::GUID;

#[derive(Serialize, Deserialize)]
pub(super) struct Family {
    pub ip: IpAddr,
    pub prefix: u8,
    pub servers: String,
    original_dns: String,
    mtu: u32,
    metric: u32,
    automatic: bool,
    site_prefix: u32,
}

#[derive(Serialize, Deserialize)]
struct Journal {
    guid: [u8; 16],
    luid: u64,
    applied_mtu: u32,
    families: Vec<Family>,
}

fn key(guid: GUID) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(&guid.data1.to_be_bytes());
    bytes[4..6].copy_from_slice(&guid.data2.to_be_bytes());
    bytes[6..8].copy_from_slice(&guid.data3.to_be_bytes());
    bytes[8..].copy_from_slice(&guid.data4);
    bytes
}

fn path() -> Result<PathBuf> {
    // LocalSystem's own profile. The client cannot specify this location.
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("service profile")?)
            .join("Vault")
            .join(if cfg!(test) {
                "test-pending-network-v1.json"
            } else {
                "pending-network-v1.json"
            }),
    )
}

impl Family {
    // A third party may have changed only one of these settings.
    fn restore_interface(&self, row: &mut MIB_IPINTERFACE_ROW, applied_mtu: u32) -> bool {
        let mut changed = false;
        if row.NlMtu == applied_mtu && self.mtu != applied_mtu {
            row.NlMtu = self.mtu;
            changed = true;
        }
        if !row.UseAutomaticMetric && row.Metric == 1 && (self.automatic || self.metric != 1) {
            row.UseAutomaticMetric = self.automatic;
            row.Metric = self.metric;
            changed = true;
        }
        if self.ip.is_ipv6() && row.SitePrefixLength == 0 && self.site_prefix != 0 {
            row.SitePrefixLength = self.site_prefix;
            changed = true;
        }
        // IPv4 can report a nonzero site prefix that the setter rejects.
        if !self.ip.is_ipv6() && changed {
            row.SitePrefixLength = 0;
        }
        changed
    }

    pub(super) fn capture(
        guid: GUID,
        row: &MIB_IPINTERFACE_ROW,
        ip: IpAddr,
        prefix: u8,
        servers: String,
    ) -> io::Result<Self> {
        Ok(Self {
            ip,
            prefix,
            servers,
            original_dns: dns::read(guid, ip.is_ipv6())?,
            mtu: row.NlMtu,
            metric: row.Metric,
            automatic: row.UseAutomaticMetric,
            site_prefix: row.SitePrefixLength,
        })
    }
}

fn persist(file: &Path, journal: &Journal) -> Result<()> {
    fs::create_dir_all(file.parent().context("journal directory")?)?;
    ensure!(!file.try_exists()?, "pending network recovery");
    let temp = file.with_extension("tmp");
    let mut out = fs::File::create(&temp)?;
    out.write_all(&serde_json::to_vec(journal)?)?;
    out.sync_all()?;
    drop(out);
    fs::rename(temp, file)?;
    Ok(())
}

pub(super) fn save(
    guid: GUID,
    luid: NET_LUID_LH,
    applied_mtu: u32,
    families: Vec<Family>,
) -> Result<Vec<Family>> {
    // SAFETY: Value is the entire NET_LUID union.
    let journal = Journal {
        guid: key(guid),
        luid: unsafe { luid.Value },
        applied_mtu,
        families,
    };
    // Do not claim rows an external configurator already created.
    for family in &journal.families {
        // SAFETY: query only fully keyed records on this fresh adapter.
        unsafe {
            let mut entry = MIB_UNICASTIPADDRESS_ROW::default();
            InitializeUnicastIpAddressEntry(&mut entry);
            entry.InterfaceLuid = luid;
            entry.Address = inet(family.ip);
            ensure!(
                !found(GetUnicastIpAddressEntry(&mut entry))?,
                "tunnel address already exists"
            );
            for mut route in split_routes(luid, family.ip.is_ipv6()) {
                ensure!(
                    !found(GetIpForwardEntry2(&mut route))?,
                    "tunnel route already exists"
                );
            }
        }
    }
    persist(&path()?, &journal)?;
    Ok(journal.families)
}

fn found(code: u32) -> io::Result<bool> {
    match code {
        ERROR_NOT_FOUND | ERROR_FILE_NOT_FOUND => Ok(false),
        _ => check(code).map(|()| true),
    }
}

fn match_adapter(
    identities: impl Iterator<Item = ([u8; 16], u64)>,
    journal: &Journal,
    allow_missing: bool,
) -> Result<bool> {
    for (guid, luid) in identities {
        if guid == journal.guid {
            ensure!(luid == journal.luid, "adapter identity changed");
            return Ok(true);
        }
    }
    ensure!(allow_missing, "waiting for adapter enumeration");
    Ok(false)
}

// A deleted Wintun LUID can yield ERROR_INVALID_PARAMETER during conversion.
// Only a successful table snapshot can establish that the original GUID is gone.
fn adapter_present(journal: &Journal, allow_missing: bool) -> Result<bool> {
    let mut table = ptr::null_mut();
    // SAFETY: the OS owns all rows until FreeMibTable. Both identity fields
    // are copied before returning and the snapshot is released on errors too.
    unsafe {
        check(GetIfTable2(&mut table)).context("enumerate recovery interfaces")?;
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let result = match_adapter(
            rows.iter()
                .map(|r| (key(r.InterfaceGuid), r.InterfaceLuid.Value)),
            journal,
            allow_missing,
        );
        FreeMibTable(table.cast());
        result
    }
}

fn rollback(journal: &Journal, allow_missing: bool) -> Result<()> {
    if !adapter_present(journal, allow_missing)? {
        return Ok(());
    }
    let luid = NET_LUID_LH {
        Value: journal.luid,
    };
    let mut guid = GUID::default();
    // SAFETY: recheck the live binding before changing any keyed record.
    unsafe {
        check(ConvertInterfaceLuidToGuid(&luid, &mut guid))
            .context("confirm recovery interface")?;
        ensure!(key(guid) == journal.guid, "adapter identity changed");
        for family in journal.families.iter().rev() {
            for mut route in split_routes(luid, family.ip.is_ipv6()).into_iter().rev() {
                if found(GetIpForwardEntry2(&mut route))?
                    && route.Metric == 0
                    && route.Protocol == MIB_IPPROTO_NETMGMT
                {
                    found(DeleteIpForwardEntry2(&route))?;
                }
            }
        }
        for family in journal.families.iter().rev() {
            let v6 = family.ip.is_ipv6();
            let mut row = MIB_IPINTERFACE_ROW {
                InterfaceLuid: luid,
                Family: if v6 { AF_INET6 } else { AF_INET },
                ..Default::default()
            };
            if !found(GetIpInterfaceEntry(&mut row))? {
                continue;
            }
            if dns::same_servers(&dns::read(guid, v6)?, &family.servers) {
                dns::write(guid, v6, &family.original_dns).context("restore tunnel DNS")?;
            }
            let mut entry = MIB_UNICASTIPADDRESS_ROW::default();
            InitializeUnicastIpAddressEntry(&mut entry);
            entry.InterfaceLuid = luid;
            entry.Address = inet(family.ip);
            if found(GetUnicastIpAddressEntry(&mut entry))?
                && entry.OnLinkPrefixLength == family.prefix
            {
                found(DeleteUnicastIpAddressEntry(&entry))?;
            }
            if family.restore_interface(&mut row, journal.applied_mtu) {
                check(SetIpInterfaceEntry(&mut row)).context("restore tunnel MTU and metric")?;
            }
        }
    }
    Ok(())
}

fn replay(file: &Path, undo: impl FnOnce(&Journal) -> Result<()>) -> Result<()> {
    let bytes = match fs::read(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let journal = serde_json::from_slice(&bytes)?;
    undo(&journal)?;
    fs::remove_file(file)?;
    Ok(())
}

pub fn recover() -> Result<()> {
    recover_idle(true)
}

pub fn recover_idle(allow_missing: bool) -> Result<()> {
    replay(&path()?, |journal| rollback(journal, allow_missing)).context("recover tunnel settings")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Requires an elevated isolated VM and the pinned Wintun DLL next to the test executable"]
    fn rollback_each_step() -> Result<()> {
        // Replay a previous interrupted test before creating another adapter.
        recover()?;
        let assignment = TunnelAssignment::new("192.0.2.23", "255.255.255.0", "2001:db8::23", 64)
            .map_err(anyhow::Error::msg)?;
        let config = vault_core::settings::EdgeSettings {
            host: "example.invalid".into(),
            port: "9527".into(),
            password: "test".into(),
            dns_ipv4: "192.0.2.1".into(),
            dns_ipv6: "2001:db8::1".into(),
            ..Default::default()
        }
        .validate()
        .unwrap();
        for fail_at in 1..=10 {
            let tunnel = super::Tunnel::open()?;
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut step = 0;
            let failure = apply(tunnel.luid, &assignment, &config, 1500, deadline, || {
                step += 1;
                ensure!(step != fail_at, "injected interruption");
                Ok(())
            })
            .unwrap_err();
            assert_eq!(failure.to_string(), "injected interruption");
            let saved: Journal = serde_json::from_slice(&fs::read(path()?)?)?;
            // Keep the adapter alive to exercise rollback even when closing
            // a Wintun handle would have removed the entire device.
            // Simulate another route manager changing one row after setup.
            let mut changed = split_routes(tunnel.luid, false)[0];
            if fail_at == 10 {
                // SAFETY: this is a test-only row on the new adapter.
                unsafe {
                    check(GetIpForwardEntry2(&mut changed))?;
                    changed.Metric = 42;
                    check(SetIpForwardEntry2(&changed))?;
                }
            }
            recover().with_context(|| format!("rollback after step {fail_at}"))?;
            recover()?;
            if fail_at == 10 {
                // SAFETY: verify and remove only the test mutation.
                unsafe {
                    check(GetIpForwardEntry2(&mut changed))?;
                    assert_eq!(changed.Metric, 42);
                    check(DeleteIpForwardEntry2(&changed))?;
                }
            }
            let guid = GUID::from_u128(u128::from_be_bytes(saved.guid));
            for f in saved.families {
                let v6 = f.ip.is_ipv6();
                let restored = interface(tunnel.luid, v6)?;
                assert_eq!(restored.NlMtu, f.mtu);
                assert_eq!(restored.UseAutomaticMetric, f.automatic);
                assert_eq!(dns::read(guid, v6)?, f.original_dns);
                // SAFETY: only query rows on this test adapter.
                unsafe {
                    let mut address = MIB_UNICASTIPADDRESS_ROW::default();
                    InitializeUnicastIpAddressEntry(&mut address);
                    address.InterfaceLuid = tunnel.luid;
                    address.Address = inet(f.ip);
                    assert!(!found(GetUnicastIpAddressEntry(&mut address))?);
                    for mut route in split_routes(tunnel.luid, v6) {
                        assert!(!found(GetIpForwardEntry2(&mut route))?);
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn partial_restore() {
        let family = Family {
            ip: "2001:db8::23".parse().unwrap(),
            prefix: 64,
            servers: String::new(),
            original_dns: String::new(),
            mtu: 1500,
            metric: 25,
            automatic: true,
            site_prefix: 64,
        };
        for (mtu, metric, expected) in [(1280, 7, (1500, 7, false)), (1320, 1, (1320, 25, true))] {
            let mut row = MIB_IPINTERFACE_ROW {
                NlMtu: mtu,
                Metric: metric,
                SitePrefixLength: 48,
                ..Default::default()
            };
            assert!(family.restore_interface(&mut row, 1280));
            assert_eq!((row.NlMtu, row.Metric, row.UseAutomaticMetric), expected);
            assert_eq!(row.SitePrefixLength, 48);
            assert!(!family.restore_interface(&mut row, 1280));
        }
    }

    #[test]
    fn adapter_identity() {
        let saved = Journal {
            guid: [1; 16],
            luid: 7,
            applied_mtu: 1400,
            families: vec![],
        };
        assert!(match_adapter(std::iter::empty(), &saved, false).is_err());
        assert!(!match_adapter(std::iter::empty(), &saved, true).unwrap());
        assert!(!match_adapter([([2; 16], 7)].into_iter(), &saved, true).unwrap());
        assert!(match_adapter([([1; 16], 8)].into_iter(), &saved, true).is_err());
        assert!(match_adapter([([1; 16], 7)].into_iter(), &saved, true).unwrap());
    }

    #[test]
    fn replay_interrupted_cleanup() {
        let dir = std::env::temp_dir().join(format!("vault-recovery-{}", std::process::id()));
        let file = dir.join("journal.json");
        let journal = Journal {
            guid: [7; 16],
            luid: 23,
            applied_mtu: 1400,
            families: vec![],
        };
        persist(&file, &journal).unwrap();
        assert!(replay(&file, |_| anyhow::bail!("injected cleanup failure")).is_err());
        assert!(persist(&file, &journal).is_err());
        replay(&file, |saved| {
            assert_eq!(saved.luid, 23);
            assert_eq!(saved.guid, [7; 16]);
            Ok(())
        })
        .unwrap();
        replay(&file, |_| panic!("already recovered")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

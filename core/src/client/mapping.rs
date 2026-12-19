// SPDX-License-Identifier: MIT
//! Gateway mapping renewal and withdrawal.

use super::*;

const MAPPING_IDLE: Duration = Duration::from_secs(30);
const MAPPING_WITHDRAWALS: u8 = 3;

#[derive(Default)]
struct MappingState {
    needed_since: Option<tokio::time::Instant>,
    idle_since: Option<tokio::time::Instant>,
    revision: u64,
    announced: bool,
    withdrawals_left: u8,
}

impl MappingState {
    fn update(&mut self, needed: bool, now: tokio::time::Instant) {
        if needed {
            self.needed_since.get_or_insert(now);
            self.idle_since = None;
        } else {
            self.needed_since = None;
            self.idle_since.get_or_insert(now);
        }
    }

    fn acquire_due(&self, now: tokio::time::Instant, retry_at: tokio::time::Instant) -> bool {
        now >= retry_at
            && self
                .needed_since
                .is_some_and(|since| now - since >= Duration::from_secs(2))
    }

    fn release_due(&self, now: tokio::time::Instant) -> bool {
        self.idle_since
            .is_some_and(|since| now - since >= MAPPING_IDLE)
    }

    fn withdraw(&mut self) {
        if self.announced && self.withdrawals_left == 0 {
            self.withdrawals_left = MAPPING_WITHDRAWALS;
        }
    }

    fn should_announce(&self, mapped: bool) -> bool {
        mapped || self.withdrawals_left > 0
    }

    fn record_announcement(&mut self, port: u16) {
        if port == 0 {
            self.announced = false;
            self.withdrawals_left = self.withdrawals_left.saturating_sub(1);
        } else {
            self.announced = true;
            self.withdrawals_left = 0;
        }
    }
}

pub(super) async fn run_gateway_mapping(
    gateway: Gateway,
    local_port: u16,
    public_ip: std::net::Ipv4Addr,
    discovery: SharedDiscovery,
    socket: &UdpSocket,
    crypto: &CryptoCore,
    remote: SocketAddr,
) {
    use protocol::{PeerMapping, find_peer_message::Data};

    let mut tick = interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut lease: Option<crate::gateway::Lease> = None;
    let mut retry_at = tokio::time::Instant::now();
    let mut state = MappingState::default();
    let mut next_announcement = retry_at;
    let mut renew_at = retry_at;
    let mut buffer = Buffer::new(EXTRA_LEN + 1);
    loop {
        tick.tick().await;
        let now = tokio::time::Instant::now();
        let (needed, can_announce) = {
            let discovery = discovery.lock().unwrap_or_else(|e| e.into_inner());
            (
                discovery.mapping_needed(Instant::now()),
                discovery.accepts_mapping(),
            )
        };
        state.update(needed, now);
        if lease.is_none() && state.acquire_due(now, retry_at) {
            match gateway.map(local_port, public_ip).await {
                Ok(mapped) => {
                    info!(local_port, endpoint = ?mapped.advertised(), "Acquired gateway UDP mapping");
                    renew_at = tokio::time::Instant::now() + mapped.renew_after();
                    lease = Some(mapped);
                    next_announcement = now;
                }
                Err(error) => {
                    debug!(%error, "Gateway UDP mapping unavailable");
                    retry_at = now + Duration::from_secs(60);
                }
            }
        }
        if needed
            && let Some(mapped) = lease.as_mut()
            && now >= renew_at
        {
            if mapped.renew().await.is_ok() {
                renew_at = tokio::time::Instant::now() + mapped.renew_after();
                next_announcement = now;
            } else {
                debug!("Gateway UDP mapping renewal failed");
                lease = None;
                retry_at = now + Duration::from_secs(30);
                state.withdraw();
                next_announcement = now;
            }
        }
        if state.release_due(now) && (lease.is_some() || state.announced) {
            lease = None;
            state.withdraw();
            next_announcement = now;
        }
        let advertised = lease.as_ref().and_then(|mapped| mapped.advertised());
        if can_announce && now >= next_announcement && state.should_announce(advertised.is_some()) {
            let (port, lifetime_ms) = advertised.unwrap_or_default();
            state.revision += 1;
            send_find_peer(
                &mut buffer,
                crypto,
                socket,
                remote,
                Data::Mapping(PeerMapping {
                    revision: state.revision,
                    port: u32::from(port),
                    lifetime_ms,
                }),
            );
            state.record_announcement(port);
            next_announcement = now + Duration::from_secs(10);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/client/mapping.rs"]
mod tests;

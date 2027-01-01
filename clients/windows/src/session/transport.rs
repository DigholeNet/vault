// SPDX-License-Identifier: MIT
use crate::network;
use std::{
    collections::HashMap,
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use vault_core::{
    client::{ClientCallbacks, ClientError, TransportPath, TransportRoutes, TunnelSetup},
    settings::TunnelAssignment,
};

pub(super) enum Event {
    Prepare(std::sync::mpsc::Sender<u64>),
    Setup(u64, TunnelAssignment, Arc<TunnelSetup>),
    Failed(String),
}

pub(super) struct Platform {
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) mtu: std::sync::atomic::AtomicU32,
    pub(super) packets: mpsc::Sender<Vec<u8>>,
    pub(super) events: mpsc::UnboundedSender<Event>,
    pub(super) downlink_drops: AtomicU64,
}

impl ClientCallbacks for Platform {
    fn resolve_transport(&self) -> Option<Result<TransportPath, ClientError>> {
        Some(self.resolve())
    }

    fn on_transport_assigned(
        &self,
        assignment: TunnelAssignment,
        routes: Option<TransportRoutes>,
        setup: Arc<TunnelSetup>,
    ) {
        if let Some(routes) = routes {
            let _ = self
                .events
                .send(Event::Setup(routes.generation, assignment, setup));
        } else {
            setup.complete(Err("missing transport generation".into()));
        }
    }

    fn on_ip_assigned(&self, assignment: TunnelAssignment, setup: Arc<TunnelSetup>) {
        self.on_transport_assigned(assignment, None, setup);
    }
    fn on_packets(&self, packets: Vec<Vec<u8>>) {
        for packet in packets {
            if self.packets.try_send(packet).is_err() {
                self.downlink_drops.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    fn on_error(&self, message: String) {
        let _ = self.events.send(Event::Failed(message));
    }
}

impl Platform {
    fn resolve(&self) -> Result<TransportPath, ClientError> {
        // Core invokes this on its blocking resolver. Wait for the owner to
        // release the old split routes and DNS before doing any system lookup.
        let (send, ready) = std::sync::mpsc::channel();
        self.events
            .send(Event::Prepare(send))
            .map_err(|_| ClientError::NotConnected)?;
        let generation = ready
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| ClientError::NotConnected)?;
        let mut exits = HashMap::new();
        let mut candidates = Vec::new();
        tracing::info!("Resolving Supernode and looking up physical routes");
        for (addr, exit) in network::resolve(&self.host, self.port)? {
            let family = if addr.is_ipv6() { "IPv6" } else { "IPv4" };
            tracing::info!("{family} physical route available, link MTU {}", exit.mtu);
            candidates.push(addr);
            exits.insert(addr, exit);
        }
        let mtu = exits
            .values()
            .map(|exit| exit.mtu)
            .min()
            .ok_or(ClientError::NotConnected)?;
        self.mtu.store(mtu, Ordering::Release);
        Ok(TransportPath {
            candidates,
            generation,
            prepare_socket: Arc::new(move |socket, addr, _| {
                let exit = exits.get(&addr).ok_or(io::ErrorKind::NetworkUnreachable)?;
                exit.bind(socket, addr.is_ipv6())?;
                Ok(None)
            }),
        })
    }
}

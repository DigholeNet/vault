// SPDX-License-Identifier: MIT
//! Public API integration tests: handshake, heartbeat and data flow against the shared
//! mock server (vault_core::test_utils).

mod handshake;
mod reconnect;
mod setup;

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;
use tokio::time::timeout;
use vault_core::PeerId;
use vault_core::client::{ClientCallbacks, ClientConfig, ClientSession, TunnelSetup};
use vault_core::test_utils::run_mock_server;

#[derive(Debug)]
enum Event {
    Data,
    IpAssigned(String, String, String, i32),
    Error(String),
}

struct TestCallbacks {
    events: UnboundedSender<Event>,
}

impl ClientCallbacks for TestCallbacks {
    fn on_packets(&self, packets: Vec<Vec<u8>>) {
        for _ in &packets {
            let _ = self.events.send(Event::Data);
        }
    }

    fn on_ip_assigned(
        &self,
        assignment: vault_core::settings::TunnelAssignment,
        setup: Arc<TunnelSetup>,
    ) {
        let ipv4 = assignment.ipv4.expect("IPv4 assignment");
        let ipv6 = assignment.ipv6.expect("IPv6 assignment");
        let _ = self.events.send(Event::IpAssigned(
            ipv4.address.to_string(),
            ipv4.netmask.to_string(),
            ipv6.address.to_string(),
            ipv6.prefix_len.into(),
        ));
        setup.complete(Ok(()));
    }

    fn on_error(&self, error: String) {
        let _ = self.events.send(Event::Error(error));
    }
}

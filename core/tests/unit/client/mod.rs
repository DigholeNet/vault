// SPDX-License-Identifier: MIT
//! Unit tests loaded inside the client module to retain access to its internals.

mod lifecycle;
mod metrics;
mod packets;
mod resolution;
mod socket;

use super::*;

struct NoCallbacks;
impl ClientCallbacks for NoCallbacks {
    fn on_packets(&self, _: Vec<Vec<u8>>) {}
    fn on_ip_assigned(&self, _: crate::settings::TunnelAssignment, setup: Arc<TunnelSetup>) {
        setup.complete(Ok(()));
    }
    fn on_error(&self, _: String) {}
}

fn idle_session() -> ClientSession {
    ClientSession {
        inner: Arc::new(ClientInner {
            uplink: Arc::new(UplinkCounters::default()),
            resolving_transport: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            config: ClientConfig {
                password: "test".into(),
                hosts: vec!["127.0.0.1".into()],
                port: 1,
                id: PeerId([1; 16]),
                device_name: String::new(),
                platform: String::new(),
                managed_transport: false,
                peer_socket_setup: None,
                socket_protect: None,
            },
            callbacks: Arc::new(NoCallbacks),
            runtime: Arc::new(SessionRuntime::new().unwrap()),
            algorithms: Vec::new(),
            state: Arc::new(Mutex::new(ClientState::new())),
        }),
    }
}

pub(super) fn crypto_pair() -> (CryptoCore, CryptoCore) {
    crate::crypto::test_crypto_pair(&crate::AlgorithmType::Aes128Gcm, b"test")
}

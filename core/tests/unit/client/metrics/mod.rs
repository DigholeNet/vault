// SPDX-License-Identifier: MIT
//! Exercise metrics through actual UDP receive/decrypt/callback work, not
//! just the counter helpers. Subscribers are scoped to each data-loop future.

mod delivery;
mod rejection;
mod reports;

use crate::client::downlink::{enqueue_downlink, try_enqueue_peer};
use crate::client::*;
use std::collections::BTreeMap;
use std::fmt;
use tracing::field::{Field, Visit};
use tracing::instrument::WithSubscriber;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::{Layer, Registry};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct DownlinkEvents(Arc<Mutex<Vec<Fields>>>);

impl Layer<Registry> for DownlinkEvents {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, Registry>) {
        #[derive(Default)]
        struct FieldsVisitor(Fields);
        impl Visit for FieldsVisitor {
            fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
                self.0.insert(field.name().to_owned(), format!("{value:?}"));
            }
        }
        let mut fields = FieldsVisitor::default();
        event.record(&mut fields);
        if fields.0.get("message").map(String::as_str) == Some("VPN downlink metrics") {
            self.0.lock().unwrap().push(fields.0);
        }
    }
}

impl DownlinkEvents {
    fn snapshots(&self) -> Vec<Fields> {
        self.0.lock().unwrap().clone()
    }
}

struct DeliveryCallbacks {
    delivered: mpsc::UnboundedSender<Vec<Vec<u8>>>,
    delay: Duration,
    errors: Option<mpsc::UnboundedSender<String>>,
}

impl ClientCallbacks for DeliveryCallbacks {
    fn on_packets(&self, packets: Vec<Vec<u8>>) {
        // Model synchronous platform TUN work, whose cost should appear in
        // callback metrics rather than in cryptographic failure counters.
        std::thread::sleep(self.delay);
        self.delivered.send(packets).unwrap();
    }

    fn on_ip_assigned(&self, _: crate::settings::TunnelAssignment, setup: Arc<TunnelSetup>) {
        setup.complete(Ok(()));
    }

    fn on_error(&self, error: String) {
        if let Some(errors) = &self.errors {
            errors.send(error).unwrap();
        } else {
            panic!("unexpected data-loop error: {error}");
        }
    }
}

struct DataLoop {
    inner: Arc<ClientInner>,
    task: JoinHandle<()>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    server: UdpSocket,
    client_address: SocketAddr,
    sender_crypto: CryptoCore,
    delivered: mpsc::UnboundedReceiver<Vec<Vec<u8>>>,
    events: DownlinkEvents,
}

impl DataLoop {
    async fn start() -> Self {
        Self::start_with_errors(None).await
    }

    async fn start_with_errors(errors: Option<mpsc::UnboundedSender<String>>) -> Self {
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_address = socket.local_addr().unwrap();
        let server_address = server.local_addr().unwrap();
        let (receiver_crypto, sender_crypto) =
            crate::crypto::test_crypto_pair(&crate::AlgorithmType::Aes128Gcm, b"metrics-test-key");
        let receiver_crypto = Arc::new(receiver_crypto);
        let (delivered_tx, delivered) = mpsc::unbounded_channel();
        let inner = Arc::new(ClientInner {
            uplink: Arc::new(UplinkCounters::default()),
            resolving_transport: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            config: ClientConfig {
                password: String::new(),
                hosts: vec!["127.0.0.1".into()],
                port: server_address.port(),
                id: PeerId([3; 16]),
                device_name: String::new(),
                platform: String::new(),
                managed_transport: false,
                peer_socket_setup: None,
                socket_protect: None,
            },
            callbacks: Arc::new(DeliveryCallbacks {
                delivered: delivered_tx,
                delay: Duration::from_millis(2),
                errors,
            }),
            runtime: Arc::new(SessionRuntime::new().unwrap()),
            algorithms: Vec::new(),
            state: Arc::new(Mutex::new(ClientState::new())),
        });
        let events = DownlinkEvents::default();
        let subscriber = tracing_subscriber::registry().with(events.clone());
        let running = inner.clone();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(
            async move {
                // Drop the data future while the scoped subscriber is still
                // entered. Tokio task.abort drops outside WithSubscriber's
                // poll scope; production uses a global subscriber instead.
                tokio::select! {
                    _ = running.run_data_loop(socket, receiver_crypto, server_address, 17, None) => {}
                    _ = stop_rx => {}
                }
            }
            .with_subscriber(subscriber),
        );
        Self {
            inner,
            task,
            stop: Some(stop_tx),
            server,
            client_address,
            sender_crypto,
            delivered,
            events,
        }
    }

    fn data_packet(&self, data: &[u8]) -> Vec<u8> {
        let mut packet = Buffer::new(EXTRA_LEN + 1);
        packet.write_all(data).unwrap();
        protocol::build_data_interface(&mut packet, &self.sender_crypto).unwrap();
        packet.as_ref().to_vec()
    }

    async fn send(&self, corrupt: bool) {
        let mut packet = self.data_packet(&[0x45; 64]);
        if corrupt {
            // Invalid AEAD tag with a fresh nonce: must be counted as a
            // decryption failure and never delivered to the platform.
            *packet.last_mut().unwrap() ^= 1;
        }
        self.send_raw(&packet).await;
    }

    async fn send_raw(&self, packet: &[u8]) {
        self.server
            .send_to(packet, self.client_address)
            .await
            .unwrap();
    }

    async fn wait_for_delivery(&mut self) {
        assert_eq!(
            tokio::time::timeout(Duration::from_millis(500), self.delivered.recv())
                .await
                .expect("local UDP packet should be delivered promptly"),
            Some(vec![vec![0x45; 64]])
        );
    }

    async fn stop(mut self) -> Vec<Fields> {
        self.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut self.task).await;
        self.inner.clear_connection().await;
        self.events.snapshots()
    }
}

impl Drop for DataLoop {
    fn drop(&mut self) {
        self.task.abort();
        let inner = self.inner.clone();
        self.inner
            .runtime
            .spawn(async move { inner.clear_connection().await });
    }
}

fn number(fields: &Fields, name: &str) -> f64 {
    fields
        .get(name)
        .unwrap_or_else(|| panic!("missing metric {name}: {fields:?}"))
        .parse()
        .unwrap()
}

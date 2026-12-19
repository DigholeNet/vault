// SPDX-License-Identifier: MIT
//! Receive pump, heartbeat sampling and bounded callback delivery.

use super::*;

impl ClientInner {
    pub(super) async fn run_data_loop(
        &self,
        socket: Arc<UdpSocket>,
        crypto: Arc<CryptoCore>,
        remote_addr: SocketAddr,
        generation: u64,
        discovery: Option<SharedDiscovery>,
    ) {
        info!("Data loop started for {remote_addr}");
        let (packet_tx, mut packet_rx) =
            mpsc::channel::<(SocketAddr, Vec<u8>, Option<Instant>)>(DOWNLINK_QUEUE_CAPACITY);
        let heartbeat_sample = Arc::new(Mutex::new(HeartbeatSampling::default()));
        let receive_metrics = Arc::new(ReceiveMetrics::new(&packet_tx));

        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.lifecycle.closed() {
                return;
            }
            let receive_socket = socket.clone();
            let metrics = receive_metrics.clone();
            let peer_filter = discovery.clone();
            let receive_handle = tokio::spawn(async move {
                let mut buf = vec![0u8; 65535];
                loop {
                    match receive_socket.recv_from(&mut buf).await {
                        Ok((len, from)) => {
                            if from == remote_addr {
                                let received_at =
                                    (len > 0 && buf[0] == protocol::HEARTBEAT).then(Instant::now);
                                if !enqueue_downlink(
                                    &packet_tx,
                                    &metrics,
                                    (from, buf[..len].to_vec(), received_at),
                                )
                                .await
                                {
                                    break;
                                }
                            } else if peer_filter.as_ref().is_some_and(|filter| {
                                filter
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .admit(from, &buf[..len])
                            }) && !try_enqueue_peer(&packet_tx, &metrics, || {
                                (from, buf[..len].to_vec(), None)
                            }) {
                                break;
                            }
                        }
                        Err(e) => {
                            metrics.record_receive_error(&e);
                            warn!("Receive error: {e}");
                            break;
                        }
                    }
                }
            });

            let heartbeat_socket = socket.clone();
            let heartbeat_crypto = crypto.clone();
            let heartbeat_id = self.config.id;
            let sample = heartbeat_sample.clone();
            let heartbeat_handle = tokio::spawn(async move {
                let mut ticker = interval(Duration::from_secs(HEARTBEAT_INTERVAL_SECS));
                info!("Heartbeat loop started (interval={HEARTBEAT_INTERVAL_SECS}s)");
                loop {
                    ticker.tick().await;
                    let ping_ts = sample
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .next_timestamp();
                    let mut buf = Buffer::new(EXTRA_LEN + 1);
                    if let Err(e) = protocol::build_heartbeat_ping(
                        &mut buf,
                        &heartbeat_crypto,
                        &heartbeat_id,
                        ping_ts,
                    ) {
                        warn!("Failed to build ping: {e}");
                        continue;
                    }
                    sample
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .sent_regular_ping(ping_ts, Instant::now());
                    match heartbeat_socket.send_to(buf.as_ref(), remote_addr).await {
                        Ok(bytes) => {
                            debug!("Heartbeat ping sent ({bytes} bytes to {remote_addr})")
                        }
                        Err(e) => warn!("Failed to send heartbeat: {e}"),
                    }
                }
            });

            state.receive_handle = Some(receive_handle);
            state.heartbeat_handle = Some(heartbeat_handle);
        }

        let mut last_pong = Instant::now();
        let timeout = Duration::from_millis(HEARTBEAT_TIMEOUT_MS);

        // Reused for heartbeat parsing. Data packets decrypt in their own Vec.
        let mut heartbeat_buf = Buffer::new(0);
        // Raw-packet staging is reused. Delivery transfers ownership of batch,
        // so reserve its next allocation once, when the first data packet arrives.
        let mut pending = Vec::with_capacity(DATA_BATCH_CAPACITY);
        let mut batch: Vec<Vec<u8>> = Vec::new();

        // Keep the timer outside select: recreating sleep(1s) per packet
        // postpones maintenance indefinitely while traffic keeps arriving.
        let mut report = DownlinkReport::new(receive_metrics.clone(), remote_addr, generation);
        let mut ticker = maintenance_interval();
        // Counts packets that are neither HEARTBEAT nor DATA_INTERFACE
        // (e.g. REJECTED after a NAT mapping change, or random internet
        // noise hitting this ephemeral port). Throttled to avoid log spam.
        let mut discovery_tick = interval(Duration::from_millis(100));
        let mut discovery_buf = discovery
            .as_ref()
            .map(|_| Buffer::new(EXTRA_LEN + protocol::REGISTER_HEADER));
        let mut unknown_packets: u64 = 0;
        // REJECTED is a single unauthenticated byte, so anyone on the path
        // can forge it. Instead of tearing the session down immediately we
        // probe the server with a ping and only reconnect if no
        // authenticated packet arrives within a few seconds.
        let mut rejected_since: Option<Instant> = None;

        loop {
            tokio::select! {
                packet = packet_rx.recv() => {
                    let Some(first) = packet else {
                        warn!("Receiver ended for {remote_addr}, exiting data loop");
                        break;
                    };
                    receive_metrics.queue.observe(packet_rx.len().saturating_add(1));
                    // Opportunistically drain queued packets (non-blocking) so a
                    // burst is processed and delivered with a single callback.
                    pending.clear();
                    pending.push(first);
                    while pending.len() < DATA_BATCH_CAPACITY {
                        match packet_rx.try_recv() {
                            Ok(p) => pending.push(p),
                            Err(_) => break,
                        }
                    }

                    batch.clear();
                    let mut direct = [None; DATA_BATCH_CAPACITY];
                    let pending_packets = pending.len();
                    for (from, mut packet, received_at) in pending.drain(..) {
                        if from != remote_addr {
                            if let (Some(discovery), Some(buffer)) = (&discovery, &mut discovery_buf) {
                                let authorization = discovery.lock().unwrap_or_else(|e| e.into_inner())
                                    .receive_direct(&socket, buffer, from, &mut packet, Instant::now());
                                if authorization.is_some() {
                                    if batch.is_empty() {
                                        batch.reserve_exact(pending_packets);
                                    }
                                    direct[batch.len()] = authorization;
                                    batch.push(packet);
                                }
                            }
                            continue;
                        }
                        if packet.is_empty() {
                            continue;
                        }
                        let packet_type = packet[0];

                        match packet_type {
                            protocol::HEARTBEAT => {
                                heartbeat_buf.clear();
                                if heartbeat_buf.write_all(&packet[1..]).is_ok() {
                                    match protocol::parse_pong(&mut heartbeat_buf, &crypto) {
                                        Ok(pong) => {
                                            if let Some(discovery) = &discovery {
                                                discovery.lock().unwrap_or_else(|e| e.into_inner()).confirm();
                                            }
                                            debug!("Pong received from {remote_addr}");
                                            last_pong = Instant::now();
                                            rejected_since = None;
                                            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                                            state.last_pong = last_pong;
                                            if let Some(rtt) = received_at.and_then(|at| {
                                                heartbeat_sample.lock().unwrap_or_else(|e| e.into_inner())
                                                    .received_pong(pong.ping_ts, at)
                                            }) && state.connection_generation == generation
                                            {
                                                state.network_rtt = Some((generation, rtt.as_millis() as u64));
                                            }
                                        }
                                        Err(e) => {
                                            warn!("Pong parse failed: {e}");
                                        }
                                    }
                                }
                            }
                            protocol::DATA_INTERFACE => {
                                if decrypt_packet(&crypto, &mut packet).is_ok() {
                                    if let Some(discovery) = &discovery {
                                        let mut discovery = discovery.lock().unwrap_or_else(|e| e.into_inner());
                                        discovery.confirm();
                                        discovery.observe_relayed(&packet, Instant::now());
                                    }
                                    // Any successfully authenticated
                                    // packet proves the session is alive;
                                    // refresh the liveness timestamp so
                                    // lost pongs during active traffic do
                                    // not cause a spurious reconnect.
                                    last_pong = Instant::now();
                                    rejected_since = None;
                                    self.state.lock().unwrap_or_else(|e| e.into_inner()).last_pong = last_pong;
                                    if batch.is_empty() {
                                        batch.reserve_exact(pending_packets);
                                    }
                                    batch.push(packet);
                                } else {
                                    report.decrypt_failure();
                                    {
                                        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                                        state.decrypt_failures.fetch_add(1, Ordering::Relaxed);
                                    }
                                    debug!("Downlink packet decrypt failed");
                                }
                            }
                            protocol::FIND_PEER => {
                                if let Some(discovery) = &discovery
                                    && let Some(buffer) = &mut discovery_buf
                                    && packet.len() <= protocol::MAX_FIND_PEER_PLAINTEXT + EXTRA_LEN + crate::TAG_LEN + 1
                                {
                                    buffer.clear();
                                    let reply = buffer.write_all(&packet[1..]).map_err(Into::into)
                                        .and_then(|()| protocol::parse_find_peer(buffer, &crypto))
                                        .and_then(|data| {
                                            let now = Instant::now();
                                            let mut discovery = discovery.lock().unwrap_or_else(|e| e.into_inner());
                                            let reply = discovery.receive(data, now)?;
                                            let punches = discovery.poll_paths(&socket, buffer, now);
                                            Ok((reply, punches))
                                        });
                                    match reply {
                                        Ok((reply, punches)) => {
                                            for data in reply.into_iter().chain(punches) {
                                                send_find_peer(buffer, &crypto, &socket, remote_addr, data);
                                            }
                                        }
                                        Err(error) => debug!("Dropping FIND_PEER from {remote_addr}: {error}"),
                                    }
                                }
                            }
                            protocol::REJECTED => {
                                // The supernode claims it no longer recognizes
                                // this socket address (NAT mapping changed, or
                                // the server restarted). REJECTED itself is
                                // unauthenticated, so confirm with a ping
                                // before reconnecting.
                                if rejected_since.is_none() {
                                    rejected_since = Some(Instant::now());
                                    let ping_ts = {
                                        let mut sample = heartbeat_sample.lock().unwrap_or_else(|e| e.into_inner());
                                        sample.sent_liveness_ping();
                                        sample.next_timestamp()
                                    };
                                    warn!(
                                        "REJECTED received from {remote_addr}, probing session liveness"
                                    );
                                    let mut buf = Buffer::new(EXTRA_LEN + 1);
                                    match protocol::build_heartbeat_ping(
                                        &mut buf,
                                        &crypto,
                                        &self.config.id,
                                        ping_ts,
                                    ) {
                                        Ok(()) => {
                                            if let Err(e) =
                                                socket.send_to(buf.as_ref(), remote_addr).await
                                            {
                                                warn!("Failed to send liveness ping: {e}");
                                            }
                                        }
                                        Err(e) => warn!("Failed to build liveness ping: {e}"),
                                    }
                                }
                            }
                            _ => {
                                unknown_packets += 1;
                                if unknown_packets <= 10 || unknown_packets.is_multiple_of(100) {
                                    warn!(
                                        "Unknown packet type 0x{packet_type:02x} ({} bytes) from {remote_addr}; total={unknown_packets}",
                                        packet.len()
                                    );
                                }
                            }
                        }
                    }

                    if !batch.is_empty() {
                        self.state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .commit_downlink(&mut batch, &direct, discovery.as_ref());
                    }
                    if !batch.is_empty() {
                        let packet_count = batch.len();
                        for packet in &batch {
                            report.packet(packet.len());
                        }
                        let callback_started = Instant::now();
                        self.callbacks.on_packets(std::mem::take(&mut batch));
                        report.batch(packet_count, callback_started.elapsed());
                    }
                }
                _ = discovery_tick.tick(), if discovery.is_some() => {
                    if let (Some(discovery), Some(buffer)) = (&discovery, &mut discovery_buf) {
                        let now = Instant::now();
                        let mut discovery = discovery.lock().unwrap_or_else(|e| e.into_inner());
                        let punches = discovery.poll_paths(&socket, buffer, now);
                        for query in punches.into_iter().chain(discovery.due_queries(now)) {
                            send_find_peer(buffer, &crypto, &socket, remote_addr, query);
                        }
                    }
                }

                _ = ticker.tick() => {
                    report.report_if_due();
                }
            }
            // Check after either event so sustained incoming traffic cannot
            // postpone liveness decisions until the maintenance tick.
            if let Some(since) = rejected_since
                && since.elapsed() > Duration::from_secs(3)
            {
                warn!("Session still rejected by {remote_addr} after liveness probe, reconnecting");
                self.callbacks
                    .on_error("session rejected by server".to_string());
                break;
            }
            if last_pong.elapsed() > timeout {
                warn!("Heartbeat timeout for {remote_addr}, exiting data loop");
                self.callbacks.on_error("heartbeat timeout".to_string());
                break;
            }
        }

        info!("Data loop ended for {remote_addr}");
    }
}

#[derive(Default)]
struct HeartbeatSampling {
    state: HeartbeatSample,
    last_ping_ts: i64,
}

#[derive(Clone, Copy)]
enum HeartbeatSample {
    Confirming(u8),
    Ready {
        echo: bool,
    },
    Sent {
        ping_ts: i64,
        at: Instant,
        echo: bool,
    },
    Done,
}

impl Default for HeartbeatSample {
    fn default() -> Self {
        Self::Confirming(0)
    }
}

impl HeartbeatSampling {
    fn next_timestamp(&mut self) -> i64 {
        self.last_ping_ts = current_ts().max(self.last_ping_ts.saturating_add(1));
        self.last_ping_ts
    }

    fn sent_regular_ping(&mut self, ping_ts: i64, at: Instant) {
        self.state = match self.state {
            HeartbeatSample::Confirming(sent) => {
                HeartbeatSample::Confirming(sent.saturating_add(1))
            }
            HeartbeatSample::Ready { echo } => HeartbeatSample::Sent { ping_ts, at, echo },
            HeartbeatSample::Sent { echo: true, .. } => HeartbeatSample::Sent {
                ping_ts,
                at,
                echo: true,
            },
            HeartbeatSample::Sent { echo: false, .. } | HeartbeatSample::Done => {
                HeartbeatSample::Done
            }
        };
    }

    fn sent_liveness_ping(&mut self) {
        self.state = match self.state {
            // Old servers cannot distinguish an extra ping from the initial or
            // measured regular ping. Servers that echo can still match it.
            HeartbeatSample::Confirming(_) => HeartbeatSample::Confirming(u8::MAX),
            HeartbeatSample::Ready { echo: false } | HeartbeatSample::Sent { echo: false, .. } => {
                HeartbeatSample::Done
            }
            state => state,
        };
    }

    fn received_pong(&mut self, echoed_ts: Option<i64>, received_at: Instant) -> Option<Duration> {
        match self.state {
            HeartbeatSample::Confirming(sent) => {
                self.state = match echoed_ts {
                    Some(_) => HeartbeatSample::Ready { echo: true },
                    None if sent == 1 => HeartbeatSample::Ready { echo: false },
                    None => HeartbeatSample::Done,
                };
                None
            }
            HeartbeatSample::Sent { ping_ts, at, echo } if echoed_ts == echo.then_some(ping_ts) => {
                let rtt = received_at.checked_duration_since(at)?;
                if rtt >= Duration::from_secs(HEARTBEAT_INTERVAL_SECS) {
                    return None;
                }
                self.state = HeartbeatSample::Done;
                Some(rtt)
            }
            _ => None,
        }
    }
}

/// Keep the received allocation through delivery. Compact only after AEAD
/// authentication and replay checks succeed; the header/tag stay out of FFI.
pub(super) fn decrypt_packet(crypto: &CryptoCore, packet: &mut Vec<u8>) -> anyhow::Result<()> {
    let (packet_type, payload) = packet
        .split_first_mut()
        .ok_or_else(|| anyhow::anyhow!("empty packet"))?;
    let plaintext_len = crypto.decrypt_slice(payload, *packet_type)?.len();
    let plaintext_start = 1 + EXTRA_LEN;
    packet.copy_within(plaintext_start..plaintext_start + plaintext_len, 0);
    packet.truncate(plaintext_len);
    Ok(())
}

pub(super) async fn enqueue_downlink<T>(
    sender: &mpsc::Sender<T>,
    metrics: &ReceiveMetrics,
    packet: T,
) -> bool {
    match sender.try_send(packet) {
        Ok(()) => {
            metrics
                .queue
                .observe(sender.max_capacity() - sender.capacity());
            true
        }
        Err(mpsc::error::TrySendError::Full(packet)) => {
            metrics.queue.observe(sender.max_capacity());
            let started = Instant::now();
            let result = sender.send(packet).await;
            // The packet is retained while waiting for space. This measures
            // completed backpressure, not packet loss or kernel UDP overflow.
            metrics.record_wait(started.elapsed());
            result.is_ok()
        }
        Err(mpsc::error::TrySendError::Closed(_)) => false,
    }
}

pub(super) fn try_enqueue_peer<T>(
    sender: &mpsc::Sender<T>,
    metrics: &ReceiveMetrics,
    packet: impl FnOnce() -> T,
) -> bool {
    // The socket reader is the sole producer. Reserve room for center traffic
    // and drop peer frames at the limit, before allocating their buffers.
    if sender.capacity() > DOWNLINK_CENTER_RESERVE {
        match sender.try_reserve() {
            Ok(permit) => {
                permit.send(packet());
                metrics
                    .queue
                    .observe(sender.max_capacity() - sender.capacity());
            }
            Err(mpsc::error::TrySendError::Full(())) => {}
            Err(mpsc::error::TrySendError::Closed(())) => return false,
        }
    }
    !sender.is_closed()
}

#[cfg(test)]
#[path = "../../tests/unit/client/downlink.rs"]
mod tests;

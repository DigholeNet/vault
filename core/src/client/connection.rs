// SPDX-License-Identifier: MIT
//! Attempt lifecycle, network changes and tunnel activation.

use super::*;

impl ClientInner {
    pub(super) async fn run(
        self: &Arc<Self>,
        mut shutdown_rx: mpsc::Receiver<()>,
        mut reconnect_rx: mpsc::Receiver<()>,
    ) -> Result<(), ClientError> {
        let mut reconnect_delay = INITIAL_RECONNECT_DELAY_MS;
        let mut attempts = HandshakeAttempts::new();
        loop {
            let result = tokio::select! {
                biased;
                _ = shutdown_rx.recv() => break,
                _ = reconnect_rx.recv() => {
                    info!("Underlying network changed, reconnecting");
                    reconnect_delay = INITIAL_RECONNECT_DELAY_MS;
                    None
                }
                result = self.try_connect(&mut attempts) => Some(result),
            };
            // try_connect may have been cancelled with live data-pump tasks.
            // Tear them down before opening another socket; keep statistics.
            attempts.shutdown().await;
            self.clear_connection().await;
            if self
                .state
                .lock()
                .map_err(|_| ClientError::InternalError("lock poisoned".into()))?
                .lifecycle
                .closed()
            {
                break;
            }
            if result.is_none()
                && !Self::settle_network_changes(&mut shutdown_rx, &mut reconnect_rx).await
            {
                break;
            }
            match result {
                Some(Err(e)) => {
                    warn!("Connection attempt failed: {e}; retrying in {reconnect_delay}ms");
                    self.callbacks.on_error(e.to_string());
                    tokio::select! {
                        biased;
                        _ = shutdown_rx.recv() => break,
                        _ = reconnect_rx.recv() => {
                            reconnect_delay = INITIAL_RECONNECT_DELAY_MS;
                            if !Self::settle_network_changes(&mut shutdown_rx, &mut reconnect_rx).await {
                                break;
                            }
                            continue;
                        }
                        _ = sleep(Duration::from_millis(reconnect_delay)) => {}
                    }
                    reconnect_delay = (reconnect_delay * 2).min(MAX_RECONNECT_DELAY_MS);
                }
                _ => reconnect_delay = INITIAL_RECONNECT_DELAY_MS,
            }
        }
        attempts.shutdown().await;
        self.clear_connection().await;
        Ok(())
    }

    /// OS bridges only report events; coalescing and transport restart stay here.
    pub(super) async fn settle_network_changes(
        shutdown_rx: &mut mpsc::Receiver<()>,
        reconnect_rx: &mut mpsc::Receiver<()>,
    ) -> bool {
        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.recv() => return false,
                _ = reconnect_rx.recv() => continue,
                _ = sleep(Duration::from_millis(NETWORK_CHANGE_DEBOUNCE_MS)) => return true,
            }
        }
    }

    pub(super) async fn clear_connection(&self) {
        let handles = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(discovery) = state.discovery.take() {
                discovery
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .disable();
            }
            state.clear_uplink();
            [
                state.receive_handle.take(),
                state.heartbeat_handle.take(),
                state.uplink_handle.take(),
            ]
        };
        for handle in handles.iter().flatten() {
            handle.abort();
        }
        for handle in handles.into_iter().flatten() {
            let _ = handle.await;
        }
    }

    async fn try_connect(
        self: &Arc<Self>,
        attempts: &mut HandshakeAttempts,
    ) -> Result<(), ClientError> {
        let (generation, network_generation) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            // A generation identifies an attempt even when it fails or keeps
            // the same IP. Consumers must not infer transport identity from IP.
            state.connection_generation = state.connection_generation.saturating_add(1);
            (state.connection_generation, state.network_generation)
        };
        let (candidates, transport_routes, prepare_socket) = match self.resolve_transport().await? {
            Some(path) => {
                let candidates = resolver::normalize(path.candidates, self.config.port)?;
                let routes = TransportRoutes {
                    addresses: candidates
                        .iter()
                        .map(|addr| addr.ip().to_string())
                        .collect(),
                    generation: path.generation,
                };
                (candidates, Some(routes), Some(path.prepare_socket))
            }
            None => (self.resolve_candidates().await?, None, None),
        };
        info!(
            "Racing {} supernode candidate(s): {candidates:?}",
            candidates.len()
        );
        let HandshakeTransport {
            socket,
            crypto,
            remote_addr,
            response,
            peer_key,
            peer_socket,
        } = self
            .race_handshakes(attempts, candidates, prepare_socket)
            .await?;
        info!("Handshake race won by {remote_addr}");

        let addresses = crate::settings::TunnelAssignment::new(
            &response.ipv4,
            &response.ipv4_mask,
            &response.ipv6,
            response.ipv6_prefixlen,
        )
        .map_err(ClientError::HandshakeFailed)?;
        let needs_setup = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.network_generation != network_generation || state.lifecycle.closed() {
                return Err(ClientError::NotConnected);
            }
            let changed = state.assigned_addresses.as_ref() != Some(&addresses)
                || state.transport_routes != transport_routes;
            if changed {
                // The OS may have replaced the previous tunnel even if the
                // new configuration fails or the attempt is cancelled.
                state.assigned_addresses = None;
            }
            changed
        };
        if needs_setup {
            let (complete, ready) = oneshot::channel();
            self.callbacks.on_transport_assigned(
                addresses.clone(),
                transport_routes.clone(),
                Arc::new(TunnelSetup(Mutex::new(Some(complete)))),
            );
            // The server holds the unconfirmed handshake for 15 seconds.
            tokio::time::timeout(Duration::from_secs(10), ready)
                .await
                .map_err(|_| ClientError::InternalError("platform configuration timed out".into()))?
                .map_err(|_| {
                    ClientError::InternalError("platform configuration was abandoned".into())
                })?
                .map_err(|error| {
                    ClientError::InternalError(format!("platform configuration failed: {error}"))
                })?;
        }

        let mut peer_socket = peer_socket;
        let gateway = peer_socket.as_mut().and_then(|peer| peer.gateway.take());
        let discovery = peer_key
            .filter(|_| response.peer_session_epoch != 0)
            .map(|key| {
                let mut discovery = Discovery::new(
                    addresses.clone(),
                    self.config.id,
                    response.peer_session_epoch,
                    key,
                    remote_addr,
                );
                if let Some(socket) = peer_socket {
                    discovery.enable_direct(socket);
                }
                Arc::new(Mutex::new(discovery))
            });
        let public_v4 = response.public_ip.parse::<std::net::Ipv4Addr>().ok();

        let (uplink_tx, uplink_rx) = mpsc::channel::<Vec<u8>>(UPLINK_QUEUE_CAPACITY);
        let queue_metrics = Arc::new(UplinkQueueMetrics::new(&uplink_tx));
        {
            let mut state = self
                .state
                .lock()
                .map_err(|_| ClientError::InternalError("lock poisoned".to_string()))?;
            if state.lifecycle.closed() || state.network_generation != network_generation {
                return Err(ClientError::NotConnected);
            }
            let uplink_handle = self.runtime.spawn(Self::run_uplink_loop(
                socket.clone(),
                crypto.clone(),
                remote_addr,
                uplink_rx,
                self.uplink.clone(),
                queue_metrics.clone(),
                generation,
                discovery.clone(),
            ));
            state.discovery = discovery.clone();
            state.last_pong = Instant::now();
            state.uplink_tx = Some(uplink_tx);
            state.uplink_queue_metrics = Some(queue_metrics);
            state.uplink_handle = Some(uplink_handle);
            state.assigned_addresses = Some(addresses);
            state.transport_routes = transport_routes;
            state.public_ip = response.public_ip;
            state.remote_addr = Some(remote_addr);
        }

        info!(
            "Transport ready: generation={generation} peer={remote_addr} outer_ip={} uplink_capacity={UPLINK_QUEUE_CAPACITY} downlink_capacity={DOWNLINK_QUEUE_CAPACITY} session_not_connected_total={}",
            if remote_addr.ip().to_canonical().is_ipv4() {
                "IPv4"
            } else {
                "IPv6"
            },
            self.uplink.not_connected.load(Ordering::Relaxed)
        );

        let data = self.run_data_loop(
            socket.clone(),
            crypto.clone(),
            remote_addr,
            generation,
            discovery.clone(),
        );
        if let (Some(gateway), Some(discovery), Some(public_ip)) = (gateway, discovery, public_v4)
            && remote_addr.is_ipv4()
            && let Ok(local) = socket.local_addr()
        {
            tokio::select! {
                () = data => {}
                () = run_gateway_mapping(gateway, local.port(), public_ip, discovery, &socket, &crypto, remote_addr) => {}
            }
        } else {
            data.await;
        }

        Ok(())
    }
}

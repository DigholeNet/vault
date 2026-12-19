// SPDX-License-Identifier: MIT
//! Candidate resolution, socket preparation and authenticated handshake racing.

use super::*;

/// Resolve and order server candidates before a platform tunnel is enabled.
/// Uses the blocking OS resolver; platform callers must use a worker thread.
/// Does not create a runtime, so Linux's synchronous startup callback can also
/// call this while entered into its application runtime.
pub fn resolve_server_candidates(host: &str, port: u16) -> Result<Vec<SocketAddr>, ClientError> {
    use socket2::{SockAddr, SockAddrStorage};
    use std::ffi::{CStr, CString};

    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = CString::new(host).map_err(|error| ClientError::DnsFailed(error.to_string()))?;
    let service = CString::new(port.to_string()).expect("numeric port has no NUL");
    // Let the OS handle literals too, including NAT64 synthesis where supported.
    // Explicit flags also avoid Darwin's implicit AI_ADDRCONFIG for zero flags.
    let hints = libc::addrinfo {
        ai_flags: libc::AI_NUMERICSERV,
        ai_family: libc::AF_UNSPEC,
        ai_socktype: libc::SOCK_DGRAM,
        // SAFETY: remaining addrinfo fields accept zero/null for lookup hints.
        ..unsafe { std::mem::zeroed() }
    };
    let mut result = std::ptr::null_mut();
    // SAFETY: strings and hints stay live; getaddrinfo initializes result on success.
    let status = unsafe { libc::getaddrinfo(host.as_ptr(), service.as_ptr(), &hints, &mut result) };
    if status != 0 {
        // SAFETY: gai_strerror returns a static NUL-terminated error description.
        let error = unsafe { CStr::from_ptr(libc::gai_strerror(status)) };
        return Err(ClientError::DnsFailed(error.to_string_lossy().into_owned()));
    }

    let mut candidates = Vec::new();
    let mut cursor = result;
    while !cursor.is_null() {
        // SAFETY: the list and its sockaddr allocations remain live until freeaddrinfo.
        let info = unsafe { &*cursor };
        let mut storage = SockAddrStorage::zeroed();
        if !info.ai_addr.is_null() && info.ai_addrlen <= storage.size_of() {
            // SAFETY: getaddrinfo supplies a valid sockaddr and its matching length;
            // the separate, zeroed destination is large enough for the copy.
            let address = unsafe {
                std::ptr::copy_nonoverlapping(
                    info.ai_addr.cast::<u8>(),
                    (&raw mut storage).cast::<u8>(),
                    info.ai_addrlen as usize,
                );
                SockAddr::new(storage, info.ai_addrlen)
            };
            if let Some(address) = address.as_socket()
                && !candidates.contains(&address)
            {
                candidates.push(address);
            }
        }
        cursor = info.ai_next;
    }
    // SAFETY: result is the successful getaddrinfo allocation and is freed once.
    unsafe { libc::freeaddrinfo(result) };
    if candidates.is_empty() {
        return Err(ClientError::DnsFailed("no addresses".to_string()));
    }
    candidates.sort_by_key(SocketAddr::is_ipv4);
    Ok(candidates)
}

pub(super) async fn resolve_candidates_async(
    hosts: &[String],
    port: u16,
) -> Result<Vec<SocketAddr>, ClientError> {
    let mut candidates: Vec<SocketAddr> = Vec::new();
    let mut last_error = ClientError::DnsFailed("no addresses".to_string());
    for host in hosts {
        let lookup = tokio::time::timeout(Duration::from_secs(DNS_TIMEOUT_SECS), async {
            let host = host.clone();
            tokio::task::spawn_blocking(move || resolve_server_candidates(&host, port))
                .await
                .unwrap_or_else(|error| Err(ClientError::InternalError(error.to_string())))
        })
        .await;
        match lookup {
            Ok(Ok(addrs)) => {
                for addr in addrs {
                    if !candidates.contains(&addr) {
                        candidates.push(addr);
                    }
                }
            }
            Ok(Err(e)) => {
                warn!("Resolving {host} failed: {e}");
                last_error = e;
            }
            Err(_) => {
                warn!("Resolving {host} timed out");
                last_error = ClientError::DnsFailed("timeout".to_string());
            }
        }
    }
    if candidates.is_empty() {
        return Err(last_error);
    }
    // Address-family preference belongs to the client, not platform glue.
    candidates.sort_by_key(SocketAddr::is_ipv4);
    Ok(candidates)
}

pub(super) struct HandshakeTransport {
    pub(super) socket: Arc<UdpSocket>,
    pub(super) crypto: Arc<CryptoCore>,
    pub(super) remote_addr: SocketAddr,
    pub(super) response: HandshakeResponse,
    pub(super) peer_key: Option<PeerKeyPair>,
    pub(super) peer_socket: Option<PeerSocket>,
}

pub(super) type HandshakeAttempts =
    JoinSet<(usize, SocketAddr, Result<HandshakeTransport, ClientError>)>;

impl ClientInner {
    pub(super) async fn resolve_transport(&self) -> Result<Option<TransportPath>, ClientError> {
        if !self.config.managed_transport {
            return Ok(None);
        }
        let callbacks = self.callbacks.clone();
        let resolving = self.resolving_transport.clone();
        let worker = tokio::task::spawn_blocking(move || {
            if resolving.swap(true, Ordering::AcqRel) {
                return Err(ClientError::DnsFailed(
                    "platform resolution still pending".into(),
                ));
            }
            struct Resolution(Arc<AtomicBool>);
            impl Drop for Resolution {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            let _resolution = Resolution(resolving);
            callbacks.resolve_transport().unwrap_or_else(|| {
                Err(ClientError::DnsFailed(
                    "physical network unavailable".into(),
                ))
            })
        });
        tokio::time::timeout(Duration::from_secs(DNS_TIMEOUT_SECS), worker)
            .await
            .map_err(|_| ClientError::DnsFailed("platform resolution timed out".into()))?
            .map_err(|error| ClientError::DnsFailed(error.to_string()))?
            .map(Some)
    }

    /// Resolve every configured host and concatenate the addresses in
    /// preference order, deduplicated. Hosts are usually IP literals (the
    /// platform resolves before the tunnel comes up); a lookup failure for
    /// one host does not discard the others.
    pub(super) async fn resolve_candidates(&self) -> Result<Vec<SocketAddr>, ClientError> {
        if let Some(addresses) = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .routed_candidates
            .clone()
        {
            return Ok(addresses);
        }
        resolve_candidates_async(&self.config.hosts, self.config.port).await
    }

    /// Race the candidates Happy-Eyeballs style: each attempt starts
    /// HANDSHAKE_RACE_STAGGER_MS after the previous one and the first
    /// completed handshake wins. Losing attempts are aborted during the
    /// handshake phase — before they have sent a single encrypted packet —
    /// so the supernode never promotes (and therefore never evicts) a
    /// losing session. When every attempt fails, the most preferred
    /// candidate's error is returned.
    pub(super) async fn race_handshakes(
        self: &Arc<Self>,
        attempts: &mut HandshakeAttempts,
        candidates: Vec<SocketAddr>,
        prepare_socket: Option<PeerSocketSetup>,
    ) -> Result<HandshakeTransport, ClientError> {
        let mut errors: Vec<Option<ClientError>> = (0..candidates.len()).map(|_| None).collect();
        for (index, addr) in candidates.into_iter().enumerate() {
            let inner = Arc::clone(self);
            let prepare_socket = prepare_socket.clone();
            attempts.spawn(async move {
                if index > 0 {
                    sleep(Duration::from_millis(
                        HANDSHAKE_RACE_STAGGER_MS * index as u64,
                    ))
                    .await;
                }
                (
                    index,
                    addr,
                    inner.handshake_attempt(addr, prepare_socket.as_ref()).await,
                )
            });
        }
        while let Some(joined) = attempts.join_next().await {
            let (index, remote_addr, result) = match joined {
                Ok(v) => v,
                // A panicked attempt must not take down the whole race.
                Err(e) => {
                    warn!("Handshake attempt task failed: {e}");
                    continue;
                }
            };
            match result {
                Ok(winner) => {
                    attempts.shutdown().await;
                    return Ok(winner);
                }
                Err(e) => {
                    warn!("Handshake attempt #{index} to {remote_addr} failed: {e}");
                    errors[index] = Some(e);
                }
            }
        }
        Err(errors
            .into_iter()
            .flatten()
            .next()
            .unwrap_or_else(|| ClientError::HandshakeFailed("all candidates failed".to_string())))
    }

    /// One racing attempt: bind a socket matching the address family and
    /// run the full SPAKE2/X25519 handshake against a single candidate.
    /// Cancellation-safe: the attempt owns no shared state, so aborting it
    /// mid-handshake is a plain drop of its socket.
    async fn handshake_attempt(
        &self,
        remote_addr: SocketAddr,
        prepare_socket: Option<&PeerSocketSetup>,
    ) -> Result<HandshakeTransport, ClientError> {
        info!("Connecting to {remote_addr}");

        let (private_key, public_key) =
            create_ecdh_keypair().map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;
        let public_key_bytes = public_key.as_ref().to_vec();

        let bind_addr: SocketAddr = if remote_addr.is_ipv6() {
            "[::]:0".parse().unwrap()
        } else {
            "0.0.0.0:0".parse().unwrap()
        };
        let socket = UdpSocket::bind(bind_addr)
            .await
            .map_err(|e| ClientError::BindFailed(e.to_string()))?;
        configure_udp_receive_buffer(&socket);

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            if let Some(protect) = &self.config.socket_protect
                && !protect(socket.as_raw_fd())
            {
                return Err(ClientError::ProtectFailed);
            }
        }

        #[cfg(unix)]
        let peer_socket = {
            use std::os::unix::io::AsRawFd;
            let setup = prepare_socket.or(self.config.peer_socket_setup.as_ref());
            let prepared = setup.and_then(|setup| {
                setup(socket.as_raw_fd(), remote_addr, socket.local_addr().ok()?)
            });
            if prepare_socket.is_some() && prepared.is_none() {
                return Err(ClientError::BindFailed(
                    "could not bind to the resolved physical network".into(),
                ));
            }
            prepared
        };
        #[cfg(not(unix))]
        let peer_socket = None;

        let socket = Arc::new(socket);
        let mut recv_buf = vec![0u8; 65535];

        // SPAKE2 authenticates the shared password without putting any
        // password-derived verifier on the wire: a passive observer cannot
        // verify password guesses offline, and an active attacker gets one
        // guess per handshake.
        let (pake_state, pake_message) =
            pake::start_client(self.config.password.as_bytes(), &self.config.id.0);

        let peer_key = if peer_socket.is_some() {
            match PeerKeyPair::generate() {
                Ok(key) => Some(key),
                Err(error) => {
                    warn!("Could not enable peer discovery for this session: {error}");
                    None
                }
            }
        } else {
            None
        };
        let handshake_buf = protocol::build_handshake_request(
            &self.config.id,
            &pake_message,
            &self.algorithms,
            &public_key_bytes,
            current_ts_secs(),
            &self.config.device_name,
            &self.config.platform,
            peer_key.as_ref().map(|key| {
                (
                    key.public,
                    peer_socket
                        .as_ref()
                        .and_then(|s| s.lan_endpoint.map(Into::into)),
                )
            }),
        )
        .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;

        socket
            .send_to(handshake_buf.as_ref(), remote_addr)
            .await
            .map_err(|e| ClientError::IoError(e.to_string()))?;

        // Wait for the handshake response, ignoring packets from other
        // senders and duplicate/stray packets from the server itself.
        let len = tokio::time::timeout(Duration::from_secs(HANDSHAKE_TIMEOUT_SECS), async {
            loop {
                let (len, from) = socket
                    .recv_from(&mut recv_buf)
                    .await
                    .map_err(|e| ClientError::IoError(e.to_string()))?;
                if from == remote_addr && len > 0 && recv_buf[0] == protocol::INIT {
                    break Ok::<usize, ClientError>(len);
                }
                debug!("Ignoring handshake-phase packet from {from}");
            }
        })
        .await
        .map_err(|_| ClientError::HandshakeFailed("handshake response timeout".to_string()))??;

        recv_buf.truncate(len);

        let handshake = protocol::parse_handshake(&recv_buf[1..])
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;

        let response = match handshake {
            Handshake::Response(r) => r,
            Handshake::Request(_) => {
                return Err(ClientError::HandshakeFailed(
                    "received request instead of response".to_string(),
                ));
            }
        };

        // The server's confirmation MAC proves it holds the same password
        // (and that the response was not tampered with) before we send any
        // traffic.
        let pake_key = pake_state
            .finish(&response.pake_message)
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;
        protocol::verify_response_confirm(&response, &pake_key, &handshake_buf.as_ref()[1..])
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;

        // Freshness + binding: the timestamp must be near our clock, and
        // the response must echo this attempt's ephemeral public key, so
        // captured responses cannot be replayed into a later session.
        protocol::check_handshake_ts(response.timestamp, current_ts_secs())
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?;
        if response.request_public_key != public_key_bytes {
            return Err(ClientError::HandshakeFailed(
                "response not bound to this handshake request".to_string(),
            ));
        }

        let algorithm_type = response.algorithm.algorithm_type;

        // The session key is bound to the PAKE exchange via the HKDF salt.
        let crypto = Arc::new(
            CryptoCore::new(
                private_key,
                &algorithm_type,
                &response.public_key_data,
                Role::Initiator,
                &pake_key,
            )
            .map_err(|e| ClientError::HandshakeFailed(e.to_string()))?,
        );

        Ok(HandshakeTransport {
            socket,
            crypto,
            remote_addr,
            response,
            peer_key,
            peer_socket,
        })
    }
}

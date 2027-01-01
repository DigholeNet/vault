// SPDX-License-Identifier: MIT
use super::protocol::{Command, Profile, Reply, VERSION};
use crate::{network, session};
use anyhow::Result;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{sync::watch, task::JoinHandle};
use vault_core::PeerId;

struct Worker {
    session_id: u32,
    cancel: Arc<AtomicBool>,
    status: watch::Receiver<session::Status>,
    task: JoinHandle<Result<()>>,
}

#[derive(Default)]
pub(super) struct Controller {
    generation: PeerId,
    cleanup_pending: bool,
    startup: Option<std::time::Instant>,
    worker: Option<Worker>,
    failure_stage: Option<&'static str>,
}

impl Controller {
    pub(super) fn new() -> Self {
        let mut controller = Self {
            startup: Some(std::time::Instant::now()),
            ..Default::default()
        };
        controller.recover();
        controller
    }

    pub(super) async fn maintain(&mut self) {
        self.reap().await;
        if self.cleanup_pending {
            self.recover();
        }
    }

    pub(super) async fn shutdown(self) -> Result<()> {
        if let Some(worker) = self.worker {
            worker.cancel.store(true, Ordering::Release);
            worker.task.await??;
        }
        Ok(())
    }

    fn recover(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let settled = self
            .startup
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(10));
        self.cleanup_pending = match network::recover_idle(settled) {
            Ok(()) => false,
            Err(error) => {
                tracing::error!("Network recovery incomplete: {error:#}");
                true
            }
        };
        if !self.cleanup_pending && self.failure_stage == Some("cleanup") {
            self.failure_stage = None;
        }
    }

    pub(super) fn logoff(&mut self, id: u32) {
        if self.worker.as_ref().is_some_and(|w| w.session_id == id) {
            tracing::info!("Controller session logged off");
            self.handle(
                id,
                Command::Disconnect {
                    generation: self.generation.to_string(),
                },
            );
        }
    }

    pub(super) async fn reap(&mut self) {
        if self.worker.as_ref().is_some_and(|w| w.task.is_finished())
            && let Some(worker) = self.worker.take()
        {
            self.failure_stage = match worker.task.await {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(session::failure_stage(&error)),
                Err(_) => Some("worker"),
            };
            self.generation = PeerId::default();
            if self.failure_stage == Some("cleanup") || self.failure_stage == Some("worker") {
                self.cleanup_pending = true;
            }
            if let Some(stage) = self.failure_stage {
                tracing::error!("VPN session ended, failure stage: {stage}");
            } else {
                tracing::info!("VPN session ended normally");
            }
        }
    }

    fn start(
        &mut self,
        session_id: u32,
        settings: Profile,
        id: String,
    ) -> Result<(), &'static str> {
        if self.worker.is_some() {
            return Err("busy");
        }
        if self.cleanup_pending {
            return Err("cleanup");
        }
        let settings = settings.validate()?;
        let id = id.parse::<PeerId>().map_err(|_| "configuration")?;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (tx, status) = watch::channel(session::Status::default());
        let task = tokio::task::spawn_blocking(move || session::run(settings, id, stop, tx));
        self.generation = PeerId::default();
        self.worker = Some(Worker {
            session_id,
            cancel,
            status,
            task,
        });
        self.failure_stage = None;
        Ok(())
    }

    pub(super) fn handle(&mut self, caller: u32, command: Command) -> Reply {
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.session_id != caller)
        {
            return Reply::denied("session");
        }
        let mut peer_id = None;
        let mut error = None;
        let mut logs = None;
        if let Command::Connect { generation, .. }
        | Command::Disconnect { generation }
        | Command::RetryCleanup { generation } = &command
            && generation != &self.generation.to_string()
        {
            return self.reply(Some("stale"), None, None);
        }
        match command {
            Command::GetStatus {} => {}
            Command::GetLogs {} => match vault_core::logger::shared::read() {
                Ok(text) => logs = Some(text),
                Err(_) => error = Some("logs"),
            },
            Command::ClearLogs {} => {
                if vault_core::logger::shared::clear().is_err() {
                    error = Some("logs");
                }
            }
            Command::CreatePeerId {} => peer_id = Some(PeerId::default().to_string()),
            Command::RetryCleanup { .. } => {
                if self.worker.is_some() {
                    error = Some("busy");
                } else if self.cleanup_pending {
                    self.recover();
                }
            }
            Command::Disconnect { .. } => {
                if let Some(worker) = &self.worker {
                    tracing::info!("Disconnect requested");
                    worker.cancel.store(true, Ordering::Release);
                }
                self.failure_stage = None;
            }
            Command::Validate { profile } => {
                error = profile.validate().err();
                return self.reply(error, None, None);
            }
            Command::Connect {
                profile, peer_id, ..
            } => {
                error = self.start(caller, profile, peer_id).err();
                if let Some(field) = error {
                    tracing::warn!("Connection request rejected: {field}");
                }
            }
        }
        self.reply(
            error.or(self.failure_stage.map(|_| "connection")),
            peer_id,
            logs,
        )
    }

    fn reply(
        &self,
        error: Option<&'static str>,
        peer_id: Option<String>,
        logs: Option<String>,
    ) -> Reply {
        Reply {
            version: VERSION,
            generation: self.generation.to_string(),
            cleanup_pending: self.cleanup_pending,
            logs,
            running: self.worker.is_some(),
            stopping: self
                .worker
                .as_ref()
                .is_some_and(|w| w.cancel.load(Ordering::Acquire)),
            status: self
                .worker
                .as_ref()
                .map(|w| w.status.borrow().clone())
                .unwrap_or_default(),
            error,
            failure_stage: self.failure_stage,
            peer_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_logs() {
        use vault_core::logger::shared;
        let dir = std::env::temp_dir().join(format!("vault-log-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        shared::set_path(dir.join("vault.ne.log").to_str().unwrap());
        shared::append("INFO first session");
        shared::rotate_for_new_session().unwrap();
        shared::append("WARN second session");
        let mut controller = Controller::default();
        let get = || serde_json::from_str::<Command>(r#"{"command":"getLogs"}"#).unwrap();
        let logs = controller.handle(42, get()).logs.unwrap();
        assert!(logs.contains("first session") && logs.contains("second session"));
        assert!(controller.handle(42, Command::GetStatus {}).logs.is_none());
        assert!(
            serde_json::from_str::<Command>(r#"{"command":"clearLogs","path":"other"}"#).is_err()
        );
        let clear = serde_json::from_str::<Command>(r#"{"command":"clearLogs"}"#).unwrap();
        assert!(controller.handle(42, clear).error.is_none());
        assert_eq!(controller.handle(42, get()).logs.as_deref(), Some(""));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn active_controller() -> (Controller, Arc<AtomicBool>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let controller = Controller {
            worker: Some(Worker {
                session_id: 42,
                cancel: cancel.clone(),
                status: watch::channel(session::Status::default()).1,
                task: tokio::spawn(async { Ok(()) }),
            }),
            ..Default::default()
        };
        (controller, cancel)
    }

    #[tokio::test]
    async fn foreign_session() {
        let (mut controller, cancel) = active_controller();
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/ipc-v2.json")).unwrap();
        for command in [
            Command::GetStatus {},
            Command::GetLogs {},
            Command::ClearLogs {},
            Command::CreatePeerId {},
            serde_json::from_value(valid_profile()).unwrap(),
            serde_json::from_value(cases["connect"]["body"].clone()).unwrap(),
            Command::RetryCleanup {
                generation: controller.generation.to_string(),
            },
            Command::Disconnect {
                generation: controller.generation.to_string(),
            },
        ] {
            let reply = controller.handle(8, command);
            assert_eq!(reply.error, Some("session"));
            assert!(reply.generation.is_empty() && reply.logs.is_none() && !reply.running);
        }
        assert!(!cancel.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn stale_disconnect() {
        let (mut controller, cancel) = active_controller();
        let stale = controller.handle(
            42,
            Command::Disconnect {
                generation: PeerId::default().to_string(),
            },
        );
        assert_eq!(stale.error, Some("stale"));
        assert!(!cancel.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn stalled_pipe() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for partial in [true, false] {
            let (mut controller, cancel) = active_controller();
            let (tx, mut logoffs) = tokio::sync::mpsc::unbounded_channel();
            let (mut client, mut server) = tokio::io::duplex(1024);
            let exchange = super::super::transfer(&mut server, &mut controller, &mut logoffs, 42);
            let client_io = async {
                tx.send(8).unwrap();
                let request = br#"{"command":"getStatus"}"#;
                client.write_u32_le(request.len() as u32).await.unwrap();
                if !partial {
                    client.write_all(request).await.unwrap();
                    let size = client.read_u32_le().await.unwrap();
                    let mut reply = vec![0; size as usize];
                    client.read_exact(&mut reply).await.unwrap();
                }
                assert!(!cancel.load(Ordering::Acquire));
                tx.send(42).unwrap();
            };
            tokio::time::timeout(Duration::from_secs(1), async {
                let (result, ()) = tokio::join!(exchange, client_io);
                assert!(result.is_err());
            })
            .await
            .unwrap();
            assert!(cancel.load(Ordering::Acquire));
        }
    }

    #[tokio::test]
    async fn owner_logoff() {
        let (mut controller, cancel) = active_controller();
        controller.logoff(8);
        assert!(!cancel.load(Ordering::Acquire));
        controller.logoff(42);
        assert!(controller.handle(42, Command::GetStatus {}).stopping);
        assert!(cancel.load(Ordering::Acquire));
    }

    #[test]
    fn validate_without_connect() {
        let mut controller = Controller {
            failure_stage: Some("timeout"),
            ..Default::default()
        };
        let input = valid_profile();
        let reply = controller.handle(42, serde_json::from_value(input).unwrap());
        assert!(!reply.running && reply.error.is_none());
        assert_eq!(controller.failure_stage, Some("timeout"));
        assert!(!serde_json::to_string(&reply).unwrap().contains("secret"));
    }

    fn valid_profile() -> serde_json::Value {
        serde_json::json!({"command":"validate","profile":{"host":"[2001:db8::1]",
            "port":"9527","password":"secret","dnsIpv4":"192.0.2.1","dnsIpv6":"2001:db8::2","mtu":"1280"}})
    }

    #[test]
    fn validation_parity() {
        let mut controller = Controller::default();
        let input = valid_profile();
        let id = controller
            .handle(42, Command::CreatePeerId {})
            .peer_id
            .unwrap();
        for (field, value) in [
            ("host", ""),
            ("port", "0"),
            ("port", "65536"),
            ("password", ""),
            ("dnsIpv4", "::1"),
            ("dnsIpv6", "127.0.0.1"),
            ("mtu", "1200"),
            ("mtu", "9000"),
        ] {
            let mut invalid = input.clone();
            invalid["profile"][field] = value.into();
            let result = controller.handle(42, serde_json::from_value(invalid.clone()).unwrap());
            assert_eq!(result.error, Some(field));
            invalid["command"] = "connect".into();
            invalid["generation"] = controller.generation.to_string().into();
            invalid["peerId"] = id.clone().into();
            let reply = controller.handle(42, serde_json::from_value(invalid).unwrap());
            assert_eq!(reply.error, result.error, "{field}={value:?}");
            assert!(!reply.running);
            assert!(!serde_json::to_string(&reply).unwrap().contains("secret"));
            assert!(controller.worker.is_none());
        }
    }

    #[test]
    fn cleanup_blocks_connect() {
        let mut controller = Controller {
            cleanup_pending: true,
            ..Default::default()
        };
        let mut request = serde_json::json!({"command":"connect","generation":"old","profile":valid_profile()["profile"],"peerId":PeerId::default().to_string()});
        let stale = controller.handle(42, serde_json::from_value(request.clone()).unwrap());
        assert_eq!(stale.error, Some("stale"));
        request["generation"] = stale.generation.into();
        let blocked = controller.handle(42, serde_json::from_value(request).unwrap());
        assert_eq!(blocked.error, Some("cleanup"));
        assert!(blocked.cleanup_pending && !blocked.running);
    }

    #[test]
    fn stale_cleanup() {
        let mut controller = Controller {
            cleanup_pending: true,
            ..Default::default()
        };
        let reply = controller.handle(
            42,
            Command::RetryCleanup {
                generation: "old".into(),
            },
        );
        assert_eq!(reply.error, Some("stale"));
        assert!(reply.cleanup_pending);
    }

    #[test]
    fn unknown_fields() {
        assert!(serde_json::from_str::<Command>(r#"{"command":"getStatus","unknown":1}"#).is_err());
    }

    #[test]
    fn idle_disconnect() {
        let mut controller = Controller::default();
        assert!(
            !controller
                .handle(
                    42,
                    Command::Disconnect {
                        generation: controller.generation.to_string()
                    }
                )
                .running
        );
    }
}

// SPDX-License-Identifier: MIT
//! One local request and one response per connection. A dropped UI never owns the VPN.
use crate::app;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io, ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::{Notify, watch},
    task::JoinHandle,
    time::timeout,
};
use vault_core::{
    PeerId,
    settings::{EdgeSettings, SettingsField},
};
use windows_sys::Win32::{
    Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED, LocalFree},
    Security::{Authorization::*, SECURITY_ATTRIBUTES},
};

const PIPE: &str = r"\\.\pipe\Vault.Control.v1";
const LIMIT: usize = 8192;

pub fn open(sid: &str) -> Result<NamedPipeServer> {
    ensure!(
        sid.starts_with("S-1-") && sid[4..].bytes().all(|c| c.is_ascii_digit() || c == b'-'),
        "invalid owner"
    );
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{sid})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = ptr::null_mut();
    // SAFETY: NUL-terminated SDDL, descriptor allocated by Windows, retained
    // until CreateNamedPipe returns. Never fall back to a default ACL.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let mut attr = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = ServerOptions::new()
            .first_pipe_instance(true)
            .max_instances(1)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(PIPE, ptr::from_mut(&mut attr).cast());
        LocalFree(descriptor);
        Ok(result?)
    }
}

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "camelCase", deny_unknown_fields)]
enum Command {
    GetStatus {},
    GetLogs {},
    ClearLogs {},
    CreatePeerId {},
    Connect {
        host: String,
        port: String,
        password: String,
        #[serde(default, rename = "dnsIpv4")]
        dns_ipv4: String,
        #[serde(default, rename = "dnsIpv6")]
        dns_ipv6: String,
        #[serde(default)]
        mtu: String,
        #[serde(rename = "peerId")]
        peer_id: String,
    },
    Disconnect {},
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    version: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    logs: Option<String>,
    running: bool,
    stopping: bool,
    error: Option<&'static str>,
    peer_id: Option<String>,
    failure_stage: Option<&'static str>,
    #[serde(flatten)]
    status: app::Status,
}

struct Worker {
    cancel: Arc<AtomicBool>,
    status: watch::Receiver<app::Status>,
    task: JoinHandle<Result<()>>,
}

#[derive(Default)]
struct Controller {
    worker: Option<Worker>,
    failure_stage: Option<&'static str>,
}

impl Controller {
    async fn reap(&mut self) {
        if self.worker.as_ref().is_some_and(|w| w.task.is_finished())
            && let Some(worker) = self.worker.take()
        {
            self.failure_stage = match worker.task.await {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(app::failure_stage(&error)),
                Err(_) => Some("worker"),
            };
            if let Some(stage) = self.failure_stage {
                tracing::error!("VPN session ended, failure stage: {stage}");
            } else {
                tracing::info!("VPN session ended normally");
            }
        }
    }

    fn start(&mut self, settings: EdgeSettings, id: String) -> Result<(), &'static str> {
        if self.worker.is_some() {
            return Err("busy");
        }
        let settings = settings.validate().map_err(|field| match field {
            SettingsField::Host => "host",
            SettingsField::Port => "port",
            SettingsField::Password => "password",
            SettingsField::DnsIpv4 => "dnsIpv4",
            SettingsField::DnsIpv6 => "dnsIpv6",
            SettingsField::Mtu => "mtu",
            _ => "configuration",
        })?;
        let id = id.parse::<PeerId>().map_err(|_| "configuration")?;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (tx, status) = watch::channel(app::Status::default());
        let task = tokio::task::spawn_blocking(move || app::run(settings, id, stop, tx));
        self.worker = Some(Worker {
            cancel,
            status,
            task,
        });
        self.failure_stage = None;
        Ok(())
    }

    fn handle(&mut self, command: Command) -> Reply {
        let mut peer_id = None;
        let mut error = None;
        let mut logs = None;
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
            Command::Disconnect {} => {
                if let Some(worker) = &self.worker {
                    tracing::info!("Disconnect requested");
                    worker.cancel.store(true, Ordering::Release);
                }
                self.failure_stage = None;
            }
            Command::Connect {
                host,
                port,
                password,
                dns_ipv4,
                dns_ipv6,
                mtu,
                peer_id: id,
            } => {
                tracing::info!("Connect requested, validating tunnel settings");
                error = self
                    .start(
                        EdgeSettings {
                            host,
                            port,
                            password,
                            dns_ipv4,
                            dns_ipv6,
                            mtu,
                            ..Default::default()
                        },
                        id,
                    )
                    .err();
                if let Some(field) = error {
                    tracing::warn!("Connection request rejected: {field}");
                }
            }
        }
        Reply {
            version: 1,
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
            error: error.or(self.failure_stage.map(|_| "connection")),
            failure_stage: self.failure_stage,
            peer_id,
        }
    }
}

async fn exchange(pipe: &mut NamedPipeServer, controller: &mut Controller) -> Result<()> {
    let size = pipe.read_u32_le().await? as usize;
    ensure!((1..=LIMIT).contains(&size), "invalid frame");
    let mut data = vec![0; size];
    pipe.read_exact(&mut data).await?;
    let parsed = serde_json::from_slice(&data);
    data.fill(0);
    let reply = serde_json::to_vec(&controller.handle(parsed?))?;
    pipe.write_u32_le(reply.len() as u32).await?;
    pipe.write_all(&reply).await?;
    // DisconnectNamedPipe discards unread bytes. Wait for the reader's acknowledgement.
    pipe.read_u8().await?;
    Ok(())
}

pub async fn serve(
    mut pipe: NamedPipeServer,
    stop: &Notify,
    stopping: impl FnOnce(),
) -> Result<()> {
    let mut controller = Controller::default();
    let result = loop {
        let accepted = tokio::select! {
            biased;
            _ = stop.notified() => break Ok(()),
            result = pipe.connect() => result,
        };
        match accepted {
            Ok(()) => {
                controller.reap().await;
                tokio::select! {
                    _ = stop.notified() => break Ok(()),
                    _ = timeout(Duration::from_secs(3), exchange(&mut pipe, &mut controller)) => (),
                }
            }
            // The UI may have closed between opening the pipe and ConnectNamedPipe.
            Err(e) if matches!(e.raw_os_error(), Some(code) if code == ERROR_NO_DATA as i32 || code == ERROR_BROKEN_PIPE as i32) =>
                {}
            Err(e) => break Err(e.into()),
        }
        if let Err(error) = pipe.disconnect()
            && error.raw_os_error() != Some(ERROR_PIPE_NOT_CONNECTED as i32)
        {
            break Err(error.into());
        }
    };
    stopping();
    drop(pipe);
    if let Some(worker) = controller.worker {
        worker.cancel.store(true, Ordering::Release);
        worker.task.await??;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_commands_use_the_fixed_service_store() {
        use vault_core::logger::shared;
        let dir = std::env::temp_dir().join(format!("vault-log-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        shared::set_path(dir.join("vault.ne.log").to_str().unwrap());
        shared::append("INFO first session");
        shared::rotate_for_new_session().unwrap();
        shared::append("WARN second session");
        let mut controller = Controller::default();
        let get = || serde_json::from_str::<Command>(r#"{"command":"getLogs"}"#).unwrap();
        let logs = controller.handle(get()).logs.unwrap();
        assert!(logs.contains("first session") && logs.contains("second session"));
        assert!(controller.handle(Command::GetStatus {}).logs.is_none());
        assert!(
            serde_json::from_str::<Command>(r#"{"command":"clearLogs","path":"other"}"#).is_err()
        );
        let clear = serde_json::from_str::<Command>(r#"{"command":"clearLogs"}"#).unwrap();
        assert!(controller.handle(clear).error.is_none());
        assert_eq!(controller.handle(get()).logs.as_deref(), Some(""));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn protocol() {
        let mut controller = Controller::default();
        let id = controller.handle(Command::CreatePeerId {}).peer_id.unwrap();
        let command = serde_json::from_value(serde_json::json!({
            "command":"connect","host":"::1","port":"0","password":"hidden","peerId":id
        }))
        .unwrap();
        let reply = controller.handle(command);
        assert_eq!(reply.error, Some("port"));
        for (key, value) in [
            ("dnsIpv4", "::1"),
            ("dnsIpv6", "127.0.0.1"),
            ("mtu", "9000"),
        ] {
            let cmd = serde_json::from_value(serde_json::json!({
                "command":"connect","host":"::1","port":"9527","password":"hidden",
                "peerId":id, (key):value
            }))
            .unwrap();
            assert_eq!(controller.handle(cmd).error, Some(key));
        }
        assert!(!reply.running);
        assert!(!serde_json::to_string(&reply).unwrap().contains("hidden"));
        assert!(serde_json::from_str::<Command>(r#"{"command":"getStatus","unknown":1}"#).is_err());
        assert!(!controller.handle(Command::Disconnect {}).running);
    }
}

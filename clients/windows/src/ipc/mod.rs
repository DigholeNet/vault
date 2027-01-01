// SPDX-License-Identifier: MIT
//! One local request and one response per connection. A dropped UI never owns the VPN.
use anyhow::{Result, ensure};
use std::{io, os::windows::io::AsRawHandle, ptr, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::Notify,
    time::timeout,
};
use windows_sys::Win32::{
    Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED, LocalFree},
    Security::{Authorization::*, SECURITY_ATTRIBUTES},
};
use zeroize::Zeroizing;

mod controller;
mod protocol;
use controller::Controller;
use protocol::Reply;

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

async fn exchange(
    pipe: &mut NamedPipeServer,
    controller: &mut Controller,
    logoffs: &mut tokio::sync::mpsc::UnboundedReceiver<u32>,
) -> Result<()> {
    let mut caller = 0;
    // SAFETY: query the connected pipe on every request, including reads.
    ensure!(
        unsafe {
            windows_sys::Win32::System::Pipes::GetNamedPipeClientSessionId(
                pipe.as_raw_handle(),
                &mut caller,
            )
        } != 0
            && caller != 0,
        "client session unavailable"
    );
    transfer(pipe, controller, logoffs, caller).await
}

async fn transfer(
    pipe: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
    controller: &mut Controller,
    logoffs: &mut tokio::sync::mpsc::UnboundedReceiver<u32>,
    caller: u32,
) -> Result<()> {
    let read = async {
        let size = pipe.read_u32_le().await? as usize;
        ensure!((1..=LIMIT).contains(&size), "invalid frame");
        let mut data = Zeroizing::new(vec![0; size]);
        pipe.read_exact(&mut data).await?;
        Ok(protocol::decode(&data))
    };
    let parsed = with_logoff(read, controller, logoffs, caller).await?;
    let response = match parsed {
        Ok(command) => controller.handle(caller, command),
        Err(code) => Reply::denied(code),
    };
    let reply = serde_json::to_vec(&response)?;
    let write = async {
        pipe.write_u32_le(reply.len() as u32).await?;
        pipe.write_all(&reply).await?;
        // DisconnectNamedPipe discards unread bytes. Wait for the reader's acknowledgement.
        pipe.read_u8().await?;
        Ok(())
    };
    with_logoff(write, controller, logoffs, caller).await
}

// A partial frame or a missing acknowledgement must not delay owner sign-out.
async fn with_logoff<T>(
    io: impl Future<Output = Result<T>>,
    controller: &mut Controller,
    logoffs: &mut tokio::sync::mpsc::UnboundedReceiver<u32>,
    caller: u32,
) -> Result<T> {
    tokio::pin!(io);
    loop {
        tokio::select! {
            biased;
            Some(id) = logoffs.recv() => {
                controller.logoff(id);
                ensure!(id != caller, "caller signed out");
            }
            result = &mut io => return result,
        }
    }
}

pub async fn serve(
    mut pipe: NamedPipeServer,
    stop: &Notify,
    mut logoffs: tokio::sync::mpsc::UnboundedReceiver<u32>,
    stopping: impl FnOnce(),
) -> Result<()> {
    let mut controller = Controller::new();
    let mut maintenance = tokio::time::interval(Duration::from_secs(5));
    maintenance.tick().await;
    let result = loop {
        let accepted = tokio::select! {
            biased;
            _ = stop.notified() => break Ok(()),
            _ = maintenance.tick() => {
                controller.maintain().await;
                continue;
            }
            Some(id) = logoffs.recv() => {
                controller.logoff(id);
                continue;
            }
            result = pipe.connect() => result,
        };
        match accepted {
            Ok(()) => {
                controller.reap().await;
                tokio::select! {
                    biased;
                    _ = stop.notified() => break Ok(()),
                    // Leave enough time for a waiting UI to acquire this single pipe.
                    _ = timeout(Duration::from_secs(2), exchange(&mut pipe, &mut controller, &mut logoffs)) => (),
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
    controller.shutdown().await?;
    result
}

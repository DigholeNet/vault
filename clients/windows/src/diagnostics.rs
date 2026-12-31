// SPDX-License-Identifier: MIT
//! Runs in Vault.exe, so application checks use the user's network context.
//! All scheduling, deadlines, probes and result classification belong to core.
#![cfg(windows)]
mod logs;
use std::{
    ffi::CStr,
    io,
    os::raw::c_char,
    time::{Duration, Instant},
};
use vault_core::diagnostics::{
    Config, Engine, Scope,
    transport::{self, Cancellation, NetworkBinding, SocketHandle},
};
use windows_sys::Win32::Networking::WinSock::*;

#[derive(serde::Deserialize)]
struct Input {
    #[serde(flatten)]
    config: Config,
    interface: Option<u32>,
}

struct Interface(u32);
impl NetworkBinding for Interface {
    fn bind(&self, fd: SocketHandle, ipv6: bool) -> io::Result<()> {
        let (level, option, index) = if ipv6 {
            (IPPROTO_IPV6, IPV6_UNICAST_IF, self.0)
        } else {
            (IPPROTO_IP, IP_UNICAST_IF, self.0.to_be())
        };
        // SAFETY: core lends a live socket and Winsock copies the DWORD.
        unsafe {
            if setsockopt(fd as _, level, option, (&index as *const u32).cast(), 4) == SOCKET_ERROR
            {
                return Err(io::Error::from_raw_os_error(WSAGetLastError()));
            }
        }
        Ok(())
    }
}

type Progress = extern "C" fn(*const u8, usize);
fn run(input: Input, cancel: &Cancellation, progress: Progress) -> Result<(), ()> {
    let tunnel = input.config.tunnel_ipv4.is_some() || input.config.tunnel_ipv6.is_some();
    let interface = input.interface.filter(|i| *i != 0).map(Interface);
    if tunnel != interface.is_some() {
        return Err(());
    }
    let mut engine = Engine::new(input.config, 0).map_err(|_| ())?;
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    loop {
        let request = if cancel.is_cancelled() {
            engine.cancel(now()).map_err(|_| ())?;
            None
        } else {
            engine.next_request(now()).map_err(|_| ())?
        };
        let data = serde_json::to_vec(&engine.snapshot()).map_err(|_| ())?;
        progress(data.as_ptr(), data.len());
        let Some(req) = request else { return Ok(()) };
        let network: &dyn NetworkBinding = match (&interface, req.scope) {
            (Some(binding), Scope::Tunnel) => binding,
            _ => &transport::DefaultNetwork,
        };
        let budget = Duration::from_millis(req.deadline_ms.saturating_sub(now()));
        let observation = transport::execute(&req.operation, &req.domain, budget, network, cancel);
        if !cancel.is_cancelled() {
            engine
                .complete(req.id, observation, now())
                .map_err(|_| ())?;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn vault_checks_new() -> *mut Cancellation {
    Box::into_raw(Box::new(Cancellation::default()))
}

/// # Safety
/// The caller retains the handle until the run and any cancellation have returned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vault_checks_cancel(handle: *const Cancellation) {
    unsafe { (*handle).cancel() }
}

/// # Safety
/// Release a handle returned by vault_checks_new exactly once after use.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vault_checks_free(handle: *mut Cancellation) {
    unsafe { drop(Box::from_raw(handle)) }
}

/// # Safety
/// The handle, NUL-terminated UTF-8 config and synchronous callback must remain
/// valid until return. Snapshot bytes only live until the callback returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vault_checks_run(
    handle: *const Cancellation,
    json: *const c_char,
    progress: Progress,
) -> i32 {
    std::panic::catch_unwind(|| {
        let input = serde_json::from_slice(unsafe { CStr::from_ptr(json) }.to_bytes());
        match input {
            Err(_) => 1,
            Ok(input) => i32::from(run(input, unsafe { &*handle }, progress).is_err()),
        }
    })
    .unwrap_or(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn cancellation_and_invalid_interface_do_not_start_probes() {
        static DONE: AtomicBool = AtomicBool::new(false);
        extern "C" fn observe(ptr: *const u8, length: usize) {
            // SAFETY: the callback receives a borrowed JSON buffer.
            let bytes = unsafe { std::slice::from_raw_parts(ptr, length) };
            if let Ok(snapshot) = serde_json::from_slice::<vault_core::diagnostics::Snapshot>(bytes)
            {
                DONE.store(
                    snapshot.cancelled && snapshot.probes.is_empty(),
                    Ordering::Release,
                );
            }
        }
        let cancel = Cancellation::default();
        cancel.cancel();
        let mut input = Input {
            config: Config::default(),
            interface: None,
        };
        input.config.tunnel_ipv4 = Some("10.8.0.2".parse().unwrap());
        assert!(run(input, &cancel, observe).is_err());
        run(
            Input {
                config: Config::default(),
                interface: None,
            },
            &cancel,
            observe,
        )
        .unwrap();
        assert!(DONE.load(Ordering::Acquire));
    }
}

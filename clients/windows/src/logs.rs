// SPDX-License-Identifier: MIT
//! WinUI uses the same log format, rotation and merge order as Apple.
use crate::Progress;
use std::{ffi::CStr, os::raw::c_char};
use vault_core::logger::shared;

fn init() -> bool {
    static READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *READY.get_or_init(|| {
        let Some(root) = std::env::var_os("LOCALAPPDATA") else {
            return false;
        };
        let folder = std::path::PathBuf::from(root).join("Vault");
        if std::fs::create_dir_all(&folder).is_err() {
            return false;
        }
        shared::set_path(&folder.join("vault.log").to_string_lossy());
        true
    })
}

/// # Safety
/// The caller retains the NUL-terminated UTF-8 message until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vault_log_append(message: *const c_char, warning: bool) {
    let _ = std::panic::catch_unwind(|| {
        if init() && !message.is_null() {
            let line = unsafe { CStr::from_ptr(message) }.to_string_lossy();
            shared::append_record(if warning { "WARN" } else { "INFO" }, "app", &line, None);
        }
    });
}

/// # Safety
/// The caller retains the NUL-terminated UTF-8 tunnel log until return.
/// The merged buffer is borrowed only for the duration of the callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vault_log_read(tunnel: *const c_char, emit: Progress) -> bool {
    std::panic::catch_unwind(|| {
        if !init() || tunnel.is_null() {
            return false;
        }
        let Ok(local) = shared::read() else {
            return false;
        };
        let remote = unsafe { CStr::from_ptr(tunnel) }.to_string_lossy();
        let merged = shared::merge_chronologically(&[local, remote.into_owned()]);
        emit(merged.as_ptr(), merged.len());
        true
    })
    .unwrap_or(false)
}

#[unsafe(no_mangle)]
pub extern "C" fn vault_log_clear() -> bool {
    std::panic::catch_unwind(|| init() && shared::clear().is_ok()).unwrap_or(false)
}

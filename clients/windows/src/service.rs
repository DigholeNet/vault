// SPDX-License-Identifier: MIT
use std::{ffi::c_void, io, ptr};
use tokio::sync::Notify;
use vault_core::logger::shared;

fn init_logs(sid: &str) {
    // LocalSystem's private profile. Never take a filename from the IPC client.
    let Some(root) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let folder = std::path::PathBuf::from(root).join("Vault").join(sid);
    if std::fs::create_dir_all(&folder).is_err() {
        return;
    }
    shared::set_path(&folder.join("vault.ne.log").to_string_lossy());
    let _ = tracing_subscriber::fmt()
        .with_writer(shared::TraceLogWriter)
        .with_max_level(tracing::Level::INFO)
        .without_time()
        .with_target(false)
        .with_ansi(false)
        .compact()
        .try_init();
    tracing::info!("VaultService {} starting", env!("CARGO_PKG_VERSION"));
}
use windows_sys::Win32::{
    Foundation::{ERROR_CALL_NOT_IMPLEMENTED, ERROR_SERVICE_SPECIFIC_ERROR},
    System::Services::*,
};

const NAME: *const u16 = windows_sys::w!("VaultService");
static STOP: Notify = Notify::const_new();

pub fn dispatch() -> io::Result<()> {
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: NAME.cast_mut(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table is terminated and lives until the dispatcher returns.
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe extern "system" fn control(code: u32, _: u32, _: *mut c_void, _: *mut c_void) -> u32 {
    match code {
        SERVICE_CONTROL_SHUTDOWN | SERVICE_CONTROL_STOP => STOP.notify_one(),
        SERVICE_CONTROL_INTERROGATE => {}
        _ => return ERROR_CALL_NOT_IMPLEMENTED,
    }
    0
}

unsafe extern "system" fn service_main(_: u32, _: *mut *mut u16) {
    // SAFETY: static service name and callback; the handler uses no context.
    let handle = unsafe { RegisterServiceCtrlHandlerExW(NAME, Some(control), ptr::null()) };
    if handle.is_null() {
        return;
    }
    let report = |state, failed| {
        let pending = matches!(state, SERVICE_START_PENDING | SERVICE_STOP_PENDING);
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            dwWin32ExitCode: if failed {
                ERROR_SERVICE_SPECIFIC_ERROR
            } else {
                0
            },
            dwServiceSpecificExitCode: u32::from(failed),
            dwCheckPoint: u32::from(pending),
            dwWaitHint: if pending { 30000 } else { 0 },
        };
        // SAFETY: called serially from the SCM entry point, STOPPED is last.
        unsafe { SetServiceStatus(handle, &status) != 0 }
    };
    report(SERVICE_START_PENDING, false);
    let result = std::panic::catch_unwind(|| -> anyhow::Result<()> {
        // Only the administrator configuring SCM selects the controller account.
        let sid = std::env::args()
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("missing owner"))?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let pipe = crate::ipc::open(&sid)?;
                init_logs(&sid);
                anyhow::ensure!(report(SERVICE_RUNNING, false), "SCM status");
                tracing::info!("Control pipe ready, waiting for VPN requests");
                crate::ipc::serve(pipe, &STOP, || {
                    report(SERVICE_STOP_PENDING, false);
                })
                .await
            })
    });
    let failed = !matches!(result, Ok(Ok(())));
    tracing::info!(failed, "VaultService stopped");
    report(SERVICE_STOPPED, failed);
}

// SPDX-License-Identifier: MIT
//! Logging facilities for the two deployment shapes of vault-core:
//!
//! - [`shared`] (all platforms): mobile clients via vault-bridge. A single
//!   log file owned and rotated by the platform app, appended line-by-line
//!   without holding an fd; also home of the panic hook.
//! - `rolling` (Linux): server and standalone edge daemons. Per-target
//!   daily rolling files with asynchronous buffering; entry point is
//!   `rolling::init_logger`.

#[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
mod daily;
#[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
pub mod rolling;
pub mod shared;

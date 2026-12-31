// SPDX-License-Identifier: MIT
#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(non_snake_case)] // The SCM executable is named VaultService.exe.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    service::dispatch()
}

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod ipc;
#[cfg(windows)]
mod network;
#[cfg(windows)]
mod service;
#[cfg(windows)]
mod wintun;

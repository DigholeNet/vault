// SPDX-License-Identifier: MIT
use std::{fs, sync::Arc};

use anyhow::Context;
use clap::Parser;
use serde::de::DeserializeOwned;
use tracing::info;

use crate::{SysSignal, logger::rolling::LoggerGuard};

#[cfg(any(target_os = "linux", test))]
#[derive(Parser, Debug)]
struct EdgeArgs {
    #[command(flatten)]
    common: Args,

    /// Select a named profile from the configuration file.
    #[arg(long)]
    profile: Option<String>,
}

#[derive(Parser, Debug, Default)]
struct Args {
    /// Read configuration options from the specified file.
    #[arg(long)]
    config: Option<String>,

    /// Print debug information
    #[arg(short, long, conflicts_with = "quiet")]
    verbose: bool,

    /// Only print errors and warnings
    #[arg(short, long)]
    quiet: bool,

    /// Print the version and exit
    #[arg(long)]
    version: bool,

    /// Run the process in the background
    #[arg(long)]
    daemon: bool,

    /// Store the process id in this file when daemonizing
    #[arg(long)]
    pid_file: Option<String>,

    /// Run as other user
    #[arg(long)]
    user: Option<String>,

    /// Run as other group
    #[arg(long)]
    group: Option<String>,

    /// Write logs to this directory (default: /var/log/vault/; no console output)
    #[arg(long)]
    log_dir: Option<String>,

    #[arg(short)]
    s: Option<String>,
}

#[cfg(target_os = "linux")]
fn drop_privileges(
    user: Option<&str>,
    group: Option<&str>,
    bind_service: bool,
) -> anyhow::Result<()> {
    use caps::{CapSet, Capability};
    use std::collections::HashSet;

    // PR_SET_KEEPCAPS: keep the permitted set across the UID change;
    // privdrop would otherwise clear it.
    caps::securebits::set_keepcaps(true)?;
    let mut pd = privdrop::PrivDrop::default();
    if let Some(user) = user {
        pd = pd.user(user);
    }
    if let Some(group) = group {
        pd = pd.group(group);
    }
    pd.apply()?;

    // Re-arm exactly the capabilities the daemons still need: NET_ADMIN for
    // TUN/route/iptables management, NET_RAW for raw packet sockets, and
    // DAC_OVERRIDE for root-owned configuration and control files in /run.
    let mut wanted: HashSet<Capability> = [
        Capability::CAP_NET_ADMIN,
        Capability::CAP_NET_RAW,
        Capability::CAP_DAC_OVERRIDE,
    ]
    .into_iter()
    .collect();
    if bind_service {
        wanted.insert(Capability::CAP_NET_BIND_SERVICE);
    }
    caps::set(None, CapSet::Permitted, &wanted)?;
    caps::set(None, CapSet::Effective, &wanted)?;
    // PR_CAP_AMBIENT_RAISE requires the capability to be in both Permitted
    // and Inheritable; a plain root shell starts with an empty Inheritable
    // set, so without this the ambient raise below always fails with EPERM.
    caps::set(None, CapSet::Inheritable, &wanted)?;
    for cap in &wanted {
        caps::raise(None, CapSet::Ambient, *cap)?;
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn drop_privileges(
    user: Option<&str>,
    group: Option<&str>,
    _bind_service: bool,
) -> anyhow::Result<()> {
    // Linux capabilities do not exist elsewhere; plain UID/GID change.
    let mut pd = privdrop::PrivDrop::default();
    if let Some(user) = user {
        pd = pd.user(user);
    }
    if let Some(group) = group {
        pd = pd.group(group);
    }
    pd.apply()?;
    Ok(())
}

pub fn app_main<T: DeserializeOwned, F, F2>(
    name: &str,
    logger_init: F,
    do_run: F2,
) -> anyhow::Result<()>
where
    F: FnOnce(bool, bool, Option<&String>) -> anyhow::Result<LoggerGuard>,
    F2: FnOnce(Arc<SysSignal>, T) -> anyhow::Result<()>,
{
    app_main_inner(Args::parse(), name, logger_init, do_run, |value| {
        Ok(value.try_into()?)
    })
}

#[cfg(target_os = "linux")]
pub fn app_main_with_profiles<T, F, F2, F3>(
    name: &str,
    logger_init: F,
    do_run: F2,
    select: F3,
) -> anyhow::Result<()>
where
    F: FnOnce(bool, bool, Option<&String>) -> anyhow::Result<LoggerGuard>,
    F2: FnOnce(Arc<SysSignal>, T) -> anyhow::Result<()>,
    F3: FnOnce(toml::Value, Option<&str>) -> anyhow::Result<T>,
{
    let args = EdgeArgs::parse();
    app_main_inner(args.common, name, logger_init, do_run, |value| {
        select(value, args.profile.as_deref())
    })
}

fn app_main_inner<T, F, F2, F3>(
    args: Args,
    name: &str,
    logger_init: F,
    do_run: F2,
    select: F3,
) -> anyhow::Result<()>
where
    F: FnOnce(bool, bool, Option<&String>) -> anyhow::Result<LoggerGuard>,
    F2: FnOnce(Arc<SysSignal>, T) -> anyhow::Result<()>,
    F3: FnOnce(toml::Value) -> anyhow::Result<T>,
{
    if args.version {
        println!("Vault v{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let sock_path = format!("/run/{name}.socket");

    if let Some(s) = &args.s
        && s.eq("quit")
    {
        // Sender side: only the path is needed; binding here would unlink
        // the running instance's socket.
        let signal = SysSignal::new(sock_path);
        signal.send_quit_signal()?;
        return Ok(());
    }

    if args.user.is_some() || args.group.is_some() {
        anyhow::ensure!(
            unsafe { libc::geteuid() } == 0,
            "--user/--group require starting as root"
        );
    }

    // Validate before daemonizing or touching control paths. Acquire the
    // instance lock before forking so duplicate starts fail in the caller.
    let (config, signal) = load_selected_and_lock(args.config.as_deref(), sock_path, select)?;

    if args.user.is_some() || args.group.is_some() {
        // Capabilities are per-thread. Establish the final identity before
        // daemonization, logging, Tokio or the client creates any threads.
        drop_privileges(
            args.user.as_deref(),
            args.group.as_deref(),
            name == "supernode",
        )?;
    }

    // Declared before the runtime so it drains logs after runtime/daemon cleanup.
    let _logger_guard = if args.daemon {
        let mut daemonize = daemonize::Daemonize::new();
        if let Some(pid_file) = &args.pid_file {
            daemonize = daemonize.pid_file(pid_file).chown_pid_file(true);
        }
        daemonize.start().context("Failed to daemonize")?;
        // The logger must start after the fork: the non-blocking file
        // writer's background thread does not survive daemonize, so a
        // logger created earlier would silently stop writing.
        let guard = logger_init(args.verbose, args.quiet, args.log_dir.as_ref())?;
        info!("Running process as daemon");
        guard
    } else {
        logger_init(args.verbose, args.quiet, args.log_dir.as_ref())?
    };

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(4)
        .thread_name("vault")
        .build()?;

    let signal_init = signal.clone();
    rt.spawn(async move { signal_init.init().await });

    // Retain the instance lock until do_run has finished *all* cleanup,
    // even when its own signal field is dropped before its network guards.
    let run_signal = signal.clone();
    rt.block_on(async move { do_run(run_signal, config) })?;

    Ok(())
}

#[cfg(test)]
fn load_and_lock<T: DeserializeOwned>(
    config_path: Option<&str>,
    sock_path: String,
) -> anyhow::Result<(T, Arc<SysSignal>)> {
    load_selected_and_lock(config_path, sock_path, |value| Ok(value.try_into()?))
}

fn load_selected_and_lock<T, F>(
    config_path: Option<&str>,
    sock_path: String,
    select: F,
) -> anyhow::Result<(T, Arc<SysSignal>)>
where
    F: FnOnce(toml::Value) -> anyhow::Result<T>,
{
    let path = config_path.context("--config must be provided")?;
    let content = fs::read_to_string(path)?;
    let value = toml::from_str(&content)?;
    let config = select(value)?;
    let signal = Arc::new(SysSignal::bind(sock_path)?);
    Ok((config, signal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[derive(serde::Deserialize)]
    struct Config {
        _port: u16,
    }

    #[test]
    fn only_edge_accepts_profiles() {
        use clap::CommandFactory;
        let args = ["vault", "--config", "test.toml", "--profile", "work"];
        assert!(Args::try_parse_from(args).is_err());
        assert!(
            !Args::command()
                .render_help()
                .to_string()
                .contains("--profile")
        );
        let edge = EdgeArgs::try_parse_from(args).unwrap();
        assert_eq!(edge.profile.as_deref(), Some("work"));
        assert_eq!(edge.common.config.as_deref(), Some("test.toml"));
        assert!(
            EdgeArgs::command()
                .render_help()
                .to_string()
                .contains("--profile")
        );
    }

    #[test]
    fn failed_start_keeps_socket() {
        let dir = std::env::temp_dir().join(format!(
            "vs-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        fs::create_dir(&dir).unwrap();
        let sock = dir.join("control.socket").to_str().unwrap().to_string();
        let owner = SysSignal::bind(sock.clone()).unwrap();
        let inode = fs::metadata(&sock).unwrap().ino();
        let config = dir.join("config.toml");
        fs::write(&config, "invalid toml").unwrap();
        assert!(load_and_lock::<Config>(config.to_str(), sock.clone()).is_err());
        assert_eq!(fs::metadata(&sock).unwrap().ino(), inode);
        fs::write(&config, "_port = 1234").unwrap();
        assert!(load_and_lock::<Config>(config.to_str(), sock.clone()).is_err());
        assert_eq!(fs::metadata(&sock).unwrap().ino(), inode);
        drop(owner);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_config_no_socket() {
        let dir = std::env::temp_dir().join(format!(
            "vs-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        fs::create_dir(&dir).unwrap();
        let sock = dir.join("control.socket").to_str().unwrap().to_string();
        assert!(load_and_lock::<Config>(None, sock).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(dir).unwrap();
    }
}

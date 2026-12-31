# Vault for Windows

WinUI 3 client for Windows 11 x64 with a Rust service using Wintun and the shared Vault core.

[Windows](https://www.dighole.net/docs/windows.html) · [Build and install](https://www.dighole.net/docs/windows.html#prepare) · [Verify](https://www.dighole.net/docs/windows.html#verify) · [Uninstall](https://www.dighole.net/docs/windows.html#uninstall)

Run from the repository root after [setting up the toolchain](https://www.dighole.net/docs/windows.html#prepare).

```powershell
cargo test --locked -p vault-core -p vault-windows --features vault-core/test
pwsh -File scripts/package-windows.ps1
```

After the default Debug build succeeds, install the unsigned preview from the repository root as administrator on an isolated test machine.

```powershell
pwsh -File dist/windows-x64/Debug/install.ps1
```

Opening Vault starts a stopped service without connecting the VPN. For an existing preview with the updated binaries, run `pwsh -File dist/windows-x64/Debug/configure-service.ps1` once as administrator to apply startup permissions and recovery settings.

Closing the window keeps Vault in the notification area. Left-click its icon to restore the window or right-click for actions. Windows may place the icon under **Show hidden icons**.

Choose **Quit** from the tray before running the window test in an interactive session. It checks concurrent launches, minimize and restore, and close to tray without connecting to a VPN.

```powershell
pwsh -File clients/windows/tests/WindowSmoke.ps1 -Exe "$env:ProgramFiles/Vault/Vault.exe"
```

# Vault for Windows

WinUI 3 client for Windows 11 x64 with a Rust service using Wintun and the shared Vault core.

[Windows](https://www.dighole.net/docs/windows.html) · [Build and install](https://www.dighole.net/docs/windows.html#prepare) · [Verify](https://www.dighole.net/docs/windows.html#verify) · [Uninstall](https://www.dighole.net/docs/windows.html#uninstall)

Build with PowerShell 7.4+ from the repository root after [setting up the toolchain](https://www.dighole.net/docs/windows.html#prepare). Include the x64 MSVC redistributable files in Visual Studio Build Tools. The package bundles the runtime for both the app and the service, so users need no separate Visual C++ installation.

```powershell
cargo test --locked -p vault-core -p vault-windows --features vault-core/test
pwsh -File scripts/package-windows.ps1
```

Install the trusted, unsigned preview from an elevated x64 Windows PowerShell 5.1 session on an isolated Windows 11 test machine. PowerShell 7 is only needed for the build. The example uses the default Debug output from the repository root. For a Release build, replace `Debug` with `Release`.

```powershell
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File dist/windows-x64/Debug/install.ps1
```

Update the app and service together. Quit the old app from the tray before replacing either binary. The current service requires a session generation for connection changes.

Opening Vault starts a stopped service without connecting the VPN. For an existing preview with the updated binaries, run `powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File dist/windows-x64/Debug/configure-service.ps1` once as administrator to apply startup permissions and recovery settings.

Closing the window keeps Vault in the notification area. Left-click its icon to restore the window or right-click for actions. Windows may place the icon under **Show hidden icons**. **Quit** waits for the service to disconnect. Signing out of the session that started the tunnel also disconnects it.

Choose **Quit** from the tray before running the window test in an interactive session. It checks three window sizes, concurrent launches, minimize and restore, and close to tray without connecting to a VPN.

```powershell
pwsh -File clients/windows/tests/WindowSmoke.ps1 -Exe "$env:ProgramFiles/Vault/Vault.exe"
```

### Uninstall

Disconnect and choose **Quit** from the tray. Run these commands as administrator in Windows PowerShell 5.1.

```powershell
Stop-Service -Name VaultService -ErrorAction Stop
sc.exe delete VaultService
if ($LASTEXITCODE -ne 0) { throw "Service deletion failed ($LASTEXITCODE)." }
```

After successful service deletion, remove the preview's `%ProgramFiles%\Vault` folder and Vault Start menu shortcut. Keep the shared Wintun driver.

### Network rollback test

Only run this test from a local administrator console on a disposable Windows VM with Vault stopped. It temporarily changes DNS and routing on a fresh Wintun adapter. Place the pinned x64 `wintun.dll` from the preview package beside the Rust service test executable. Run that executable with `--ignored rollback_each_step --test-threads=1`. It interrupts each of ten dual-stack setup steps and checks recovery twice before closing the adapter.

### Connection stress test

Use an isolated Windows VM with the matching service, the UI closed and the VPN idle. Supply a dedicated directory containing two DPAPI test profiles saved by the current user. Run the stability test in an elevated console under that same account to read service CPU time. The first profile must reach the test server through its tunnel. Supply an IP literal URL serving exactly 1 MiB. The example uses a lab address, without redirects or a proxy.

```powershell
dotnet build clients/windows/tests/ServiceSmoke.csproj
$test = "clients/windows/tests/NetworkSmoke.ps1"
& $test -Profiles $testDirectory -Cycles 100 > cycles.csv
& $test -Profiles $testDirectory -Minutes 1440 -Probe "http://198.18.26.123:18026/test" > soak.csv
```

Cycles alternate profiles. Only the last connection is held. Each probe binds to the matching tunnel address. For a dual-stack profile pass two URLs as an array. The drops column sums Core uplink queue drops, Windows downlink queue drops and Wintun write drops. The last three columns report these separately. CSV reports the slower transfer in KiB/s every 30 seconds and service counters every five seconds. The runner rejects gaps over 60 seconds and compares 60-sample averages after warm-up and at the end. Growth over 64 MiB or 32 handles fails the test. These are regression thresholds, not proof of leak-free operation.

Use Ctrl+C for a controlled stop. The runner checks active adapters and DNS after each disconnect. The wrapper compares default, split and NetMgmt routes, DNS, interface state, metrics and MTU before and after the run. Keep the host and guest awake for the soak. Test sleep, logout and reboot separately.

### Lifecycle checks

Use the same isolated environment. The second profile should be dual stack. Start records an idle network snapshot, connects, rejects an invalid profile without disrupting the session, probes both families and **leaves the test tunnel running**. Only the session generation and the network baseline are saved in the test folder.

```powershell
$test = "clients/windows/tests/NetworkSmoke.ps1"
$targets = @("http://198.18.26.123:18026/test", "http://[fd26:ab:cd::123]:18026/test")
& $test -Profiles $testDirectory -Stage start -Probe $targets
# After a path change or wake, wait for the network to settle.
& $test -Profiles $testDirectory -Stage resume -Probe $targets
```

Resume requires the original generation, checks actual transfers and disconnects that session. For sign-out or reboot, repeat start, perform the transition, then run `& $test -Profiles $testDirectory -Stage idle` as the original user. This requires an idle service and a restored network snapshot. The scripts never initiate a power transition or sign the user out.

# SPDX-License-Identifier: MIT
# Run in an interactive Windows session with Vault closed. No tunnel is created.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
if (Get-Process Vault -ErrorAction SilentlyContinue) {
    throw 'Quit Vault from the system tray first.'
}
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class VaultWindow {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
}
'@
function Start-VaultWindow {
    Start-Process $Exe -WorkingDirectory (Split-Path $Exe) -PassThru
}
$first = Start-VaultWindow
try {
    for ($n = 0; $n -lt 100; $n++) {
        Start-Sleep -Milliseconds 200
        $first.Refresh()
        if ($first.HasExited) { throw "Startup failed $($first.ExitCode)" }
        if ($first.MainWindowTitle -eq 'Vault') { break }
    }
    $handle = $first.MainWindowHandle
    if (!$handle) { throw 'No Vault window' }
    foreach ($size in @(@(480, 420), @(800, 600), @(1024, 720))) {
        if (![VaultWindow]::SetWindowPos($handle, 0, 0, 0, $size[0], $size[1], 6)) { throw 'Resize failed' }
        Start-Sleep -Milliseconds 400
        $first.Refresh()
        if ($first.HasExited -or !$first.Responding) { throw "Unresponsive after resize to $size" }
    }
    [void][VaultWindow]::ShowWindowAsync($handle, 6)
    Start-Sleep -Milliseconds 600
    if (![VaultWindow]::IsIconic($handle)) { throw 'Could not minimize' }
    $others = 1..3 | ForEach-Object { Start-VaultWindow }
    foreach ($p in $others) {
        if (!$p.WaitForExit(15000) -or $p.ExitCode) { throw 'Duplicate process did not exit normally' }
    }
    Start-Sleep -Seconds 1
    $first.Refresh()
    if ($first.HasExited -or $first.MainWindowHandle -ne $handle -or [VaultWindow]::IsIconic($handle)) {
        throw 'Original window was not restored'
    }
    if (@(Get-Process Vault | Where-Object Path -eq $Exe).Count -ne 1) { throw 'More than one UI process' }
    if (!$first.CloseMainWindow()) { throw 'Could not request close to tray' }
    for ($n = 0; $n -lt 50 -and [VaultWindow]::IsWindowVisible($handle); $n++) {
        Start-Sleep -Milliseconds 100
    }
    if ($first.HasExited -or [VaultWindow]::IsWindowVisible($handle)) { throw 'Close did not hide to tray' }
    $restore = Start-VaultWindow
    if (!$restore.WaitForExit(15000) -or $restore.ExitCode) { throw 'Tray activation failed' }
    Start-Sleep -Seconds 1
    $first.Refresh()
    if ($first.HasExited -or $first.MainWindowHandle -ne $handle -or ![VaultWindow]::IsWindowVisible($handle)) {
        throw 'Original window was not restored from tray'
    }
    "PASS - window restore (PID $($first.Id))"
} finally {
    foreach ($p in @($first) + @($others)) {
        if ($p -and !$p.HasExited) { $p.Kill(); [void]$p.WaitForExit(5000) }
    }
}

$batch = 1..3 | ForEach-Object { Start-VaultWindow }
try {
    for ($n = 0; $n -lt 120; $n++) {
        Start-Sleep -Milliseconds 250
        $active = @($batch | Where-Object { !$_.HasExited })
        if (!$active.Count) { throw 'All cold launches exited' }
        if ($active.Count -eq 1) {
            $active[0].Refresh()
            if ($active[0].MainWindowTitle -eq 'Vault') { break }
        }
    }
    if ($active.Count -ne 1 -or !$active[0].MainWindowHandle) { throw 'Cold launch was not single-instance' }
    "PASS - single instance (PID $($active[0].Id))"
} finally {
    foreach ($p in $batch) {
        if (!$p.HasExited) { $p.Kill(); [void]$p.WaitForExit(5000) }
    }
}

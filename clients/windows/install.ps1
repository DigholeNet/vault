# SPDX-License-Identifier: MIT
#Requires -RunAsAdministrator
#Requires -Version 5.1
[CmdletBinding()]
param([string]$Account = [Security.Principal.WindowsIdentity]::GetCurrent().Name)
$ErrorActionPreference = 'Stop'
if (![Environment]::Is64BitProcess) { throw 'Use x64 PowerShell.' }
$owner = [Security.Principal.NTAccount]::new($Account).Translate([Security.Principal.SecurityIdentifier])
if (!$owner.IsAccountSid()) { throw 'Select a Windows user account.' }
$source = Join-Path $PSScriptRoot 'Vault'
$root = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Vault'
$shortcut = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'Vault.lnk'
if ((Get-Service -Name VaultService -ErrorAction SilentlyContinue) -or
    (Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $shortcut)) {
    throw 'An existing Vault installation or shortcut was found. Remove it before installing this preview.'
}
foreach ($file in 'Vault.exe','vault_diagnostics.dll','Vault.ico','Vault.png','Vault.pri','App.xbf','MainWindow.xbf','service/VaultService.exe','service/wintun.dll') {
    if (!(Test-Path -LiteralPath (Join-Path $source $file) -PathType Leaf)) { throw "Missing $file" }
}
# Fresh protected directory, never run a privileged service from a user-writable build tree.
New-Item -ItemType Directory -Path $root | Out-Null
$registered = $false
try {
    Copy-Item -Path (Join-Path $source '*') -Destination $root -Recurse
    $binary = Join-Path $root 'service/VaultService.exe'
    New-Service -Name VaultService -DisplayName 'Vault VPN' -StartupType Automatic `
        -BinaryPathName ('"{0}" {1}' -f $binary, $owner.Value) | Out-Null
    $registered = $true
    & (Join-Path $PSScriptRoot 'configure-service.ps1')
    Start-Service -Name VaultService
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    $link.TargetPath = Join-Path $root 'Vault.exe'
    $link.IconLocation = "$root\Vault.exe,0"
    $link.WorkingDirectory = $root
    $link.Save()
} catch {
    if ($registered) {
        Stop-Service -Name VaultService -ErrorAction SilentlyContinue
        $sc = Join-Path ([Environment]::SystemDirectory) 'sc.exe'
        $result = & $sc delete VaultService
        if ($LASTEXITCODE -ne 0) {
            throw "Install failed: $_. Service rollback failed ($LASTEXITCODE): $result"
        }
    }
    Remove-Item -LiteralPath $root -Recurse -Force
    throw
}

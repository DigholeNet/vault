# SPDX-License-Identifier: MIT
# Requires PowerShell 7, VS C++ tools, .NET 10, Rust stable, Python and protoc.
[CmdletBinding()]
param([ValidateSet('Debug','Release')] [string]$Configuration = 'Debug')
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $metadata = cargo metadata --format-version 1 --locked --no-deps | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq vault-windows).version
    $output = Join-Path $PWD "dist/windows-x64/$Configuration"
    $ui = Join-Path $output 'Vault'
    $service = Join-Path $ui 'service'
    New-Item -ItemType Directory -Force -Path $service | Out-Null
    $argsRust = @('build','--locked','-p','vault-windows','--target','x86_64-pc-windows-msvc')
    if ($Configuration -eq 'Release') { $argsRust += '--release' }
    cargo @argsRust
    python scripts/localize.py generate --target windows --output clients/windows/ui
    # Rebuild the PRI after changing the generated language catalogs.
    dotnet clean clients/windows/ui/Vault.Windows.csproj -c $Configuration -r win-x64 -p:Platform=x64
    dotnet publish clients/windows/ui/Vault.Windows.csproj -c $Configuration -r win-x64 --self-contained true -p:Platform=x64 "-p:Version=$version" -o $ui
    $binary = Join-Path $metadata.target_directory "x86_64-pc-windows-msvc/$($Configuration.ToLowerInvariant())/VaultService.exe"
    Copy-Item $binary $service
    Copy-Item (Join-Path (Split-Path $binary) vault_diagnostics.dll) $ui
    # Both MSVC binaries need the redistributable in their own application directory.
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $crt = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
        -find 'VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT\vcruntime140.dll' |
        Sort-Object { (Get-Item -LiteralPath $_).VersionInfo.FileVersionRaw } -Descending |
        Select-Object -First 1
    if (!$crt) { throw 'Install the x64 Visual C++ redistributable files in Visual Studio Build Tools.' }
    Copy-Item -LiteralPath $crt -Destination $service
    Copy-Item -LiteralPath $crt -Destination $ui
    Copy-Item LICENSE, NOTICE $ui

    $tmp = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))
    try {
        $zip = Join-Path $tmp.FullName 'wintun.zip'
        Invoke-WebRequest 'https://www.wintun.net/builds/wintun-0.14.1.zip' -OutFile $zip
        if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne '07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51') {
            throw 'Wintun SDK checksum mismatch'
        }
        Expand-Archive $zip -DestinationPath $tmp.FullName
        Copy-Item (Join-Path $tmp.FullName 'wintun/bin/amd64/wintun.dll') $service
        Copy-Item (Join-Path $tmp.FullName 'wintun/LICENSE.txt') (Join-Path $service 'Wintun-LICENSE.txt')
    } finally {
        Remove-Item -LiteralPath $tmp.FullName -Recurse -Force
    }
    Copy-Item clients/windows/install.ps1, clients/windows/configure-service.ps1 $output
    Write-Host "Vault $version preview: $ui"
} finally {
    Pop-Location
}

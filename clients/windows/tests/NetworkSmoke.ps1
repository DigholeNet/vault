# SPDX-License-Identifier: MIT
# Run in an isolated Windows VM. Service CPU sampling can require elevation. Never changes physical interfaces.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Profiles,
    [ValidateSet('stability', 'start', 'resume', 'idle')][string]$Stage = 'stability',
    [int]$Cycles = 1,
    [int]$Minutes = 0,
    [string[]]$Probe = @(),
    [string]$Runner = "$PSScriptRoot/bin/Debug/net10.0-windows/ServiceSmoke.exe"
)
$ErrorActionPreference = 'Stop'
function Get-VaultNetworkState {
    # Include host exceptions and third-party VPN routes, excluding transient local addresses.
    $routes = Get-NetRoute -PolicyStore ActiveStore | Where-Object {
        $_.DestinationPrefix -match '/[01]$' -or $_.Protocol -eq 'NetMgmt'
    } |
        ForEach-Object { "route $($_.InterfaceAlias) $($_.Protocol) $($_.DestinationPrefix) $($_.NextHop) $($_.RouteMetric)" }
    $dns = Get-DnsClientServerAddress | ForEach-Object {
        "dns $($_.InterfaceAlias) $($_.AddressFamily) $($_.ServerAddresses -join ',')"
    }
    $interfaces = Get-NetIPInterface | ForEach-Object {
        "link $($_.InterfaceAlias) $($_.AddressFamily) $($_.NlMtu) $($_.InterfaceMetric) $($_.ConnectionState)"
    }
    @($routes; $dns; $interfaces) | Sort-Object
}
$snapshot = Join-Path $Profiles 'test-network.txt'
if ($Stage -eq 'start') {
    if (Test-Path $snapshot) { throw 'Unfinished test session' }
    Get-VaultNetworkState | Set-Content -LiteralPath $snapshot
    try {
        & $Runner --lifecycle start $Profiles @Probe
        if ($LASTEXITCODE) { throw "Start failed with $LASTEXITCODE" }
    } catch {
        if (!(Test-Path (Join-Path $Profiles 'test-generation.txt'))) { Remove-Item -LiteralPath $snapshot }
        throw
    }
    return
}
$before = if ($Stage -eq 'stability') { Get-VaultNetworkState } else { Get-Content -LiteralPath $snapshot }
try {
    if ($Stage -eq 'stability') {
        & $Runner --stability $Profiles $Cycles $Minutes @Probe
    } else {
        & $Runner --lifecycle $Stage $Profiles @Probe
    }
    if ($LASTEXITCODE) { throw "Connection test exited with $LASTEXITCODE" }
} finally {
    for ($attempt = 0; $attempt -lt 10; $attempt++) {
        $difference = Compare-Object $before (Get-VaultNetworkState)
        if (!$difference) { break }
        Start-Sleep -Milliseconds 500
    }
    if ($difference) { throw "Network drift after disconnect: $($difference | Out-String)" }
}
if ($Stage -ne 'stability') { Remove-Item -LiteralPath $snapshot }

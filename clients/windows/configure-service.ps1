# SPDX-License-Identifier: MIT
#Requires -RunAsAdministrator
#Requires -Version 7.4
# Run after registering VaultService, or once on an existing preview installation.
$ErrorActionPreference = 'Stop'
$sc = Join-Path ([Environment]::SystemDirectory) 'sc.exe'
function Invoke-VaultServiceControl {
    param([string[]]$Arguments)
    $result = & $sc @Arguments
    if ($LASTEXITCODE -ne 0) { throw ($result -join "`n") }
    $result
}

# Use the controller SID registered by the installer, never the elevating account.
$service = Get-CimInstance Win32_Service -Filter "Name='VaultService'"
$exe = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Vault\service\VaultService.exe'
if (!$service -or $service.PathName -notmatch ('^"' + [regex]::Escape($exe) + '" (S-1-[0-9-]+)$')) {
    throw 'Expected a VaultService installation with a registered controller account.'
}
$sid = [Security.Principal.SecurityIdentifier]::new($Matches[1])
if (!$sid.IsAccountSid()) { throw 'Invalid Vault controller account.' }

# Preserve the existing ACL and grant only SERVICE_QUERY_STATUS | SERVICE_START.
$sddl = ((Invoke-VaultServiceControl @('sdshow','VaultService')) -join '').Trim()
$descriptor = [Security.AccessControl.CommonSecurityDescriptor]::new($false, $false, $sddl)
$descriptor.DiscretionaryAcl.AddAccess([Security.AccessControl.AccessControlType]::Allow, $sid, 0x14,
    [Security.AccessControl.InheritanceFlags]::None, [Security.AccessControl.PropagationFlags]::None)
$dacl = $descriptor.GetSddlForm([Security.AccessControl.AccessControlSections]::Access)
Invoke-VaultServiceControl @('sdset','VaultService',$dacl) | Out-Null
# Back off on repeated failures. A successful stop must stay stopped.
Invoke-VaultServiceControl @('failure','VaultService','reset=','86400','actions=',
    'restart/5000/restart/30000/restart/300000') | Out-Null
Invoke-VaultServiceControl @('failureflag','VaultService','1') | Out-Null

# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
    Removes the loopback adapter of the IPv4 integration test.

.DESCRIPTION
    Uninstalls the device of the adapter "netmorph-test" that
    Install-TestAdapter.ps1 created. Refuses adapters that are no
    KM-TEST loopback adapter. Run in an elevated PowerShell.
#>
[CmdletBinding()]
param(
    [string] $Name = 'netmorph-test'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$adapter = Get-NetAdapter -Name $Name -ErrorAction SilentlyContinue
if (-not $adapter) {
    Write-Host "There is no adapter '$Name'."
    return
}
if ($adapter.InterfaceDescription -notlike '*KM-TEST Loopback*') {
    throw "'$Name' is no loopback adapter ($($adapter.InterfaceDescription)), it is left alone."
}

pnputil /remove-device $adapter.PnPDeviceID
if ($LASTEXITCODE -ne 0) {
    throw "pnputil could not remove the device $($adapter.PnPDeviceID) (exit code $LASTEXITCODE)."
}
Write-Host "Removed '$Name'."

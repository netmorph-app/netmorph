# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
    Smoke test of the netmorph setup: silent install, service and command line, install over it, silent
    uninstall with and without /REMOVEDATA.

.DESCRIPTION
    Needs administrator rights and a machine without netmorph: the script refuses to run if the service
    or the data folder %ProgramData%\netmorph exists, because the test deletes the data folder.
    Used by the CI. Details: docs/installer.md

.PARAMETER Setup
    The setup to test. Default: the newest artifacts/installer/netmorph-*-setup.exe.
#>
[CmdletBinding()]
param(
    [string] $Setup
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path $PSScriptRoot -Parent
$installDir = Join-Path $env:ProgramFiles 'netmorph'
$dataDir = Join-Path $env:ProgramData 'netmorph'
$shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\netmorph.lnk'
$environmentKey = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
$logDir = Join-Path $root 'artifacts/installer/logs'

if (-not $Setup) {
    $Setup = Get-ChildItem (Join-Path $root 'artifacts/installer/netmorph-*-setup.exe') |
        Sort-Object LastWriteTime | Select-Object -Last 1 -ExpandProperty FullName
    if (-not $Setup) { throw 'No setup found in artifacts/installer. Run scripts/Build-Installer.ps1 first.' }
}

if (Get-Service netmorph -ErrorAction Ignore) { throw 'The service netmorph is installed. Run the test on a machine without netmorph.' }
if (Test-Path $dataDir) { throw "$dataDir exists. The test would delete it; run it on a machine without netmorph." }
New-Item -ItemType Directory -Force $logDir | Out-Null

$failures = [Collections.Generic.List[string]]::new()
$checks = 0
function Assert-That([bool] $condition, [string] $description) {
    $script:checks++
    if ($condition) { Write-Host "  ok    $description" }
    else { Write-Host "  FAIL  $description"; $script:failures.Add($description) }
}

function Invoke-Silently([string] $program, [string[]] $arguments, [string] $log) {
    $all = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$(Join-Path $logDir $log)`"") + $arguments
    return (Start-Process $program -ArgumentList $all -Wait -PassThru).ExitCode
}

function Test-OnPath {
    $path = (Get-ItemProperty $environmentKey).Path
    return ($path -split ';') -contains $installDir
}

function Test-Installed([string] $step) {
    Write-Host "Installed ($step)"
    $service = Get-CimInstance Win32_Service -Filter "Name='netmorph'"
    Assert-That ($null -ne $service) 'service is installed'
    if ($service) {
        Assert-That ($service.State -eq 'Running') "service is running (state $($service.State))"
        Assert-That ($service.StartMode -eq 'Auto') 'service starts automatically'
        Assert-That ($service.StartName -eq 'LocalSystem') 'service runs as LocalSystem'
        Assert-That ($service.PathName -eq "`"$installDir\netmorph-service.exe`"") "service runs from Program Files ($($service.PathName))"
    }
    Assert-That (Test-Path "$installDir\netmorph-app.exe") 'app is installed'
    foreach ($file in 'LICENSE.txt', 'THIRD-PARTY-LICENSES.txt', 'RUST-LIBRARY-LICENSES.html') {
        Assert-That (Test-Path "$installDir\$file") "$file is installed"
    }
    Assert-That (Test-OnPath) 'program folder is on the system PATH'
    Assert-That (Test-Path $shortcut) 'start menu shortcut exists'

    $output = & "$installDir\netmorph.exe" status 2>&1
    Assert-That ($LASTEXITCODE -eq 0) "netmorph status succeeds (exit code $LASTEXITCODE)"
    Assert-That ([bool]($output -match '^Profiles: \d+$')) 'service has loaded the profiles'
    Assert-That (Test-Path $dataDir) 'service has created the data folder'
}

function Test-Uninstalled([string] $step) {
    Write-Host "Uninstalled ($step)"
    Assert-That ($null -eq (Get-Service netmorph -ErrorAction Ignore)) 'service is removed'
    Assert-That (-not (Test-Path $installDir)) 'program folder is removed'
    Assert-That (-not (Test-OnPath)) 'program folder is removed from the system PATH'
    Assert-That (-not (Test-Path $shortcut)) 'start menu shortcut is removed'
}

$uninstaller = Join-Path $installDir 'unins000.exe'
try {
    Write-Host "Testing $Setup"
    $code = Invoke-Silently $Setup @() 'install-1.log'
    Assert-That ($code -eq 0) "setup succeeds (exit code $code)"
    Test-Installed 'first install'

    $code = Invoke-Silently $Setup @() 'install-2.log'
    Assert-That ($code -eq 0) "setup over an existing installation succeeds (exit code $code)"
    Test-Installed 'reinstall'

    $code = Invoke-Silently $uninstaller @() 'uninstall-1.log'
    Assert-That ($code -eq 0) "uninstall succeeds (exit code $code)"
    # The uninstaller hands over to a copy of itself and returns before it has finished.
    Start-Sleep -Seconds 2
    Test-Uninstalled 'keeping data'
    Assert-That (Test-Path (Join-Path $dataDir 'logs')) 'data folder is kept'

    $code = Invoke-Silently $Setup @() 'install-3.log'
    Assert-That ($code -eq 0) "setup with kept data succeeds (exit code $code)"
    Test-Installed 'install with kept data'

    $code = Invoke-Silently $uninstaller @('/REMOVEDATA') 'uninstall-2.log'
    Assert-That ($code -eq 0) "uninstall with /REMOVEDATA succeeds (exit code $code)"
    Start-Sleep -Seconds 2
    Test-Uninstalled 'removing data'
    Assert-That (-not (Test-Path $dataDir)) 'data folder is removed'
}
finally {
    # Leaves the machine clean even if a step failed.
    if (Test-Path $uninstaller) { Invoke-Silently $uninstaller @('/REMOVEDATA') 'uninstall-cleanup.log' | Out-Null }
}

Write-Host "$($checks - $failures.Count) of $checks checks passed."
if ($failures.Count -gt 0) { throw "Setup test failed: $($failures -join '; ')" }

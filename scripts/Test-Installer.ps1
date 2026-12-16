# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
    Smoke test of the netmorph setup: silent install, service and command line, install over it, silent
    uninstall with and without /REMOVEDATA, install with prepared profiles, settings and central profiles,
    update through the service.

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

# The checks read the output of the command line.
$env:NETMORPH_LANGUAGE = 'en'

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
    foreach ($file in 'netmorph.admx', 'en-US\netmorph.adml', 'de-DE\netmorph.adml') {
        Assert-That (Test-Path "$installDir\policy\$file") "policy\$file is installed"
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

function Get-AutostartForAll {
    return (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run').PSObject.Properties['netmorph']?.Value
}

# Every text the policy template names has to be in both languages.
function Test-PolicyTemplate {
    Write-Host 'Policy template'
    $policy = Join-Path $root 'installer/policy'
    $template = Get-Content (Join-Path $policy 'netmorph.admx') -Raw
    $null = [xml] $template
    foreach ($language in 'en-US', 'de-DE') {
        $resources = ([xml] (Get-Content (Join-Path $policy "$language/netmorph.adml") -Raw)).policyDefinitionResources.resources
        foreach ($match in [regex]::Matches($template, '\$\((string|presentation)\.(\w+)\)')) {
            $table = $match.Groups[1].Value
            $id = $match.Groups[2].Value
            Assert-That ($resources."${table}Table".$table.id -contains $id) "$language has the $table $id"
        }
    }
}

# Installs with the files an administrator prepares: the profiles and settings of this computer, exported,
# changed and deployed after removing everything, then central profiles through the policy.
function Test-Deployment {
    Write-Host 'Deployment'
    $files = Join-Path ([IO.Path]::GetTempPath()) "netmorph deployment $PID"
    New-Item -ItemType Directory $files | Out-Null
    $profiles = Join-Path $files 'profiles.json'
    $settings = Join-Path $files 'settings.json'
    $central = Join-Path $files 'central.json'
    $policyKey = 'HKLM:\SOFTWARE\Policies\netmorph'
    $cli = "$installDir\netmorph.exe"
    try {
        $id = [guid]::NewGuid().ToString()
        # The schema version of the build, taken from an export of the installed program.
        $code = Invoke-Silently $Setup @() 'deployment-1.log'
        Assert-That ($code -eq 0) "setup for the export succeeds (exit code $code)"
        & $cli export $profiles | Out-Null
        & $cli deploy export-settings $settings | Out-Null
        Assert-That ($LASTEXITCODE -eq 0) "settings are exported (exit code $LASTEXITCODE)"
        Invoke-Silently $uninstaller @('/REMOVEDATA') 'deployment-2.log' | Out-Null
        Start-Sleep -Seconds 2

        $content = Get-Content $profiles -Raw | ConvertFrom-Json -AsHashtable
        $content['profiles'] = @(@{ id = $id; name = 'Deployed'; subprofiles = @() })
        $content | ConvertTo-Json -Depth 10 | Set-Content $profiles
        $content['profiles'] = @(@{ id = [guid]::NewGuid().ToString(); name = 'Central'; subprofiles = @() })
        $content | ConvertTo-Json -Depth 10 | Set-Content $central
        $content = Get-Content $settings -Raw | ConvertFrom-Json -AsHashtable
        $content['automationBeforeSignIn'] = $true
        $content['encryptProfiles'] = $true
        $content | ConvertTo-Json -Depth 10 | Set-Content $settings

        $missing = Invoke-Silently $Setup @("/PROFILES=`"$files\missing.json`"") 'deployment-3.log'
        Assert-That ($missing -ne 0) "a missing file ends setup (exit code $missing)"
        Assert-That (-not (Test-Path $installDir)) 'a missing file installs nothing'

        $arguments = "/PROFILES=`"$profiles`"", "/SETTINGS=`"$settings`"", '/MERGETASKS=autostartall'
        foreach ($run in 1, 2) {
            $code = Invoke-Silently $Setup $arguments "deployment-apply-$run.log"
            Assert-That ($code -eq 0) "setup with profiles and settings succeeds, run $run (exit code $code)"
            $listing = & $cli profiles
            Assert-That ([bool]($listing -match "^Deployed\s.*$id")) 'the profile is there with its ID'
            $status = & $cli status
            Assert-That ($status -contains 'Automatic activation before sign-in: on') 'activation before sign-in is on'
            Assert-That ($status -contains 'Encryption of the profile file: on') 'the profile file is encrypted'
            Assert-That ((Get-AutostartForAll) -eq "`"$installDir\netmorph-app.exe`" --tray") 'the app starts for all users'
        }

        New-Item -Force $policyKey | Out-Null
        Set-ItemProperty $policyKey CentralProfiles $central
        # The service reads the policy at its start.
        Restart-Service netmorph
        $listing = @()
        foreach ($try in 1..20) {
            $listing = & $cli profiles
            if ($listing -match '^Central\s') { break }
            Start-Sleep -Milliseconds 500
        }
        Assert-That ([bool]($listing -match '^Central\s')) 'the central profile is there'
        Assert-That ([bool]($listing -match '^Deployed\s')) 'the profile of the computer is still there'

        Set-Content $settings '{"netmorph": "settings", "unknown": true}'
        $code = Invoke-Silently $Setup @("/SETTINGS=`"$settings`"") 'deployment-invalid.log'
        Assert-That ($code -eq 101) "invalid settings end with exit code 101 (exit code $code)"

        Invoke-Silently $uninstaller @('/REMOVEDATA') 'deployment-uninstall.log' | Out-Null
        Start-Sleep -Seconds 2
        Test-Uninstalled 'after the deployment'
        Assert-That ($null -eq (Get-AutostartForAll)) 'the start for all users is removed'
    }
    finally {
        Remove-Item -Recurse -Force $policyKey -ErrorAction Ignore
        Remove-Item -Recurse -Force $files -ErrorAction Ignore
    }
}

# Updates through the service from the folder of the policy. The folder holds the setup under test with the name
# of a higher version, so the service reports after the update that this version is not the installed one. It is
# signed with a key made for the test, which the policy names.
function Test-Update {
    Write-Host 'Update through the service'
    $files = Join-Path ([IO.Path]::GetTempPath()) "netmorph update $PID"
    New-Item -ItemType Directory $files | Out-Null
    $policyKey = 'HKLM:\SOFTWARE\Policies\netmorph'
    $cli = "$installDir\netmorph.exe"
    $name = 'netmorph-99.0.0-setup.exe'
    $key = Join-Path $files 'test-key'
    $setupLog = Join-Path $installDir 'updates\setup.log'
    $sshKeygen = Join-Path $env:SystemRoot 'System32\OpenSSH\ssh-keygen.exe'
    if (-not (Test-Path $sshKeygen)) { $sshKeygen = (Get-Command ssh-keygen).Source }
    $checksum = Join-Path $files "$name.sha256"
    $writeChecksum = {
        param([string] $hash)
        Set-Content $checksum "$hash  $name"
        Remove-Item "$checksum.sig" -ErrorAction Ignore
        & $sshKeygen -q -Y sign -n netmorph-release -f $key $checksum 2>&1 | Out-Null
        if (-not (Test-Path "$checksum.sig")) { throw 'ssh-keygen wrote no signature.' }
    }
    $serviceId = { (Get-CimInstance Win32_Service -Filter "Name='netmorph'").ProcessId }
    try {
        $code = Invoke-Silently $Setup @() 'update-1.log'
        Assert-That ($code -eq 0) "setup before the update succeeds (exit code $code)"
        New-Item -Force $policyKey | Out-Null
        Set-ItemProperty $policyKey UpdateFolder $files
        $output = & $cli update check
        Assert-That ($LASTEXITCODE -eq 0) "an empty folder is no error (exit code $LASTEXITCODE)"
        Assert-That (-not ($output -match 'is available')) 'an empty folder has no new version'

        Copy-Item $Setup (Join-Path $files $name)
        $hash = (Get-FileHash -Algorithm SHA256 (Join-Path $files $name)).Hash.ToLowerInvariant()
        & $sshKeygen -q -t ed25519 -N '' -C test -f $key
        $before = & $serviceId

        Set-Content $checksum "$hash  $name"
        $output = & $cli update check 2>&1
        Assert-That (-not ($output -match 'is available')) 'a setup without signature is not offered'

        & $writeChecksum $hash
        $output = & $cli update install 2>&1
        Assert-That ($LASTEXITCODE -ne 0) "a signature of an unknown key is refused (exit code $LASTEXITCODE)"
        Assert-That ([bool]($output -match 'signature is not one of a trusted key')) 'the refusal names the signature'

        Set-ItemProperty $policyKey UpdateKey (Get-Content "$key.pub" -Raw).Trim()
        Add-Content $checksum ' '
        $output = & $cli update install 2>&1
        Assert-That ([bool]($output -match 'signature is not one of a trusted key')) 'a checksum changed after signing is refused'

        & $writeChecksum ('0' * 64)
        $output = & $cli update install 2>&1
        Assert-That ($LASTEXITCODE -ne 0) "a wrong checksum is refused (exit code $LASTEXITCODE)"
        Assert-That ([bool]($output -match 'checksum does not match')) 'the refusal names the checksum'
        Assert-That (-not (Test-Path $setupLog)) 'no refused setup was started'

        & $writeChecksum $hash
        $output = & $cli update install 2>&1
        Assert-That ($LASTEXITCODE -eq 0) "the update starts (exit code $LASTEXITCODE): $($output -join ' / ')"
        $done = $false
        foreach ($try in 1..120) {
            Start-Sleep -Seconds 1
            $now = & $serviceId
            if ($now -and $now -ne $before -and (Get-Content $setupLog -Raw -ErrorAction Ignore) -match 'Log closed') {
                $done = $true
                break
            }
        }
        Assert-That $done 'setup replaces the service'
        if (Test-Path $setupLog) { Copy-Item $setupLog (Join-Path $logDir 'update-2.log') }
        Assert-That (-not (Test-Path (Join-Path $installDir 'updates\pending.json'))) 'the new service has finished the update'
        Test-Installed 'after the update'
        $status = & $cli update status 2>&1
        Assert-That ([bool]($status -match 'Version 99\.0\.0 was not installed')) 'another version than the expected one is reported'

        Set-ItemProperty $policyKey DisableUpdates 1 -Type DWord
        $output = & $cli update check 2>&1
        Assert-That ($LASTEXITCODE -ne 0) "the policy switches updates off (exit code $LASTEXITCODE)"
        Assert-That ([bool]($output -match 'switched off by a policy')) 'the refusal names the policy'

        Invoke-Silently $uninstaller @('/REMOVEDATA') 'update-uninstall.log' | Out-Null
        Start-Sleep -Seconds 2
        Test-Uninstalled 'after the update'
    }
    finally {
        Remove-Item -Recurse -Force $policyKey -ErrorAction Ignore
        Remove-Item -Recurse -Force $files -ErrorAction Ignore
    }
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

    Test-PolicyTemplate
    Test-Deployment
    Test-Update
}
finally {
    # Leaves the machine clean even if a step failed.
    if (Test-Path $uninstaller) { Invoke-Silently $uninstaller @('/REMOVEDATA') 'uninstall-cleanup.log' | Out-Null }
}

Write-Host "$($checks - $failures.Count) of $checks checks passed."
if ($failures.Count -gt 0) { throw "Setup test failed: $($failures -join '; ')" }
# The last program above was refused on purpose; its exit code would fail the step of the CI.
exit 0

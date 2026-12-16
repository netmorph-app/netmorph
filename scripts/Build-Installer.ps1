# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
    Builds the netmorph setup: builds app, service and command line in release mode and compiles
    installer/netmorph.iss with Inno Setup.

.DESCRIPTION
    Output: <OutputDir>/netmorph-<version>-setup.exe. Details: docs/installer.md

    Inno Setup is taken from -InnoSetupDir, otherwise the pinned version is downloaded once into
    <ToolsDir>/innosetup-<version> (portable, without entries in Windows) after checking SHA-256 and
    signature.

.PARAMETER ToolsDir
    Folder for downloaded build tools. Default: environment variable NETMORPH_TOOLS_DIR, otherwise .tools
    in the repository.

.PARAMETER SourceUrl
    Where the source code of the build can be found, shown in the license notice of the setup.
    Default: environment variable NETMORPH_SOURCE_URL, otherwise the public repository. A build from
    changed source code needs the address of that source code.

.PARAMETER SkipBuild
    Takes the programs from the last release build instead of running cargo.
#>
[CmdletBinding()]
param(
    [string] $OutputDir = 'artifacts/installer',
    [string] $InnoSetupDir,
    [string] $ToolsDir = $env:NETMORPH_TOOLS_DIR,
    [string] $SourceUrl = $env:NETMORPH_SOURCE_URL,
    [switch] $SkipBuild
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest

# Pinned Inno Setup; update version and hash together.
$InnoVersion = '7.1.1'
$InnoUrl = "https://github.com/jrsoftware/issrc/releases/download/is-$($InnoVersion -replace '\.', '_')/innosetup-$InnoVersion-x64.exe"
$InnoSha256 = '8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0'

$DefaultSourceUrl = 'https://github.com/netmorph-app/netmorph'

$Programs = 'netmorph-app.exe', 'netmorph.exe', 'netmorph-service.exe'

$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$OutputDir = [IO.Path]::GetFullPath($OutputDir, $root)
if (-not $SourceUrl) { $SourceUrl = $DefaultSourceUrl }
$ToolsDir = if ($ToolsDir) { [IO.Path]::GetFullPath($ToolsDir, $root) } else { Join-Path $root '.tools' }

function Get-InnoSetupCompiler {
    if ($InnoSetupDir) {
        $iscc = Join-Path $InnoSetupDir 'ISCC.exe'
        if (-not (Test-Path $iscc)) { throw "ISCC.exe not found in $InnoSetupDir." }
        return $iscc
    }

    $dir = Join-Path $ToolsDir "innosetup-$InnoVersion"
    $iscc = Join-Path $dir 'ISCC.exe'
    if (Test-Path $iscc) { return $iscc }

    $download = Join-Path ([IO.Path]::GetTempPath()) "innosetup-$InnoVersion-x64.exe"
    Write-Host "Downloading Inno Setup $InnoVersion"
    Invoke-WebRequest $InnoUrl -OutFile $download
    $hash = (Get-FileHash $download -Algorithm SHA256).Hash
    if ($hash -ne $InnoSha256) { throw "Inno Setup download has SHA-256 $hash, expected $InnoSha256." }
    $signature = Get-AuthenticodeSignature $download
    if ($signature.Status -ne 'Valid') { throw "Inno Setup download has no valid signature: $($signature.StatusMessage)" }

    $process = Start-Process $download -Wait -PassThru -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', '/PORTABLE=1', "/DIR=`"$dir`"")
    Remove-Item $download
    if ($process.ExitCode -ne 0 -or -not (Test-Path $iscc)) { throw "Installing Inno Setup failed with exit code $($process.ExitCode)." }
    return $iscc
}

function Get-Commit {
    $commit = $env:GITHUB_SHA
    if (-not $commit) {
        $commit = git rev-parse HEAD
        if (git status --porcelain) { $commit += ' with local changes' }
    }
    return $commit
}

# License notice of installer/license-notice.txt followed by GPL-2.0 and GPL-3.0, with Windows line endings
# for the information page of Setup. The text of GPL-3.0 comes with the Rust toolchain.
function New-LicenseFile([string] $path, [string] $version) {
    $notice = (Get-Content installer/license-notice.txt -Raw).
        Replace('@VERSION@', $version).
        Replace('@COMMIT@', (Get-Commit)).
        Replace('@SOURCE@', $SourceUrl)
    $gpl3 = Join-Path (rustc --print sysroot) 'share/doc/rust/licenses/GPL-3.0-or-later.txt'
    $text = $notice + (Get-Content LICENSES/GPL-2.0-or-later.txt -Raw) + "`n`n" + (Get-Content $gpl3 -Raw)
    # With a byte order mark: without one Setup reads the file in the code page of the system.
    [IO.File]::WriteAllText($path, ($text -replace '\r?\n', "`r`n"), [Text.UTF8Encoding]::new($true))
}

$metadata = cargo metadata --no-deps --format-version 1 --locked | ConvertFrom-Json
$version = ($metadata.packages | Where-Object name -eq 'netmorph-app').version
$fileVersion = $version -replace '[-+].*$', ''
$release = Join-Path $metadata.target_directory 'release'
Write-Host "Building setup for netmorph $version"

$iscc = Get-InnoSetupCompiler

if (-not $SkipBuild) {
    cargo build --release --locked -p netmorph-app -p netmorph-cli -p netmorph-service
}

$staging = Join-Path $OutputDir 'staging'
if (Test-Path $staging) { Remove-Item -Recurse -Force $staging }
New-Item -ItemType Directory -Force $staging | Out-Null
foreach ($program in $Programs) {
    Copy-Item (Join-Path $release $program) $staging
}
Copy-Item -Recurse installer/policy $staging
New-LicenseFile (Join-Path $staging 'LICENSE.txt') $version
& (Join-Path $PSScriptRoot 'Export-ThirdPartyLicenses.ps1') -OutputDir $staging

& $iscc "/DAppVersion=$version" "/DFileVersion=$fileVersion" "/DStagingDir=$staging" "/O$OutputDir" '/Qp' installer/netmorph.iss

$setup = Get-Item (Join-Path $OutputDir "netmorph-$version-setup.exe")
Write-Host ("Setup: {0} ({1:N1} MiB)" -f $setup.FullName, ($setup.Length / 1MB))

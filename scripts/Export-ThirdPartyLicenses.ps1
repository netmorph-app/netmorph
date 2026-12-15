# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
    Writes the license texts of everything the programs are linked with into a folder, for the setup.

.DESCRIPTION
    THIRD-PARTY-LICENSES.txt: all crates of the three programs with license and source, followed by the
    license files from the crates, word for word and each text once. A crate without a license file is
    listed with its authors and the standard text of its license.
    RUST-LIBRARY-LICENSES.html: notices of the Rust standard library, as shipped with the toolchain.

    Fails if a crate has neither a license file nor a license with a known standard text.
    Called by Build-Installer.ps1. Details: docs/installer.md#license-texts

.PARAMETER OutputDir
    Folder for both files.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $OutputDir
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest

$root = Split-Path $PSScriptRoot -Parent
$OutputDir = [IO.Path]::GetFullPath($OutputDir, $root)

$Target = 'x86_64-pc-windows-msvc'
$Programs = 'netmorph-app', 'netmorph-cli', 'netmorph-service'
# Names of license files, also with a prefix or suffix such as LICENSE-MIT, or in a folder .licenses.
$LicenseName = '^(licen[sc]es?|copying|copyright|notice|unlicense|authors)([-_. ].*)?$'
# Test data and examples are not part of the programs.
$SkippedFolders = 'tests', 'test_fonts', 'examples', 'benches', 'html5lib-tests', 'xml5lib-tests'
$Rule = '=' * 80

# License files of a crate: its root, its source and folders named after licenses.
function Get-LicenseFile([string] $crateDir) {
    foreach ($file in Get-ChildItem $crateDir -Recurse -File -Force) {
        $folders = [IO.Path]::GetRelativePath($crateDir, $file.DirectoryName) -split '[\\/]'
        if ($folders | Where-Object { $_ -in $SkippedFolders }) { continue }
        if ($file.Extension -in '.rs', '.svg') { continue }
        if ($file.Name -match $LicenseName -or $folders -contains '.licenses') { $file }
    }
}

Push-Location $root
try {
    $metadata = cargo metadata --format-version 1 --locked --filter-platform $Target | ConvertFrom-Json
    # Normal dependencies only: build scripts and tests are not part of the programs.
    $tree = cargo tree --locked --target $Target --edges normal --prefix none --no-dedupe --format '{p}' $(
        $Programs | ForEach-Object { '--package', $_ })
    $sysroot = rustc --print sysroot
}
finally {
    Pop-Location
}

$packages = @{}
foreach ($package in $metadata.packages) { $packages["$($package.name) v$($package.version)"] = $package }
$crates = foreach ($line in $tree | Where-Object { $_ } | Sort-Object -Unique) {
    $key = ($line -split ' ')[0..1] -join ' '
    if (-not $packages.ContainsKey($key)) { throw "Crate $key of cargo tree is missing in cargo metadata." }
    # Crates of the workspace have no source.
    if ($packages[$key].source) { $packages[$key] }
}
$crates = @($crates | Sort-Object name, version -Unique)
if ($crates.Count -eq 0) { throw 'cargo tree lists no crates.' }

# Standard texts come with the Rust toolchain.
$rustDoc = Join-Path $sysroot 'share/doc/rust'
$standardTexts = [ordered]@{}
# Case-sensitive, unlike [ordered]@{}: texts that differ only in case stay apart.
$texts = [Collections.Specialized.OrderedDictionary]::new()
$overview = [Text.StringBuilder]::new()
$withoutFile = [Text.StringBuilder]::new()

foreach ($crate in $crates) {
    $name = "$($crate.name) $($crate.version)"
    [void] $overview.AppendLine("$name`n    License: $($crate.license)`n    Source:  https://crates.io/crates/$($crate.name)/$($crate.version)")

    $files = @(Get-LicenseFile (Split-Path $crate.manifest_path -Parent))
    foreach ($file in $files) {
        $text = (Get-Content $file.FullName -Raw) ?? ''
        $key = ($text -replace '\s+', ' ').Trim()
        if (-not $key) { continue }
        if (-not $texts.Contains($key)) { $texts[$key] = @{ Text = $text.Trim("`r", "`n"); Crates = [Collections.Generic.List[string]]::new() } }
        if (-not $texts[$key].Crates.Contains($name)) { $texts[$key].Crates.Add($name) }
    }
    if ($files.Count -gt 0) { continue }

    $known = @($crate.license -split '\s+(?:OR|AND)\s+|/|[()]' | Where-Object { $_ } |
        Where-Object { Test-Path (Join-Path $rustDoc "licenses/$_.txt") })
    if ($known.Count -eq 0) { throw "$name has no license file and no standard text for '$($crate.license)'." }
    foreach ($id in $known) { $standardTexts[$id] = Get-Content (Join-Path $rustDoc "licenses/$id.txt") -Raw }
    $authors = if ($crate.authors) { $crate.authors -join ', ' } else { "the authors of $($crate.name)" }
    [void] $withoutFile.AppendLine("$name`n    Copyright (c) $authors`n    License: $($crate.license)")
}

$out = [Text.StringBuilder]::new()
[void] $out.AppendLine(@"
Libraries in the programs of netmorph

The programs contain the libraries below. Their license texts follow the list.
The notices of the Rust standard library are in RUST-LIBRARY-LICENSES.html.

$($overview.ToString().TrimEnd())
"@)
foreach ($entry in $texts.Values) {
    [void] $out.AppendLine("`n$Rule`nLicense file of: $($entry.Crates -join ', ')`n$Rule`n`n$($entry.Text)")
}
if ($withoutFile.Length -gt 0) {
    [void] $out.AppendLine("`n$Rule`nLibraries without a license file, under the standard texts below`n$Rule`n`n$($withoutFile.ToString().TrimEnd())")
    foreach ($id in $standardTexts.Keys) {
        [void] $out.AppendLine("`n$Rule`nStandard text of $id`n$Rule`n`n$($standardTexts[$id].Trim("`r", "`n"))")
    }
}

New-Item -ItemType Directory -Force $OutputDir | Out-Null
[IO.File]::WriteAllText((Join-Path $OutputDir 'THIRD-PARTY-LICENSES.txt'), ($out.ToString() -replace '\r?\n', "`r`n"))
Copy-Item (Join-Path $rustDoc 'COPYRIGHT-library.html') (Join-Path $OutputDir 'RUST-LIBRARY-LICENSES.html')
Write-Host "License texts: $($crates.Count) crates, $($texts.Count) license files, $($standardTexts.Count) standard texts"

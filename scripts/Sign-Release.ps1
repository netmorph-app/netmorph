# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
    Signs the draft of a release, so that installed versions accept it as an update.

.DESCRIPTION
    Loads the setup and its checksum from the draft on GitHub, compares them, signs the checksum with
    ssh-keygen and adds the signature to the draft. The private key stays in the SSH agent, which asks for
    consent; the public keys come from RELEASE_KEYS in crates/core/src/update.rs.

    Needs gh, signed in with write access, and the OpenSSH of Windows with an agent that holds the key.
    Details: docs/development.md#signing

.PARAMETER Version
    Version of the draft without "v", for example 0.2.0.

.PARAMETER Reserve
    Signs with the reserve key instead of the first one.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidatePattern('^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$')]
    [string] $Version,
    [switch] $Reserve
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest

$root = Split-Path $PSScriptRoot -Parent
$repository = 'netmorph-app/netmorph'
# Same as NAMESPACE in crates/core/src/signature.rs.
$namespace = 'netmorph-release'
# Reaches the agents of Windows, unlike the one of Git.
$sshKeygen = Join-Path $env:SystemRoot 'System32\OpenSSH\ssh-keygen.exe'
$tag = "v$Version"
$setup = "netmorph-$Version-setup.exe"

$source = Get-Content (Join-Path $root 'crates/core/src/update.rs') -Raw
$keys = @([regex]::Matches($source, '"(ssh-ed25519 [A-Za-z0-9+/=]+)[^"]*"') | ForEach-Object { $_.Groups[1].Value })
if ($keys.Count -ne 2) { throw "Expected two keys in RELEASE_KEYS, found $($keys.Count)." }
$key = $keys[$Reserve ? 1 : 0]

$release = gh release view $tag --repo $repository --json isDraft,assets | ConvertFrom-Json
if (-not $release.isDraft) { throw "$tag is published already. A published version is not changed." }

# What gets signed has to come from the commit that was tagged here.
$local = git -C $root rev-parse "$tag^{commit}"
$remote = gh api "repos/$repository/commits/$tag" --jq .sha
if ($local -ne $remote) { throw "The tag $tag is $local here and $remote on GitHub." }

$folder = Join-Path ([IO.Path]::GetTempPath()) "netmorph-sign-$([guid]::NewGuid())"
New-Item -ItemType Directory $folder | Out-Null
try {
    gh release download $tag --repo $repository --dir $folder --pattern $setup --pattern "$setup.sha256"
    $checksumFile = Join-Path $folder "$setup.sha256"
    $checksum = (Get-FileHash -Algorithm SHA256 (Join-Path $folder $setup)).Hash.ToLowerInvariant()
    if ((Get-Content $checksumFile -Raw).Trim() -cne "$checksum  $setup") {
        throw "$setup.sha256 does not belong to the setup of the draft."
    }
    Write-Host "Commit:  $local"
    Write-Host "SHA-256: $checksum  $setup"

    $keyFile = Join-Path $folder 'release.pub'
    Set-Content $keyFile $key
    & $sshKeygen -Y sign -n $namespace -f $keyFile $checksumFile

    $signers = Join-Path $folder 'signers'
    Set-Content $signers "netmorph $key"
    $check = Start-Process $sshKeygen -NoNewWindow -Wait -PassThru -RedirectStandardInput $checksumFile -ArgumentList @(
        '-Y', 'verify', '-n', $namespace, '-I', 'netmorph', '-f', "`"$signers`"", '-s', "`"$checksumFile.sig`"")
    if ($check.ExitCode -ne 0) { throw 'The signature is not valid.' }

    gh release upload $tag "$checksumFile.sig" --repo $repository --clobber
    Write-Host "Signature added to the draft of $tag."
}
finally {
    Remove-Item -Recurse -Force -LiteralPath $folder
}

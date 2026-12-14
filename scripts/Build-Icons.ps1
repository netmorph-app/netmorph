# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
    Builds the icon files in assets/ from their SVG templates.

.DESCRIPTION
    Renders every size with resvg and packs the images as PNG into an ICO file. Sizes up to 24 pixels
    come from the small template (*-small.svg), which is drawn on whole pixels, larger ones from the
    full template.

      assets/netmorph.ico               program, windows and setup: 16 to 256 pixels
      assets/netmorph-problem.ico       tray icon with a problem: 16 to 64 pixels
      assets/wizard/netmorph-<n>.png    image at the top of the setup wizard, one per scaling

    The files are checked in, so a build needs no resvg. Run this script after changing a template and
    commit the result. Details: docs/user-interface.md#icon

.PARAMETER Resvg
    Path to resvg.exe. Default: resvg from PATH, install with `cargo install resvg --locked`.
#>
[CmdletBinding()]
param(
    [string] $Resvg = 'resvg'
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest

$root = Split-Path $PSScriptRoot -Parent
$assets = Join-Path $root 'assets'

# Largest size drawn from the small template.
$SmallUpTo = 24

$Icons = @(
    @{ Name = 'netmorph'; Sizes = 16, 20, 24, 32, 40, 48, 64, 256 },
    @{ Name = 'netmorph-problem'; Sizes = 16, 20, 24, 32, 40, 48, 64 }
)

# Image area of the setup wizard at 100 % to 250 % scaling (Inno Setup, WizardSmallImageFile).
$WizardSizes = 58, 77, 97, 116, 124, 143, 159

if (-not (Get-Command $Resvg -ErrorAction SilentlyContinue)) {
    throw "resvg not found. Install it with 'cargo install resvg --locked' or pass -Resvg."
}

$work = Join-Path ([IO.Path]::GetTempPath()) "netmorph-icons-$PID"
New-Item -ItemType Directory -Force $work | Out-Null
try {
    foreach ($icon in $Icons) {
        $images = foreach ($size in $icon.Sizes) {
            $template = if ($size -le $SmallUpTo) { "$($icon.Name)-small.svg" } else { "$($icon.Name).svg" }
            $png = Join-Path $work "$($icon.Name)-$size.png"
            & $Resvg --width $size --height $size (Join-Path $assets $template) $png
            [pscustomobject]@{ Size = $size; Data = [IO.File]::ReadAllBytes($png) }
        }

        # ICO: header, one 16-byte entry per image, then the images. PNG images keep their own
        # size and depth; the entry repeats them, with 0 for 256.
        $stream = [IO.MemoryStream]::new()
        $writer = [IO.BinaryWriter]::new($stream)
        $writer.Write([uint16]0)
        $writer.Write([uint16]1)
        $writer.Write([uint16]$images.Count)
        $offset = 6 + 16 * $images.Count
        foreach ($image in $images) {
            $edge = [byte]($image.Size % 256)
            $writer.Write($edge)
            $writer.Write($edge)
            $writer.Write([byte]0)
            $writer.Write([byte]0)
            $writer.Write([uint16]1)
            $writer.Write([uint16]32)
            $writer.Write([uint32]$image.Data.Length)
            $writer.Write([uint32]$offset)
            $offset += $image.Data.Length
        }
        foreach ($image in $images) { $writer.Write($image.Data) }
        $writer.Flush()

        $target = Join-Path $assets "$($icon.Name).ico"
        [IO.File]::WriteAllBytes($target, $stream.ToArray())
        Write-Host "$target ($($icon.Sizes -join ', ') px)"
    }

    $wizard = Join-Path $assets 'wizard'
    New-Item -ItemType Directory -Force $wizard | Out-Null
    foreach ($size in $WizardSizes) {
        & $Resvg --width $size --height $size (Join-Path $assets 'netmorph.svg') (Join-Path $wizard "netmorph-$size.png")
    }
    Write-Host "$wizard ($($WizardSizes -join ', ') px)"
}
finally {
    Remove-Item -Recurse -Force $work
}

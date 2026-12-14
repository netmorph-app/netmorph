# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

<#
.SYNOPSIS
    Creates the loopback adapter the IPv4 integration test configures.

.DESCRIPTION
    Installs a Microsoft KM-TEST Loopback Adapter (inbox driver netloop.inf),
    names it "netmorph-test" and sets the metric of its IPv4 and IPv6
    interfaces to 5000, so that gateways of the tests never carry traffic of
    the computer. The tests in netmorph-platform change only this adapter and
    only when they run with administrator rights.

    Below Ndi\params of its driver key it adds two driver properties that
    the driver ignores but CIM offers like any other, for the tests of the
    setting driver-properties: NetmorphTestChoice (enum, 0 or 1) and
    NetmorphTestNumber (int, 576 to 9000 in steps of 2).

    If an adapter with the name exists, only the driver properties are added
    where they are missing. Run in an elevated PowerShell;
    Remove-TestAdapter.ps1 removes the adapter again.
#>
[CmdletBinding()]
param(
    [string] $Name = 'netmorph-test'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not ([Security.Principal.WindowsPrincipal] $identity).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Administrator rights are needed: run the script in an elevated PowerShell.'
}

# Adds the test driver properties below Ndi\params of the driver key of the
# adapter, with their default values, as the installation of a driver does.
function Add-TestDriverProperties([Microsoft.Management.Infrastructure.CimInstance] $Adapter) {
    $class = 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}'
    $guid = $Adapter.InterfaceGuid
    $key = Get-ChildItem $class -ErrorAction SilentlyContinue |
        Where-Object { (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).NetCfgInstanceId -eq $guid } |
        Select-Object -First 1
    if (-not $key) {
        throw "The driver key of '$($Adapter.Name)' was not found."
    }
    $params = Join-Path $key.PSPath 'Ndi\params'
    $properties = @(
        @{ Keyword = 'NetmorphTestChoice'; Values = [ordered]@{
                ParamDesc = 'netmorph test choice'; type = 'enum'; default = '0' }
            Choices = [ordered]@{ '0' = 'Off'; '1' = 'On' } },
        @{ Keyword = 'NetmorphTestNumber'; Values = [ordered]@{
                ParamDesc = 'netmorph test number'; type = 'int'; default = '1500'
                min = '576'; max = '9000'; step = '2' }
            Choices = $null }
    )
    foreach ($property in $properties) {
        $path = Join-Path $params $property.Keyword
        if (Test-Path $path) { continue }
        New-Item -Path $path -Force | Out-Null
        foreach ($entry in $property.Values.GetEnumerator()) {
            Set-ItemProperty -Path $path -Name $entry.Key -Value $entry.Value
        }
        if ($property.Choices) {
            New-Item -Path (Join-Path $path 'enum') -Force | Out-Null
            foreach ($entry in $property.Choices.GetEnumerator()) {
                Set-ItemProperty -Path (Join-Path $path 'enum') -Name $entry.Key -Value $entry.Value
            }
        }
        Set-ItemProperty -Path $key.PSPath -Name $property.Keyword -Value $property.Values.default
    }
}

$existing = Get-NetAdapter -Name $Name -ErrorAction SilentlyContinue
if ($existing) {
    Add-TestDriverProperties $existing
    Write-Host "The adapter '$Name' exists already; its test driver properties are in place."
    return
}

# A root enumerated device of class Net with hardware ID *MSLOOP, then the
# driver for that ID. Windows has no inbox command for this.
Add-Type -Language CSharp -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public static class NetmorphLoopback
{
    [StructLayout(LayoutKind.Sequential)]
    struct DeviceInfo
    {
        public int Size;
        public Guid ClassGuid;
        public int Instance;
        public IntPtr Reserved;
    }

    [DllImport("setupapi.dll", SetLastError = true)]
    static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid classGuid, IntPtr parent);

    [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool SetupDiCreateDeviceInfoW(IntPtr set, string className, ref Guid classGuid,
        string description, IntPtr parent, int flags, ref DeviceInfo info);

    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr set, ref DeviceInfo info, int property,
        byte[] buffer, int size);

    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiCallClassInstaller(int function, IntPtr set, ref DeviceInfo info);

    [DllImport("setupapi.dll", SetLastError = true)]
    static extern bool SetupDiDestroyDeviceInfoList(IntPtr set);

    [DllImport("newdev.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr parent, string hardwareId, string inf,
        int flags, out bool restart);

    const int GenerateId = 1;           // DICD_GENERATE_ID
    const int HardwareIdProperty = 1;   // SPDRP_HARDWAREID
    const int RegisterDevice = 0x19;    // DIF_REGISTERDEVICE
    const int Force = 1;                // INSTALLFLAG_FORCE

    public static void Install(string inf)
    {
        Guid net = new Guid("4d36e972-e325-11ce-bfc1-08002be10318");
        const string id = "*MSLOOP";
        IntPtr set = SetupDiCreateDeviceInfoList(ref net, IntPtr.Zero);
        if (set == new IntPtr(-1)) throw new Win32Exception();
        try
        {
            DeviceInfo info = new DeviceInfo();
            info.Size = Marshal.SizeOf(typeof(DeviceInfo));
            if (!SetupDiCreateDeviceInfoW(set, "Net", ref net, null, IntPtr.Zero, GenerateId, ref info))
                throw new Win32Exception();
            // REG_MULTI_SZ: the ID and two terminating NULs.
            byte[] ids = Encoding.Unicode.GetBytes(id + "\0\0");
            if (!SetupDiSetDeviceRegistryPropertyW(set, ref info, HardwareIdProperty, ids, ids.Length))
                throw new Win32Exception();
            if (!SetupDiCallClassInstaller(RegisterDevice, set, ref info))
                throw new Win32Exception();
        }
        finally
        {
            SetupDiDestroyDeviceInfoList(set);
        }
        bool restart;
        if (!UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero, id, inf, Force, out restart))
            throw new Win32Exception();
    }
}
'@

$known = @(Get-NetAdapter -IncludeHidden | ForEach-Object InterfaceGuid)
[NetmorphLoopback]::Install((Join-Path $env:windir 'INF\netloop.inf'))

$adapter = $null
foreach ($second in 1..30) {
    Start-Sleep -Seconds 1
    $adapter = Get-NetAdapter -IncludeHidden |
        Where-Object { $_.InterfaceGuid -notin $known -and $_.InterfaceDescription -like '*KM-TEST Loopback*' } |
        Select-Object -First 1
    if ($adapter) { break }
}
if (-not $adapter) {
    throw 'The loopback adapter was installed, but did not show up within 30 seconds.'
}

Rename-NetAdapter -Name $adapter.Name -NewName $Name
foreach ($family in 'IPv4', 'IPv6') {
    Set-NetIPInterface -InterfaceIndex $adapter.ifIndex -AddressFamily $family -InterfaceMetric 5000
}
Add-TestDriverProperties $adapter

Write-Host "Created '$Name' ($($adapter.InterfaceDescription), $($adapter.InterfaceGuid))."

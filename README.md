<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/netmorph-wordmark-dark.svg">
    <img src="assets/netmorph-wordmark.svg" alt="netmorph" width="480">
  </picture>
</h1>

<h3 align="center">Network profiles switched in one click</h3>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--2.0--or--later-blue" alt="License: GPL-2.0-or-later"></a>
  <img src="https://img.shields.io/badge/status-early%20development-orange" alt="Status: early development">
  <img src="https://img.shields.io/badge/platform-Windows%2011%2024H2%2B-0078D4" alt="Platform: Windows 11 24H2 or later">
  <img src="https://img.shields.io/badge/built%20with-Rust-B7410E" alt="Built with Rust">
  <a href="https://buymeacoffee.com/greenlander"><img src="https://img.shields.io/badge/Buy%20me%20a%20coffee-FFDD00?logo=buymeacoffee&logoColor=black" alt="Buy me a coffee"></a>
</p>

netmorph keeps the network settings of each place in a profile: IP addresses, DNS, Wi-Fi, network drives, printer, proxy and more. One click in the tray, a command or a condition activates a profile, and another one switches everything back, for example to DHCP.

## Highlights

### One click per network

- **Profiles in a tree:** groups for sites and machines, notes, sorting by name or last activation, copy and paste of profiles and settings.
- **Subprofiles per adapter:** one profile sets the LAN and the Wi-Fi adapter at once, each tied to an adapter by GUID, MAC address or name, or to the first connected one.
- **Activate anywhere:** from the tray, the main window, the command line (`netmorph activate Plant`) or a shortcut, with a dialog that shows each step.
- **Read current settings:** turn the state of the computer into a profile, from the editor or with `netmorph capture`.

### Every network setting

- **IPv4 and IPv6:** DHCP or several static addresses with prefix, gateways with metric, DNS and WINS.
- **TCP/IP:** DNS suffix and registration, primary suffix and search list, NetBIOS, interface metric, persistent routes.
- **Adapter:** enable, disable or restart, driver properties such as speed and jumbo packets, own MAC address, protocol bindings, network category.
- **Hosts file:** entries per profile, flushed from the DNS cache at once.

### Wi-Fi

- **Scan** with signal, channel, band, standard and security of every access point.
- **Windows profiles:** create, edit, sort, export and import them, for the user or all users.
- **In a profile:** connect to a network or a given access point, or disconnect.
- **Options:** quick connect from the tray, switch to the strongest access point, radio off while a LAN cable is plugged in.

### Workplace

- **Network drives** with their own user name, the password kept in the Windows Credential Manager.
- **Default printer**, **proxy** of the user and the WinHTTP proxy of the computer.
- **Scripts and programs:** run scripts before and after the changes, end and start programs, elevated after a UAC prompt if needed.

### Automatic activation

- **Conditions** on adapters, Wi-Fi networks and signal strength, network names and categories, gateway MAC, VPN, ping, time and user, combined with *all* or *any*.
- **Before sign-in:** the service activates a profile on a computer nobody has signed in to yet.

### Tools

- **Adapter details:** IDs, addresses, leases, driver, driver properties and bindings of every adapter.
- **Console** for `ping`, `tracert`, `nslookup`, `netstat` and `ipconfig`, with a form for the options and live output.
- **Network scanner** for an address range or the neighbor cache: name, MAC address, vendor, response time and shares, with filter, favorites, Wake-on-LAN, export and the free addresses of a subnet.
- **Connections:** TCP connections, listening ports and UDP endpoints with process, addresses and state, live and with a filter.
- **Windows settings:** network connections, network settings, firewall, Device Manager and proxy settings from one menu, also in the tray.

### Safe by design

- **Two processes:** the app runs without administrator rights; a service makes the system changes and accepts only its own messages over a named pipe with an ACL.
- **Administration mode:** an administrator password protects activating, editing, single profiles or categories of settings, enforced by the service.
- **Updates on request:** netmorph tells about a new version and installs it through the service, without administrator rights and only with a valid signature; a policy sets an own folder or switches it off.
- **Ready for many computers:** silent setup with prepared profiles and settings, read-only profiles from a share, templates for group policies.
- **Hands off the rest:** routes, hosts entries, drives and radios that netmorph did not create stay untouched.
- **Private:** no account, no telemetry, no connection to the internet except the daily look at the releases on GitHub, which can be switched off, and loading the vendor list of the network scanner on request. Passwords never leave the Credential Manager, not even in an export, and the file with the profiles can be encrypted.

## Requirements

| | |
|---|---|
| System | Windows 11 24H2 or later, x64 |
| Rights | Administrator rights to install the service; the app runs as a standard user |

## Installation

> [!NOTE]
> netmorph is in early development. The setup is not signed, so Windows SmartScreen warns when it is started; each release carries a SHA-256 checksum to compare.

Download `netmorph-<version>-setup.exe` from the [latest release](https://github.com/netmorph-app/netmorph/releases/latest) and run it. It installs the app, the command line `netmorph` and the service, and starts the app with Windows. Silent:

```bat
netmorph-<version>-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
```

Later versions install from within netmorph, with "Install" in the hint about a new version or `netmorph update install`.

Uninstall from the Windows settings or with `unins000.exe /VERYSILENT` in the program folder; `/REMOVEDATA` also deletes the profiles. Details in [installer.md](docs/installer.md), many computers in [deployment.md](docs/deployment.md).

## Building and contributing

netmorph is written in Rust: GPUI with gpui-component for the user interface, the `windows` crate with CIM, IP Helper and the Native Wifi API for the system, and Inno Setup for the setup. Bug reports and ideas are welcome in the [issues](https://github.com/netmorph-app/netmorph/issues), pull requests as described in [CONTRIBUTING.md](CONTRIBUTING.md). Vulnerabilities are reported privately ([SECURITY.md](SECURITY.md)).

| Document | Contents |
|---|---|
| [development.md](docs/development.md) | Toolchain, commands, tests, workflow, CI, releases |
| [CHANGELOG.md](CHANGELOG.md) | Changes per version |
| [architecture.md](docs/architecture.md) | Crates, service and IPC, activation, log |
| [profile-store.md](docs/profile-store.md) | Profile format and setting types |
| [network.md](docs/network.md), [wifi.md](docs/wifi.md), [workplace.md](docs/workplace.md), [automation.md](docs/automation.md), [tools.md](docs/tools.md) | Behavior of the settings, Wi-Fi, automatic activation and tools |
| [user-interface.md](docs/user-interface.md) | User interface |
| [command-line.md](docs/command-line.md), [service.md](docs/service.md), [installer.md](docs/installer.md) | Command line, service, setup |
| [deployment.md](docs/deployment.md) | Prepared and central profiles, group policies, Intune |

## Support

netmorph is free and open source. If it saves you time, you can [buy me a coffee](https://buymeacoffee.com/greenlander) ☕

## Disclaimer

netmorph is not affiliated with Microsoft. Windows is a trademark of the Microsoft group of companies. Other product names belong to their owners and only identify the products.

The project is **AI-assisted**: much of the code and documentation is written with [Claude Code](https://claude.com/claude-code).

## License

Copyright (C) 2026 Christopher Anders

GPL-2.0-or-later, see [LICENSE](LICENSE). Dependencies under Apache-2.0, among them GPUI, are compatible with GPLv3 only, so programs that contain them are distributed under GPLv3 ([architecture.md](docs/architecture.md#license)). The setup contains the license texts of all bundled libraries.

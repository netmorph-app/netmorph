<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Changelog

Changes that users notice, newest version first, in the form of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions follow [Semantic Versioning](https://semver.org/); below 1.0, a minor version may change behavior. The section of a version becomes the text of its release ([releases](docs/development.md#releases)).

## [Unreleased]

### Changed

- The help of the command lines appears without bold and underlined text.

## [0.2.0] - 2026-12-16

From this version on, netmorph finds new versions and installs them on request. 0.1.0 cannot do that yet: the setup of 0.2.0 is run by hand, profiles and settings stay.

### Added

- Updates through the service: netmorph looks for a new version once a day, tells about it and installs it on request, without administrator rights. "Updates" under "Settings" and command `netmorph update`. Only setups signed with the release key are installed. The daily check can be switched off; the administration mode protects the installation.
- Policies "Switch off updates within netmorph" and "Folder with updates", the latter with an optional key for own setups, setting `checkForUpdates` for the deployment.

### Changed

- Setup ends the app in the sessions of other users as well, so that an update by a software deployment does not fail because of it.

## [0.1.0] - 2026-12-16

First release.

### Added

- Profiles in a tree with groups and subprofiles per adapter, activation from the main window, the tray, the command line and shortcuts, reading the current settings of the computer into a profile, export and import.
- Settings for IPv4, IPv6, DNS, WINS, routes, adapter state, driver properties, MAC address, protocol bindings, network category and hosts file.
- Wi-Fi: scan, Windows Wi-Fi profiles, connecting through a profile, quick connection from the tray, switching to the strongest access point, radio off while a LAN cable is plugged in.
- Network drives, default printer, proxy of the user and WinHTTP proxy, scripts and programs.
- Automatic activation by conditions, also before sign-in.
- Adapter details, console for network commands and network scanner.
- Setup with service, app and command line.
- Title bar with the netmorph wordmark, light or dark like Windows.
- The main window shows profiles changed on the command line or by another user as soon as it is opened or comes to the front. Unsaved changes stay.
- Programs and documents to start are chosen in the file dialog of Windows or typed.
- TCP connections, listening ports and UDP endpoints of the computer with process, addresses, state and a filter, in the tab "Connections" under "Tools".
- Administration mode: an administrator password protects exiting, activating, editing profiles and the settings, locks single profiles and restricts categories of settings. Command `netmorph admin`.
- Encryption of the profile file and its backups for the whole computer, under "Settings" or with `netmorph encryption`.
- Setup takes over prepared profiles and settings (`/PROFILES`, `/SETTINGS`) and can start netmorph for all users of the computer. Command `netmorph deploy`.
- Central profiles: the policy "Central profiles" names a file whose profiles every computer shows read-only. Templates for the group policy editor come with the setup.
- Menu "Windows settings" under "Tools" and in the tray: network connections, network settings, firewall, Device Manager and proxy settings.
- German and English for app, command line and messages of the service: language of Windows, or chosen under "Settings". `NETMORPH_LANGUAGE` sets it for scripts.

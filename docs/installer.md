<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Setup

## Overview

| Property | Value |
|---|---|
| Setup | `netmorph-<version>-setup.exe`, Inno Setup 7 from [installer/netmorph.iss](../installer/netmorph.iss), no MSI, not signed, about 10 MiB, German or English depending on the Windows language |
| Requirement | Windows 11 from 24H2 (build 26100, `MinVersion`), x64, administrator rights |
| Installation folder | `%ProgramFiles%\netmorph`, without a folder page. Another target (for example `/DIR=`) aborts before copying. The folder is in the system `PATH`. |
| Programs | `netmorph-app.exe` (shortcut in the Start menu), `netmorph.exe`, `netmorph-service.exe`, with static C runtime ([development.md](development.md#layout)) |
| Service | `netmorph`, installed and started by Setup ([service.md](service.md)) |
| Policy templates | `policy\netmorph.admx` with `en-US` and `de-DE` from [installer/policy](../installer/policy) ([deployment.md](deployment.md#policies)) |
| Uninstaller | `unins000.exe` in the installation folder, entry "netmorph" under Settings → Apps |

Every version ships the same files (three programs, policy templates, `LICENSE.txt`, two files with [license texts](#license-texts)); Setup deletes nothing before copying. Setups of the same version overwrite each other; for a release, `version` in `[workspace.package]` must increase.

## Installing

After the info page with the [license notice](#license-notice), Setup offers on the first installation:

| Task | Name for `/TASKS` | Default |
|---|---|---|
| Start netmorph when I sign in to Windows | `autostart` | on |
| Start netmorph for all users of this computer | `autostartall` | off |
| Desktop shortcut | `desktopicon` | off |

- The autostart applies to the account that runs Setup and is the same value as "Start with Windows" in the app. It is not offered on an update; the previous setting stays.
- `autostartall` writes the same value below `HKLM` for every user and takes the place of `autostart`. It is also offered on an update, with the previous choice; without it, Setup removes the value.
- After copying, Setup installs the service with `netmorph-service install`. If that fails, the programs stay installed, Setup shows the message (in silent mode only in the log) and ends with exit code 100. The service creates the data folder on its first start.
- At the end Setup can start the app without administrator rights.

### Silent

With administrator rights:

```text
netmorph-0.2.0-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART [/MERGETASKS="!autostart"] [/PROFILES=<file>] [/SETTINGS=<file>] [/LOG="C:\Temp\netmorph-setup.log"]
```

`/PROFILES` and `/SETTINGS` take over prepared profiles and settings ([deployment.md](deployment.md#silent-installation)): Setup checks before copying that the files exist, and after setting up the service runs `netmorph deploy apply`. Both also work without the silent mode.

`/SILENT` instead of `/VERYSILENT` shows the progress, `/MERGETASKS="desktopicon"` creates the desktop shortcut. Further parameters: [Setup Command Line Parameters](https://jrsoftware.org/ishelp/index.php?topic=setupcmdline).

| Exit code | Meaning |
|---|---|
| 0 | success |
| 1 to 8 | failed or cancelled ([Setup Exit Codes](https://jrsoftware.org/ishelp/index.php?topic=setupexitcodes)); 7 also for a target outside `%ProgramFiles%` or a missing file of `/PROFILES` or `/SETTINGS` |
| 100 | programs installed, service not installed; message in the log |
| 101 | programs and service installed, profiles or settings not applied; message in the log |

## Updating

The new Setup is installed over the installed version. Setup stops the service with `netmorph-service stop`, closes a running app (interactively after a prompt, silently without one; unsaved changes in the editor are lost), replaces the programs, installs the service again and starts it. Data is kept. If Setup aborts before copying, it starts the previous service again. It does not restart the app; an [update through the service](#updates-through-the-service) does. A service installed by hand from another folder is moved to `%ProgramFiles%`.

### Running app

- Setup closes the app through the Restart Manager (`CloseApplications=force`) and checks only `netmorph-app.exe` (`CloseApplicationsFilter`). Shortly after an installation, system services (Cryptographic Services, Application Identity) still hold the new programs open; without the filter a silent update would abort with exit code 5.
- The Restart Manager closes programs only in the session of Setup. Before copying, Setup therefore ends the app in all other sessions with `taskkill /F`: those of other users, and every one if the service or a software deployment runs Setup in session 0.
- GPUI handles `WM_ENDSESSION` in its hidden window and ends the app without a prompt, at the end of the session as well as through the Restart Manager. The app removes its tray icon in doing so (`on_app_quit` in `Shell`); otherwise it would remain until the next mouse movement.

## Updates through the service

The service looks for new versions and installs them with Setup. Users need no administrator rights; nothing is loaded or installed before one of them asks for it.

| Place | Use |
|---|---|
| App | Notification once per version, hint above the content with "Install", group "Updates" under [Settings](user-interface.md#settings-area) |
| Command line | `netmorph update status\|check\|install\|daily-check` ([command-line.md](command-line.md#console-program)) |

### Check

- **Source:** the address `releases/latest` of the repository on GitHub, which redirects to the newest release; its tag holds the version. Drafts and prereleases do not count. The programming interface of GitHub is not used, because its limit per address would be reached by many computers behind one gateway. The policy `UpdateFolder` names a [folder](deployment.md#updates) instead.
- **When:** once a day by the service, for the first time 2 minutes after its start, after a failure again after an hour; at any time with "Check now" or `netmorph update check`. The daily check is on by default and can be switched off for the computer (`checkForUpdates` in `settings.json`, [deployment.md](deployment.md#settings-file)).
- GitHub sees the IP address of the computer and the name `netmorph` as user agent, nothing else.
- Only a version higher than the installed one is offered. The result stays in the memory of the service; the app asks for it with the profiles and every hour.

### Installation

1. The app asks about unsaved changes and sends `installUpdate` with the version shown. The service refuses another version than the one it found last, a running activation and, if protected, a caller without the [administrator password](service.md#administration-mode).
2. The service loads `netmorph-<version>-setup.exe`, at most 100 MiB, and the files with `.sha256` and `.sha256.sig` next to it. It checks the [signature](#signature) of the checksum file, then the SHA-256 checksum and the version in it. The file names are built from the version.
3. It writes the setup to `updates` in the installation folder, which only administrators can change, and `pending.json` with the versions and the sessions the app runs in. Then it starts Setup silently as LocalSystem, with the log `updates\setup.log`.
4. Setup stops the service, ends the app, replaces the programs and starts the new service.
5. The new service reads `pending.json` once, logs the success and starts the app again in its sessions with the rights of each user: with the window for whoever asked in the app, otherwise with the tray icon only.

If Setup gives up, the previous service starts again, reports the problem and brings the app back. A service outside `%ProgramFiles%` is not updated. Files: `update.rs` in `netmorph-core` (versions, checksum, `pending.json`), `updates.rs` in `netmorph-platform` (source) and `netmorph-service` (sequence).

### Signature

- The file with the checksum, which names the setup with its version, is signed with Ed25519 in the format of OpenSSH (`ssh-keygen -Y sign`, namespace `netmorph-release`, SHA-512). Without a valid signature the service does not start the setup, wherever it comes from.
- The public keys are part of the program (`RELEASE_KEYS` in `crates/core/src/update.rs`): one in use and one as a reserve. The private keys are neither in the repository nor on GitHub; a release is signed by hand ([development.md](development.md#signing)). Whoever takes over the account on GitHub or can write the folder of the policy therefore cannot hand out a setup of their own.
- For setups an administrator built, the policy `UpdateKey` names a further public key. It counts only for the folder of `UpdateFolder`.
- The signature does not tell whether the code is good: whoever could change the source code or the build before the release was signed is not held back by it. An older version with its signature is not installed, because only higher versions than the installed one are.
- The client names only a version. Address, folder and file names come from the program or from a policy that only administrators can set.

A setup started by hand is not checked. `ssh-keygen` checks the files of a release; the file `signers` holds one line, `netmorph` and the public key (`netmorph ssh-ed25519 AAAA…`):

```text
ssh-keygen -Y verify -f signers -I netmorph -n netmorph-release -s netmorph-<version>-setup.exe.sha256.sig < netmorph-<version>-setup.exe.sha256
```

## Uninstalling

Through Settings → Apps → netmorph, or silently with administrator rights:

```text
"%ProgramFiles%\netmorph\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART [/REMOVEDATA]
```

Uninstalling ends running instances of the app without a prompt (`taskkill /F`) and removes the service, programs, license texts, shortcuts and the `PATH` entry, the autostart for all users, and for the uninstalling account also the autostart and the notification registration (`HKCU\Software\Classes\AppUserModelId\netmorph.app`). In other accounts these entries remain; an orphaned autostart has no effect.

`%ProgramData%\netmorph` remains, and a later installation takes it over. `/REMOVEDATA` deletes it and `%LOCALAPPDATA%\netmorph` of the uninstalling account. There is no page to choose this, because uninstalling through the Windows settings runs without own pages.

## License notice

- `LICENSE.txt` is in the installation folder and appears in Setup as an info page (`InfoBeforeFile`), not as a license page with consent, because the GPL does not require consent to use the program.
- The build script assembles it from [installer/license-notice.txt](../installer/license-notice.txt) and the texts of GPL-2.0 and GPL-3.0 (from the Rust toolchain), because the programs as a whole are distributed under GPLv3 ([architecture.md](architecture.md#license)). The notice names the version, the copyright, the conditions in short form, the files with the [license texts](#license-texts) of the bundled libraries, the location of the source code and the commit of the build.
- The address of the source code is the public repository. Whoever builds and distributes a setup from changed source code sets the address of that source code with `NETMORPH_SOURCE_URL`; the [CI](development.md#ci) takes the repository of the run.

### License texts

[scripts/Export-ThirdPartyLicenses.ps1](../scripts/Export-ThirdPartyLicenses.ps1) writes two files for the installation folder:

| File | Content |
|---|---|
| `THIRD-PARTY-LICENSES.txt` | All crates in the three programs (`cargo tree`, only normal dependencies for Windows) with license and address on crates.io, then their license files word for word, each text once |
| `RUST-LIBRARY-LICENSES.html` | Notices of the Rust standard library, from the Rust toolchain |

A crate without a license file is listed with its authors and the standard text of its license from the Rust toolchain. If there is none for the license, the build fails; the script then needs the text.

## Building the setup

In PowerShell 7 in the repository root: `.\scripts\Build-Installer.ps1`. The script

1. on the first call downloads Inno Setup in version `$InnoVersion` (currently 7.1.1) from the releases on GitHub as a portable copy to `.tools/innosetup-<version>` and checks SHA-256 and signature,
2. builds the three programs with `cargo build --release --locked`,
3. copies them and the policy templates to `artifacts/installer/staging` and creates `LICENSE.txt` and the [license texts](#license-texts) there,
4. compiles [installer/netmorph.iss](../installer/netmorph.iss) to `artifacts/installer/netmorph-<version>-setup.exe`.

| Parameter | Environment variable | Effect |
|---|---|---|
| `-SourceUrl <URL>` | `NETMORPH_SOURCE_URL` | address of the source code in the license notice instead of the public repository |
| `-ToolsDir <folder>` | `NETMORPH_TOOLS_DIR` | folder for Inno Setup instead of `.tools` |
| `-InnoSetupDir <folder>` | – | use an existing Inno Setup |
| `-SkipBuild` | – | programs from the last release build, without `cargo build` |

Version from `[workspace.package]` of the root `Cargo.toml`, commit from `GITHUB_SHA` or `git rev-parse HEAD` (with "with local changes" if the working tree has changes), build folder from cargo (also `CARGO_TARGET_DIR`). A new version of Inno Setup goes into the script with version number and SHA-256.

### Smoke test

`.\scripts\Test-Installer.ps1`, with administrator rights: installs the most recently built Setup silently, checks service, command line, license texts, `PATH` and shortcut, installs again over it, uninstalls with and without `/REMOVEDATA` and checks each time what was removed and what remains. Then it exports the settings, changes them and installs with `/PROFILES`, `/SETTINGS` and `autostartall`, twice, sets the policy for central profiles and checks that a missing file and invalid settings are reported. Finally it updates through the service from a folder named by the policy, with a missing and a wrong signature and a wrong checksum first, and switches updates off by the policy. It also checks that the policy templates have every text in both languages. Logs of Setup and uninstaller in `artifacts/installer/logs`.

The test refuses to start if the service `netmorph` or `%ProgramData%\netmorph` exists, because it deletes the data folder. On development computers, the data folder must therefore be backed up and the own service removed first. In the CI both scripts run in the job `windows-build` ([development.md](development.md#ci)).

## Inno Setup license

[Inno Setup](https://jrsoftware.org/isinfo.php) by Jordan Russell and Martijn Laan; the [license](https://github.com/jrsoftware/issrc/blob/main/license.txt) permits any use, including distributing a product, and asks for a mention in the documentation. Inno Setup is not in the repository.

## Limits

- The setup has no Authenticode signature: SmartScreen warns when a downloaded setup file is started. The [signature](#signature) of the updates does not change that.
- The autostart of a user belongs to the user; the [administration mode](service.md#administration-mode) locks it only in the app.
- Updates through the service: the connection uses the proxy that Windows detects for the computer or that is set for WinHTTP, not the one of a user; where only the latter leads to the internet, the check fails. Going back to an earlier version is possible only with Setup.

## Not chosen

| Approach | Reason |
|---|---|
| MSI with WiX | From WiX 6 the binary packages fall under the EULA "Open Source Maintenance Fee" with fees for companies; WiX 5 has received no security updates since February 2026 |
| Source code as an archive in Setup | Incomplete without the source code of the dependencies, with it a multiple of the Setup size |
| License texts with `cargo-about` | Misses license files that do not match its detection, for example of the `windows` crates and the icons, and replaces them with a standard text without the copyright notice |
| Update that replaces only the changed programs | Setup already stops the service, closes the app and goes back if it cannot; a second way would need the same |
| Setup in the data folder | The new service opens everything there exclusively to [secure it](service.md#data-folder), while Setup still runs |
| Signing in the CI | The key would be a secret on GitHub, and whoever takes over the account could use it |
| Crate `ssh-key` for the signature | Brings about 30 crates, among them ciphers and other signature methods, for one check. For a known key all but the last 64 bytes of a signature are fixed, so `signature.rs` compares them |
| Update without being asked | It ends the app and can interrupt work; administrators of many computers have their software deployment |
| Own message window for `WM_ENDSESSION` | GPUI already handles the message |

<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Deployment on many computers

Silent installation with prepared profiles and settings, central profiles from one file, and the way through group policies, Intune and other software deployment. Setup itself: [installer.md](installer.md).

| Goal | Way | Later changes |
|---|---|---|
| Profiles as a start, which each computer may change | `/PROFILES` of Setup | No: a computer with profiles of its own keeps them |
| The same profiles everywhere, read-only | Policy [`CentralProfiles`](#policies) | Yes, by replacing the file |
| Administrator password, activation before sign-in, encryption | `/SETTINGS` of Setup | Yes, by applying a new file |
| App with the tray icon for every user | Task `autostartall` of Setup | With Setup |
| Versions an administrator chose, or no updates by users | Policies [`UpdateFolder` and `DisableUpdates`](#updates) | Yes |

All of them can be combined.

## Preparing the files

On one computer with netmorph, the reference computer:

1. Create the profiles. For the adapter, "first connected" or a name fits many computers; a GUID or a MAC address fits only one.
2. Set what the [settings file](#settings-file) holds: under "Settings" the activation before sign-in, the encryption and the administrator password with its rules.
3. Write both files, the second command with administrator rights:

```text
netmorph export profiles.json
netmorph deploy export-settings settings.json
```

Passwords are never in `profiles.json` ([profile-store.md](profile-store.md#secrets)). Each user enters the password of a network drive once.

### Settings file

JSON, read strictly: an unknown property or a wrong value is an error and changes nothing. What is missing stays as it is on the computer.

```json
{
  "netmorph": "settings",
  "automationBeforeSignIn": true,
  "checkForUpdates": false,
  "encryptProfiles": true,
  "administration": {
    "passwordHash": "$argon2id$v=19$…",
    "rules": { "protected": ["editProfiles", "settings"] }
  }
}
```

| Property | Content |
|---|---|
| `netmorph` | Always `settings` |
| `automationBeforeSignIn` | [Activation before sign-in](service.md#before-sign-in) |
| `checkForUpdates` | Daily [check for a new version](installer.md#check). `false` switches off only the check by itself, the policy [`DisableUpdates`](#updates) the updates as a whole |
| `encryptProfiles` | [Encryption of the profile file](profile-store.md#encryption) |
| `administration` | Hash of the administrator password and rules as in `administration.json` ([service.md](service.md#file)). Replaces password and rules of the computer. `lockedProfiles` that the computer does not have are left out. Without a password on the reference computer the property is missing |

- The file holds a hash, not the password. Whoever can read it can try passwords on a computer of their own: choose a long password and let only administrators and the computers read the file.
- The preferences of a user, such as the clicks on the tray icon, are not part of it.

## Silent installation

With administrator rights, or as LocalSystem:

```text
netmorph-0.1.0-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /MERGETASKS=autostartall /PROFILES=profiles.json /SETTINGS=settings.json
```

| Parameter | Effect |
|---|---|
| `/PROFILES=<file>` | Takes over the profiles of an export with their IDs, unless the computer already has groups or profiles of its own |
| `/SETTINGS=<file>` | Applies a [settings file](#settings-file) |
| `/MERGETASKS=autostartall` | Starts the app with the tray icon for every user. Without it, the autostart applies only to the account that runs Setup, with software deployment to nobody |

- A relative path starts at the folder of the setup file. Paths with spaces need quotes: `/PROFILES="C:\Temp\my profiles.json"`.
- A missing file ends Setup with exit code 7 before anything is installed. Exit code 101: installed, but the files could not be applied; the reason is in the log of Setup (`/LOG=<file>`). All exit codes: [installer.md](installer.md#silent).
- The same parameters work for an update. The profiles of the computer then stay, the settings are applied again.

Without Setup, with administrator rights:

```text
netmorph deploy apply --profiles profiles.json --settings settings.json
```

- Both files are checked first; if one is invalid, nothing changes.
- The [administration mode](service.md#administration-mode) does not hold it back: an administrator can replace the password anyway.
- Because the profiles keep their IDs, a shortcut or task with `--activate <ID>` works on every computer. `netmorph profiles` shows the IDs.

## Central profiles

The service reads the file named by the policy and shows its profiles behind those of the computer. Users activate and duplicate them, but neither change nor delete them; conditions for the automatic activation work as in any other profile. Behavior, copy and limits: [profile-store.md](profile-store.md#central-profiles).

1. Export the profiles on the reference computer, put the file on a share.
2. Permissions on share and file: read for the computers (the group "Domain Computers"), write only for administrators. The service [signs in to the share as the computer](https://learn.microsoft.com/en-us/windows/win32/services/localsystem-account), not as the user.
3. Set the policy to the path, for example `\\server\netmorph\profiles.json`.

- The computers take over a changed file within 15 minutes, a changed policy within a minute after it has arrived. `netmorph status` shows the file, the number of profiles and the last reading or the problem.
- Replace the file as a whole, for example by renaming a finished copy. A half written file is refused, and the profiles read before stay.
- **Whoever can write the file decides what runs on the computers:** profiles can contain scripts and programs that run in the session of the user who activates them, and settings that the service applies with system rights. This applies to a path on the computer as well; a folder that users can write to does not fit.

## Updates

By default the service looks for a new version on GitHub once a day, and every user may install it through the service without administrator rights ([installer.md](installer.md#updates-through-the-service)). For managed computers:

| Goal | Way |
|---|---|
| New versions only through the software deployment | Policy `DisableUpdates`: no check, no hint, no installation through the service. Setup still updates |
| Users install the versions an administrator releases | Policy `UpdateFolder`: netmorph offers only what is in the folder and does not ask GitHub |
| Installation only with the administrator password | Rule "Updates" of the [administration mode](service.md#administration-mode) |
| No daily check, updates on request | `"checkForUpdates": false` in the [settings file](#settings-file) |

For the folder:

1. Copy the three files of a release, `netmorph-<version>-setup.exe` and the same name with `.sha256` and `.sha256.sig`, with their names; the last one last. The highest version with all three files counts; one without signature is not offered.
2. Permissions as for [central profiles](#central-profiles): read for the computers, write only for administrators.

The service runs the setup as LocalSystem, but only with a valid [signature](installer.md#signature). Whoever can write the folder can hold back versions, not hand out a setup of their own.

For setups built from changed source code, sign the checksum with an own key and name its public part in the policy `UpdateKey`:

```text
ssh-keygen -t ed25519 -f update-key
ssh-keygen -Y sign -n netmorph-release -f update-key netmorph-<version>-setup.exe.sha256
```

Whoever has this key and can write the folder gets system rights on the computers. If both policies are set, `DisableUpdates` counts. The service reads them at every check and every installation.

## Policies

Key `HKLM\SOFTWARE\Policies\netmorph`, writable only for administrators:

| Value | Type | Content |
|---|---|---|
| `CentralProfiles` | `REG_SZ` or `REG_EXPAND_SZ` | Absolute path of the file with the [central profiles](#central-profiles), on a share or on the computer. Missing or empty: no central profiles |
| `DisableUpdates` | `REG_DWORD` | 1 switches the [updates](#updates) through the service off. Missing or 0: on |
| `UpdateFolder` | `REG_SZ` or `REG_EXPAND_SZ` | Absolute path of the folder with the [updates](#updates). Missing or empty: the releases on GitHub |
| `UpdateKey` | `REG_SZ` | Public Ed25519 key (`ssh-ed25519 AAAA…`) that the setups in this folder may be signed with besides those of netmorph. Missing: only the keys of netmorph |

Setup puts templates for the group policy editor into `%ProgramFiles%\netmorph\policy`: `netmorph.admx` with the languages `en-US` and `de-DE`. The policies are under Computer Configuration, Administrative Templates, netmorph.

## Group policy

The software installation of group policies takes [Windows Installer packages](https://learn.microsoft.com/en-us/troubleshoot/windows-server/group-policy/use-group-policy-to-install-software); Setup is a program. A startup script of the computer installs it instead. It [runs as Local System](https://learn.microsoft.com/en-us/previous-versions/windows/it-pro/windows-server-2012-r2-and-2012/dn789196(v=ws.11)).

1. Put the setup file, `profiles.json`, `settings.json` and the script into a folder of a share that only the computers and administrators can read.
2. Add the script under Computer Configuration, Policies, Windows Settings, Scripts, Startup:

```powershell
$version = '0.1.0'
$key = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{3C9E5B1A-7D42-4F0E-B6A8-2E91D4C07F35}_is1'
if ((Get-ItemProperty $key -ErrorAction Ignore).DisplayVersion -eq $version) { exit 0 }

$setup = Join-Path $PSScriptRoot "netmorph-$version-setup.exe"
$arguments = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/MERGETASKS=autostartall',
    '/PROFILES=profiles.json', '/SETTINGS=settings.json', '/LOG=C:\Windows\Temp\netmorph-setup.log'
exit (Start-Process $setup -ArgumentList $arguments -Wait -PassThru).ExitCode
```

3. For central profiles copy `netmorph.admx` and the language folders into the [Central Store](https://learn.microsoft.com/en-us/troubleshoot/windows-client/group-policy/create-and-manage-central-store), `\\<domain>\SYSVOL\<domain>\policies\PolicyDefinitions`, and enable "Central profiles".

The script installs only another version than the one present. To apply new settings without a new version, run `netmorph deploy apply` in a script of its own. If users can install [updates](#updates) themselves, the comparison would put the version of the script back; set `DisableUpdates`, or compare with greater than or equal.

## Intune

As a [Win32 app](https://learn.microsoft.com/en-us/intune/intune-service/apps/apps-win32-add): pack the setup file, `profiles.json` and `settings.json` from one folder into an `.intunewin` file.

| Field | Value |
|---|---|
| Install command | `netmorph-0.1.0-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /MERGETASKS=autostartall /PROFILES=profiles.json /SETTINGS=settings.json` |
| Uninstall command | `"C:\Program Files\netmorph\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART` |
| Install behavior | System |
| Return codes | 0 success; 7, 100 and 101 failed |
| Requirements | x64, Windows 11 24H2 |
| Detection rule | Registry, key `HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\{3C9E5B1A-7D42-4F0E-B6A8-2E91D4C07F35}_is1`, value `DisplayVersion`, version comparison, greater than or equal to `0.1.0`, not associated with a 32-bit app |

For central profiles either import `netmorph.admx` with `en-US\netmorph.adml` as a [custom template](https://learn.microsoft.com/en-us/intune/intune-service/configuration/administrative-templates-import-custom) (a preview of Intune that takes only `en-US`), or set the value under [Policies](#policies) with a PowerShell script. A computer that does not belong to the domain of the share cannot sign in to it; there the file goes to the computer, into a folder only administrators can write to, for example as a further Win32 app.

## Other software deployment

Any system that runs a program with administrator rights or as LocalSystem fits: the command of [Silent installation](#silent-installation), success with exit code 0, detection through the registry value `DisplayVersion` as with Intune.

## Limits

- Checked with the setup in the CI (installation with files, policy in the registry, uninstallation), not in a domain or with Intune.
- Central profiles come from a file, not from a web address, and are the same for all users of a computer.
- The setup is not signed and not an MSI package ([installer.md](installer.md#limits)).
- `/SETTINGS` cannot remove an administrator password; `netmorph admin remove-password` does, elevated.

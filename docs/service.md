<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Service

Operation of the service `netmorph`, data folder and troubleshooting. Structure, pipe and protocol: [Connection to the service](architecture.md#connection-to-the-service); activation and log: [Activation sequence](architecture.md#activation-sequence).

## Overview

| Property | Value |
|---|---|
| Service name, display name | `netmorph`, `netmorph Service` |
| Program, account | `netmorph-service.exe`, LocalSystem, own process |
| Start type | Automatic |
| On failure | Restart after 5 s, 30 s, 60 s, also when the service itself exits with an error code. The counter is reset after one day. |
| Data folder | `%ProgramData%\netmorph\`, SYSTEM and administrators only ([data folder](#data-folder)) |

The setup installs the service and removes it on uninstall ([installer.md](installer.md)). The commands below are needed only for troubleshooting and on development machines.

## Commands

In a command prompt with administrator rights:

```text
netmorph-service install      Install (or update) the service and start it
netmorph-service uninstall    Stop and remove the service
netmorph-service start        Start the service
netmorph-service stop         Stop the service
netmorph-service help         Help
```

- `install` installs the service for exactly the program file that was called. It must be located under `%ProgramFiles%`, because whoever can replace the program file of a service runs code as SYSTEM; otherwise `install` ends with exit code 1 without changing anything ([development](#development)). An existing service is stopped; path, account, start type, description and restart settings are overwritten; then it starts again.
- `uninstall` also ends without an error if the service is not installed. Both commands are therefore suitable for silent installations and scripts.
- Without an argument, the program is the service itself; this is how the service control manager calls it.
- On success no command prints anything; errors go to stderr.

| Exit code | Meaning |
|---|---|
| 0 | Success |
| 1 | Error, e.g. service not installed, program file not under `%ProgramFiles%`, or state not reached within 30 s |
| 2 | Unknown command or wrong arguments |
| 5 | No administrator rights |

## Checking the status

`netmorph status`, without administrator rights. If the service is running, it shows version and protocol version, the own user as seen by the service, the [state of the profiles](#data-folder) whether activation before sign-in, the [encryption of the profiles](profile-store.md#encryption) and the daily [check for a new version](installer.md#updates-through-the-service) are switched on, and a new version that was found, with [central profiles](profile-store.md#central-profiles) also their file, number and last reading or the problem, exit code 0. Otherwise the reason goes to stderr, for a stopped service together with the start command, exit code 4 ([exit codes](command-line.md#exit-codes)). Possible states: [Without a running service](architecture.md#without-a-running-service). The user interface shows the same state as a notice in the main window.

## Before sign-in

`netmorph automation before-sign-in [on|off]`, without administrator rights, shows or switches for the computer whether the service activates profiles according to their conditions while nobody is signed in; off initially, in the app in the area "Settings". The service then applies only settings with context "service" and writes its decisions with the category `automation` to the [log](#log). Stored in `%ProgramData%\netmorph\settings.json`. Behavior: [Activation before sign-in](automation.md#activation-before-sign-in).

## Administration mode

An administrator password protects parts of netmorph for all users of the computer. Without a password the mode is off and every interactive user may do everything, as before. Set in the app under "Settings", "Administration", or with `netmorph admin set-password`; what is protected is chosen in the app.

| Rule | Effect without the password | Checked by |
|---|---|---|
| Activate profiles | No activation from app, tray, command line or shortcut, nor by the automatic activation of the app | Service |
| Edit profiles | No change of profiles and groups, no import | Service |
| Program settings | No change of the [activation before sign-in](#before-sign-in), of the [encryption of the profiles](profile-store.md#encryption) and of the daily check for a new version | Service |
| Program settings | Area "Settings" and the main switch of the automatic activation locked | App |
| Exit | "Exit" in the tray menu asks for the password | App |
| Updates | No installation of a new version through the [service](installer.md#updates-through-the-service). Looking for one stays possible | Service |
| Locked profile | Can be activated and moved, neither changed nor deleted | Service |
| Restricted category | Settings of the category are neither added, changed nor removed, and new or imported profiles must not contain any. Activating, and deleting a whole profile, stay possible | Service |

Categories: TCP/IP, adapter and driver, hosts file, Wi-Fi connection, network drives and printer, proxy, scripts and programs. `SettingKind::category` assigns every setting type; the adapter and the switch of a subprofile count as part of its settings.

### Unlocking

- `unlockAdministration` with the password unlocks the mode for the account in its session, in app and command line alike. It locks again with "Lock", `netmorph admin lock`, "Exit", the end of the service, or 10 minutes after the last operation that needed it.
- A wrong password is answered after 1 s, one request after the other for all callers. A client that disconnects does not shorten the pause.
- Administrator rights do not lift the rules, so that an administrator signed in with the own account does not change protected profiles by accident. They only allow changing or removing the password without knowing the old one, the way out of a forgotten password: `netmorph admin remove-password`, elevated. `netmorph deploy apply` replaces password and rules in the same way ([deployment.md](deployment.md#settings-file)).
- The first password may be set by every interactive user, just as they may change the profiles until then. An administrator can replace it.
- A new password locks the mode for everybody else.

### Enforcement

- The service compares the profiles before and after every change (`Rules::check_change` in `netmorph-core::administration`); all operations that change profiles pass this check. It refuses with the error code `protected` and writes the refusal to the [log](#log).
- App and command line know the rules only for display. When the service refuses, the app asks for the password and repeats the operation. The automatic activation never asks; it logs the refusal. `netmorph` and `--activate` report the error.
- Activation [before sign-in](#before-sign-in) is done by the service itself and is not refused.

### File

`%ProgramData%\netmorph\administration.json`, accessible only for SYSTEM and administrators ([data folder](#data-folder)):

- `passwordHash`: Argon2id (19 MiB, 2 passes, random salt per password) in PHC format. The password itself is neither stored nor logged; messages with a password hide it in debug output.
- `rules`: `protected`, `lockedProfiles` (IDs), `restrictedCategories`.
- The file is read strictly. If it is damaged, everything counts as protected and no password unlocks it; an administrator sets or removes the password elevated, which also resets the rules.

### Limits

- Exit and the settings of the user are protected only in the app: the process and `%LocalAppData%\netmorph\preferences.json` belong to the user. Whoever ends the app in Task Manager or edits the file bypasses this part. While the service is not connected, the app does not ask for the password.
- Protecting "Activate profiles" also stops the automatic activation of the app, because the service cannot tell the two apart.
- The rules apply to the whole computer, not per user or group. Wi-Fi profiles of Windows and the tools are not covered; they need no rights of netmorph.

## Log

`%ProgramData%\netmorph\logs\service-<yyyyMMdd>.jsonl`; structure, retention and content in [architecture.md](architecture.md#log). Reading without administrator rights via the service:

```text
netmorph log                                  newest 100 entries from level info
netmorph log --level debug --limit 1000       everything, at most 1000 entries
netmorph log --activation <ID>                one activation, the ID is shown at the end of activate
netmorph log --since 2026-12-05T08:00:00Z     from a point in time (UTC)
```

Entries are in the language of the app or command line that caused them, otherwise in that of Windows ([languages](architecture.md#languages)).

If the service cannot secure the data folder, it writes no log; `netmorph status` shows the reason.

## Data folder

| File under `%ProgramData%\netmorph\` | Content |
|---|---|
| `profiles.json`, `backup\`, `statistics.json` | Profiles, backups and activation counters ([profile-store.md](profile-store.md)) |
| `central.json` | Copy of the [central profiles](profile-store.md#central-profiles) |
| `settings.json` | Computer settings: `automationBeforeSignIn` ([Computer setting](automation.md#computer-setting)), `checkForUpdates` ([check](installer.md#check)) |
| `administration.json` | Hash of the administrator password and rules ([Administration mode](#administration-mode)) |
| `routes.json` | Routes created by netmorph ([Removing only own routes](network.md#removing-only-own-routes)) |
| `logs\` | [Log](#log) |

At startup the service sets up the folder: owner Administrators, full access only for SYSTEM and administrators, nothing inherited from the parent folder. Entries below it receive the same owner and only the inherited rights. The service removes symbolic links, junctions and files with additional hard links, including a link in place of the folder itself. Users need no access.

- Users may create folders under `%ProgramData%`. Whoever creates the folder before the service would otherwise remain its owner and could make the service change rights elsewhere via a link or hard link.
- Every object is opened without following links (`FILE_FLAG_OPEN_REPARSE_POINT`) and changed via its handle (`SetKernelObjectSecurity`, without propagation to child objects). Without `FILE_SHARE_DELETE`, nobody can rename or replace it in the meantime.
- For this, the service enables the privileges for taking ownership, backup and restore.
- Not chosen: `SetNamedSecurityInfo` or `TreeResetNamedSecurityInfo`. They work via paths and propagate rights to child objects themselves; a link set between check and change could redirect them.

If the service cannot secure the folder or cannot read the profile file, it keeps running; the profile store stays unloaded and does not overwrite the file. `getServiceInfo` reports the state with the reason; the user interface shows it as a notice:

| State | Meaning | Remedy |
|---|---|---|
| `loaded` | Profile file read or not yet present | – |
| `unreadable` | Profile file present but not readable | Repair the file or copy back a backup from `backup\`, then restart the service. An [encrypted](profile-store.md#encryption) file or backup is readable only in the Windows installation it comes from; otherwise remove the file and import an export |
| `unavailable` | Data folder could not be created or secured | Check the reason in the notice, restart the service |

## Troubleshooting

| Message | Cause |
|---|---|
| Service exits with error 183 (`ERROR_ALREADY_EXISTS`) | Another process holds the pipe name. The service restarts after 5 s, 30 s and 60 s and runs as soon as the name is free. Find the process e.g. with Sysinternals `handle.exe -a netmorph`. |
| `The pipe of the netmorph service belongs to another process.` | As above, the pipe does not belong to the service. |
| `The netmorph service denied access.` | The caller is not signed in interactively, e.g. a scheduled task without a signed-in user. Run elevated. |
| `Version … was not installed: …` | An [update through the service](installer.md#updates-through-the-service) failed; the previous version runs on. Reason in the message or in `updates\setup.log` in the installation folder. |
| `The netmorph service uses protocol version …` | Service and program come from different versions. Reinstall. |

Further hints in the log (`netmorph log --level warning`).

## Development

Install the service from the build folder, with administrator rights:

```text
cargo build -p netmorph-service
target\debug\netmorph-service.exe install --allow-unprotected-location
```

- `--allow-unprotected-location` lifts the check for `%ProgramFiles%`. The service then runs files from a folder that the own user can change; this is acceptable only on development machines; remove it afterwards with `uninstall`.
- The running service locks the program file: stop it with `stop` before a new build, then `start`.
- The encryption of the profiles belongs to the account: a file encrypted by the service cannot be read by the program in the console, which runs as the own user, and the other way round.
- Without an argument and outside the service control manager, the program runs in the console until Ctrl+C, with administrator rights so that it can secure the data folder. App and command line connect only to the installed, running service and report "not installed", "stopped" or "belongs to another process" against the console program. The pipe logic is therefore tested by unit tests in `netmorph-platform` and `netmorph-service`, which run server and client in the test process.

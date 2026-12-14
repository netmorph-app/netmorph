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

`netmorph status`, without administrator rights. If the service is running, it shows version and protocol version, the own user as seen by the service, the [state of the profiles](#data-folder) and whether activation before sign-in is switched on, exit code 0. Otherwise the reason goes to stderr, for a stopped service together with the start command, exit code 4 ([exit codes](command-line.md#exit-codes)). Possible states: [Without a running service](architecture.md#without-a-running-service). The user interface shows the same state as a notice in the main window.

## Before sign-in

`netmorph automation before-sign-in [on|off]`, without administrator rights, shows or switches for the computer whether the service activates profiles according to their conditions while nobody is signed in; off initially, in the app in the area "Settings". The service then applies only settings with context "service" and writes its decisions with the category `automation` to the [log](#log). Stored in `%ProgramData%\netmorph\settings.json`. Behavior: [Activation before sign-in](automation.md#activation-before-sign-in).

## Log

`%ProgramData%\netmorph\logs\service-<yyyyMMdd>.jsonl`; structure, retention and content in [architecture.md](architecture.md#log). Reading without administrator rights via the service:

```text
netmorph log                                  newest 100 entries from level info
netmorph log --level debug --limit 1000       everything, at most 1000 entries
netmorph log --activation <ID>                one activation, the ID is shown at the end of activate
netmorph log --since 2026-12-05T08:00:00Z     from a point in time (UTC)
```

If the service cannot secure the data folder, it writes no log; `netmorph status` shows the reason.

## Data folder

| File under `%ProgramData%\netmorph\` | Content |
|---|---|
| `profiles.json`, `backup\`, `statistics.json` | Profiles, backups and activation counters ([profile-store.md](profile-store.md)) |
| `settings.json` | Computer settings ([Computer setting](automation.md#computer-setting)) |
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
| `unreadable` | Profile file present but not readable | Repair the file or copy back a backup from `backup\`, then restart the service |
| `unavailable` | Data folder could not be created or secured | Check the reason in the notice, restart the service |

## Troubleshooting

| Message | Cause |
|---|---|
| Service exits with error 183 (`ERROR_ALREADY_EXISTS`) | Another process holds the pipe name. The service restarts after 5 s, 30 s and 60 s and runs as soon as the name is free. Find the process e.g. with Sysinternals `handle.exe -a netmorph`. |
| `The pipe of the netmorph service belongs to another process.` | As above, the pipe does not belong to the service. |
| `The netmorph service denied access.` | The caller is not signed in interactively, e.g. a scheduled task without a signed-in user. Run elevated. |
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
- Without an argument and outside the service control manager, the program runs in the console until Ctrl+C, with administrator rights so that it can secure the data folder. App and command line connect only to the installed, running service and report "not installed", "stopped" or "belongs to another process" against the console program. The pipe logic is therefore tested by unit tests in `netmorph-platform` and `netmorph-service`, which run server and client in the test process.

<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Command line

| Program | Purpose |
|---|---|
| `netmorph.exe` | Scripts and console: progress as text, exit code |
| `netmorph-app.exe` | Shortcuts and Task Scheduler: activation window, notification or silent, exit code |

Both need the running service ([service.md](service.md)), no admin rights except for `netmorph deploy`.

## Console program

`netmorph <command>`:

| Command | Effect |
|---|---|
| `activate <profile> [<profile> …]` | Activates the profiles one after the other. Plan, one line per step and result per profile on stdout, errors on stderr. The program runs user steps itself. Ctrl+C: [Cancellation](#cancellation) |
| `profiles` | Name, group (path with " / ") and ID of all profiles |
| `export <file> [<element> …] [--force]`<br>`import <file> [--group <group>] [--on-conflict replace\|keep-both\|skip]` | [Export and import](#export-and-import) |
| `status` | State of the service, of the [central profiles](profile-store.md#central-profiles), of the activation before sign-in, of the encryption and of the updates ([service.md](service.md#checking-the-status)) |
| `encryption [on\|off]` | Shows the encryption of the profile file, or switches it with `on`/`off` ([profile-store.md](profile-store.md#encryption)) |
| `log [--activation <ID>] [--level <level>] [--since <time>] [--limit <count>]` | Newest entries of the service log, oldest first. Without options 100 entries from level `info`, `--limit` at most 1000, `--since` as UTC time like `2026-12-05T08:00:00Z` ([service.md](service.md#log)) |
| `adapters [--all] [--details] [<adapter name> …]` | Adapters with type, status and MAC address; hidden ones only with `--all`. With names only these, hidden ones included; an unknown name is an error. `--details`: everything about each adapter instead of the table ([tools.md](tools.md#adapter-details)) |
| `wifi [--no-scan] [--format text\|csv\|html] [--output <file> [--force]]` | Access points in range, strongest signal first. Scans first; `--no-scan` shows the last scan of Windows. `--output` writes to a file, format without `--format` by its extension, an existing file only with `--force` ([wifi.md](wifi.md#scan-and-network-list)) |
| `wifi profiles\|export\|import\|delete\|move\|connect …` | Wi-Fi profiles of Windows: `profiles` lists, `export <folder> [<profile> …]`, `import <file> … [--replace] [--user]` (XML), `delete <profile> …`, `move <profile> <position>`, `connect <profile> [--bssid <MAC>]` waits for the result; each with `--adapter`, without it the first Wi-Fi adapter. `move` counts from 1, `import` without `--user` applies to all users ([wifi.md](wifi.md#windows-wi-fi-profiles)) |
| `wifi log [--limit <count>]` | Log of the Wi-Fi adapters with local time, oldest first ([wifi.md](wifi.md)) |
| `automation log [--limit <count>]` | Log of the automatic activation with local time, oldest first ([automation.md](automation.md)) |
| `automation check` | Per profile and condition "met", "not met" or "unknown", and the profile the automatic activation would choose. Scans and pings, activates nothing ([automation.md](automation.md)) |
| `automation before-sign-in [on\|off]` | Shows the activation before sign-in, or switches it with `on`/`off` ([service.md](service.md#before-sign-in)) |
| `admin status\|unlock\|lock\|set-password\|remove-password` | [Administration mode](service.md#administration-mode): state and rules, unlocking for the user in this session, the password. The password is typed without echo, a new one twice; without a console it is read from stdin |
| `deploy apply [--profiles <file>] [--settings <file>]`<br>`deploy export-settings <file> [--force]` | Takes over profiles and settings prepared for many computers, or writes the settings of this one for it. Needs administrator rights ([deployment.md](deployment.md)) |
| `update status\|check\|install`<br>`update daily-check [on\|off]` | New versions ([installer.md](installer.md#updates-through-the-service)): what is known, look now, look and install, the daily check of the service. `check` and `install` end with exit code 2 if the check fails. `install` ends once Setup runs; the service is back shortly afterwards |
| `capture <profile name> [<adapter name> …]` | Profile from the current state of the adapters as a profile file on stdout, the result per setting on stderr (`ipv4 captured: Ethernet 5`). Without adapter names, the connected, not hidden LAN and Wi-Fi adapters are used ([network.md](network.md#capturing-the-current-settings)). Empty profile name: wrong argument |
| `info` | Version, protocol version, platform, data folder |
| `--version`, `--help` | Version, help with the exit codes |

```text
> netmorph activate "Line 3" dhcp
Activating 'Line 3', 1 step
[1/1] succeeded IPv4 Ethernet
Activation of 'Line 3' succeeded (activation 0b6f…)
Activating 'DHCP', 1 step
[1/1] skipped   IPv4 Ethernet
Activation of 'DHCP' skipped (activation 4c1e…)
```

Help and output are in the language chosen in the app, otherwise in that of Windows ([languages](architecture.md#languages)). A script that reads the output sets `NETMORPH_LANGUAGE=en` or `de`, so that it does not depend on the user; exit codes are the same in every language.

### Cancellation

Ctrl+C cancels after the running step: the service reports the remaining steps as cancelled, further profiles do not run. A second Ctrl+C exits immediately with exit code 3. A task listens for Ctrl+C from program start and sets a flag that every activation waits for and that the sequence checks before each profile; a Ctrl+C between two profiles is therefore not lost.

## App

```text
netmorph-app [--tray]
netmorph-app --activate <profile> [<profile> …] [--notify | --silent]
netmorph-app --help
```

| Option | Effect |
|---|---|
| none | Tray icon and main window; if the app is already running, it shows its main window |
| `--tray` | Only the tray icon, as on start with Windows |
| `--activate` | Activates the profiles one after the other in a process of its own and exits with the exit code. Per profile one activation window at the bottom right of the primary screen, the next one as soon as the previous one is closed (by hand or after success). With several profiles "Profile 1 of 3" below the title. "Retry" and "Cancel" as in the main window; the last run counts. Alt+F4 acts like "Close", not during the activation |
| `--notify` | With `--activate`: no window, at the end a notification with the overall result as heading and one sentence per profile |
| `--silent` | With `--activate`: result only in the exit code and in the service log |
| `--help`, `-h`, `-?`, `/?` | Help, in the console when started from one, otherwise in a message box |
| `--version` | Version, like `--help` |

- `--tray` together with `--activate` is a wrong argument. Wrong arguments are shown like the help and exit with 6. Options are case-sensitive.
- With `--activate`, the process does not register as single instance and starts no tray icon. If a running instance activates at the same time, the service reports "another activation is running". Errors before the first activation, such as an unknown profile, appear in a message box, with `--notify` as a notification.
- Target of a shortcut, for example `"C:\Program Files\netmorph\netmorph-app.exe" --activate "Line 3" --notify`.
- Windows shells do not wait for programs with a window; for the exit code, wait explicitly or use the console program:

```bat
start /wait "" netmorph-app.exe --activate "Line 3" --silent
echo %ERRORLEVEL%
```

```powershell
(Start-Process netmorph-app.exe -ArgumentList '--activate', '"Line 3"', '--silent' -Wait -PassThru).ExitCode
```

### Notifications

`--notify` and `--silent` run without GPUI on a tokio runtime in the main thread. For the notification, the app then starts GPUI without a window with the app ID `netmorph.app` (registration: [architecture.md](architecture.md#gpui)), shows it and exits. Windows keeps it in the notification area afterwards.

## Specifying profiles

- By name (case-insensitive) or by the ID from `netmorph profiles`; groups play no role.
- An ID is a UUID in any notation, also in curly braces. A UUID that is not a profile ID is looked up as a name. If a name is the ID of another profile, the ID wins.
- With several profiles of the same name, the message lists their IDs. A name that starts with `-` works only via the ID.
- All profiles are looked up before the first activation (`select_profiles` on the result of `getProfiles`). If one is missing or ambiguous, none is activated; the message lists all problems.
- Several profiles run in the given order, each as its own activation over its own connection, also after a warning or error of an earlier one. A cancellation ends the sequence.

## Export and import

```text
> netmorph export plant-a.json "Plant A" dhcp
3 profiles exported to 'plant-a.json'
> netmorph import plant-a.json --group Customers
group 'Plant A' in 'Customers' exists already: [m]erge into it, [k]eep both, [s]kip or [a]bort? m
profile 'Line 1' in 'Customers / Plant A' exists already: [r]eplace it, [k]eep both, [s]kip or [a]bort? r
Imported: 1 profile added, 1 replaced
```

- An element of `export` is a group (with its content) or a profile, specified as under [Specifying profiles](#specifying-profiles).
- `-` as file writes to stdout, messages then go to stderr. An existing file is overwritten only with `--force`.
- Passwords are never in the file; if a setting had one, `export` reports the count. The file is not encrypted, also with `encryption on`.
- `import` appends to the top level or, with `--group`, to a group.
- If a name is already taken, `import` asks per element as in the example. `a` or the end of input aborts, nothing is imported, exit code 3.
- `--on-conflict` decides all conflicts the same way without asking. Without a console and without `--on-conflict`, `import` lists the conflicts, imports nothing, exit code 2.
- Unknown or ambiguous group or element: exit code 5.
- File and rules: [profile-store.md](profile-store.md#export-and-import).

## Exit codes

The same for console program and app:

| Code | Meaning |
|---|---|
| 0 | Success: all steps successful or unchanged, another command successful |
| 1 | Warning |
| 2 | Error: a step failed, a profile could not be activated (for example because another activation is running) or another command failed |
| 3 | Cancelled |
| 4 | Service not available or profiles not readable, nothing activated |
| 5 | Profile or group not found or not unique, nothing activated, exported or imported |
| 6 | Unknown command or wrong arguments |

- 0 to 3 follow the overall status of an activation (`ExitStatus`). With several profiles, the most severe result counts: cancelled before error before warning before success. An activation without a report counts as an error.
- `--help` and `--version` exit with 0; the help of both programs lists the codes.
- `capture` exits with 1 if a setting has a warning or was not captured, with 2 if none was captured.
- An unknown adapter name exits with 2 for `adapters` and `capture`, for `capture` without output.
- `wifi`: 5 for an unknown profile, 1 if `import` skipped an existing profile without `--replace`.

## Task Scheduler

If the task runs only while the user is signed in, both programs work. Without interactive sign-in, the service admits only administrators ([architecture.md](architecture.md#connection-to-the-service)); the task needs highest privileges and `--silent` or the console program, because windows and notifications appear only in a signed-in session.

## Structure

| Part | Crate |
|---|---|
| `ExitStatus`, `select_profiles`, `profile_listing` | `netmorph-core::command_line` |
| `find_profiles`, `NotActivated`, `activate`, `read_document` | `netmorph-platform::client` |
| `ActivationSequence`, `ProfileResult`, texts of the notification | `netmorph-ui::command_line` |
| `activation_panel` with `DialogAction` for main window, tray and command line, `ActivationView`, arguments (`Args`), `command_line::run`, message box, `placement::bottom_right` | `netmorph-app` |
| Commands, Ctrl+C | `netmorph-cli` |

Both programs run user steps via `UserSettings`; a new setting type with user steps thus works in all variants.

Tested are the selection of profiles, exit codes, sequence, texts and arguments of both programs; not tested are windows, message boxes and notification of the app.

## Limits

- A click on the notification opens nothing; that would need a COM activator.
- With a protected action, the command line does not ask for the administrator password but reports the error; `netmorph admin unlock` beforehand. The rules are changed only in the app.
- `capture` does not save in the service, only to stdout.
- The names of commands, options and values are the same in every language.

## Not chosen

| Approach | Reason |
|---|---|
| Only the console program | From a shortcut a console window flashes up; windows and notifications are missing |
| Only the app | Shells do not wait for Windows programs; output to the console only afterwards via `AttachConsole` |
| Passing `--activate` to the running instance | The single instance passes on only a signal; the exit code would be lost |
| Exit code 2 for wrong arguments as with `clap` | 2 is the error of an activation |
| Notification via `Shell_NotifyIcon` | The process would have to hold a tray icon; the message disappears with the icon |

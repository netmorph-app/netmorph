<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Workplace

Network drives, default printer, proxy, scripts and programs of the user session, and the WinHTTP proxy of the computer. Fields of the types: [profile-store.md](profile-store.md), context and order: [Ablauf einer Aktivierung](architecture.md#activation-sequence).

## Common behavior

- Stage `Configure`, without adapter. User steps run through `UserSettings` (`crates/platform/src/client.rs`), `winhttp-proxy` runs in the service through `SystemSettings`. Without a connected user process: warning `not run: no user process is connected to run settings of the user session`.
- Windows calls run on a thread for blocking work; comparison and change run under a lock. If a call fails, the step ends with the error from Windows.
- A profile without the setting leaves the existing state alone; nothing is restored on a profile change.
- "Read current settings" reads network drives, default printer and both proxies (`StateReader::network_drives`, `printers`, `proxy`, `winhttp_proxy`); a new profile from the current state does not get them. Scripts and programs: `NotSupported`.
- Editor: rows under "Further settings" (`winhttp-proxy` with the tag "computer"), state in `netmorph-ui::TcpipForm`, views under `main_view/`.

## Setting network-drives

- `drives` in connection order. `letter` `A`–`Z` (also read in lower case and with a colon), `path` `\\server\freigabe` also with subfolders, `userName` otherwise the user of the session, `reconnect`: Windows reconnects at every sign-in. A property for a password is rejected on reading.

| State of the letter | Action |
|---|---|
| connected to the same path and `reconnect` | stays, no matter who connected it |
| not connected | connect |
| other path, other `reconnect` or not reachable | disconnect and reconnect, also a drive of the user |
| connected by netmorph, no longer listed | disconnect |
| connected by the user, not listed | stays |

- Paths are compared ignoring case and a trailing `\`; the user name does not count. An empty setting disconnects the own drives.
- Own list `%LocalAppData%\netmorph\drives.json` (`DriveLedger`) with letter and path; an entry applies only as long as the letter leads to this path.
- If one drive fails, the others continue and the step ends with an error. Message: `disconnected T:; changed S: from \\old\service to \\192.168.0.10\service; connected P: to \\fileserver\projects`.
- Reading: `WNetOpenEnumW`/`WNetEnumResourceW` for `RESOURCE_CONNECTED` and `RESOURCE_REMEMBERED`, `RESOURCETYPE_DISK`, only with a letter; remembered only means not connected.
- Connecting: `WNetAddConnection2W` with `CONNECT_UPDATE_PROFILE` (with `reconnect`) or `CONNECT_TEMPORARY`, without `CONNECT_INTERACTIVE`. Disconnecting: `WNetCancelConnection2W` with `CONNECT_UPDATE_PROFILE`, without force; fails with open files.
- Error text from Windows with code, for `ERROR_EXTENDED_ERROR` from `WNetGetLastErrorW`. For 1219 (`ERROR_SESSION_CREDENTIAL_CONFLICT`) a hint that Windows allows only one user per server at a time.
- A process elevated through UAC has its own session unless the policy `EnableLinkedConnections` is set: `netmorph activate` from an elevated console connects drives that Explorer does not show.

### Passwords

- Generic credential per path and user name: `netmorph:drive=\\server\freigabe;user=plant\operator` (lower case, without trailing `\`), `CRED_TYPE_GENERIC`, `CRED_PERSIST_LOCAL_MACHINE`, at most 256 characters.
- The app writes it directly from the password field (`CredWriteW`); the password reaches neither editor state, service, profile nor export. When connecting, the user process reads it (`CredReadW`) and overwrites the copy afterwards. Without a password the sign-in fails (5, 86, 1326) with a hint about the missing password.
- The Credential Manager encrypts the entries with DPAPI for the account; only programs of this user read them.
- Windows entries for a server (`cmdkey`) stay untouched.

### Validation and editor

- Errors: `drive P is listed twice`; `drive P: '<path>' does not start with \\server\share`, `… is no path of the form \\server\share, without \ at the end`, `the path contains the character '*', which is not allowed` (`/ : * ? " < > |`, control characters), `the path is longer than 259 characters`; `the user name contains a control character`, `… is longer than 513 characters`.
- Take over: all drives with a letter, sorted, with `reconnect`, without user name; unsuitable paths with `drive P left out: …`.
- Side panel (`main_view/drives.rs`): per drive letter, path, user name, "Reconnect at sign-in"; "+ Drive" up to 26, the new letter is the last free one from Z to D. With a user name a masked password field; "Store" and "Remove" take effect immediately, independent of "Save".

### Limits

- Passwords apply per computer and account, an import does not bring them; no setting through the command line; two profiles with the same path and user name share one; unused ones stay stored.
- No own timeout, Windows determines the wait. A disconnected drive of the user is not restored. No drive without a letter, no WebDAV.
- Not chosen: connecting in the service with the user's token (would need the user's password); `CRED_TYPE_DOMAIN_PASSWORD` (applies to every access to the server, overwrites entries of the user); user name in the comparison through `WNetGetUserW` (different spelling, every activation would reconnect); `net use` (password on the command line).

## Setting default-printer

`printer` as Windows lists it (also `\\server\printer`), ignoring case. Without `printer` Windows manages the default printer.

DWORD `LegacyDefaultPrinterMode` under `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Windows` (also a policy in `Printing.admx`): 1 means user, any other value or missing means Windows. Observed under Windows 11 24H2: `SetDefaultPrinterW` does not change the value. Windows keeps a separate default printer for each state of the option, `Get/SetDefaultPrinterW` act on the matching one, and after switching the other one applies immediately. With the option on, a set printer applies only until the next print on another one; therefore netmorph switches it off.

| Setting | State | Action |
|---|---|---|
| with printer | managed by Windows | option off, then set the printer, even if it is already reported |
| with printer | managed by the user, other / same default | set / skipped |
| with printer | not installed | error `the printer 'Plotter' is not installed for this user` |
| without printer | managed by the user / by Windows | option on / skipped |

- Messages: `Windows no longer manages the default printer; default printer Office printer`, `default printer Office printer`, `Windows manages the default printer`.
- Printer list: `EnumPrintersW` with `PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS`, level 4, without querying other computers. Reading `GetDefaultPrinterW` (`ERROR_FILE_NOT_FOUND`: none), setting `SetDefaultPrinterW`, option through `RegGetValueW`/`RegSetKeyValueW`. Not in the service: LocalSystem does not have the printers and `HKCU` of the user.
- Validation: `the name of the printer contains a control character`. Take over without a default printer: `there is no default printer`.
- Menu (`main_view/printer.rs`), read again on every opening: "Managed by Windows", the printers by name, "(current default)", a missing chosen one with "(not installed)". No free text field.
- Limits: Management by Windows stays off until a profile without a printer switches it on. A group policy can reset the value. Printers are not installed or connected.

## Setting proxy

Proxy of the user (WinINet) for browsers and most programs. `autoDetect`, `script` (PAC file) and `server` can apply at the same time; a missing part is switched off, without any part the connection is direct.

- `server`: `proxy.example:8080` or per protocol (`http`, `https`, `ftp`, `socks`) `http=proxy.example:8080;https=secure.example:8443`, IPv6 in square brackets. `exceptions`: addresses without proxy server. `bypassLocal`: names without a dot without proxy server (entry `<local>` in Windows).
- Windows asks for the credentials of a proxy on access.

### Procedure

Applies also to [winhttp-proxy](#setting-winhttp-proxy): read, write on deviation, read again. If the proxy still deviates afterwards (for example because of a policy): error `Windows did not take <Proxy> over, it is: …`. After a change the message names the previous state (`was direct connection`).

- Enabled parts are compared, ignoring case; the order of the exceptions counts. Exceptions without a server are not written.
- Texts of disabled parts (server, exceptions) remain in Windows; when the script is switched off, Windows removes `AutoConfigURL`.
- Titles: `Proxy: server proxy.example:8080 with 3 exceptions`, `Proxy: automatic detection, script http://proxy.example/proxy.pac`, `WinHTTP proxy: direct connection`.
- Reading: `InternetQueryOptionW` with `INTERNET_OPTION_PER_CONNECTION_OPTION` without connection name (local network): `INTERNET_PER_CONN_FLAGS_UI` (as fallback `…_FLAGS`), `…_PROXY_SERVER`, `…_PROXY_BYPASS`, `…_AUTOCONFIG_URL`.
- Setting: `InternetSetOptionW` with `INTERNET_PER_CONN_FLAGS` from `PROXY_TYPE_DIRECT`, `_PROXY`, `_AUTO_PROXY_URL`, `_AUTO_DETECT`, then `INTERNET_OPTION_SETTINGS_CHANGED` and `INTERNET_OPTION_REFRESH`: running programs read the proxy again without signing in again, and Windows fetches a setup script immediately. Not through the registry (`ProxyEnable`, `ProxyServer`, `AutoConfigURL`): detection is stored only in a binary value, and running programs would not learn of the change.

### Validation and editor

- Errors: `the address of the setup script contains a space or control character`, `… is longer than 2083 characters`; `the proxy server contains a space or control character`; `the proxy server names the unknown protocol 'gopher'; known are http, https, ftp, socks`; `'<entry>' is not a proxy server like proxy:8080` (for IPv6 without brackets with `; an IPv6 address goes in brackets`); `the port of the proxy server '<entry>' is not a number from 1 to 65535`; `the exception '<exception>' contains a space, semicolon or control character`; `the exception <local> is the property bypassLocal`.
- Warnings: `the exceptions are not used without a proxy server`; `the address of the setup script contains a password, which every user of the computer and every export shows` (`http://user:password@…`). A server with a password is an error. Reachability is not checked.
- Side panel (`main_view/proxy.rs`): "Detect the settings automatically", "Setup script", "Proxy server" and "Port" (stored as `Server:Port`; a server per protocol goes entirely into the first field), "Exceptions" (semicolon, comma or space), "Reach names without a dot without the proxy server". An empty field switches the part off.
- Limits: Only the proxy of the local network; proxies of dial-up and VPN connections stay. No Firefox proxy.

## Setting winhttp-proxy

WinHTTP proxy for services (`netsh winhttp show proxy`), only a server with exceptions, or none. `server`, `exceptions`, `bypassLocal`, procedure and validation as for [proxy](#setting-proxy); without `server` direct. Runs in the service, also without a user process.

- `WinHttpGetDefaultProxyConfiguration`/`WinHttpSetDefaultProxyConfiguration` with `WINHTTP_ACCESS_TYPE_NAMED_PROXY` or `_NO_PROXY`. Windows writes `WinHttpSettings` into the 64-bit and the 32-bit view of the registry.
- Limit: no advanced settings (`netsh winhttp set advproxy` with script and detection).
- Not chosen: `netsh winhttp set proxy` (parsing the output instead of an error code).

## Scripts and programs

Phases `First` (`script-before`), `Early` (`stop-programs`), `Late` (`start-programs`), `Last` (`script-after`).

- "Delay" in each of the four side panels (−3600 to 3600 s, empty for 0) writes `delaySeconds`; the summary names it (`Batch, 3 lines, 10 s earlier`). State `netmorph-ui::RunForm` (`TcpipField::Run`), view `main_view/run.rs`.
- On cancellation a step is not interrupted; each type limits its own duration. An open UAC prompt is not limited.
- `path`, `arguments`, `workingDirectory`, `process`: environment variables are expanded (`ExpandEnvironmentStringsW`). Errors: texts over 2048 characters or with control characters (`the path of program 1 is too long`, `… contains a control character`), `more than 32 programs`.
- Security: A profile runs code with the rights of whoever activates it; every interactive user may change and import profiles. No confirmation prompt; the steps appear in the activation dialog and in the log. An elevated user process runs everything elevated. Script text and parameters are part of the export, `remove_secrets` removes nothing.
- Limits: No prompt before foreign scripts; the category "Scripts and programs" of the [administration mode](service.md#administration-mode) restricts who enters them into profiles. No scripts or programs run before sign-in.

## Setting script-before

Applies equally to `script-after`. `language` `batch` (default) or `powershell`; `script` at most 64 KiB, skipped without text; `timeoutSeconds` 1–3600, default 60.

- File `netmorph-<process>-<counter>-<time>.cmd` or `.ps1` in the temporary folder of the user, UTF-8 with CRLF, PowerShell with BOM; deleted afterwards. Not as text in `cmd /c`: multiple lines and special characters do not work reliably.
- Batch: `%SystemRoot%\System32\cmd.exe /d /s /c "chcp 65001 >nul & "<file>""`. PowerShell: `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <file>`.
- Without window (`CREATE_NO_WINDOW`) and input, in a job object; after the timeout `TerminateJobObject` ends it together with child processes. Output is read continuously and the last 64 KiB are kept; output that is not UTF-8 is read in the OEM code page. The step waits at most 2 s for a program detached with `start`.

| End | Status | Message |
|---|---|---|
| exit code 0 | successful | `exit code 0: <last line>` |
| other | error | `exit code 3: <up to five last lines>` |
| timeout | error | `ended after the timeout of 60 s: <output>` |
| start fails | error | `cannot run the script: <error>` |

- Output at most 400 characters; exit codes above 65535 additionally in hexadecimal (`-1073741510 (0xC000013A)`).
- Validation: `the timeout of the script must be 1 to 3600 seconds`, `the script is longer than 65536 bytes`, `the script contains a NUL character`.
- Limits: The job is assigned after the start, so a child started immediately can escape the timeout. A group policy for the execution policy takes precedence over `Bypass`. PowerShell reports non-terminating errors with exit code 0 (`$ErrorActionPreference = 'Stop'`). No `pwsh`. Virus scanners can block running from the temporary folder.

## Setting stop-programs

`process` file name (without the extension `.exe`) or path (text with `\`, `/` or `:`), ignoring case; `graceSeconds` 0–300, default 5.

- Processes of the own session from `CreateToolhelp32Snapshot` (`ProcessIdToSessionId`), excluding its own process; a path is compared with `QueryFullProcessImageNameW`. A process that has already ended but is still listed does not count.
- Visible main windows receive `WM_CLOSE`; the rest after `graceSeconds`, and processes without a visible window immediately, receive `TerminateProcess`; programs only in the notification area therefore end immediately. No `WM_CLOSE` to invisible windows, helper windows react unpredictably.
- A process that cannot be opened (for example elevated) is an error; the others are ended. Messages: `monitor.exe closed`, `sync.exe ended (3 processes)`; if none runs, skipped.
- Additional validation: `program 1 has no name`, `the time to close of program 1 must be 0 to 300 seconds`.

## Setting start-programs

`path` program, name in the search path or document; `window` `normal`, `minimized`, `maximized`, `hidden`; `elevated` with UAC prompt; `waitSeconds` 1–3600 waiting for the end, without a value no waiting.

- `ShellExecuteExW` (not `CreateProcessW`: it knows neither elevation nor documents) with `SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI` on its own thread with COM in the STA; window `SW_SHOWNORMAL`, `SW_SHOWMINNOACTIVE`, `SW_SHOWMAXIMIZED`, `SW_HIDE`.
- Without `elevated` the default verb, with `elevated` `runas`; declined (`ERROR_CANCELLED`): `the administrator rights were declined`.
- Each program is tried in list order; the step takes the most severe result.
- The folder button next to the path opens the file dialog of Windows for every file type and enters the full path (`MainWindowState::program_chosen`), canceling changes nothing. A shortcut enters its target, without its arguments. Names in the search path and environment variables are typed. If the editor shows a new state of the profile when the dialog ends, the path is not entered and the status line says so.

| Action | Status | Message |
|---|---|---|
| started, without wait time | successful | `monitor.exe started` |
| exit code 0 / other | successful / error | `check.exe exit code 0` / `check.exe: exit code 2` |
| still runs after the wait time | warning | `check.exe still runs after 30 s`, keeps running |
| no process to wait for (document taken over by a running program) | warning | |

- Additional validation: `program 1 has no path`, `the wait for program 1 must be 1 to 3600 seconds`.

## Tests

Unit tests in `netmorph-core` and `netmorph-ui`: format, validation, comparison, results, take over, fields.

### Tests network-drives

`netmorph-platform` always reads the session. Only with `NETMORPH_TEST_NETWORK_DRIVES=1`: connect two free letters with `print$` through `\\localhost` and `\\127.0.0.1`, change path and `reconnect`, let a missing share fail, disconnect; store, replace and remove a password for a server under `.invalid`.

### Tests default-printer

Only with `NETMORPH_TEST_DEFAULT_PRINTER=1`: option on, set a local printer, second run, a missing one fails, back to Windows; the option and both default printers are restored.

### Tests proxy

Only with `NETMORPH_TEST_PROXY=1`: proxy of the user in all combinations, restored afterwards including remembered texts. Likewise WinHTTP with `NETMORPH_TEST_WINHTTP_PROXY=1` and administrator rights.

### Tests scripts and programs

Always run and change nothing on the system: batch and PowerShell (exit code, umlauts, labels, timeout including child process, deleted file); starting and ending the test program itself as a helper process (`helper_waits_to_be_ended`, `#[ignore]`).

<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Architecture

Technology and license, crates, processes and threads, connection to the service, activation sequence, log and execution context per setting type.

## Technology

### License

**GPL-2.0-or-later**, copyright holder Christopher Anders. License text in `LICENSE` and `LICENSES/GPL-2.0-or-later.txt`; SPDX information and admission of new dependencies in [development.md](development.md).

- GPUI and gpui-component are licensed under Apache-2.0. According to the FSF, Apache-2.0 is compatible with GPLv3 but not with GPLv2 ([FSF license list](https://www.gnu.org/licenses/license-list.html), [ASF on GPL compatibility](https://www.apache.org/licenses/GPL-compatibility.html)). A shipped program with GPUI is therefore effectively distributed under GPLv3. Parts without Apache-2.0 dependencies remain usable under GPLv2.
- GPL-2.0-only is excluded, for own code as well as for dependencies, because it is incompatible with Apache-2.0, and thus with GPUI and many Rust crates.
- `cargo deny check` checks the licenses of all dependencies against [deny.toml](../deny.toml). All dependencies come from crates.io, `allow-git` is empty.
- Every program shows copyright and license with `--version`. Every distribution carries the obligations of the GPL, above all to ship or offer the source code of the shipped state, and the license texts of the bundled libraries ([installer.md](installer.md#license-texts)).
- The icons from `gpui-kit-assets` come from Lucide (ISC).

Licenses in `deny.toml` beyond MIT, Apache-2.0 and BSD:

| License | Crates | Compatibility |
|---|---|---|
| 0BSD | `enum-iterator` (gpui-component) | Permissive without conditions, compatible with every GPL version |
| CC0-1.0 | `notify` (gpui-component) | Waiver of rights, compatible with the GPL according to the [FSF license list](https://www.gnu.org/licenses/license-list.html#CC0) |
| MPL-2.0 | `dwrote`, `option-ext` (GPUI) | Weak per-file copyleft. MPL-2.0 names GPL-2.0-or-later as a "Secondary License" (section 3.3); a combination is allowed as long as a file is not marked "Incompatible With Secondary Licenses". The MPL files remain under MPL-2.0. |

### Toolchain and platform

- Rust, edition 2024, stable toolchain in the version from [rust-toolchain.toml](../rust-toolchain.toml) ([raising it](development.md#ci)). Target on Windows `x86_64-pc-windows-msvc` with MSVC Build Tools and Windows SDK ([development.md](development.md#prerequisites)). The C runtime is linked statically (`+crt-static` in [.cargo/config.toml](../.cargo/config.toml)); no Visual C++ Redistributable is needed.
- Only Windows 11 from 24H2 (build 26100), x64, is supported, including IoT Enterprise LTSC 2024. Another platform only extends `netmorph-platform` and the programs; functions without a counterpart report "not supported".
- Windows programs are built on Windows; from Linux, the GPUI shaders would need `fxc.exe` via Wine. Command line with `clap` ([command-line.md](command-line.md)), setup with Inno Setup, without signing, without downloads from the network ([installer.md](installer.md)).

### Windows interfaces

Bindings via the crate `windows` (windows-rs), in the version GPUI uses ([dependencies](development.md#dependencies)). Priority: Win32 API, then CIM/WMI; external programs (`netsh`, PowerShell) only as an exception.

| Area | API |
|---|---|
| Addresses, gateways, routes, DNS, change notifications | IP Helper API; for persistent changes CIM `MSFT_NetIPAddress`, `MSFT_NetRoute` |
| DHCP, adapter state, driver properties, bindings, network category | CIM `root/StandardCimv2` (`MSFT_NetIPInterface`, `MSFT_NetAdapter` …) |
| Wi-Fi | Native Wifi API (`wlanapi.dll`) |
| Network drives, default printer, Windows proxy | `WNetAddConnection2`, `SetDefaultPrinter`, WinINet (in the user process) |
| Firewall | COM `INetFwPolicy2` |
| Network scanner | IP Helper API (`ResolveIpNetEntry2`, `GetIpNetTable2`, `IcmpSendEcho`), `GetNameInfoW`, `NetShareEnum`, WinHTTP for the vendor list |
| Connections | IP Helper API (`GetExtendedTcpTable`, `GetExtendedUdpTable`), Tool Help library for the names of the processes |
| Pages of the Windows settings | `ShellExecuteExW` (in the user process) |

The IP Helper API does not create addresses persistently, so IPv4 and IPv6 are written via CIM ([network.md](network.md)).

## Crates

| Crate | Platform | Content |
|---|---|---|
| `netmorph-core` | neutral | Data model and profile store ([profile-store.md](profile-store.md)), activation engine (`activation`, `SettingHandler`), one module per setting type with validation, target/actual comparison and `apply` against a trait, adapter model, automatic activation (`automation`, `condition`), rules of the administration mode (`administration`), central profiles (`central`), settings file of the deployment (`deployment`), versions, checksums and signatures of the updates (`update`, `signature`, crate `ed25519-dalek`), capture (`capture`), console, network scanner and vendor list (`scanner`, `oui`), connections of the computer (`connections`), pages of the Windows settings (`windows_pages`), user and computer settings, profile selection and exit codes of the command line, file log, version and license notice |
| `netmorph-i18n` | neutral | Texts in German and English, language of the process and of a task, help of the command lines ([languages](#languages)) |
| `netmorph-protocol` | neutral | Messages, protocol version, handshake and framing, both ends over any byte stream (`Connection` for the client, `accept` and `serve` for the service), `ServiceUnavailable` |
| `netmorph-platform` | one module per system | System access: one facade `src/<topic>.rs` per topic, implementation in `src/windows/`, otherwise `src/unsupported.rs` with "not supported". In addition data folder, encryption of the profile file (`data_protection`), policies of the computer (`policy`), connection to the service and user steps (`client`); on Windows pipe with ACL, caller identification, server verification, service control, securing of the data folder and start with UAC |
| `netmorph-service` | Windows | Program `netmorph-service` ([service.md](service.md)): pipe server, operations (`handler`, tested platform-neutrally), activation, system steps (`system`), automatic activation before sign-in (`prelogon`, `automation`), reading of the central profiles (`central`), updates (`updates`), administration mode with password hash (`administration`, crate `argon2`), log |
| `netmorph-cli` | Windows | Program `netmorph` ([command-line.md](command-line.md)) |
| `netmorph-ui` | neutral | State and logic of the user interface without GPUI ([user-interface.md](user-interface.md)), automatic activation sequence (`AutomationRunner`), service notice (`ServiceStatus`), activation sequence of the command line |
| `netmorph-app` | Windows | Program `netmorph-app`: GPUI views, tray, single instance, notifications, background threads, `--activate`; on other systems a placeholder that reports "not supported" |

- Path `crates/<short name>`. Dependencies only point downwards: programs use `core`, `protocol` and `platform`; `platform` and `ui` use `core` and `protocol`; `core` and `protocol` depend on no other crate of the workspace but `netmorph-i18n`, which every crate uses. `netmorph-app` additionally uses `ui`.
- `i18n`, `core`, `protocol` and `ui` contain no `unsafe` (`#![forbid(unsafe_code)]`).
- Platform code lives only in `netmorph-platform` and the programs, each behind `#[cfg(windows)]`. Everything else also compiles and tests on Linux; the CI checks this. GPUI, `tray-icon` and the Windows bindings are included only for Windows.

## Processes and threads

- `netmorph-service` runs as the service `netmorph` under LocalSystem (crate `windows-service`, [service.md](service.md)): profile store in `%ProgramData%\netmorph`, activation, steps with context "service", automatic activation before sign-in. It is the only process that writes the profile file and accepts only the operations from `netmorph-protocol`; arbitrary commands, programs or scripts as SYSTEM do not exist.
- `netmorph-app` (once per session) and `netmorph` run as the user: user interface, tray, command line, user steps, automatic activation, per-user data in `%LocalAppData%\netmorph` ([user-interface.md](user-interface.md)). They read and change profiles only via the IPC. What is readable without admin rights (adapters, addresses, Wi-Fi, conditions of the automatic activation, state for capture), they read themselves via `netmorph-platform`.

### Without UAC prompt

All programs run with the rights of the caller (`asInvoker`) and never request elevation. `netmorph-app` receives its manifest from GPUI; the command line and the service program receive one via `embed-manifest` in the build script, with only `asInvoker` and the supported system. One integration test per program checks the embedded manifest. Only `netmorph-service` needs elevated rights, for its commands, which check this themselves. The defaults of `embed-manifest` (DPI, UTF-8 code page, Common Controls) are not chosen; they change the behavior of the console programs.

### App

Operation in [user-interface.md](user-interface.md).

- GPUI runs the Win32 message loop on the main thread. The tray icon (`tray-icon`) is created on the same thread; the messages of its hidden window pass through this loop.
- Tray, menu and a second program start send `Input`s over a channel (`async-channel`). A GPUI foreground task passes them to the entity `Shell` (`gui/shell.rs`), which manages the main window, info window and activation window and keeps menu, tooltip and icon up to date.
- The views hold no logic; they draw the state from `netmorph-ui`. New logic goes there, with tests. `MainWindowState` collects jobs (`Effect`); the view passes them to background threads and hands their answers back. The GPUI thread never waits for the pipe.
- Closing hides the window: `on_window_should_close` refuses and hides it via its Win32 handle (`ShowWindow`), because GPUI has no hide function. With `QuitMode::Explicit` only the tray menu ends the program.
- Single instance via a named mutex and a named auto-reset event in the session namespace (`Local\`). The second start grants the first one the foreground with `AllowSetForegroundWindow`, sets the event and ends with exit code 0. The thread `single-instance` of the first instance waits for it.

| Thread | Task |
|---|---|
| `netmorph-service-client` | Checking and starting the service, requests over the pipe |
| `netmorph-updates` | Reading, looking for and installing new versions; the service answers only when it is done |
| `netmorph-administration` | Requests of the [administration mode](service.md#administration-mode), so that the pause after a wrong password and a running activation do not block each other |
| `netmorph-adapters`, `netmorph-adapter-details` | Adapter list and details ([network.md](network.md#adapter-list), [tools.md](tools.md#adapter-details)) |
| `netmorph-addresses` | Current addresses for tooltip and info window ([user-interface.md](user-interface.md#tray-icon)) |
| `netmorph-capture` | Capturing the current state ([network.md](network.md#capturing-the-current-settings)) |
| `netmorph-wifi`, `netmorph-wifi-profiles`, `netmorph-wifi-watch` | Access points, Wi-Fi profiles, Wi-Fi options ([wifi.md](wifi.md)) |
| `netmorph-conditions`, `netmorph-ping` | Conditions of the automatic activation ([automation.md](automation.md#condition-types)) |
| `netmorph-console` | Console programs one after another, job without `Effect` via `ConsoleWorker` ([tools.md](tools.md#console)) |
| `netmorph-scanner`, `netmorph-scan`, `netmorph-vendors` | Scans one after another with up to 256 threads each, vendor list, jobs without `Effect` via `ScannerWorker` ([tools.md](tools.md#network-scanner)) |
| `netmorph-connections` | Connections of the computer with their processes ([tools.md](tools.md#connections)) |

### GPUI

GPUI (framework of the Zed editor) with gpui-component. On Windows, GPUI draws with Direct3D 11 and sets text with DirectWrite.

- **Source:** `gpui-kit` from crates.io with an exact version (`=0.13.0`) in `[workspace.dependencies]`. `gpui-kit` brings gpui-component and requires GPUI as the weekly snapshot `gpui-pre` with `=0.3.16`. `Cargo.lock` pins all other versions with checksums.
- **Update** as a separate pull request, opened by Dependabot as group `gpui` ([dependency updates](development.md#dependency-updates)): raise the version of `gpui-kit` in the root `Cargo.toml`, `cargo update -p gpui-kit`, `cargo deny check`, adapt the views, check window, tray and notification by hand. The interfaces are not stable before 1.0. If Zed publishes its own GPUI release, the switch from `gpui-pre` is to be checked.
- **Windows open asynchronously:** `gpui_kit::open_window` returns a task, the window opens after the current update. A window that may be closed before that has a state for it (`Popup` in `shell.rs`, `window` of the `Runner` in `command_line.rs`); if it is unwanted once it is open, it closes at once. Dropping the task instead could leave an open window behind.
- **Build:** GPUI compiles its HLSL shaders with `fxc.exe` from the Windows SDK ([development.md](development.md#prerequisites)). A release build of the workspace without intermediate artifacts takes a few minutes; the CI job `windows-build` reports build time and sizes. `netmorph-app.exe` is about 32 MiB (release, static C runtime, without symbols), `netmorph.exe` and `netmorph-service.exe` about 4.4 MiB each.
- **Design and DPI:** GPUI embeds a manifest with `PerMonitorV2` (`resources/windows/gpui.manifest.xml` in `gpui-pre`). Behavior in [user-interface.md](user-interface.md#main-window).
- **Notifications:** `App::show_system_notification` (Windows toast). GPUI sets the AppUserModelID `netmorph.app` for the process and registers it under `HKCU\Software\Classes\AppUserModelId\netmorph.app` with a display name, so that toasts appear without a Start menu shortcut. The setup creates a shortcut with this ID and removes the entry on uninstall ([installer.md](installer.md)).
- **Accessibility:** On Windows, `gpui-pre` includes AccessKit. Buttons, text fields and texts appear in UI Automation; list entries only as text, not as selectable items.

**Not chosen:** gpui-component via a Git revision (does not pin GPUI more tightly, because the Git state also uses `gpui-pre` from crates.io, and would need `allow-git`); GPUI directly from the Zed repository (gpui-component only compiles against the matching `gpui-pre` version); tray on its own thread with its own message loop (the GPUI event loop also processes the messages of the tray window).

## Connection to the service

Before sending, the client checks that the pipe belongs to the service ([server verification](#server-verification)); then follow the handshake with [caller identification](#caller-identification) and JSON messages in length-prefixed frames.

- The connection in `netmorph-protocol` runs over `AsyncRead`/`AsyncWrite`. Handshake, framing and rejection of unknown messages are therefore also tested on Linux (`tokio::io::duplex`). The pipe lives in `netmorph-platform`.
- tokio with a single-threaded runtime (`current_thread`) in the service, the command line and the service thread of the app. tokio provides named pipes for server and client, including first instance, rejection of remote clients, custom security attributes and timeouts. Caller identification impersonates the client only on the currently running thread.

### Pipe and ACL

- Name `\\.\pipe\netmorph`, byte mode, asynchronous, `PIPE_REJECT_REMOTE_CLIENTS`.
- ACL as SDDL `D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x0012019b;;;IU)`: network logons denied, SYSTEM and administrators full access, interactive users (`INTERACTIVE`) read and write without `FILE_CREATE_PIPE_INSTANCE`. The client therefore opens with exactly `FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES`, not with `GENERIC_WRITE`, which would contain `FILE_CREATE_PIPE_INSTANCE`.
- The first instance is created with `FILE_FLAG_FIRST_PIPE_INSTANCE`. If another process already holds the name, the service exits with `ERROR_ALREADY_EXISTS` (183). After that, one instance is always waiting: the next one is created before the connected one moves to its task.
- At most 16 simultaneous connections; further clients wait and give up after the handshake timeout.

### Handshake

The client sends `NMPH` and its protocol version (32 bit, little endian, 8 bytes in total), then one byte with the number of its [language](#languages); the service answers with `NMPH`, its own protocol version and the status `Accepted` (0), `ProtocolMismatch` (1) or `Rejected` (2), 9 bytes.

- The service must have read from the pipe before it may impersonate the client. The fixed message can be checked without a JSON parser.
- Foreign data or no handshake within 5 s closes the connection without an answer. If the service does not answer within 5 s, the client reports `NotResponding`.
- Only the same version is compatible (`PROTOCOL_VERSION` in `crates/protocol/src/lib.rs`, raised on every change to a message), because service and clients are installed together. Otherwise the service answers with `ProtocolMismatch` and closes, before it reads the language: a client of any version learns why it is refused.

### Caller identification

After reading the handshake, the service impersonates the client (`ImpersonateNamedPipeClient`), opens only its token with `TOKEN_QUERY` as itself and reverts immediately (`RevertToSelf`). If reverting fails, the process exits. Account name, SID and group check then run in the context of the service, because a thread with a token of level `Identification` must not call LSA.

- The client connects with `SECURITY_IDENTIFICATION`: the service can read the token but cannot act on behalf of the client. An anonymous client, or one whose token cannot be read, receives `Rejected`.
- Only a caller with the Administrators group active in the token counts as elevated (`CheckTokenMembership`). A non-elevated administrator counts as a user.
- Session and process ID come from `GetNamedPipeClientSessionId` and `GetNamedPipeClientProcessId`.

### Server verification

Before sending, the client compares the process ID of the pipe server (`GetNamedPipeServerProcessId`) with the one the service control manager reports for `netmorph`. If they differ, it asks a second time, in case the service has restarted in the meantime, and otherwise aborts with `Untrusted`. A process that occupies the name before the service (pipe squatting) receives neither handshake nor request. The comparison needs no special rights.

### Framing

Every message is a frame: length in bytes as 32 bit little endian, followed by UTF-8 JSON. The reader checks the length before the content and never buffers more than its limit: 1 MiB for messages to the service, 16 MiB to the client. A frame that is too large or truncated closes the connection. Reading uses `FrameReader`, which keeps its own buffer and can therefore be canceled in `tokio::select!` without data loss.

### Messages

Own envelope, defined exhaustively as Rust enums in `netmorph-protocol::message`, read with serde and `deny_unknown_fields`, properties in camelCase as in the profile format. The service converts the messages from the types of `netmorph-core`, so that a change in core does not change the protocol unnoticed.

```json
{"type":"request","id":7,"request":{"op":"getServiceInfo"}}
{"type":"response","id":7,"outcome":{"ok":{"op":"getServiceInfo","result":{"version":"0.2.0","protocolVersion":13,"caller":{…},"store":{"state":"loaded","profiles":3}}}}}
{"type":"event","event":{"kind":"stepCompleted","activationId":"…","step":{"index":0,"status":"warning","message":"…","durationMs":12}}}
{"type":"request","id":1,"request":{"op":"runUserStep","args":{"activationId":"…","index":1,"title":"…","setting":{"kind":"…"}}}}
{"type":"cancel","id":2}
```

- Each side counts up the IDs of its requests; the response repeats them. Arguments are under `args`, the result under `result` with the same `op`.
- An unknown message type, an unknown operation or an unknown property closes the connection. Each operation validates its own arguments. Domain errors come as `error` with a code and a text for the user; internal details are not sent to the client.
- One request runs per connection; another one during that time receives `busy`. For a query alongside an activation, the client opens a second connection. During a request the client reads continuously: events go to its `Callbacks`, it answers callbacks from the service, and the response with its ID ends the request. The service reads, writes and drives the request concurrently in one task and writes the events of a request before its response.

| Operation | Content |
|---|---|
| `getServiceInfo` | Version and protocol version of the service, caller as seen by the service (account, SID, elevated, session, process), state of the profile store and of the [central profiles](profile-store.md#central-profiles) |
| `getProfiles`, `saveProfile`, `saveGroup`, `addProfiles`, `moveItems`, `deleteItems`, `importItems` | Read and change the profile tree ([profile-store.md](profile-store.md)) |
| `getComputerSettings`, `saveComputerSettings` | Computer settings ([automation.md](automation.md#computer-setting)) |
| `getProfileEncryption`, `saveProfileEncryption` | Encryption of the profile file ([profile-store.md](profile-store.md#encryption)) |
| `getAdministration`, `unlockAdministration`, `lockAdministration`, `setAdministratorPassword`, `removeAdministratorPassword`, `saveAdministrationRules` | [Administration mode](service.md#administration-mode); each answers with the state (`off`, `locked`, `unlocked`, `damaged`) and the rules |
| `getDeploymentSettings`, `applyDeployment` | Settings and profiles for the [deployment](deployment.md), only for an elevated caller |
| `getUpdates`, `checkForUpdates`, `saveUpdateSettings`, `installUpdate` | [Updates](installer.md#updates-through-the-service): each answers with the installed version, the source, the daily check, the last check and the version found. `checkForUpdates` waits for the network, `installUpdate` until Setup runs |
| `activateProfile`, `getLog`, `cancel` | [Activation messages](#activation-messages) |

Error codes: `invalidArguments`, `unavailable` (profile store not available), `notFound` (profile missing), `busy` (activation or update running, or connection occupied), `protected` (needs the administrator password), `readOnly` (concerns a central profile), `elevationRequired` (needs administrator rights), `internal`.

### Without a running service

The client does not throw an error but returns `ServiceUnavailable`:

| State | Meaning |
|---|---|
| `NotSupported` | No service for this operating system |
| `NotInstalled` | Service not installed |
| `Stopped` | Service installed but stopped. Starting is possible. |
| `Pending` | Service is starting or stopping and is not ready after 10 s |
| `NotResponding` | Pipe missing, all instances occupied, or no answer within 5 s |
| `ProtocolMismatch` | Different protocol versions, for example after an incomplete update |
| `AccessDenied` | The pipe ACL denies access, or the service could not identify the caller |
| `Untrusted` | The pipe does not belong to the installed service |
| `Failed` | Other error while connecting |

- App and command line connect only to the installed service, not to the program running in the console. Display in `netmorph status` and the user interface: [service.md](service.md#checking-the-status).
- The user interface checks the service at startup and shows every state other than "available" as a notice. "Start service" for `Stopped` starts `netmorph-service start` after a UAC prompt (`client::start_service_elevated`); the path comes from the service control manager, whose configuration only administrators may change. For the other states, "Retry" checks again.

### Limits of the service

- Processes without an interactive logon, for example scheduled tasks without a signed-in user, lack `INTERACTIVE` and can use the command line only elevated.
- Every interactive user can read the log via `getLog`; it also contains the user names of other callers. The [administration mode](service.md#administration-mode) restricts changes and activations, not reading. The pipe cannot be restricted to a local group.
- Profiles cannot be restored from a backup via the IPC.

**Not chosen:**

- JSON-RPC 2.0: method names mapped to types by hand, errors with numeric codes; serde enums define the messages exhaustively and type-checked.
- Pipe in message mode instead of a length prefix: exists only on Windows; a length prefix works over any byte stream, including `tokio::io::duplex` in the tests.
- `smol`/`async-io`: no named pipes for the server. Blocking threads: callbacks need simultaneous reading and writing with timeouts.
- Caller via `OpenProcess` and process token: process IDs are reused; impersonation yields the token of the connection.
- Reader task per connection instead of `FrameReader`: the stream belongs to the connection and is not `'static`.

## Activation sequence

The engine lives in `netmorph-core::activation`: `plan` builds the steps, `run` waits out the delays, executes each step via a `StepExecutor` and reports progress to an `ActivationObserver`.

### Setting type interface

`SettingKind` (`netmorph-core::setting`) has one variant per type. Its properties (`name`, `context`, `describe`, `uses_adapter`, `stage`, `phase`) define short name, context (`Service` or `User`), step title, need for the adapter of the subprofile and order; steps for a new type in [profile-store.md](profile-store.md).

`SettingHandler::apply(&SettingKind, Option<&AdapterReference>) -> StepOutcome` is asynchronous; `adapter` is the adapter of the subprofile, also in the user process. The service holds the handler for `Service` (`SystemSettings`, `crates/service/src/system.rs`); app and command line hold the one for `User` (`UserSettings`, `crates/platform/src/client.rs`). The context belongs to the type so that the service knows the context of all types.

- A handler compares target and actual state itself and reports `skipped` when there is nothing to do.
- It reports expected problems as a warning or error, never as a panic. A panic in a service handler runs in its own task, becomes the error of the step and is written to the log with its text; the client only receives `internal error in the service, see the log`. This holds as long as the release profile keeps `panic = "unwind"`.
- The types `test` (service) and `test-user` (user) exist only with the feature `test-kinds`, which only `[dev-dependencies]` enable.

### Steps and status

Every setting the profile applies (`apply` on setting and subprofile) becomes a step:

| Status | Meaning |
|---|---|
| `succeeded` | applied |
| `skipped` | unchanged, the state was already correct |
| `warning` | executed with a notice, or not executable in this situation, for example a user step without a user process |
| `failed` | not applied |
| `canceled` | not executed due to cancellation, set only by the engine |

A failed step does not abort the activation. The overall status is the most severe individual status in the order `canceled`, `failed`, `warning`, `succeeded`; `skipped` counts as success. If a handler itself reports `canceled`, it counts as `failed`.

### Order and delay

Every setting has `delaySeconds` (default 0, at most ±3600, `MAX_DELAY_SECONDS`; a value outside is an error on reading and saving). Sorting is:

1. by `delaySeconds`: 0 are the network changes, negative values run that many seconds before, positive values after;
2. by phase (`SettingKind::phase`) across all subprofiles: `First` (script before), `Early` (stop programs), `Main` (remaining settings), `Late` (start programs), `Last` (script after);
3. by subprofile and within it by stage (`SettingKind::stage`): `Prepare` (for example enable adapter), `Driver` (driver and bindings before the IP configuration), `Configure` (most settings), `Finish` (for example restart adapter);
4. by the order in the profile.

Between two steps the engine waits for the difference of their values, from the end of one to the start of the next: program A with −10, IP with 0, program B with +5 results in A, 10 s, IP, 5 s, B. The first step starts immediately if its value is ≤ 0; if a profile has only positive values, the engine waits before the first one.

### Cancellation

Cancellation happens between steps and during a waiting time. The running step is completed; the remaining ones end with `canceled`. Handlers receive no cancellation signal and limit long waiting times themselves. Triggers are the client's `cancel` message for its running request, closing the connection and stopping the service; in that case the service waits up to 15 s for the running step to end and logs it if it has to cut the step off.

### Sequence in the service

- The service works with a copy of the profile. A running activation keeps its settings even if the profiles change.
- At most one activation at a time; a second request receives `busy`.
- The service executes system steps itself via `SystemSettings`. It sends user steps as the callback `runUserStep` to the client of the activation and waits for the result without a timeout. App and command line show the progress and execute user steps via `ActivationCallbacks` from `netmorph-platform::client`.
- A user step transfers the setting in the format of the profile file with `kind`, without `apply` and `delaySeconds`, and for a setting on the adapter also `adapter`. The client reads it with the same strict rules and executes only types of the context `User`.
- If the client is gone before it answers, the step ends with `warning` without running. A client without user steps (`NoCallbacks`) also answers with `warning`.
- If the service activates by itself before sign-in, it does not plan user steps ([automation.md](automation.md#service-steps-only)).
- Limit: if the client hangs in a user step, the activation hangs until the client cancels or closes the connection. Scripts and programs limit their own duration ([workplace.md](workplace.md#scripts-and-programs)).

### Activation messages

| Direction | Message | Content |
|---|---|---|
| Client → service | Request `activateProfile` | `profileId`, response `ActivationReport` with status per step |
| Client → service | Request `getLog` | Filter, response log entries ([Log](#log)) |
| Client → service | `cancel` | ID of the running request |
| Service → client | Event `activationPlanned`, `waiting`, `stepStarted`, `stepCompleted` | Progress |
| Service → client | Request `runUserStep` | User step, client response with status and text |

**Not chosen:** interrupting the running step on cancellation (can leave a setting half applied, for example an address without a gateway); keeping the context in the handler instead of the type (the service does not have the handlers of the user steps); core types directly as messages (a change in core would change the protocol without the protocol version rising).

## Log

File log of the service in `netmorph-core::log`, JSON Lines, one line per entry with time (UTC, milliseconds), level (`debug`, `info`, `warning`, `error`), category, text, optionally `activationId` and further values under `fields`.

- Stored in `%ProgramData%\netmorph\logs\service-<yyyyMMdd>.jsonl` by the UTC date of the entry; from 10 MiB further parts `service-<yyyyMMdd>-<n>.jsonl`; the newest 30 files are kept. After a restart the service continues writing in the last part of the day.
- The log is opened only after the service has secured the data folder, so that it never writes through a link created beforehand; until then up to 1000 entries stay in memory (`BUFFER_ENTRIES`). If securing fails, there is no file log; errors before that appear only in the console, and as a service only as an exit code in the Event Viewer.
- Writing happens on a dedicated thread via a bounded queue (4096 entries); logging never blocks. If the queue is full or the file is not writable, entries are lost; the next written entry is a warning with their number. When the service runs in the console, all entries also go to stderr.
- Content: start and end of the service, rejected connections and connections ended with an error, links removed from the data folder, an unreadable profile file, changes to the computer settings, decisions of the automatic activation before sign-in and every activation (start with profile and caller, every step with status, reason and duration, end with overall status, all with their `activationId`).
- `getLog` filters by `activationId`, minimum level and point in time (`since`) and returns at most 1000 entries (`MAX_QUERY_ENTRIES`): the newest, oldest first. It skips unreadable lines, for example one that is just being written. Reading with `netmorph log` ([service.md](service.md#log)).

App and command line use the same library to write the logs of Wi-Fi and automatic activation under `%LocalAppData%\netmorph\logs` ([wifi.md](wifi.md), [automation.md](automation.md)).

Texts are in the language of the client whose request caused the entry, otherwise in that of Windows; level, category, status words and the names of the fields are always English.

**Not chosen:** log in memory as a ring buffer (after a restart of the service the log view would be empty).

## Languages

The app, the command line and the service have all texts in German and English. `netmorph-i18n` holds them in `crates/i18n/locales/en.json` and `de.json`, `{"<section>": {"<name>": "<text>"}}`; adding texts: [development.md](development.md#texts).

- `tr!("section.name")` gives a `&'static str`, `tr!("section.name", error, count = list.len())` fills placeholders like `{error}` and gives a `String`. `build.rs` puts the texts into sorted tables. A key only one file has and different placeholders in the two texts fail the build, an unknown key and a missing or superfluous placeholder do not compile; nothing is read at run time.
- **Choice** (`netmorph-platform::language`), in this order: environment variable `NETMORPH_LANGUAGE` (`de` or `en`), `language` in the [user preferences](user-interface.md#user-preferences), display language of Windows. Every language other than German is English. The service takes the display language of the computer, its commands that of the user.
- **Service:** the client sends its language in the [handshake](#handshake). `scope` sets it for the task of the connection, so that answers, messages of the steps and log entries are in it; tasks and threads started in it take it over with `scope` and `inherit`. Whatever no client asked for, such as the activation before sign-in, is in the language of Windows.
- **Command lines** (`netmorph-i18n::help`, feature `clap`): the English help is the documentation of the commands and arguments in the code, the locale files hold it for both languages below `help-<program>`; a test of each program compares the two. Headings and error messages of `clap` have texts of their own.
- Plural forms are separate texts. Decimal numbers get the separator of the language.
- **Always English:** names of commands, options and values, log levels and status words of the log, TCP states, names of standards and protocols, the license notice, messages for systems other than Windows and panics. Messages of Windows and output of its programs come in the language of Windows.
- Text fields have their own context menu (`gui/text_input.rs`), because gpui-component has no German. Its names for screen readers on the buttons within a field stay English.

**Not chosen:** Fluent or gettext (files read at run time, errors only then), `rust-i18n` (keys not checked when building), error codes instead of texts in the protocol (every message of the service would exist twice).

## Execution context of the settings

Every setting type defines its context (`SettingKind::context`); description of the types in [profile-store.md](profile-store.md).

| Context | Types |
|---|---|
| Service (LocalSystem) | `adapter-state`, `ipv4`, `ipv6`, `dns-suffix`, `primary-dns-suffix`, `dns-search-list`, `netbios`, `interface-metric`, `routes`, `driver-properties`, `mac-address`, `bindings`, `network-category`, `hosts`, `winhttp-proxy`; conditions of the automatic activation while nobody is signed in |
| User process | `network-drives`, `wifi-connection`, `default-printer`, `proxy`, `script-before`, `script-after`, `stop-programs`, `start-programs` (also elevated after a UAC prompt); conditions of the automatic activation |

What belongs to the user profile (`HKCU`, the user's credentials, session objects such as drive letters) runs in the user process; what applies system-wide and needs admin rights runs in the service. The service does not run programs or scripts defined by the user. Before sign-in, only service steps run ([automation.md](automation.md#activation-before-sign-in)).

## Further topics

- User interface with main window, editor, tray and network info: [user-interface.md](user-interface.md).
- Network adapters, assignment to the subprofile and settings for adapter, TCP/IP and hosts file: [network.md](network.md).
- Access points, Wi-Fi profiles, setting `wifi-connection`, Wi-Fi options and quick connect in the tray: [wifi.md](wifi.md).
- Automatic activation by conditions in app and service: [automation.md](automation.md).
- Network drives, printers, proxy, scripts and programs: [workplace.md](workplace.md).

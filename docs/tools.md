<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Tools

Diagnosis without a profile: details of the network adapters and a console for the diagnostic programs of Windows. Both run in the user process without admin rights and without the service.

## Adapter details

`netmorph-core::adapter_details::AdapterDetails` holds, per adapter of the [adapter list](network.md#adapter-list), what the system reports about it; `AdapterDetails::sections` turns this into labelled sections for the app, the command line and text.

| Section | Rows |
|---|---|
| Adapter | description, type, status, speed (only when connected, both directions if they differ), MTU |
| IDs | GUID, interface index, LUID, interface name, MAC address, permanent MAC address (if different), device ID, component ID |
| IPv4 | addresses with prefix length, gateways, DNS servers, DNS suffix, WINS servers, DHCP on/off, with DHCP the server, start and end of the lease in local time |
| IPv6 | addresses with prefix length and origin (manual, DHCP, router advertisement, link-local), gateways, DNS servers, DHCPv6 server, IAID, DUID |
| Driver | name, provider, version, date, file, NDIS version |
| Driver settings | offered driver settings with the effective value as the driver displays it, by name |
| Protocols | components that are not hidden, with "On" or "Off" and ID, by name |

- Rows without a value are dropped. Without an IP interface (disabled, or without bound IPv4 and IPv6) the section "IP configuration" with one sentence about it stands in place of "IPv4" and "IPv6".
- The placeholders `fec0:0:0:ffff::1` to `::3`, which Windows reports as DNS servers, are dropped.
- IP configuration, driver settings and bindings are read separately (`Part`); if one part fails, its error stands in the section.

### Sources

`netmorph_platform::adapter_details::read` reads all adapters at once:

| Values | Source |
|---|---|
| Adapters of the list | `adapters::list` (`MSFT_NetAdapter`) |
| Index, LUID, interface name, device and component ID, speed, MTU, driver | a further query of `MSFT_NetAdapter` |
| Addresses, origin, gateways, DNS, DNS suffix, DHCP on/off, DHCPv6 server, IAID, DUID | `GetAdaptersAddresses` |
| DHCP server, start and end of the lease, WINS servers | `GetAdaptersInfo` |
| Driver settings, bindings | `MSFT_NetAdapterAdvancedPropertySettingData`, `MSFT_NetAdapterBindingSettingData`, one query each for all adapters (`driver::read_all`, `bindings::read_all`) |

`GetAdaptersInfo` is needed because `IP_ADAPTER_UNICAST_ADDRESS_LH` gives only the remaining lifetime of the lease; a value from the registry of the interface would be undocumented. Without a DHCP server (`0.0.0.0` or `255.255.255.255`) the times do not apply. With four adapters reading takes about one second, almost all of it in CIM. The details are therefore not part of `NetworkAdapter`, which is read on every change and by the service.

### User interface

- A click on a row in the area "Network adapters" selects the adapter and opens a panel on the right (460 px) with its details; a second click or the cross closes it. "Hide" and "Show" do not select. An expandable row would be too long with 40 driver settings.
- With the panel open, the type stands before the description, and the columns type and MAC address are dropped. In "Driver settings" and "Protocols" the labels take the width and the value stands on the right (`DetailSection::long_labels`).
- A click on a value copies it. "Copy" in the header copies the text of the selected adapter, without a selection that of all shown adapters.
- Read on its own thread (`gui/adapter_details.rs`): on entering the area, on selecting, and after every new adapter list while the area is shown, so also on "Refresh". Until the first result "Reading the details…"; after an error the previous details stay below the message.
- State in `netmorph-ui::AdapterList` (`select`, `details_panel`, `copy_text`), view in `main_view/adapters.rs`.

**Text** (`adapter_details::text`): per adapter the name, indented the sections, below them label and value in columns, further values below in the value column; an empty line between adapters. The command `netmorph adapters --details` writes it to standard output ([command-line.md](command-line.md)).

### Limits

- The details change only with a new adapter list or "Refresh"; changed DNS servers, for example, are not reported by Windows.
- No counters (bytes, errors), no rereading at fixed intervals, no saving to a file, texts only in English (R-45).

## Console

The area "Tools" shows the console for `ping`, `tracert`, `nslookup`, `netstat` and `ipconfig`: form, command line, output. State and texts in `netmorph-ui::Console`, view in `main_view/console.rs`.

### Commands

`netmorph-core::console::Command` holds the choices per program and turns them into the arguments (`arguments`) and the displayed command line (`line`).

| Program | Fields | Switches and choices |
|---|---|---|
| `ping` | target, count (`-n`), size (`-l`, at most 65500), timeout ms (`-w`) | IP version (`-4`, `-6`), "Until stopped" (`-t`), "Don't fragment" (`-f`), resolve names (`-a`) |
| `tracert` | target, hops (`-h`, 1–255), timeout ms (`-w`) | IP version, without names (`-d`) |
| `nslookup` | name, server | `-type=`: without a choice addresses, otherwise A, AAAA, ANY, CNAME, MX, NS, PTR, SOA, SRV, TXT |
| `netstat` | – | `-a`, `-n`, `-o`, `-r`, `-e`, `-s`, `-p` with TCP, UDP, TCPv6, UDPv6; starts with `-a -n` (without `-n` name resolution takes many seconds) |
| `ipconfig` | – | overview, `/all`, `/displaydns`, `/flushdns` |

- Empty fields leave the option out; the default of the program stands as a placeholder. "Further options" is split at spaces and inserted before the target.
- Below the form stands the command line (`> ping -n 10 -w 500 192.168.0.1`) or what is still missing.
- Each field is validated while typing: not a number, out of range or an invalid target gives a red border and disables "Run"; an empty target is not marked. "Don't fragment" with IPv6 is an error.
- Target, timeout and IP version stay when the program changes, as far as the program knows them.

### Security

- Only one of the five programs is started, via its full path in the system folder (`GetSystemDirectoryW`, `system_directory` in `windows/util.rs`), never `cmd.exe`. The arguments go to the program one by one; `&` or `|` have no effect.
- Target and server only from letters, digits and `. - _ : %`, not starting with `-` or `/` (`console::is_target`); `:` and `%` for IPv6 addresses with a zone.
- The programs do not run via the service: it accepts only messages of the protocol.

### Execution

`netmorph_platform::console::run` starts the program without a window (`CREATE_NO_WINDOW`) and blocks until it ends. The app calls it on its own thread (`gui/console.rs`, `ConsoleWorker`), one program after another.

- Standard output and error output share one pipe, so the order of the lines is kept (`nslookup` writes to both).
- The output arrives line by line during the run. An incomplete line arrives as it is after every read and is replaced by its next state (`OutputLine::complete`); otherwise a hop of `tracert` without a reply would appear only after three times the timeout.
- Each line is read as UTF-8 if it is UTF-8, otherwise in the OEM code page (`MultiByteToWideChar` with `CP_OEMCP`, `console_text` in `windows/util.rs`, as for the scripts in [workplace.md](workplace.md)). The language of the output is that of Windows.
- Job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: "Stop" calls `TerminateJobObject`; if netmorph ends, for example during `ping -t`, Windows ends the program as well.
- The end is the exit code or "stopped" (`console::Ending`); a program that ended before the stop keeps its exit code.

### Output window

- All runs one below the other: command line highlighted (`> ping …`), output, at the end "Exit code …" (if not 0), "Stopped" or the error on start. Monospace font of the theme.
- The output follows new lines while its end is visible; scrolled up it stays in place; after "Clear" it follows again.
- At most 5000 lines (`MAX_CONSOLE_LINES`), only the visible ones are drawn (`uniform_list`). "Copy" copies everything, "Clear" empties; nothing is saved.
- "Run" or the Enter key starts; while a program runs, "Stop" stands there, and the form stays usable. In narrow windows fields move to the next line.

### Targets

A button next to the target opens a menu: at the top the targets of this run of the app, the latest first, at most eight (`MAX_RECENT_TARGETS`); below, per connected, not hidden adapter in the order of the adapter list, its gateways, DNS servers and own addresses with their role (`console::targets`, for example `192.168.0.1  Gateway, DNS server`). The field "Server" of `nslookup` has the same menu with the DNS servers.

The addresses are read on opening (`netmorph_platform::addresses::read` via `GetAdaptersAddresses`, about 1 ms, instead of the [adapter details](#adapter-details) with CIM and about one second). Disconnected adapters and interfaces outside the adapter list are missing; they lead nowhere (APIPA addresses of virtual Wi-Fi adapters). The placeholders `fec0:0:0:ffff::1` to `::3` and link-local IPv6 addresses are dropped; the latter would need the zone of the adapter.

The network scanner (R-39) is to set `ConsoleField::Target` and show the console; until then the area "Tools" has no tabs.

### Limits

- No link-local targets with a zone. Scrolled up, the lines move as soon as lines beyond 5000 are dropped at the front.
- No selecting with the mouse, no saving to a file, remembered targets and form only for the run of the app. Texts only in English (R-45).
- `ipconfig /release`, `/renew` and `netstat -b` need admin rights, which the app does not have; via "Further options" the program reports this itself.

## Tests

No environment variable needed; parts "under Windows" run only there.

| Crate | Adapter details | Console |
|---|---|---|
| `netmorph-core` | sections and order, rows, lease in local time, origin of IPv6 addresses, missing IP configuration, failed and empty parts, speed, text | arguments per program, number ranges, "Don't fragment" with IPv6, targets with characters of the command processor or as an option, further options before the target, targets of the adapters |
| `netmorph-platform` | fields of `IP_ADAPTER_INFO`, lease only with DHCP and server, CIM rows, assignment; under Windows every adapter has an index and a LUID, every connected one an address and bindings | lines from pieces (incomplete lines, multiple carriage returns, OEM characters with code page 850); under Windows `ipconfig` with exit code 0, `ping` to the loopback address, unknown name with exit code 1 (also on stop after the end), stop of `ping -t` |
| `netmorph-ui` | selection and panel, messages, hidden or removed adapter, text | command line, marked fields, course of a run, replaced lines, stop, failed start, line limit, remembered targets |
| `netmorph-cli` | `--details`, names and hidden adapters | – |

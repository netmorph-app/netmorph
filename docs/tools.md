<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Tools

Diagnosis without a profile: details of the network adapters, a console for the diagnostic programs of Windows, a network scanner, the connections of the computer and a menu with pages of the Windows settings. All run in the user process without admin rights and without the service.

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

The tab "Console" in the area "Tools" shows the console for `ping`, `tracert`, `nslookup`, `netstat` and `ipconfig`: form, command line, output. State and texts in `netmorph-ui::Console`, view in `main_view/console.rs`.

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

The [network scanner](#network-scanner) sets the target and shows the console for a host it found.

### Limits

- No link-local targets with a zone. Scrolled up, the lines move as soon as lines beyond 5000 are dropped at the front.
- No selecting with the mouse, no saving to a file, remembered targets and form only for the run of the app. Texts only in English (R-45).
- `ipconfig /release`, `/renew` and `netstat -b` need admin rights, which the app does not have; via "Further options" the program reports this itself.

## Network scanner

The tab "Network scanner" in the area "Tools" finds the hosts of an IPv4 range or those in the neighbor cache, with name, MAC address, vendor, response time and optionally shares; besides, favorites, Wake-on-LAN and the free addresses of a range. Everything runs in the user process without admin rights and without the service. State in `netmorph-ui::Scanner`, view in `main_view/scanner.rs`.

The area "Tools" has the tabs "Console", "Network scanner" and "Connections" (`ToolsTab`); it starts with the console. On the right of the tabs stands the menu ["Windows settings"](#windows-settings).

### Form

| Row | Content |
|---|---|
| Scan | "Address range" or "Neighbor cache" (`ScanMethod`) |
| Range | only for "Address range": the range as typed, a menu with the subnets of the adapters |
| Options | timeout of the echo request in ms (1–10000, default 1000), "Look up names" (on), "Read shares" (off) |

- Ranges (`ScanRange::parse`): one address, `192.168.0.1-192.168.1.20`, `192.168.0.20-99` (only the last byte of the end), `192.168.0.0/24`. A subnet without its network and broadcast address, `/31` and `/32` whole; any address of the subnet may stand for it. At most 65536 addresses (`MAX_SCAN_ADDRESSES`), IPv4 only.
- The menu beside the range offers per connected, not hidden adapter its IPv4 subnets with a prefix of at least 16, without loopback and link-local addresses (`scanner::subnets`), e.g. `192.168.0.0/24  Ethernet, 254 addresses`.
- A wrong range or timeout gives a red border and disables "Scan"; the line below the form shows the first problem, during the scan the progress (`120 of 254 addresses asked, 3 hosts`), after it the result or the error. Enter in the range or the timeout starts the scan. While a scan runs, "Stop" stands there.

### Course of a scan

`netmorph-core::scanner::run` asks 256 addresses at the same time (`PARALLEL_PROBES`, threads `netmorph-scan` with 256 KiB of stack) against the trait `Prober`, which `netmorph_platform::scanner::SystemProber` implements:

1. **ARP** for an address in a subnet of an interface: `GetBestRoute2` gives the interface; without a gateway as next hop `ResolveIpNetEntry2` asks the address. It drops a cached entry first, so a host that is gone does not count. Without an answer (`ERROR_BAD_NET_NAME`, about four seconds) the address is free; the echo request would need ARP as well and is not sent. An own address answers with the MAC address of its adapter (`GetAdaptersAddresses`); own addresses without one (loopback, VPN) and interfaces without ARP count as not local.
2. **Echo request** (`IcmpSendEcho`, `windows/icmp.rs`) to a host that answered ARP, for the response time, and to every address that is not local. A host behind a router counts only if it answers it.
3. The host appears as soon as it answered (`ScanEvent::Host`), again with name and shares once they are read (`scanner::merge` keeps what was known).
4. **Name** with "Look up names": `GetNameInfoW` with `NI_NAMEREQD`, the name resolution of Windows.
5. **Shares** with "Read shares": only from hosts that accept a TCP connection to port 445 within 800 ms, then `NetShareEnum` (level 1) with the credentials of the user; shares for files and printers without the special ones (`C$`, `IPC$`). An error, e.g. "Access is denied", stands in the column instead.

- **Neighbor cache:** `GetIpNetTable2` for IPv4 and IPv6, entries that answered (reachable, stale, delay, probe, permanent) with a unicast MAC address, each address once; without loopback, multicast and link-local IPv6 addresses, which would need the zone. Each gets an echo request for the response time and is listed even without an answer. Shares only for IPv4.
- **Stop** lets no further address start; the running ones end within the timeout or the time of ARP. "Stopped after 120 of 254 addresses".
- The app runs scans on the thread `netmorph-scanner` (`gui/scanner.rs`) and passes the events in batches at most every 100 ms; only the last progress of a batch counts.
- A `/24` with few hosts takes about six seconds: one round of ARP without an answer.

### List

Columns: favorite (★), address, name, MAC address, vendor, ping (`2 ms`, `–` without an answer to the echo request, `Offline` for a favorite that did not answer), shares (names, `None`, or the error). By address; up to 65536 rows, only the visible ones are drawn (`uniform_list`).

- **Filter** while typing, without case, in address, name, MAC address, vendor and shares.
- **Favorites:** "Favorites" shows only the favorites, also those that did not answer in the last scan, with what is known of them. A favorite is found by its MAC address where both have one, otherwise by its address (`Favorite::is`); found under another address or with a new name, it is updated and saved. In `preferences.json` under `scannerFavorites` as `address`, `mac` and `name` ([user-interface.md](user-interface.md#user-preferences)).
- **Copy** copies the rows shown as text separated by tabs, for a spreadsheet; **Export…** saves them as CSV after RFC 4180 with comma and CRLF, header line `Address,Name,MAC address,Vendor,Response (ms),Shares,Favorite` (`scanner::hosts_text`). The status line reports the file.
- A click on a row selects it, a second click takes the selection away. Below the list a bar with the actions of the selected host:

| Action | Effect |
|---|---|
| Ping, Trace route, Look up | Shows the console with `ping`, `tracert` or `nslookup` and the address as target (`MainWindowState::open_in_console`) |
| Wake up | Wake-on-LAN to its MAC address; disabled without one |
| Mark as favorite, Remove favorite | Marks the host or takes the mark away |
| Copy (icon) | Copies the address |

**Wake-on-LAN:** UDP to port 9 with the packet of six bytes `FF` and sixteen times the MAC address (`scanner::magic_packet`), sent to the broadcast address of every IPv4 subnet of the interfaces with a prefix up to 30 and to `255.255.255.255`, which Windows sends through one interface only (`scanner::wake_targets`). The bar reports to how many addresses it went, or the error.

### Free addresses

"Free addresses" instead of "Hosts" shows the addresses of the range scanned last from which nobody answered, joined into ranges with their number (`scanner::free_ranges`), e.g. `192.168.0.2-192.168.0.99  98 addresses`. "Copy" copies them one range per line.

- Only after a scan of a range; the neighbor cache has none. While the scan runs: complete at its end. After a stop: addresses not asked count as free.
- A device that is off or answers neither ARP nor ping may still use a free address, as may the pool of a DHCP server.

### Vendors

The vendor comes from the first three bytes of the MAC address (OUI) in the public list of the IEEE registration authority, blocks of the type MA-L (`netmorph-core::oui::Vendors`). A locally administered address (second bit of the first byte), such as the random one of a phone, shows "Locally administered".

- The list is not shipped. The line at the bottom of the tab says whether it is there; "Load vendor list" or "Update vendor list" downloads `https://standards-oui.ieee.org/oui/oui.csv` (about 4 MiB, 40000 entries) through WinHTTP with the proxy settings of Windows (`windows/http.rs`, `netmorph_platform::scanner::download_vendors`), on the thread `netmorph-vendors`. This is the only connection of netmorph to the internet, and only on this click.
- Kept compactly in `%LocalAppData%\netmorph\vendors.txt`: six hex digits, a tab and the name per line, about 1.2 MiB, read in about 50 ms the first time the tab shows. A download replaces the file only with a list that could be read (CSV with the header of the IEEE, at least 1000 entries, at most 32 MiB, status 200, 60 s timeout).

### Limits

- IPv4 ranges only; IPv6 hosts only from the neighbor cache. Hosts behind a router without an answer to the echo request are not found, nor are their MAC addresses.
- ARP waits about four seconds per address without an answer; the timeout of the form applies to the echo request only. A `/16` takes about 17 minutes.
- Names only as far as the name resolution of Windows answers a reverse lookup; no own NetBIOS or mDNS queries. No port scan besides port 445, no SNMP.
- Only the MA-L blocks of the IEEE list; devices of the smaller blocks (MA-M, MA-S) show the vendor of the large block if there is one, otherwise none.
- Favorites keep address, MAC address and name; no own label. The list and the free addresses are kept only until the next scan; nothing of a scan is saved. Texts only in English (R-45).

## Connections

The tab "Connections" in the area "Tools" shows the TCP connections, listening TCP ports and UDP endpoints of the computer over IPv4 and IPv6 with the process that owns them. State in `netmorph-ui::Connections`, view in `main_view/connections.rs`.

### List

| Column | Content |
|---|---|
| Process | file name of the program; empty without a process or if it ended while reading |
| PID | process ID; empty for connections the system keeps after the process closed them, such as "Time wait" |
| Protocol | TCP or UDP |
| Local address | address and port, IPv6 in brackets, link-local with the zone (`[fe80::1%12]:5353`); `0.0.0.0` and `[::]` stand for all addresses |
| Remote address | address and port of the other side; empty for listening ports and UDP |
| State | only TCP: Listening, SYN sent, SYN received, Established, FIN wait 1, FIN wait 2, Close wait, Closing, Last ACK, Time wait, Closed, Deleting |

- Order by process without case, PID, protocol, local and remote address, entries without a process last (`connections::sort`), so that rows stay in place when the list is read again.
- **Protocol:** "All", "TCP" or "UDP".
- **Filter** while typing, without case, in all columns. Several words separated by spaces must all appear, e.g. `browser established` or `udp :5353` (`Connection::matches`).
- **Copy** copies the rows shown with a header line, separated by tabs, for a spreadsheet (`connections_text`).
- The line at the bottom tells the number of entries, with a filter `13 of 217 entries`, or the error; after an error the previous list stays.
- A long name or address is cut off; the tooltip shows it in full.

### Reading

`netmorph_platform::connections::read` reads one table each for TCP and UDP over IPv4 and IPv6 (`GetExtendedTcpTable` with `TCP_TABLE_OWNER_PID_ALL`, `GetExtendedUdpTable` with `UDP_TABLE_OWNER_PID`), then the names of the processes from a snapshot (`CreateToolhelp32Snapshot`, `windows/processes.rs`), which also names those of other users.

- The app reads on the thread `netmorph-connections` (`gui/connections.rs`): on entering the tab, then every two seconds while it is shown and the window is not hidden, and on "Refresh".
- Without "Auto refresh" the list stays as it is, also after leaving the tab, until "Refresh".

### Limits

- A connection that opens and closes between two readings does not appear; no history, no amounts of data.
- Services in `svchost.exe` show only this name; no path of the program, no names for addresses and ports.
- No choice of the order, no closing of connections, no ending of processes. Texts only in English (R-45).

## Windows settings

The menu "Windows settings" opens the pages of Windows that belong to the network. It stands on the right of the tabs in the area "Tools" and as a submenu in the [tray menu](user-interface.md#menu), there also without the service and during an activation.

| Entry | Opens |
|---|---|
| Network connections | `ncpa.cpl` |
| Network settings | `ms-settings:network` |
| Firewall | `firewall.cpl` |
| Device Manager | `devmgmt.msc` |
| Proxy settings | `ms-settings:network-proxy` |

- Entries and targets in `netmorph-core::windows_pages::WindowsPage`. `netmorph_platform::windows_pages::open` opens them through the shell like the [programs of a profile](workplace.md#scripts-and-programs), files with their full path in the system folder (`GetSystemDirectoryW`), on a background thread.
- The pages run with the rights of the user; Windows itself asks for elevation where a page needs it.
- An error, also declined administrator rights, stands in the status line; from the tray a notification reports it.

## Tests

No environment variable needed; parts "under Windows" run only there.

| Crate | Adapter details | Console | Network scanner | Connections | Windows settings |
|---|---|---|---|---|---|
| `netmorph-core` | sections and order, rows, lease in local time, origin of IPv6 addresses, missing IP configuration, failed and empty parts, speed, text | arguments per program, number ranges, "Don't fragment" with IPv6, targets with characters of the command processor or as an option, further options before the target, targets of the adapters | forms of ranges and errors, scan against a fake network (ARP, echo request, neighbor cache, name after the host, many at once, stop), free ranges, subnets of the adapters, targets and packet of Wake-on-LAN, favorites, CSV and tabs, merging; vendor list from the CSV of the IEEE, compact form, locally administered addresses; favorites in the preferences | values as text, filter with several words, order, text | identifiers, targets |
| `netmorph-platform` | fields of `IP_ADAPTER_INFO`, lease only with DHCP and server, CIM rows, assignment; under Windows every adapter has an index and a LUID, every connected one an address and bindings | lines from pieces (incomplete lines, multiple carriage returns, OEM characters with code page 850); under Windows `ipconfig` with exit code 0, `ping` to the loopback address, unknown name with exit code 1 (also on stop after the end), stop of `ping -t` | packet of Wake-on-LAN to the loopback address (skipped if port 9 is taken), no targets; under Windows echo request to the loopback address, unicast neighbors, a gateway answers ARP (skipped without one) | byte order of addresses and ports, listening port without a remote address, table that grows; under Windows own TCP connection and UDP endpoint over IPv4 and IPv6 with the name of the process, zone of a link-local address (skipped without one) | under Windows the files exist |
| `netmorph-ui` | selection and panel, messages, hidden or removed adapter, text | command line, marked fields, course of a run, replaced lines, stop, failed start, line limit, remembered targets | marked fields, course of a scan, filter, favorites without an answer and under another address, selection, free addresses, export, vendor list read once and downloaded; address into the console | protocol and filter together, filter after a new reading, list after an error, list kept, rows copied | submenu of the tray |
| `netmorph-cli` | `--details`, names and hidden adapters | – | – | – | – |

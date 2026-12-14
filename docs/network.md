<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Network

Adapter list, assignment of adapters, setting types for adapters, TCP/IP, drivers and the hosts file, capturing the current state.

## Setting types

All types run in the service context in the phase `Main`. Computer types need no adapter (`SettingKind::uses_adapter`); if they appear in several subprofiles, the last one applied wins.

| Type | Applies to | Stage |
|---|---|---|
| [`adapter-state`](#setting-adapter-state) | adapter | `Prepare` (`enable`), `Finish` (`disable`, `restart`) |
| [`driver-properties`](#setting-driver-properties), [`mac-address`](#setting-mac-address), [`bindings`](#setting-bindings) | adapter | `Driver` |
| [`ipv4`](#setting-ipv4), [`ipv6`](#setting-ipv6), [`dns-suffix`](#setting-dns-suffix), [`netbios`](#setting-netbios), [`interface-metric`](#setting-interface-metric), [`routes`](#setting-routes) | adapter | `Configure` |
| [`primary-dns-suffix`](#setting-primary-dns-suffix), [`dns-search-list`](#setting-dns-search-list), [`hosts`](#setting-hosts) | computer | `Configure` |
| [`network-category`](#setting-network-category) | adapter | `Finish` |

For the order of the stages see [architecture.md](architecture.md#activation-sequence). This way the adapter is enabled before it is configured, driver and MAC restarts come before the IP configuration, an enabled binding comes before its setting, and a restart in `Finish` takes the configuration along. The network category runs last, because Windows reassigns the network after an address change.

Per type: validate (`SettingKind::validate`), read the state, write only differences (`setting::apply_changes`), otherwise `skipped`. Validation errors make the profile file invalid; the editor shows warnings, the activation applies anyway and names them. Comparison in `netmorph-core` (tested against mocks), system access in `netmorph-platform`, outside Windows "not supported".

### Access via CIM

- Crate `wmi`; connecting and error texts in `windows::cim`, what IPv4, IPv6, metric and routes share in `windows/tcpip.rs`. Adapter via the interface GUID, index via `ConvertInterfaceGuidToLuid` and `ConvertInterfaceLuidToIndex`.
- Classes in `root/StandardCimv2`. Without `PolicyStore` they write to the active and the persistent store; reading uses the persistent one (`PolicyStore = PersistentStore`), the state after a restart. An address present only in the active store would otherwise count as unchanged.
- `MSFT_NetIPInterface` is written per store with the context value `PolicyStore`: `PutInstance` without a store changes `RouterDiscovery` only in the active one.
- Deletion happens in both stores, "not found" is skipped, the search uses the parsed address instead of WQL text, because CIM returns link-local addresses with a zone (`fe80::10%27`).
- Integers as `VT_I4`, `uint8` as `VT_UI1`. CIM errors contain only the HRESULT (`wmi` does not pass on `MSFT_WmiError`); `windows::cim` translates common ones ("not found", "invalid parameter", "not supported", "already exists", access denied).
- The service calls the system with `spawn_blocking`; a panic becomes an error of the step.
- Not used: IP Helper (`CreateUnicastIpAddressEntry`, `CreateIpForwardEntry2`, addresses gone after a restart), `netsh` and cmdlets (output in the system language, one process per change).

## Adapter list

`netmorph_platform::adapters::list` reads `MSFT_NetAdapter` (source of `Get-NetAdapter`): with disabled adapters, without hidden system adapters (WAN miniports, kernel debugger, Wi-Fi Direct), sorted by name ignoring case. App and command line read it themselves, the service reads it anew for every adapter step. `GetAdaptersAddresses` leaves out disabled adapters, `GetIfTable2` returns filter drivers and hidden ones without a marker.

| Property | Source |
|---|---|
| ID, name, description | `InterfaceGuid`, `Name`, `InterfaceDescription` |
| MAC address | first entry of `NetworkAddresses`, otherwise `PermanentAddress`, as `02-1A-2B-3C-4D-5E`; only zeros or not 6 bytes: none |
| Status | as in `NetAdapter.Types.ps1xml`: `InterfaceOperationalStatus` 1 connected; 2 with `InterfaceAdminStatus` 2 disabled; 2, 5, 7 disconnected; 6 not present; otherwise unknown |

**Type** (`netmorph_core::adapter::classify`, first matching rule):

1. VPN: `InterfaceType` 23 or 131 or a term from `VPN_TERMS` (`vpn`, `tunnel`, `tap-windows`, `tap0901`, `wintun`, `wireguard`, `openvpn`, `anyconnect`, `pangp`, `zerotier`, `tailscale`) in the driver name or `ComponentID`
2. Wi-Fi: `NdisPhysicalMedium` 9 or `InterfaceType` 71, not virtual
3. Other: `NdisPhysicalMedium` 10 (Bluetooth) or 8 (mobile broadband)
4. Virtual: `Virtual` or without `HardwareInterface`
5. LAN: `NdisPhysicalMedium` 14 or `InterfaceType` 6
6. otherwise Other

**Changes:** `adapters::watch` with `NotifyIpInterfaceChange` (both families). The callback only sends a signal; a thread reports 500 ms after the last notification (`SETTLE_TIME`) and, if no further one arrives within 2 s, once more (`FOLLOW_UP_TIME`), because on disabling CIM shows the new status only after the notification. `CancelMibChangeNotify2` waits for running callbacks on shutdown. CIM events (`__InstanceModificationEvent … WITHIN`) would poll at fixed intervals.

**Display:** tab "Network adapters" with "Show hidden adapters (n)" and "Refresh", read on its own thread; a read error leaves the old list in place (`netmorph_ui::AdapterList`). Command `netmorph adapters` ([command-line.md](command-line.md)).

**Hidden adapters:** per user as interface GUIDs under `hiddenAdapters` in `%LocalAppData%\netmorph\preferences.json` (`UserPreferences`, `netmorph_platform::preferences_path`). Affects the display and "Wi-Fi off on LAN connection" ([wifi.md](wifi.md)), not the activation and "first connected adapter". Read leniently (invalid entries skipped, an unreadable file gives default values, unknown properties are kept), written via a temporary file.

**Limits:** Renaming triggers no notification; an adapter without IPv4 and IPv6 binding reports no changes.

## Adapter of the subprofile

Forms of `adapter` (`AdapterReference`): [profile-store.md](profile-store.md). A fixed adapter is searched for (`AdapterReference::resolve`):

1. by the interface GUID (usually survives driver updates),
2. by the current or permanent MAC address (reinstallation, another USB port); with several matches (external Hyper-V switch) the one with the same name, otherwise ambiguous,
3. by the name ignoring case (another computer).

"First connected" follows the order of the adapter list and never finds a disabled adapter. `Step` carries the assignment of its subprofile (not over IPC). Adapter types run via `adapter::apply_to_adapter` (`find_usable_adapter`), `adapter-state` via `apply_to_present_adapter` (`find_present_adapter`, including disabled ones). Disconnected adapters are configured, so that a profile can be set before the cable is plugged in.

Without a change the step fails with `cannot read the network adapters: …`, `the subprofile has no network adapter`, `network adapter 'Ethernet 1' not found`, `no connected LAN or WLAN adapter found`, `several network adapters match 'Ethernet'`, `Ethernet 2: the adapter is disabled` (only `apply_to_adapter`) or `Ethernet 3: the adapter is not present`. Messages start with the adapter (`FoundAdapter::label`); for a search other than by ID, with `(found by MAC address)`, `(found by name)` or `(first connected LAN adapter)`.

## Setting adapter-state

`action` (required): `enable`, `disable` or `restart`.

| Action | Adapter disabled | Adapter enabled |
|---|---|---|
| `enable` | `succeeded` "enabled" | `skipped` "already enabled" |
| `disable` | `skipped` "already disabled" | `succeeded` "disabled" |
| `restart` | enable, `succeeded` "enabled, the adapter was disabled" | `succeeded` "restarted", on every activation |

`adapter_state::switch` calls `Enable`, `Disable` and `Restart` of `MSFT_NetAdapter` (via `InterfaceGuid`); they return after switching (test adapter about 0.3 s and 1.4 s). The handler does not wait for link or address. Return values other than 0 are errors (`Ethernet 5: restarting the adapter failed: access denied`).

**Limits:** Return values are not documented; `Win32_NetworkAdapter` has no restart.

## Setting driver-properties

`properties`: list with `keyword` (registry name), `value`, optionally `name` and `valueName` for display without the adapter. Only listed properties are changed.

**Validation:** Error for `keyword` empty, with control characters or `\`, duplicate ignoring case, equal to `NetworkAddress` ("the MAC address is set with the setting 'mac-address', not as a driver property"), and for an empty `value`. Whether the driver knows the property and value is checked by the step.

Read via `MSFT_NetAdapterAdvancedPropertySettingData` (`InstanceID` `{GUID}::keyword`, without `IncludeHidden` and `AllProperties`): properties with an entry under `Ndi\params` and a known type. `DisplayParameterType` 5 (enum): choice from `ValidRegistryValues`/`ValidDisplayValues`; 1 to 4 (int, long, word, dword): number from `NumericParameterMinValue` to `NumericParameterMaxValue` in steps of `NumericParameterStepValue`; 6 (edit) and otherwise text. Observed, not documented.

Unknown property or unsuitable value: abort without writing (`Ethernet 2: the driver has no property '*JumboPacket'; nothing changed`). Otherwise the step writes the differing values to the driver key (existing ones keep their type, new ones as strings) and restarts the adapter once (`…; adapter restarted`, otherwise warning "… the driver takes the values up after the next restart"). Driver key: subkey of `HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}` with `NetCfgInstanceId` equal to the adapter GUID. `driver_key::read_string` cuts at the first NUL, because `RegGetValueW` reports a too large length after expanding environment variables.

Not used: `Set-NetAdapterAdvancedProperty` (without `-NoRestart` one restart per property), `PutInstance` on the read instance (`WBEM_E_ALREADY_EXISTS`, the provider takes it as `CreateInstance`; outside the range only "invalid parameter").

## Setting mac-address

`address`; if not given, the hardware address.

**Validation:** Error for multicast ("… is a multicast address; the first byte must be even", including `FF-FF-FF-FF-FF-FF`) and only zeros. Warning if not locally administered: "… is not locally administered (second digit 2, 6, A or E): it may clash with another device, and WLAN adapters often refuse it".

On start the driver takes `NetworkAddress` (twelve hex digits) from its driver key. netmorph writes the value directly to the registry, because `PutInstance` changes only existing values and some drivers do not offer the parameter or offer it with a rejected type. If the value and the effective address match: `skipped`. Otherwise write or delete, restart, read the effective address: `MAC address …; adapter restarted`, on a mismatch `failed` "the driver did not take up …, the adapter uses …; it may not support an own address". The assignment stays valid (the search goes by GUID first).

## Setting bindings

`bindings`: list with `component` (e.g. `ms_tcpip6`), `enabled`, optionally `name`; only listed components are switched. Error for an empty or duplicate `component`, warning "neither IPv4 nor IPv6 stays bound to the adapter".

Via `MSFT_NetAdapterBindingSettingData` (`ComponentID`, `DisplayName`, `Enabled`) without hidden components, switched with `Enable` and `Disable`. Missing component: "the adapter has no binding for …; nothing changed".

## Setting ipv4

Complete IPv4 configuration: static addresses, gateways, DNS and WINS servers not in the setting are removed.

| Property | Content |
|---|---|
| `addressMode`, `dnsMode` | `dhcp` (default) or `static`, independent, always written |
| `addresses` | only with `static`, at least one, each `address` and `prefixLength` 1 to 32 |
| `gateways` | only with `static`, may be empty, each `address`, optionally `metric` 1 to 9999 (without: automatic, route metric 0) |
| `dnsServers` | only with `static`, at least one, in query order |
| `winsServers` | at most two, also with DHCP |

Addresses are parsed by `std::net::Ipv4Addr` (`010.0.0.1` invalid); `ipv4::mask_from_prefix` and `prefix_from_mask` convert for the editor.

**Validation:**

- Error: `static` without an address ("static addresses need at least one address") or without a DNS server ("static DNS needs at least one DNS server"); entries with `dhcp` ("addresses are only allowed with static addresses"); prefix length out of range; address in 0.0.0.0/8, 127.0.0.0/8, 224.0.0.0/4, 240.0.0.0/4 or network or broadcast address (prefix up to 30); gateway, DNS or WINS server in 0.0.0.0/8, multicast or 240.0.0.0/4, gateway and WINS also not loopback; metric out of range ("gateway …: the metric must be 1 to 9999"); duplicate entries; more than two WINS servers.
- Warning: "gateway … is outside the networks of the addresses", "gateway … is an address of the adapter itself".
- Allowed: 169.254.0.0/16, DNS server 127.0.0.1, static addresses with DNS via DHCP.

**Reading and writing:** `ipv4::apply` reads `Ipv4State` via `Ipv4Interface` (`netmorph_platform::ipv4::AdapterIpv4`); `Ipv4Changes::between` compares addresses and gateways as a set, DNS and WINS as a list; a different prefix length or metric means delete and create anew.

| Part | Read | Write |
|---|---|---|
| DHCP | `MSFT_NetIPInterface.Dhcp` | per store |
| Addresses | `MSFT_NetIPAddress`, persistent, `PrefixOrigin` manual | `MSFT_NetIPAddress.Create`, `DeleteInstance` |
| Gateways | `MSFT_NetRoute`, persistent, destination `0.0.0.0/0` | `MSFT_NetRoute.Create` with `RouteMetric`, `DeleteInstance` |
| DNS | `GetInterfaceDnsSettings`, `NameServer` | `SetInterfaceDnsSettings` with `DNS_SETTING_NAMESERVER`, empty for DHCP |
| WINS | `HKLM\SYSTEM\CurrentControlSet\Services\NetBT\Parameters\Interfaces\Tcpip_{GUID}`, `NameServerList` | `Win32_NetworkAdapterConfiguration.SetWINSServer` |

- Order: DHCP off, delete gateways and addresses, create, DHCP on, DNS, WINS.
- The gateway metric is a share; Windows adds the interface metric.
- Without IPv4 binding: "the adapter has no IPv4 interface, IPv4 may be unbound from it".
- For "no servers" `SetWINSServer` needs empty, valid BSTRs (`VT_NULL` gives return value 68, `put_property` of `wmi` turns an empty string into a NULL BSTR); hence `IWbemClassObject::Put` with `SysAllocStringLen`. Writing only `NameServerList` does not change the running configuration.
- `Win32_NetworkAdapterConfiguration.EnableStatic`/`SetGateways` are not used: they set all addresses at once and know no automatic metric.

### ipv4: Result of the step

Title for example `IPv4 192.168.0.10/24 +1, DNS static`. Without a difference `skipped` (with the warnings of the setting), otherwise `succeeded` with the changes (`Ethernet 5: DHCP off; added 192.168.0.10/24`) or `warning` with warnings. Errors: `cannot read the IPv4 configuration: …`, `changing the IPv4 configuration failed: adding gateway 192.168.0.1: access denied`. If a change fails, the step aborts; earlier changes remain.

**Limits:** An address duplicated in the network (Windows: `Duplicate`) counts as success. At most two WINS servers.

## Setting ipv6

Like [ipv4](#setting-ipv4) without WINS. `addressMode`, `dnsMode`: `automatic` (default) or `static`; `prefixLength` 1 to 128. `automatic` switches router discovery and DHCPv6 on, `static` switches both off: the adapter then has only the addresses and gateways of the setting and its link-local address. Addresses are parsed by `std::net::Ipv6Addr` and written in the short form of RFC 5952; a zone (`fe80::1%12`) is invalid, a link-local gateway applies to the adapter of the subprofile.

**Validation:**

- Error: as with IPv4 for mode and lists; prefix length out of range; address `::`, `::1`, multicast (`ff00::/8`), IPv4-mapped (`::ffff:0:0/96`) or subnet-router anycast (host part zero, prefix up to 126); gateway `::`, `::1`, multicast or IPv4-mapped; DNS server `::`, multicast or IPv4-mapped; metric out of range; duplicate entries.
- Warning: "gateway … is neither link-local nor in the networks of the addresses", "gateway … is an address of the adapter itself".
- Allowed: static link-local addresses, DNS server `::1`.

**Reading and writing:** `ipv6::apply` with `Ipv6State`, `Ipv6Interface`, `Ipv6Changes::between`, implemented in `netmorph_platform::ipv6::AdapterIpv6`. `Dhcp` and `RouterDiscovery` of `MSFT_NetIPInterface` (address family 23) per store; addresses and gateways as with IPv4 with destination `::/0`; DNS with `DNS_SETTING_IPV6`.

- Order: DHCPv6 and router discovery off, delete, create, both on, DNS.
- Without IPv6 binding: "the adapter has no IPv6 interface, IPv6 may be unbound from it".
- The defaults `fec0:0:0:ffff::1` to `::3`, which `Get-DnsClientServerAddress` shows without DNS servers, are not returned by `GetInterfaceDnsSettings`; they count as automatic.
- Result as [with IPv4](#ipv4-result-of-the-step), for example `Ethernet 5: DHCPv6 off; router discovery off; added fd00::10/64, gateway fe80::1`.

**Limits:** Duplicate addresses in the network are not reported. The setting does not switch temporary addresses (privacy extensions) or `ManagedAddressConfiguration`. Switching off only DHCPv6 is not enough for `static`; addresses and a default route would arrive via SLAAC.

## Setting dns-suffix

`suffix` (empty: none), `registerAddresses` (default on), `useSuffixWhenRegistering` (default off); the switches are always written. Applies to both families. Warning: "using the suffix when registering has no effect while registration is off".

Via `GetInterfaceDnsSettings`/`SetInterfaceDnsSettings` (`Domain`, `RegistrationEnabled`, `RegisterAdapterName`; `DNS_SETTING_DOMAIN`, `DNS_SETTING_REGISTRATION_ENABLED`, `DNS_SETTING_REGISTER_ADAPTER_NAME`), only the changed ones. `Domain` contains only the fixed suffix; an empty one removes the own suffix, the one from the DHCP server still applies.

### DNS names

Rules for suffixes, search list and names in the hosts file (`dns::check_name`): at most 253 characters, labels of 1 to 63 characters from letters, digits, `-` and `_`, no hyphen at the start or end of a label. International names in ASCII form (`xn--…`). Comparison ignores case.

## Setting netbios

`mode`: `default` (from the DHCP server), `enabled` or `disabled`. Read via `Win32_NetworkAdapterConfiguration.TcpipNetbiosOptions` (0, 1, 2), written with `SetTcpipNetbios`. Return value 1 (restart needed): warning `NetBIOS enabled; Windows applies it after a restart`.

## Setting interface-metric

`metric` 1 to 9999 ("the interface metric must be 1 to 9999"); if not given, automatic. Applies to every present family; without both "the adapter has no IPv4 or IPv6 interface". `AutomaticMetric` and `InterfaceMetric` of `MSFT_NetIPInterface` per family and store.

When `AutomaticMetric` is switched on for IPv4, the registry value `InterfaceMetric` under `HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{GUID}` remains and would make the metric fixed again after a restart of the adapter; `netmorph-platform` deletes it with `RegDeleteKeyValueW`. The active store rejects `InterfaceMetric` 0 (`0x8004100C`).

## Setting routes

`routes`: list with `destination` (network with prefix), optionally `gateway` (without: on-link), `metric` 1 to 9999 and `persistent` (default on).

**Validation (errors):** default route (`0.0.0.0/0`, `::/0`, belongs to `ipv4`/`ipv6`), destination not at the start of its network, loopback network, gateway of another family, unspecified, multicast, broadcast, loopback or IPv4-mapped, metric out of range, duplicate route ("route … is listed twice").

The routes of the adapter with protocol "NetMgmt" are read from both stores (`MSFT_NetRoute`); present only in the active store means temporary. Created with `MSFT_NetRoute.Create`, temporary ones with `PolicyStore` `ActiveStore`, deleted via `DeleteInstance`. Messages: `removed …`, `changed …`, `added …`, per route `adding route … failed: …`.

### Removing only own routes

A route is identified by destination and gateway (`RouteKey`). The service keeps the created routes in `%ProgramData%\netmorph\routes.json`, each entry with `adapter` (GUID), `destination`, `gateway`. `routes::apply`:

1. drops own routes that no longer exist (for example temporary ones after a restart),
2. removes own routes that the setting does not contain or contains differently (metric, `persistent`),
3. creates missing routes and records them,
4. leaves a wanted, existing route not created by netmorph in place; if it differs, warning "route … exists as … and was not created by netmorph, left as it is".

Without `routes` in the profile the routes stay untouched; an applied empty setting removes all own routes of the adapter; foreign routes are never changed. The list is saved after every step under a lock, also after an error; if it cannot be read, the step fails; if it cannot be written, a warning results. Windows has no free marker on a route; own routes cannot be recognized by metric or protocol.

**Limits:** Temporary routes are gone after a restart or disconnection of the adapter until the next activation.

## Setting primary-dns-suffix

`suffix` (empty: none), validation according to [DNS names](#dns-names). Read via `GetDnsSettings` (`Domain`) and `Win32_ComputerSystem` (`PartOfDomain`, `Domain`), written with `SetDnsSettings` and `DNS_SETTING_DOMAIN`, then read back. If Windows reports the old suffix: warning "Windows uses the new suffix after a restart". In a domain with a differing suffix: warning "the computer is a member of the domain …; another primary DNS suffix can disturb name resolution and registration in the domain".

**Limits:** `DNS_SETTINGS` is not documented on its own; that `Domain` is the primary suffix is observed.

## Setting dns-search-list

`suffixes` in query order, validation according to [DNS names](#dns-names), duplicates are errors. Empty leaves the list of primary and connection suffixes to Windows. Via `GetDnsSettings` (`SearchList`, only a fixed list) and `SetDnsSettings` with `DNS_SETTING_SEARCHLIST`.

**Limits:** No search list per adapter.

## Setting hosts

`entries` in write order, each entry with `address` (IPv4 or IPv6), `names` (at least one), optionally `comment`.

**Validation:** Error for an entry without names, an invalid name according to [DNS names](#dns-names), a name listed twice for the same family ("hosts: … is listed twice for …"), a comment with a line break or control characters. Warning on applying if a line before the block names a name with another address of the same family ("… also stands in the hosts file before the block of netmorph, with …; Windows returns that address first"). Allowed: the same name for IPv4 and IPv6, `0.0.0.0` for blocking.

```text
# BEGIN netmorph - written on activation, changes here are overwritten
192.168.0.10	plc1 plc1.plant.example	# line 1
# END netmorph
```

- An applied setting replaces the block, an empty one removes it including the markers; without `hosts` in the profile the file stays untouched. An existing block stays in its place, a new one goes to the end, further blocks are removed. Same content: `skipped`.
- Markers: lines starting with `# BEGIN netmorph` or `# END netmorph` followed by end of line or whitespace. Missing end, end without start or start inside the block: abort without change ("line 12: '# BEGIN netmorph' without '# END netmorph'; correct the file by hand").
- Lines outside stay byte for byte, including ANSI and byte order mark. New lines end like those of the file, otherwise CR LF. UTF-16 is not changed ("the file is saved as UTF-16; netmorph changes only files in ANSI or UTF-8").
- Windows reads at most nine names per line (`MAX_NAMES_PER_LINE`); longer entries go onto several lines with the same address, the comment onto the first.
- Path from `DataBasePath` under `HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters` (environment variables expanded), otherwise `drivers\etc\hosts` in the system folder. Read as bytes; missing counts as empty. Written to `hosts.netmorph-new`, replaced with `ReplaceFileW` (keeps permissions and attributes). On `ERROR_SHARING_VIOLATION` (the DNS client holds the file) five attempts 100 ms apart, then in place. Read-only: the step fails. The service holds a lock meanwhile.
- Afterwards `Clear` of `MSFT_DnsClientCache` (`DnsFlushResolverCache` is not documented); if it fails, warning "clearing the DNS cache failed: …".

**Limits:** Entries with a zone ID (`fe80::1%12`) are not provided for.

## Setting network-category

`category`: `private` or `public`. Via `MSFT_NetConnectionProfile` of the adapter (`InterfaceIndex`), `NetworkCategory` 0 public, 1 private, 2 domain.

- Without a connection profile the step waits up to 90 s (`WAIT`), then "the adapter is not connected to a network". While Windows identifies the network, `WBEM_E_NOT_SUPPORTED` comes back; the step retries every 0.5 s until 90 s after the start. Without a gateway the identification takes about a minute after a restart of the adapter.
- Domain network: error "… is a domain network, Windows sets its category". Several profiles all get the category. Windows remembers it per network.

**Limits:** After an address change Windows may identify the network anew only after the step and show another category; `delaySeconds` helps.

## Editor

Structure: [user-interface.md](user-interface.md). Here only what is specific to the network.

- IPv4 and IPv6 via `netmorph-ui::IpForm` with `IpFamily`; for IPv6, field names and errors name the family ("IPv6 address 1: Not a valid IPv6 address"). `ipv4`, `ipv6` and `adapter-state` come into being only when they are applied or differ from the default.
- Order under "Further settings": Adapter state, Driver properties, MAC address, Protocol bindings, Wi-Fi connection ([wifi.md](wifi.md)), Network category, routes, interface metric, DNS suffix, NetBIOS, primary suffix, search list, Hosts file, then the types from [workplace.md](workplace.md). Computer types carry the badge "computer".
- In the row: choice (Adapter state, NetBIOS, Network category), input field (MAC address, metric, primary suffix, search list). Hint for MAC address: "Restarts the adapter. Port security of the switch, DHCP reservations and licenses bound to the address may stop working."
- Side panel (half as wide as the editor, 440 to 560 pixels): DNS suffix, routes, Hosts file (at most 256 entries), Driver properties, Protocol bindings. The last two read the driver in the user process when opened ("Reading the driver of …"). Driver properties with a "set" checkbox per property, `*SpeedDuplex`, `*JumboPacket`, `*FlowControl` and `VlanID` at the top; bindings "Unchanged", "On" or "Off". Saved entries that the driver does not offer stay editable with a warning and "×"; a value outside the driver's range is only a warning.
- States: `TcpipForm`, `AdapterForm`, `ProfileEditor::panel`.

## Capturing the current settings

`netmorph_core::capture` reads via the trait `StateReader` (implemented by `netmorph_platform::capture::LocalState`) in the app and the command line without the service and saves nothing. One branch per `SettingKind`, one method in `StateReader`. Result per setting: `Captured`, `Warning` (names what the setting cannot express), `Failed` (not readable or error after `validate`) or `NotSupported` (e.g. `adapter-state`). Adapter search as in the activation (`find_usable_adapter`). `from_state` builds the setting so that the comparison afterwards finds nothing.

| Type | Setting from the state |
|---|---|
| `ipv4` | DHCP on: `dhcp`, static entries alongside are dropped with a warning. DHCP off with addresses: `static`, sorted. DHCP off without an address: `Failed` (APIPA). No static DNS servers: `dhcp` (Windows stores both as an empty `NameServer`). More than two WINS servers, invalid (unreadable as 0.0.0.0) or duplicate entries are dropped with a warning; a metric above 9999 becomes automatic. |
| `ipv6` | both on: `automatic`; both off with addresses: `static`; one on with addresses: `static` with a warning; one off without an address: `automatic` with a warning ("… is off, an activation switches it on"); both off without an address: `Failed`; otherwise as IPv4 |
| `dns-suffix`, `netbios` | fixed suffix with switches; mode (without TCP/IP binding `Failed`) |
| `interface-metric` | metric of IPv4, otherwise IPv6; difference or above 9999 with a warning |
| `routes` | static routes sorted, invalid and duplicate ones dropped with a warning; captured routes do not belong to netmorph |
| `primary-dns-suffix`, `dns-search-list` | state of the computer, invalid or duplicate entries dropped with a warning |
| `driver-properties` | `*SpeedDuplex`, `*JumboPacket`, `*FlowControl`, `VlanID`, as far as present |
| `mac-address`, `bindings` | own address from the registry, otherwise hardware; all offered bindings |
| `network-category` | category; domain network and adapter without a network `Failed` |
| `hosts` | only the block of netmorph; foreign lines in it and invalid names are dropped with a warning; continuation lines with the same address after nine names become one entry again |

- `capture_setting` reads one setting of a subprofile (only the type counts); the caller replaces it. `capture_profile` replaces every setting of every subprofile, including those not applied, with one `CaptureEntry` each. `new_profile` creates per adapter a named, fixed-assigned subprofile with one setting each from `adapter_kinds`; without a captured setting it is dropped.
- Captured settings keep "apply" and `delaySeconds`; new ones are applied without delay. Without a choice, `default_adapters` takes the connected, not hidden LAN and Wi-Fi adapters.
- `adapter_kinds`: `ipv4`, `ipv6`, `dns-suffix`, `netbios`, `interface-metric`, `routes`. `driver_kinds` (`driver-properties`, `mac-address`, `bindings`, `network-category`) and the computer types are read only by "Read current settings"; otherwise a new profile would force the bindings and category of the place where it was created.
- If one family fails, for example without IPv6 binding, the editor names it as a warning and fills the remaining cards.
- Command `netmorph capture`: syntax, output and exit codes in [command-line.md](command-line.md).

## Test adapter

Tests on adapters change only the Microsoft KM-TEST loopback adapter `netmorph-test` and report themselves as skipped on stderr without it or without admin rights. `scripts/Install-TestAdapter.ps1` (elevated) creates it and sets the interface metric of both families to 5000, so that a test gateway never takes over traffic; `scripts/Remove-TestAdapter.ps1` removes it. The loopback driver has no advanced properties (except `NetworkAddress` of type `text`, which CIM does not offer); the script therefore creates `NetmorphTestChoice` (enum `0` Off, `1` On, default `0`) and `NetmorphTestNumber` (int 576 to 9000, step 2, default `1500`) under `Ndi\params`. Addresses from `198.18.0.0/15` (RFC 2544) and `2001:2::/48` (RFC 5180). The tests hold a shared lock (`test_adapter::find`) and restore metric and routes.

| Tests in `netmorph-platform` | Content |
|---|---|
| `ipv4::tests::test_adapter`, `ipv6::tests::test_adapter` | set static, change prefix length, metric and order, back to DHCP or automatic; per step read back, capture, skipped second run; with IPv6 a restart |
| Adapter state | off, on, restart |
| TCP/IP | suffix and registration, NetBIOS in all modes, metric fixed and automatic with restart, routes of both families with a foreign route and restart |
| Driver | change and reset test properties, MAC address, binding `ms_lltdio`, network category (skipped while Windows identifies the network) |

The test in the service applies the adapter types via `SystemSettings` with assignment. Hosts tests run in `netmorph-core` on bytes and in `netmorph-platform` in a temporary folder (also with an open and a read-only file). Only with an environment variable:

| Variable | Test |
|---|---|
| `NETMORPH_TEST_SYSTEM_DNS=1` | writes a search list and restores it, the primary suffix only to the existing value |
| `NETMORPH_TEST_SYSTEM_HOSTS=1` (admin rights) | writes names under `.invalid`, resolves the tenth name, restores the file byte for byte |

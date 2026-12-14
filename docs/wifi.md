<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Wi-Fi

Everything runs in the user process over the Native Wifi API, without admin rights and without the service. `wlanapi.dll` is loaded on first use with `LoadLibraryExW` from the system folder, not linked: Windows Server has it only with the feature "Wireless LAN Service", and a program linked against it would not start there.

## Scan and network list

Model in `netmorph-core::wifi`, system access in `netmorph_platform::wifi`. An empty SSID becomes `(hidden)`, bytes outside UTF-8 are replaced.

| Band | Frequency | Channel |
|---|---|---|
| 2.4 GHz | 2412 to 2472 MHz | (f − 2407) / 5; 2484 MHz is channel 14 |
| 5 GHz | 5150 to 5895 MHz | (f − 5000) / 5 |
| 6 GHz | 5925 to 7125 MHz | (f − 5950) / 5; 5935 MHz is channel 2 |

Standard from the newest information element: EHT (ID 255, ext. 108) Wi-Fi 7, HE (ID 255, ext. 35) Wi-Fi 6, in the 6 GHz band 6E, VHT (ID 191) Wi-Fi 5, HT (ID 45) Wi-Fi 4, otherwise 802.11b/g at 2.4 GHz, 802.11a above.

### Encryption

From the RSN element (ID 48) and the WPA element (ID 221, OUI `00-50-F2`, type 1); in transition mode all access types.

| Key management (RSN, OUI `00-0F-AC`) | Access type |
|---|---|
| 1, 3 | WPA2-Enterprise |
| 5 | WPA3-Enterprise with bit `MFPR`, otherwise WPA2-Enterprise |
| 2, 4, 6 | WPA2-Personal |
| 8, 9, 24, 25 (SAE) | WPA3-Personal |
| 11; 12, 13 | WPA3-Enterprise; WPA3-Enterprise 192-bit |
| 18 | OWE |
| other | Unknown |

- WPA element: 1 WPA-Enterprise, 2 WPA-Personal. Without either element WEP if the privacy bit is set, otherwise open.
- Ciphers: 1 WEP-40, 2 TKIP, 4 CCMP, 5 WEP-104, 8 GCMP, 9 GCMP-256, 10 CCMP-256; 0, 6, 7, 11 to 13 are dropped.
- Truncated elements count as far as they reach; missing optional fields take the defaults of the standard (RSN: CCMP, 802.1X; WPA: TKIP, 802.1X). Unknown versions are skipped.

### Windows

- `access_points()`: the last scan by Windows (`WlanGetNetworkBssList`), immediately.
- `scan(timeout)`: `WlanScan` per adapter, waits for `wlan_notification_acm_scan_complete` or `…_scan_fail` of all adapters, at most `SCAN_TIMEOUT` (5 s). An adapter on which no scan starts (radio off) is not waited for.
- Connected BSSID from `WlanQueryInterface` (`wlan_intf_opcode_current_connection`).
- Without location access, `WlanGetAvailableNetworkList`, `WlanGetNetworkBssList`, `WlanScan` and `WlanQueryInterface` (`current_connection`) return `ERROR_ACCESS_DENIED`; `WlanOpenHandle` and `WlanEnumInterfaces` do not ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/nativewifi/wi-fi-access-location-changes)). Consent under `ms-settings:privacy-location`.

| Situation | Result |
|---|---|
| `wlanapi.dll` missing, no adapter in `WlanEnumInterfaces` | `ScanError::NoAdapter` |
| `WlanOpenHandle`: `ERROR_SERVICE_NOT_ACTIVE` | `ScanError::ServiceNotRunning` |
| `ERROR_ACCESS_DENIED`, no adapter answers | `ScanError::LocationDenied` |
| one adapter fails, another answers | list of the one that answers |

### View, notes, export

- View "Access points" (`netmorph-ui::WifiList`): first the last scan, then a new one. A double-click connects ([Connecting](#connecting)).
- On an error a text instead of the list, with "Open location settings" if location access is denied; the list is then empty so that old access points do not pass as current.
- A note per BSSID (one line, at most 200 characters, six colors) in `%LocalAppData%\netmorph\access-points.json` under `accessPoints.<BSSID>`.
- Export: CSV per RFC 4180 (comma, CRLF, UTF-8 with BOM), HTML with the color as row background, text; clipboard with tabs.

**Limits:** no automatic refresh, no channel width, no vendor. **Not chosen:** `WlanGetAvailableNetworkList` (merges an SSID, without BSSID and channel), WinRT `Windows.Devices.WiFi` (no information elements, so neither standard nor WPA3), scanning in the service (location access applies per program of the user).

## Windows Wi-Fi profiles

XML per adapter (`WLANProfile`, namespace `http://www.microsoft.com/networking/WLAN/profile/v1`) with name, SSID, `connectionMode`, `nonBroadcast`, and under `MSM/security` `authentication`, `encryption`, `sharedKey`. Windows 11 writes WPA2/WPA3 as `WPA3SAE` with `transitionMode` (namespace `…/profile/v4`); 802.1X profiles carry `OneX`. Read in `netmorph-core::wifi_profile` with `roxmltree`, files in UTF-8 or UTF-16 with BOM.

| Check | Message |
|---|---|
| Name | `The profile needs a name.`, `The name has more than 255 characters.` |
| SSID | `The network needs a name (SSID).`, `The SSID is longer than 32 bytes.` |
| Key empty, none stored | `The network needs a key.` (WEP), otherwise `The network needs a password.` |
| WEP | `A WEP key has 5 or 13 characters or 10 or 26 hexadecimal digits.` |
| WPA3, WPA2/WPA3 | `The password has 8 to 63 ASCII characters.` |
| WPA, WPA2 | `The password has 8 to 63 ASCII characters, a key 64 hexadecimal digits.` |

| Security | `authentication` | `encryption` | Key |
|---|---|---|---|
| Open | `open` | `none` | – |
| Enhanced Open | `OWE` | `AES` | – |
| WEP | `open` | `WEP` | `networkKey` |
| WPA-, WPA2-Personal | `WPAPSK`, `WPA2PSK` | `AES`, `TKIP` | `passPhrase`, `networkKey` |
| WPA2/WPA3-Personal | `WPA3SAE`, `transitionMode` `true` | `AES` | `passPhrase` |
| WPA3-Personal | `WPA3SAE` | `AES` | `passPhrase` |

- New (`to_xml`): key with `protected` `false`; Windows encrypts it on saving. For all users, unless "For all users" is cleared.
- Change (`apply_to`): only changed elements are replaced in the text from Windows, the rest stays byte for byte; without a new key the stored one stays. Name (the identifier in Windows) and SSID cannot be changed. With 802.1X or unknown security only the connection mode and "hidden".
- 802.1X profiles only through import. Profiles from a group policy stay unchanged.

### Windows

| `netmorph_platform::wifi_profiles` | Windows |
|---|---|
| `interfaces`, `profiles`, `profile_xml`, `export_profile` | `WlanEnumInterfaces`, `WlanGetProfileList` (order, owner), `WlanGetProfile` |
| `set_profile` | `WlanSetProfile` for all users (flags 0) or `WLAN_PROFILE_USER` |
| `delete_profile`, `move_profile` | `WlanDeleteProfile`, `WlanSetProfilePosition` |
| `connect` | `WlanConnect` with `wlan_connection_mode_profile`, optionally the BSSID as `DOT11_BSSID_LIST`; waits for `wlan_notification_acm_connection_complete`, at most 30 s (`CONNECT_TIMEOUT`) |
| `disconnect` | `WlanDisconnect`; waits for the disconnection, at most 5 s (`DISCONNECT_TIMEOUT`) |

`WLAN_PROFILE_GET_PLAINTEXT_KEY` is never requested. On `ERROR_BAD_PROFILE` and on a failed connection the message names the reason from `WlanReasonCodeToString`.

### Export and import

- Export: one `<profile>.xml` per profile, key encrypted (`protected` `true`). Invalid characters become `_`, existing files stay (` (2)` …).
- Import: several files, name from the XML, plain-text keys too. An existing profile is replaced by the app after a confirmation, by the command line with `--replace`; it keeps its owner.

### Connecting

| Double-click on | Behavior |
|---|---|
| profile, "Connect" | connects, Windows chooses the access point |
| access point with a profile | first profile on the adapter with its SSID, over this BSSID |
| access point without a profile | form with name, SSID and security from the beacon; "Connect" creates the profile and connects |
| hidden network without a profile | likewise, with "hidden" and an empty name |
| 802.1X network without a profile | hint to create the profile in Windows or to import it |

Afterwards the app reads the access points after 3 s without a scan, because a scan at that moment returns empty; an empty answer does not replace the list.

### View

"Profiles" (`netmorph-ui::WifiProfiles`): profiles of the selected adapter in the order of Windows; import and export for the selection or for all.

**Limits:** An exported key is valid only on the computer that encrypted it. SSIDs outside UTF-8 only through import. Changes by other programs appear only at the next read. **Not chosen:** `netsh wlan` (output depends on the language, errors only as text), writing in the service (would accept arbitrary XML, does not see the user's profiles), rebuilding the profile on a change (unknown elements such as MAC randomization or EAP would be lost).

## Setting `wifi-connection`

`netmorph-core::wifi_connection`, context user, stage `Configure`, on the adapter of the subprofile.

```json
{ "kind": "wifi-connection", "profile": "Plant", "bssid": "02-1A-2B-3C-4D-5E", "apply": true }
```

`profile`: name of the Windows Wi-Fi profile, case-sensitive; without it, the adapter is disconnected. `bssid`: a fixed access point, otherwise Windows chooses. SSID and key stay with Windows.

| Check | Message |
|---|---|
| control character in the name | `the name of the Wi-Fi profile contains a control character` |
| more than 255 characters | `the name of the Wi-Fi profile is longer than 255 characters` |
| `bssid` without `profile` | `an access point needs the Wi-Fi profile to connect with` |
| address of zeros, multicast | `<bssid> is not the address of an access point` |

| Setting | State | Result |
|---|---|---|
| profile | not connected or connected otherwise, with `bssid` also over another or an unknown access point | `connected with Plant`, `connected with Plant over 02-1A-2B-3C-4D-5E` |
| profile | already connected that way | skipped |
| profile | missing on the adapter | error `the adapter has no Wi-Fi profile 'Plant'`, nothing changed |
| no profile | connected / not connected | `disconnected from Plant` / skipped |

- Further errors: `connecting with Plant failed: <reason from Windows>`, `disconnecting failed: …`, `cannot read the Wi-Fi: …` (such as `the adapter is not a Wi-Fi adapter`), `the subprofile has no network adapter`, disabled adapter. Prefixed with the adapter name (`WLAN 2: connected with Plant`).
- After a failed connection the adapter is disconnected: Windows has already dropped the old connection, and netmorph does not restore it.
- Order: after `adapter-state` and the settings that restart the adapter (driver, MAC address, bindings), before the network category.
- The user step carries the adapter of the subprofile ([architecture.md](architecture.md)); the client looks it up in its adapter list. The ID is the GUID of the Wi-Fi interface. State from `WlanQueryInterface` (`current_connection`: profile, `dot11Bssid`), connecting and disconnecting through `wifi_profiles`.
- Capture (`StateReader::wifi`): the connected profile without access point, otherwise "disconnect", only with a Wi-Fi adapter in the subprofile. A new profile from the current state does not get the setting; it would force the network of the place where it was created.
- Editor: the menu reads the profiles of the adapter each time it opens; with no Wi-Fi adapter or no unambiguous one, those of all Wi-Fi adapters. A selected profile that is missing shows with "(no such profile here)" and stays selected.

**Limits:** Without a user process the step ends with a warning; before sign-in it is not scheduled ([automation.md](automation.md)). "First connected Wi-Fi adapter" finds no disconnected one. Following steps do not wait for DHCP; `delaySeconds` serves that purpose. The access point is typed in. **Not chosen:** connecting in the service (LocalSystem does not see the user's profiles), SSID instead of profile name (several profiles can name the same SSID).

## Wi-Fi options

Take effect while the app runs, also with only the tray icon. The thread `wifi_watch` reads radio, profile and access point of every Wi-Fi adapter every 2 s, and every 30 s without an adapter or without WLAN AutoConfig. Switches under "Settings", "Wi-Fi", in `preferences.json` ([user-interface.md](user-interface.md)): `wifiOffWithLan`, `wifiRoamToStrongest`, `wifiLog`.

### Wi-Fi off with a LAN connection

LAN: a connected adapter of the kind LAN, not virtual, VPN or hidden.

| Event | Action |
|---|---|
| a LAN connection appears, also at start or when the option is switched on | switch off the radios that are on and remember them |
| LAN missing for 5 s (`LAN_LOSS_DELAY_MS`); start without LAN; option off | switch the remembered radios on |
| LAN returns within the 5 s | nothing |

- Only radios that netmorph switched off are switched on, remembered in `%LocalAppData%\netmorph\wifi-radio.json` (`switchedOff`). If the user switches Wi-Fi on next to LAN, it stays on until the next new LAN connection.
- Switching works like the Windows "Wi-Fi" switch; the adapter stays enabled: `WlanSetInterface` with `wlan_intf_opcode_radio_state` per PHY, read with `WlanQueryInterface` (`dot11SoftwareRadioState`, `dot11HardwareRadioState`). Radios switched off at the device are neither switched nor remembered; Windows ignores this state when switching. Microsoft names no specific privilege ([WlanSetInterface](https://learn.microsoft.com/en-us/windows/win32/api/wlanapi/nf-wlanapi-wlansetinterface)); it works without elevation.

### Roaming to the strongest access point

While connected, the thread scans every 60 s (`ROAM_INTERVAL`) and connects over an access point of the same adapter with the same SSID and security that is at least 10 dB (`ROAM_MARGIN_DB`) stronger; on failure it connects again without BSSID. Hidden networks and a connected access point missing from the list stay. Each scan briefly takes the radio off its channel.

**Limits:** No effect without a running app. No preferred band. **Not chosen:** disabling the adapter (needs admin rights), only disconnecting (Windows reconnects automatically), every adapter except Wi-Fi as LAN (virtual adapters of hypervisors are always connected), `WlanRegisterNotification` (another callback with `unsafe`).

### Log

`%LocalAppData%\netmorph\logs\wifi-<date>.jsonl` in the format of the service log ([architecture.md](architecture.md)), parts up to 1 MiB, at most 10 files. Every change between two reads and every action of its own, errors as warnings: state at the start, connected, disconnected, profile or access point changed, radio, adapter found or removed, switching because of LAN, change of access point with both signal strengths, tray actions, `Log stopped`.

```text
2026-12-09 22:18:34 Wi-Fi card: connected with Plant over 02-1A-2B-3C-4D-5E
2026-12-09 22:18:41 Wi-Fi card: switching off, a LAN adapter is connected
```

Adapters are named after their device; the Native Wifi API does not give the name of the connection. **Limits:** What appears and vanishes between two reads is missing. Display only with `netmorph wifi log`.

## Quick connect in the tray

Submenu "Wi-Fi" before "Open netmorph", only with a Wi-Fi adapter (`netmorph-ui::WifiMenu`): during an attempt "Connecting with …", then the profiles with a network in range including the signal (`Plant (72 %)`), the strongest first, then the others in the order of Windows, last "Disconnect". A check mark on the connected one; with several adapters, their names.

- In range: the last scan on the adapter knows an SSID of the profile; without location access all profiles, without signal.
- Read again when the mouse reaches the icon. With the radio off "Wi-Fi is switched off" or "… at the device".
- Locked during an attempt, result as a notification ("Connected with …" or the reason). Windows chooses the access point.

**Limits:** No switch for the radio, no tooltips (`muda`).

## Command line

`netmorph wifi` (list and export access points), `wifi profiles`, `export`, `import`, `delete`, `move`, `connect` (Wi-Fi profiles), `wifi log`. Syntax in [command-line.md](command-line.md).

## Tests

Without any condition, the tests of the logic (information elements, profiles of Windows 10 and 11, `wifi-connection`, options, user interface) and the reading tests of `netmorph-platform` run; without Wi-Fi a known error is accepted. No test changes the connection.

| Environment variable | Test |
|---|---|
| `NETMORPH_TEST_WIFI_SCAN=1` | scans |
| `NETMORPH_TEST_WIFI_PROFILES=1` | creates a Wi-Fi profile of the user, changes, moves and deletes it |
| `NETMORPH_TEST_WIFI_RADIO=1` | sets every radio to its current state (needs the privilege to switch) |

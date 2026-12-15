<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Automatic activation

Automatic activation of a profile by conditions.

## Conditions in the profile

Optional property `automation` of the profile:

```json
"automation": {
  "apply": true,
  "match": "all",
  "conditions": [
    { "kind": "adapter", "adapter": { "id": "1a2b3c4d-0000-4000-8000-000000000079", "name": "Ethernet 5" }, "state": "connected" },
    { "kind": "wifi", "ssid": "Plant", "state": "stronger", "dbm": -65 },
    { "kind": "time", "days": ["mon", "tue", "wed", "thu", "fri"], "from": "08:00", "to": "17:00" }
  ]
}
```

- `apply` and `match` (`all`, `any`) are required. Without `apply` the conditions are kept and automatic activation skips the profile.
- At most 32 conditions (`MAX_CONDITIONS`), otherwise "`<n>` conditions, allowed are up to 32". Without a condition a profile is never activated automatically.
- Unknown types and properties are read errors ([profile-store.md](profile-store.md)). Copy, export and import carry the conditions along.
- Editor: the button "Automation: …" (number of conditions or "off") opens a side panel (`netmorph-ui::AutomationForm`). Changing the type discards no fields; only the chosen type is saved. An invalid condition locks "Save"; without a condition no `automation` is saved. Defaults: any LAN adapter connected, Mon–Fri 08:00 to 17:00, −70 dBm. Tooltip and icon in the profile tree show automatic activation.

## Engine

`netmorph-core::automation`, without system access, the same in app and service. A condition is met, not met or unknown (`Verdict`); unknown as long as its data is missing or unreadable.

| Combination | met | not met | unknown |
|---|---|---|---|
| all | none not met, none unknown | one not met | otherwise |
| at least one | one met | none met, none unknown | otherwise |

`choose` takes the first profile with met conditions in the order of the profile file, groups before the profiles of their level (`ProfileDocument::all_profiles`); the sorting of the profile column does not count. If a profile before it is unknown, nothing is chosen, so that at start no profile with a lower priority wins.

### Decision

`Engine` remembers the profile last activated automatically and acts only when the choice differs from it:

| Situation | Action |
|---|---|
| the choice differs and holds for 5 s (`SETTLE_MS`) | the chosen profile is activated |
| the choice changes or is unknown before the 5 s are up | the timer restarts |
| no profile chosen for 5 s | the remembered profile is forgotten |
| profile activated automatically less than 60 s (`REPEAT_MS`) ago | activation when that time is up, if the choice still holds (`due_in`) |
| an activation is running, no matter who started it | no decision; afterwards the timer restarts |
| the activation cannot start (service missing, confirmation open in the main window) | again after 5 s |
| countdown cancelled (`Engine::dismissed`) | done until the choice changes; the 60 s do not start |

- The time counts from the end of an activation, because the activation changes the network; the 60 s limit an oscillation triggered that way.
- A manual activation stays until the choice changes. A failed automatic activation counts as done.
- Restart on switching on, at app start, after sign-in (app) and after the last user signs out (service): the chosen profile is activated after 5 s, even if it is active; its steps then end as skipped.

## Condition types

| Type | Properties | Met when |
|---|---|---|
| `adapter` | `adapter` (assignment), `state` (`connected`, `disconnected`) | the adapter has the status "Connected", or not |
| `wifi` | `ssid`, `bssid` (at least one), `state`, `dbm` | see [Wi-Fi](#wi-fi) |
| `network` | `name`, `category` (`private`, `public`, `domain`; at least one), `state` | a network that Windows detected on a connected adapter has the name and category, or none has |
| `gateway` | `mac`, `state` | a default gateway of a connected interface has this MAC address, or none has |
| `ping` | `host` (IP address or name), `state` (`reachable`, `unreachable`) | the host answers ICMP echo, or not |
| `vpn` | `name` (optional), `state` | a VPN with the name is connected, without a name any VPN, or none |
| `time` | `days` (`mon` to `sun`, at least one), `from`, `to` (`HH:MM`) | the local time lies within the window |
| `user` | `name`, e.g. `PLANT\operator` | the user of the evaluating process is signed in |

Where the table gives no values, `state` is `connected` or `disconnected`. Names of networks, VPNs and users are compared case-insensitively, the SSID exactly.

- **Adapter:** assignment as on the subprofile ([profile-store.md](profile-store.md)). No cable, disabled, not present and not found count as not connected. `firstConnected` skips hidden adapters; a fixed adapter counts even when hidden. If several adapters match a fixed one equally well, the condition is unknown.

### Network, gateway, VPN

- **Network:** `MSFT_NetConnectionProfile` of all adapters as with `network-category` ([network.md](network.md)). Windows assigns `domain` itself.
- **Gateway:** default gateways (IPv4, IPv6) of the interfaces with status "up" from `GetAdaptersAddresses`, MAC from the neighbor table (`GetIpNetEntry2`), otherwise resolved (`ResolveIpNetEntry2`). A gateway without an answer has no MAC. The IP address is unsuitable; it is the same in many networks.
- **VPN:** connected adapters of the kind VPN and interfaces of type PPP with status "up" (VPN and dial-up connections of Windows, not in the adapter list). Without a name, hidden adapters do not count.

### Ping, time, user

- **Ping:** the first address of the resolved name, up to three echo requests with 1 s wait each (`IcmpSendEcho`, `Icmp6SendEcho2`); one answer suffices. Only the answer of the host counts, not the message of a router; a name that cannot be resolved does not answer. All hosts of a round at once, 10 s between rounds. Not through `ping.exe`: one process per host and round, output depends on the language.
- **Time:** `from` belongs to the window, `to` does not. If `to` lies before `from`, the window ends on the next day; `days` names the day of the start. Equal times: the whole day. Local time from `GetLocalTime`.
- **User:** `GetUserNameExW` of the evaluating process (`DOMAIN\Name`); without a domain in the profile only the name. `Facts::user` distinguishes unknown, nobody and a user (`SignedIn`).

### Wi-Fi

| `state` | Met when |
|---|---|
| `in-range` / `out-of-range` | an access point of the network is received / none |
| `stronger` | one is received with at least `dbm` |
| `weaker` | none is received that strongly, including none at all |
| `connected` / `disconnected` | a Wi-Fi adapter is connected to the network / none |

- `ssid` and `bssid` together require the access point with this name.
- Connected: according to the list of access points ([wifi.md](wifi.md#scan-and-network-list)); if it is missing there, the Wi-Fi profile of the adapter named after the SSID.
- No scan for `connected` and `disconnected`, otherwise at most one per minute.
- Without a Wi-Fi adapter nothing is received and nothing is connected. If WLAN AutoConfig is not running or location access is missing, the conditions are unknown.

### Validation

| Error | Message |
|---|---|
| Wi-Fi without SSID and BSSID | a Wi-Fi condition names neither network nor access point |
| SSID empty or too long | the name of a Wi-Fi network has 1 to 32 bytes |
| `stronger`/`weaker` without `dbm` | a Wi-Fi condition on the signal names no signal strength |
| `dbm` outside −120 to 0 | the signal strength `<dbm>` dBm is outside -120 to 0 dBm |
| network without name and category | a network condition names neither name nor category |
| host empty, longer than 253 characters, with spaces, control characters or `/` | a ping names no host; the host of a ping has more than 253 characters; '`<host>`' is no host: an IP address or a name without spaces |
| time window without a day; time of day not readable (editor) | a time condition names no day; '`<text>`' is no time, expected e.g. 08:30 |
| name of a network, VPN or user | the name of a network/VPN/user is empty, has more than 256 characters, has control characters |

### Reading the conditions

Time and user at every evaluation. Two threads read the rest with `netmorph_platform::conditions`, in the app as in the [service](#flow-in-the-service), because a scan, a gateway without an answer and a ping take seconds:

| Thread | Reads | Interval |
|---|---|---|
| `netmorph-conditions` | Wi-Fi, networks, gateways, VPN | every 5 s and on a change of the adapter list |
| `netmorph-ping` | pings, separately because of slow name resolution | 10 s after the end of the last round |

Only what profiles with automatic activation switched on need is read (`Needs::of`); with the main switch off, only for the [overview](#automation-area). A missing or unreadable part of `Observed` makes its conditions unknown.

## Where automatic activation runs

| Situation | Automatic activation |
|---|---|
| at least one user signed in, also locked or disconnected | the app of this user, if it runs (also only as a tray icon) and its main switch is on; with several users, all of them |
| no session with a user | the service, if the [computer setting](#computer-setting) is on |

The app evaluates, because user steps need the user process ([architecture.md](architecture.md#execution-context-of-the-settings)), Wi-Fi and user belong to the session, and only there can an activation be announced and cancelled.

### App

- `netmorph-ui::AutomationRunner` connects engine, main switch, announcement and log; the `Shell` polls it every second. The app reads the adapter list at every notification from Windows and every 30 s (`AUTOMATION_INTERVAL_MS`).
- Activation works as from the tray menu, with the saved profile; unsaved changes in the editor stay. Main window open: activation dialog; a result dialog in front of it closes. Main window hidden: no window, result in the status bar.
- After sign-in the app activates the chosen profile with all steps and catches up on what the service had to leave out.

### Main switch

"Activate automatically", `automation` in `preferences.json` per user ([user-interface.md](user-interface.md)), off initially. Under "Settings", "Automation", in the tray menu with a check mark, and in the header of the "Automation" area.

## Overview and notification

### "Automation" area

Shows the state in one sentence, problems while reading (such as a stopped WLAN AutoConfig service), one row per profile with conditions in the order of the choice (a click opens the editor) and the log of automatic activation, newest row on top, at most 200 rows (`MAX_LOG_ROWS`).

- Built every second from the same data as the evaluation (`AutomationRunner::overview`), only while the area is shown; with the main switch off, it shows what automatic activation would do.
- The log comes from the files at start, afterwards from the runner.
- Dialogs on top catch all mouse events (`occlude`), so that a click does not open the row below.

### Status

Standing per profile from `netmorph-core::automation::standings`:

| Standing | Meaning | Dot |
|---|---|---|
| `Chosen` | met, the choice | green |
| `Outranked` | met, a profile further up is the choice | gray |
| `Waiting` | met, an unknown profile further up holds the choice back | yellow |
| `NotMet` | not met | red |
| `Unknown` | cannot be checked | yellow |
| `Off` | automatic activation off on the profile | gray |

Conditions of a switched-on profile show "met", "not met" or "unknown", even if the profile is outranked; those of a switched-off profile show "irrelevant", without evaluation. The status sentence names what happens next: a running activation, countdown, refused activation with the reason, last result, chosen profile or nothing.

### Announcement

`automationNotice` in `preferences.json` per user, under "Settings", "Automation", "Announcement".

| Value | Text | Behavior |
|---|---|---|
| `countdown` | Countdown with cancel | [Countdown](#countdown), then a notification |
| `notification` (default) | Notification | immediately, notification "Activated automatically" or "Automatic activation failed" with the text of the status bar |
| `silent` | Nothing | immediately, only log and status bar |

### Countdown

- 10 s (`COUNTDOWN_MS`) from the request of the engine, also with a hidden main window: a small window at the tray icon without focus, with profile, remaining seconds, met conditions, "Activate now" and "Cancel" (`Engine::dismissed`).
- If the choice changes or another activation starts, it ends without activation. If the main window then refuses, the runner asks again without a new countdown.
- No Windows notification with buttons: the answer would need COM activation, the notification disappears into the notification center after seconds, and it shows no running time.

## Activation before sign-in

The service evaluates the same engine as long as nobody is signed in, without countdown and notification.

- Signed in is whoever has a user name in the session list (`WTSEnumerateSessionsW`, `WTSQuerySessionInformationW` with `WTSUserName`; `netmorph-platform::sessions`). If the list is unreadable, the service activates nothing and writes that to the log once.
- If someone signs in during an activation by the service, it runs to the end; the app waits until then.
- If the service stops, the activation aborts after the running step.

### Service steps only

The step list contains only settings with context service ([architecture.md](architecture.md#execution-context-of-the-settings)); user types are not scheduled and do not end with a warning. Order and delays of the others stay. The log names the number of left-out settings; the statistics count the activation like any other.

### Conditions before sign-in

Read as in the app, only with the setting switched on and, except for the sessions, only while nobody is signed in. Differences:

- `wifi`: before sign-in Windows connects only Wi-Fi profiles for all users.
- `user`: not met (`SignedIn::Nobody`).
- Hidden adapters count; hiding applies per user.

### Computer setting

`automationBeforeSignIn` in `%ProgramData%\netmorph\settings.json` (`netmorph-core::computer_settings`), off initially. Not in `preferences.json`, because no user is present before sign-in; not in the registry, because the app could not change it there.

- Read leniently; anything unreadable counts as off. Written only when on; unknown properties stay. `/REMOVEDATA` on uninstall removes the file ([installer.md](installer.md)).
- Protocol: `getComputerSettings` without arguments answers `{ "automationBeforeSignIn": false }`; `saveComputerSettings` with `{ "automationBeforeSignIn": true }` answers with the saved state.
- Whoever may change profiles may change it. It takes effect from the next evaluation and appears in the log with the caller. There is no separate mark per profile.
- Switch "Before sign-in" under "Settings", "Automation" (`netmorph-ui::ServiceSwitch`), queried on entering; locked until the answer and without the service, with an error below, such as "The setting cannot be read: The netmorph service is stopped." If the service refuses, the switch jumps back.

### Flow in the service

| Part | Task |
|---|---|
| `prelogon::PreLogon` | pure logic: whether the service acts, choice of the engine, log lines |
| `automation::run` | polls `PreLogon` every second, activates through `activate_before_sign_in` as for clients (`Shared::run_activation`) |
| thread `netmorph-conditions` | reads the sessions every second and, while nobody is signed in, adapters and conditions |
| thread `netmorph-ping` | pings while `PreLogon` acts |
| `automation::Probe` | interface to the system access, in the test an invented computer |

Polling every second instead of waiting for `SERVICE_CONTROL_SESSIONCHANGE`: a missed notification would let the service work alongside the app.

## Command line

`netmorph automation check` (read the conditions once, show the choice, activate nothing), `automation log` (log of the app), `automation before-sign-in` (computer setting), `status`. Syntax in [command-line.md](command-line.md).

## Log

App: `%LocalAppData%\netmorph\logs\automation-<date>.jsonl` in the format of the service log ([architecture.md](architecture.md)), parts up to 1 MiB, at most 10 files. The steps are in the log of the service. Entries: switching on and off, start with automatic activation on, activation with conditions and result, countdown, no longer met, held back (once per wait), cannot start (once until it starts), choice unknown for 30 s, anything unreadable once as a warning.

```text
Activating "Cable": netmorph-test connected and any WLAN adapter connected
The conditions of "Cable" are met again; waiting 30 s because it was activated automatically a moment ago
```

Service ([service.md](service.md#log)): category `settings` for switching the setting, with the caller; `automation` for decisions; `activation` for the steps with `trigger` "before sign-in".

```text
info    automation: Nobody is signed in: profiles are activated automatically
info    automation: Activating "Plant" before sign-in: Ethernet 2 connected
info    activation: 2 settings of the user session are left out: nobody is signed in
info    automation: PLANT\operator signed in: the automatic activation before sign-in rests
```

## Tests

Without environment variables, admin rights and test adapter; pings go to the local computer. Checked are the evaluation per type (also time windows over midnight), the engine with flicker, repeat lock and cancel, status, runner and overview, `prelogon` in all situations and `automation` of the service with an invented computer, plus the system access for ping, networks, gateways, VPN and sessions on the local computer.

## Limits

- Takes effect only while the app of a signed-in user runs, or before sign-in in the service.
- Waiting times, countdown and intervals are fixed.
- Windows keeps access points for a while after the last reception; "out of range" follows with a delay.
- At a daylight saving time change a time window is one hour shorter or longer.
- Current values (SSID, network name, MAC of the gateway) cannot be taken over in the editor.
- After `netmorph import` the app evaluates the previous profiles until the next activation.
- The overview shows neither rows that other programs write into the log files during runtime, nor what the service did before sign-in. Switched-off profiles cannot be collapsed.
- No condition "nobody signed in"; a profile with `user` and `all` is never activated before sign-in.
- "Before sign-in" notices changes made elsewhere only on the next entry into the area. The [administration mode](service.md#administration-mode) can protect it.
- At shutdown the session ends before the service; in between, the service can start an activation that its stop aborts.
- Texts are not translated (R-45).

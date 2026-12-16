<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# User interface

Main window, profile tree, editor, activation dialog, tray and icon of `netmorph-app`. Processes, threads, `Shell` and `Effect`: [architecture.md](architecture.md). The texts are in German and English ([languages](architecture.md#languages)).

## Main window

Area bar on the left (symbols with tooltip, `Area::TOP` at the top, the gear at the bottom), the area on the right, the status line at the bottom across the full width.

| Area | Content |
|---|---|
| Profiles | Profile tree, editor or overview on the right |
| Wi-Fi | Network list and Wi-Fi profiles ([wifi.md](wifi.md)) |
| Network adapters | Adapter list with detail bar ([network.md](network.md), [tools.md](tools.md)) |
| Automation | Overview of the automatic activation ([automation.md](automation.md)) |
| Tools | Tabs "Console", "Network scanner" and "Connections", menu "Windows settings" ([tools.md](tools.md)) |
| Settings | [Settings area](#settings-area) |

- **Status line:** service connected or not, last message or status of the activation, "Active: <profile>, <time>" or "Last activation <status>: <profile>", "Administration unlocked" to lock it again, "Log" on the right.
- Without the service, a notice appears above the content. Changes in the editor stay and can be saved as soon as the service answers. After every failed request the app checks the service again.
- A [new version](installer.md#updates-through-the-service) appears as a hint below it, with "What has changed" (page of the release, only for GitHub), "Install" and a button that hides it until the next version or the next start. A notification tells once per version.
- State in `MainWindowState` (`netmorph-ui`) with `ProfileList`, `ProfileEditor`, `LogView`, `ActivationDialog` and confirmation prompt (`question`), forms per type in `*_form.rs`. Flows with confirmation prompts are thus tested without a window.

### Changes by other clients

The command line or the app of another user can change the profiles at any time. `MainWindowState::reload_profiles` reads them again when the window is opened or comes to the front and when the mouse reaches the tray icon; the answers to own changes contain the current state, too. A window that stays in the background is not updated.

- The selection stays, without items that are gone.
- Editor without unsaved changes: shows the new state, the tab shown stays. If the profile was deleted, the editor closes.
- Editor with unsaved changes: stays. "Discard" shows the state read last. If the profile was deleted, the status line says so; "Save" adds it again, without group, and "Discard" closes the editor.

### Log area

- Below the editor, expanded and collapsed via "Log", height adjustable (`resizable::v_resizable`).
- Category `activation` from `info` up, from `getLog` (at most 500), newest at the top. Warnings yellow, errors red. Read again after every activation.
- Local time: `netmorph_core::log::display_time` with the current offset from UTC from `netmorph_platform::utc_offset_minutes` (`GetTimeZoneInformation`).
- **Active profile:** the one of the last activation in the log, if it ended with `succeeded` or `warning`. No separate state in the service; the log survives restarts.

### Title bar

- `TitleBar` of gpui-component with the [wordmark](#icon) in place of icon and title, per theme the light or dark file, embedded by `AppAssets`. Moving, double click, snap layouts and window buttons come from Windows through hit tests (`appears_transparent`).
- The window title stays "netmorph" and is not drawn. Taskbar, Alt+Tab, Task Manager and screen readers use it.
- Dialogs cover only the area below, so the window can be moved and closed while one is open.

### Theme and high DPI

- Light or dark follows Windows, also while running (`Theme::sync_system_appearance`, `observe_window_appearance`). Colors only from the theme of gpui-component.
- Initial size 1100 × 720, minimum size 760 × 480, logical pixels. GPUI applies the initial size as the inner size. The title bar is part of it. 32 × 32 pixels stay free for the border, so the window fits on 1920 × 1200 at 200 %.
- Below 900 pixels of width, "Unsaved changes" is dropped and the name field stays at least 160 pixels wide. Adapter row and cards wrap.
- Symbols outside the default set of gpui-component are embedded individually (`icon_assets!`).

## Profile tree

| Part | Content |
|---|---|
| Header | Search, "Sorting and filter" (sorting, "Only profiles with", "Clear filter"), "Import and export" ([profile-store.md](profile-store.md#export-and-import)) |
| Tree | Groups with arrow, folder symbol and count. Profiles indented, mark "active". `ListItem` from `ProfileList::rows`, not virtualized |
| Footer | "Profile", "Group", "Current", each into the group of the selection |
| Right | Editor when exactly one profile is selected, otherwise overview |

### Create, edit, delete

| Action | Flow |
|---|---|
| "Profile" | saves "New profile" empty, focus in the name |
| "Current" | reads the connected, not hidden LAN and Wi-Fi adapters (`capture::new_profile`, [network.md](network.md)), saves "Current settings". Without anything captured, no profile |
| "Rename", F2 | Profile: focus into the name field, saved with "Save". Group: in the row, Escape cancels |
| "Duplicate" | "<name> (copy)" with new IDs for profile and subprofiles, next to the original |
| "Delete", Del | confirmation prompt, for groups with the number of profiles |

- Create, duplicate, paste and "Current" save immediately, because only a saved profile appears in the tree and can be activated. Before that, with unsaved changes, the [confirmation prompt](#confirmation-prompts).
- Names trimmed, at most 64 characters, unique ignoring case: profiles within their group, groups on their level. On a clash a number is appended ("New profile 2"). Checked in the app; the file only requires unique IDs.
- **Tooltip** of a profile: name, note, per applied subprofile the adapter and settings ("LAN (Ethernet): IPv4 192.168.0.10/24, DNS DHCP"), number and time of the last activation.
- **Overview** of a group or multiple selection: profiles with subgroup path, summary, activations and "Activate", "Rename" for the group at the top.

### Central profiles

Groups and profiles [provided centrally](profile-store.md#central-profiles) carry a lock and stand behind the own ones.

- Instead of the editor, a view shows what the profile does: name, note, conditions, per subprofile adapter and settings, with "Duplicate" and "Activate". The duplicate is an own profile on the top level.
- "Rename", "Delete", "Paste" and "Move to" are disabled, dragging from or to central items does nothing. F2 and Del name the reason in the status line. New and pasted profiles go to the top level.
- An own profile may have the name of a central one, so that a central profile that arrives later does not block saving.
- Import: a central item whose name is taken can be neither replaced nor merged, "Keep both" is preselected.

### Selection, dragging, keys

- Click selects, Ctrl+click adds or removes, Shift+click selects the range from the last clicked item. Before every change, with unsaved changes, the confirmation prompt.
- The selection is dragged if the dragged item belongs to it, otherwise only the item. Group: upper quarter "before", rest "into". Profile: upper half "before", lower half before the next item of the group or at the end. Line for "before", background for "into"; free space at the bottom is the top level. Without "Manual order", "before" becomes "into the group".
- Context menu: "Activate", "Rename", "Duplicate", "Copy", "Paste", "Move to ›", "Export…", "Delete". Groups without "Activate" and "Duplicate". "Move to" offers all levels with path. Disabled are targets that already hold everything, or into which a group must not go.
- Keys: F2, Del, Ctrl+C (selected profiles, also in selected groups), Ctrl+V (into the group of the selection), arrow up/down (visible items), left/right (collapse/expand groups), Ctrl+F (search, in the whole area). Without focus, the tree takes it.

### Search, filter, sorting

- Search ignoring case in profile name, names of the groups above, note, subprofile names, adapter assignment and values of the settings ("10.99" finds the address). All words must occur.
- Filter: only profiles that apply a setting of a chosen type.
- Groups without a match are dropped; otherwise all are expanded during search or filter.
- Sorting per group: "Manual order" (file), "Name", "Last activated", "Number of activations", "Last changed", ties by name. Groups by name, except with "Manual order".

### Clipboard

`netmorph-core::clipboard`: JSON in the format of the profile file with a mark, `{ "netmorph": "profiles", "schemaVersion": …, "profiles": [ … ] }` or `"settings"` with `settings`. Read strictly with migration ([profile-store.md](profile-store.md)). Text without the mark yields "The clipboard holds no profiles or settings of netmorph".

- Pasted profiles: new IDs for profile and subprofiles, a name unique in the target group ("<name> 2"), saved immediately.
- Settings: tab "Copy settings" (all of the subprofile), setting (cards IPv4, IPv6, rows under "Further settings") "Copy setting "<name>"", both "Paste settings". Pasted settings replace the setting of their type in the shown tab, including the switch, as an unsaved change.
- Settings that are not set cannot be copied. If the tab has an error, nothing is copied and the status line names it.

### Tree operations

`netmorph-core::tree` (`add_group`, `rename_group`, `add_profiles`, `put_profile`, `move_items`, `remove_items`) changes a `ProfileDocument` on a copy, all or nothing. `put_profile` replaces the profile with the same ID where it is, otherwise at the top. `remove_items` reports the number of removed profiles.

- `move_items`: order of the tree, not of the selection. Groups before profiles. A group goes before the group `before`, a profile before the profile `before`, otherwise to the end. The content of selected groups moves along without being moved twice.
- `TreeError`: `IntoItself` (into itself or a subgroup), `BeforeMovedItem` (`before` is moved along), `GroupNotFound`, `ItemNotFound`, on create `IdInUse`.

### Operations in the protocol

Only the service reads and writes the profile file. `importItems`: [profile-store.md](profile-store.md#export-and-import).

| Operation | Arguments | Effect |
|---|---|---|
| `getProfiles` | – | Content of the profile file |
| `saveProfile` | `profile` | replaces the profile with the same ID, otherwise appended to the profiles without group |
| `saveGroup` | `groupId`, `name`, `parentId`? | renames, or creates in `parentId` |
| `addProfiles` | `profiles`, `groupId`? | new profiles (create, paste, duplicate, "Current") |
| `moveItems` | `itemIds`, `groupId`?, `beforeId`? | like `move_items` |
| `deleteItems` | `itemIds` | deletes groups and profiles |

- Every answer contains `document` (with `schemaVersion`), `central` (IDs of the [central](profile-store.md#central-profiles) items of the top level) and `statistics`, so the app also sees changes by other clients. Profile and document travel as a JSON object, so `netmorph-protocol` does not depend on `netmorph-core`. Both sides read strictly.
- Before saving, `ProfileDocument::validate`. Invalid (unknown property, duplicate ID, setting with an error, empty group name, existing ID with `addProfiles`): `invalidArguments`, file unchanged. Unknown ID `notFound`, store not loaded `unavailable`.
- Service log, category `store`, with name, ID and caller, e.g. `Group 'Plant A' (<ID>) added to the top level`. Rejections as warnings.
- Every interactive user may change profiles, just as they may activate them, unless the [administration mode](service.md#administration-mode) protects it: error code `protected`. Central items cannot be changed: `readOnly`.

### Activation counters

`%ProgramData%\netmorph\statistics.json` (service): per profile ID under `profiles`: `activations`, `lastActivated`, `lastChanged`. Not part of the profile format; a separate file, so an activation does not write the profile file and trigger a backup.

- An activation with success or warnings is counted; `lastActivated` is its start. `lastChanged` is set by `saveProfile` and `addProfiles`, not by moving. Entries of deleted profiles are removed by the next change.
- Read leniently: unreadable entries are dropped, an unreadable file yields empty counters. Write errors become a warning in the log; the profile change still takes effect.

## Editor

Header: name, below it the note (`note`, multi-line). On the right "Unsaved changes", "Discard", "Save" and, highlighted, "Activate".

- Working copy of the profile. "Unsaved changes" when, as a profile, it differs from the saved state. DHCP and back is no change; an invalid field always is.
- What the editor does not show stays as saved when saving.

### Tabs and subprofiles

One tab per subprofile with name and a dot for the adapter: green connected, gray disconnected, faint not found. Disabled subprofiles dimmed. Each tab keeps the ID of its subprofile. Removal without confirmation prompt; "Discard" restores.

| Control | Effect |
|---|---|
| "+", "Empty subprofile" | append "Network" (if needed "Network 2") without adapter and setting at the end, focus in the name |
| "+", "One per LAN and WLAN adapter" | [One subprofile per adapter](#one-subprofile-per-adapter) |
| Drag a tab onto another | takes its place (`on_drag`, `drag_over`, `on_drop` on the `Tab`) |
| Context menu | "Rename", "Copy settings", "Paste settings", "Move left", "Move right", "Remove" |

The shown tab stays shown when moving and when a tab before it is removed. Above the adapter row: name, switch ("subprofile applied on activation" / "subprofile skipped, kept in the profile"), "Remove subprofile".

- The switch maps `apply`. When off, the activation skips all settings of the subprofile; their switches stay.
- Names trimmed, not empty, at most 64 characters, unique within the profile ignoring case, because activation and log name them. An error disables "Save" and "Activate"; the tooltip names the number ("Subprofile 2: Another subprofile has this name"), and both tabs with the same name carry it. Names already saved as equal are not flagged until one is changed.
- **Profile without subprofile:** tab "Network", saved only once something is set (adapter, switch, name, content other than DHCP for addresses and DNS without WINS). Likewise `ipv4` only when applied or different from the default. After the last tab is removed, "Network" appears again.

### One subprofile per adapter

For each not hidden LAN and Wi-Fi adapter without a firmly assigned tab (compared by ID), also disconnected ones, because the cable is often not yet plugged in when creating: a subprofile named after the adapter (with a number on a clash), firmly assigned via ID, MAC address and name ([network.md](network.md)), IPv4 and DNS on DHCP, and disabled.

New tabs at the end, the first one shown, an empty "Network" replaced. The status line reports the number, that every adapter already has one, or that none fits. If the adapter list has not been read yet, an error.

### Adapter and IP cards

- **Adapter row:** no adapter, "first connected LAN or WLAN adapter", or a not hidden adapter. A missing saved adapter as "<name> (not present)". Choosing the same adapter again (same ID) leaves the assignment as it is. Next to it, how the current list finds it (`matched by ID, connected`, `found by MAC address: …`, `not found`, `now Ethernet 2`); deviations from the ID in yellow.
- **"Read current settings"** reads in the user process (`capture::capture_setting`) IPv4, IPv6, DNS suffix, NetBIOS, interface metric, routes as well as primary suffix and search list ([network.md](network.md)). Switches stay. The result belongs to the subprofile in which the button was pressed. If that subprofile was removed or another profile is shown, the result is discarded.
- **IPv4 and DNS** are one setting `ipv4` with one switch above both cards ("Apply IPv4 and DNS"), below them the same cards for IPv6 with their own switch.
- Fields keep the typed text. Static entries stay in the editor under DHCP and come back when switching back; they are not saved. Empty rows are skipped.
- Prefix 1 to 32 or mask (`255.255.255.0` becomes 24), metric empty (automatic) or 1 to 9999, WINS at most two rows. Rules of the setting: [network.md](network.md).

### Further settings

"Further settings" with "<n> of <m> applied": per remaining type one row with switch, name, summary ("2 routes", "not set"). Settings that do not apply to the adapter of the tab carry the mark "computer" (whole computer, e.g. `hosts`, `winhttp-proxy`) or "user" (user session). All types always visible, fixed order.

- A choice or a field (adapter status, interface metric) is edited in the row, everything else via "›" in a side panel on the right below header and tabs, without dimming. No modal dialogs for settings.
- Each switch (`switch::Switch`) maps the "apply" flag. When off, the content stays, dimmed.

### Validation

While typing:

| Level | Check | Display |
|---|---|---|
| Field | not an address, prefix, mask or metric | red border, text below |
| Setting | `validate` of the type, e.g. "static addresses need at least one address" (error), "gateway … is outside the networks of the addresses" (warning) | below the cards, red or yellow |
| Name | empty, too long, taken | red border, text below |

Errors disable "Save" and "Activate"; the tooltip names the first one ("Address 2: Not a valid IPv4 address", in another tab "WLAN 2, Address 1: …"). Only what would be saved is checked, so no static fields under DHCP. Warnings do not disable anything.

### Confirmation prompts

| Occasion | Question | Answers |
|---|---|---|
| Change of selection or area, create, duplicate, paste with unsaved changes | "Unsaved changes" | Save, Discard, Cancel |
| "Install" of a new version with unsaved changes | "Unsaved changes" | Save, Discard, Cancel |
| "Activate" with unsaved changes | "Unsaved changes" | Save and activate, Activate saved state, Cancel |
| "Delete" | "Delete profile" | Delete, Cancel |
| "Remove password…" in the settings | "Remove the administrator password" | Remove, Cancel |

Modal overlay. "Save" only proceeds once the service confirms. Otherwise the changes stay and the status line names the reason. A saved state is always what gets activated, because the service reads the profiles.

### Administrator password

`PasswordDialog`, modal like the confirmation prompts, Enter confirms, Escape cancels. The typed text stays in the fields of the view, which are emptied once the service has checked it and when the dialog closes. Rules and enforcement: [Administration mode](service.md#administration-mode).

- **Before the action** if the known rules protect it: "Activate", "Exit", the settings. **After a refusal** of the service otherwise: the window keeps the job (`Effect`) and sends it again once unlocked (`MainWindowState::password_needed`). "Cancel" counts as a failed job; unsaved changes stay.
- An action of the tray menu that needs the password brings the main window to the front.
- The automatic activation never opens the dialog.
- Profile tree: lock symbol at locked profiles; "Lock profile" and "Unlock profile" in the context menu while the mode is unlocked. Editor: note with "Unlock…" about what the password is needed for. The fields stay editable; the service decides on "Save".
- While the mode is unlocked, the app reads its state every 30 s, because the service locks it by itself. "Exit" locks it before the program ends.

## Activation dialog

Modal overlay (`ActivationDialog` with `StepRow`, `StepState`, `Details`, bound to `MainWindowState::activation`). User steps run in the app. Events and report: [architecture.md](architecture.md).

Content: title "Activate "<profile>""; status (while running with a progress bar by the share of finished steps, afterwards the result with the first failed or warned step); scrollable steps; "Log of this activation" only without success; checkbox "Close automatically after a successful activation". Buttons: "Cancel", afterwards "Retry" and "Close". While the dialog is open, the state accepts no profile operations.

### Steps

Number, title, subprofile, for user steps "runs in this program", message; the state on the right:

| State | Display | From |
|---|---|---|
| Pending | empty circle | `activationPlanned` |
| Waiting | stopwatch, "Waiting 5 s", without countdown | `waiting` |
| Running | spinning ring | `stepStarted` |
| Succeeded, Skipped, Warning, Failed | check mark ("Done", "Unchanged"), warning or error symbol, with duration; message yellow or red | `stepCompleted` |
| Canceled | prohibition sign | cancellation |
| No result | exclamation mark | end without a result for the step |

- Durations below 1 s in milliseconds, above in tenths of a second.
- The `ActivationReport` overrides the states from the progress. Without a plan, the steps are built from it as "Step 1", "Step 2" … Events of another activation, events after the end and logs of earlier activations are discarded.

### Details on errors

- On warning, error or cancellation: entries of this activation (`activationId`, from `info` up, at most 100) with local time, level, text and reason, copyable as text. If the log cannot be read, the reason.
- Without a report (service not reachable, another activation running, connection lost): "The activation did not run to its end: …", open steps set to "No result", because the service still finishes the running step. If the activation was planned, its log is read. Afterwards the app checks the service.

### Cancel, retry, close

- "Cancel" sends `cancel`, status "Canceling after the current step…", "Cancel" disabled until the end, closing only afterwards. The job for the service thread carries a channel. A message on it cancels; a closed channel does not.
- "Retry", as long as the service is connected: a new activation of the same profile in the state saved at that time.
- With `closeActivationOnSuccess` the dialog closes 1.5 s (`AUTO_CLOSE_DELAY_MS`) after `succeeded` (unchanged steps count as success). Each run carries a number. The timer only closes if its run is still shown and the checkbox is still set.

## Tray

### Tray icon

- `tray-icon` with menus from `muda` on the main thread of GPUI. `tray-icon` shows the context menu itself on right click (`with_menu_on_right_click`) and re-adds the icon after a restart of Explorer (`TaskbarCreated`). The profile menu is opened by `TrayIcon::show_menu` outside of `cx.update`, because the menu runs its own message loop.
- Resource 1, on a problem 2 ([Icon](#icon)), via `tray_icon::Icon::from_resource` in the size of a small icon (`GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem())`, 16 pixels at 100 %).
- **Problem** (`TrayIconState::Problem`): service not reachable or profiles not readable. Red dot, reason in the tooltip.
- **Dark menus:** `menu_theme` calls the functions of `uxtheme.dll` that are exported only by ordinal: `SetPreferredAppMode` (135, "AllowDark"), `AllowDarkModeForWindow` (133) for the window of the tray icon, `FlushMenuThemes` (136). Only from build 18362, read from the registry. If they are missing, the menu stays light.

### Menu

Entries from `MainWindowState::tray_menu`: "Activating "<profile>"…" (only during an activation, not selectable), profiles in group submenus in the order of the file (empty groups omitted, the active one with a check mark, a click activates), "Wi-Fi" ([wifi.md](wifi.md)), "Open netmorph", "Network info" (on/off), "Windows settings" ([tools.md](tools.md#windows-settings)), "Settings", "Exit". Profiles and "Exit" are disabled during an activation.

- Read again as soon as the mouse reaches the icon or the right button is pressed. Without the service, the service is checked. Otherwise, instead of the profiles, not selectable: "Connecting to the service…", "Starting the service…", "The service is not available", "The service does not respond", "The profiles cannot be read", "Reading the profiles…" or "No profiles".
- `&` and tab characters in profile names escaped. Rebuilt only when an entry changed.

### Activation from the tray

`MainWindowState::activate_profile` with the same dialog. The saved state is activated; unsaved changes stay without a confirmation prompt. If the main window is visible, the dialog appears there and the window comes to the front. Otherwise a separate window at the tray icon (`ActivationView`, 520 × 460 effective pixels), which closes with the dialog. If a confirmation prompt is waiting in the main window or the [administrator password](#administrator-password) is needed, nothing starts and the main window comes to the front.

### Click behavior

Click (`trayClick`, default network info) and double click (`trayDoubleClick`, default main window) selectable from network info, main window, profile menu, nothing. Right click fixed to the profile menu.

If the double click has a different action than the click and not "nothing", a click waits for the double-click time (`GetDoubleClickTime`); otherwise it runs immediately. A double click discards the waiting click and clicks within the double-click time afterwards, because Windows may report the second click in addition. Logic in `TrayClicks`.

### Network info

`netmorph-platform::addresses::read` via `GetAdaptersAddresses` (IPv4, IPv6, gateways, also those obtained via DHCP), without admin rights and without the service. Read every 2 s and when the mouse reaches the icon, reported only on change. State and texts in `netmorph-ui::NetworkInfo`.

Not hidden adapters: all connected ones (at the top), LAN and Wi-Fi also when disconnected or disabled. Per adapter a header (name, type, state, "DHCP" or "Static"), IPv4 with prefix ("No address" without IPv4 and IPv6), IPv6 without link-local, default gateways, DNS without the obsolete placeholders `fec0:0:0:ffff::1` to `::3`.

- **Tooltip:** product name, running activation or service problem in short, one line per adapter such as `Ethernet: 192.168.0.10/24 (+1)`. `tray-icon` takes at most 128 UTF-16 units including the null. It ends after 127; lines that do not fit are replaced by `…`.
- **Info window** (`InfoView`): GPUI window of kind `PopUp` (without border and taskbar button, in the foreground), 460 effective pixels wide, as high as the content, at most 80 % of the work area. Position from `place_near` with the rectangle of the icon and the work area of its monitor; without a rectangle at the mouse position. Size according to that monitor's scaling.
- Per adapter a selectable text block with a copy button, "Copy all" (Ctrl+Shift+C).
- Hides on loss of focus, Escape or "Close"; with "Keep open" (`keepNetworkInfoOpen`) only on closing. Movable by its title. A click on the icon up to 400 ms after hiding does not count (`FOCUS_CLICK_WINDOW_MS`), so that it only hides the window.

## Settings area

Groups "Display" ([language](#language)), "Tray icon" (click, double click), "Start" ("Start with Windows"), "Automation" ([automation.md](automation.md)), "Wi-Fi" ([wifi.md](wifi.md)), "Profiles" ("Encrypt profiles", [profile-store.md](profile-store.md#encryption)), "Updates" (source, result of the last check, "Check now", "Install", switch for the daily check), "Administration" (password, unlocking, a switch per protected action and restricted category, [service.md](service.md#administration-mode)). If the settings are protected, all groups but the last are locked until "Unlock…". Changes take effect and are saved immediately, otherwise "The setting was not saved: …".

### Language

"Language of Windows" (default), "Deutsch" or "English", for the app, the command line and what the service reports to them. Takes effect at once, also in the tray menu. Placeholders of the fields are set anew, profiles and adapters are read again; results already shown, such as the output of a tool or an error message, keep their language. Log entries stay as they were written.

### Autostart

`netmorph-platform::autostart` writes the value `netmorph` to `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`: program path in quotes and `--tray`. Without admin rights, read again on every opening.

If there is an active entry of the same name below `HKLM`, which [Setup](installer.md#installing) writes for all users, the switch is on and locked with a note. If both entries exist, the second start ends by itself, because `--tray` does not open the window of the running app.

Task Manager and Settings disable an entry without deleting it: the first byte of the value with the same name under `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` is odd. Switching on deletes this marker, switching off deletes both values. "On" only if the entry starts this program and is not disabled. Otherwise a notice that switching on allows it again, that it starts another program (switching off and on enters this one), or the error message of the registry.

### User preferences

`%LocalAppData%\netmorph\preferences.json` (`netmorph-core::preferences`), only values that differ from the default. To change a value, the file is read again, only that one value changed and the file saved, so no old state overwrites another value. Unknown properties and values are kept; an unknown value acts like the default.

| Property | Content | Default |
|---|---|---|
| `closeActivationOnSuccess` | activation dialog closes after success | off |
| `trayClick`, `trayDoubleClick` | `networkInfo`, `mainWindow`, `profileMenu`, `nothing` | `networkInfo`, `mainWindow` |
| `keepNetworkInfoOpen` | info window stays open | off |
| `language` | language of the texts, `de` or `en` | that of Windows |
| `profileSort` | sorting of the profile tree | order of the file |
| `collapsedGroups` | collapsed groups | none |
| `notifiedUpdate` | version a notification told about | none |
| `scannerFavorites` | favorites of the network scanner, each with `address`, optionally `mac` and `name` ([tools.md](tools.md#list)) | none |

Further values: [network.md](network.md), [wifi.md](wifi.md), [automation.md](automation.md).

## Start and exit

With Windows (`--tray`) only the tray icon, otherwise also the main window ([command-line.md](command-line.md)). A second instance without `--tray` hands over to the first, which brings its main window to the foreground. With `--tray` it ends without a message. Closing only hides the main window.

"Exit" with unsaved changes first shows the main window with the confirmation prompt; "Cancel" does not exit. It can need the [administrator password](#administrator-password). Disabled during an activation, because user steps need the process. End of the session: [installer.md](installer.md).

## Icon

Four nodes form an "N": two vertical lines and the diagonal from the top left. Gradient from blue `#1F7AD1` to cyan `#00D2FF`, visible on light (`#F3F3F3`) and dark (`#202020`) taskbar backgrounds, blue on dark about 3.6 : 1.

Sources under `assets/`: `netmorph.svg` (256 × 256, from 32 pixels) and `netmorph-small.svg` (16 × 16, lines on whole pixels, for 16 to 24 pixels), plus a `-problem` variant of each with a red dot `#E81123` instead of the bottom right node, separated by a gap. SPDX data of the SVG in the XML comment, ICO and PNG in `REUSE.toml`.

**Wordmark:** `netmorph-wordmark.svg` for light and `netmorph-wordmark-dark.svg` for dark backgrounds, at the top of the README and in the [title bar](#title-bar). Their `width` and `height` are the size in the title bar, because GPUI renders an image at twice that size and scales it without intermediate steps. The mark is the N, the other letters are lines of the same width, so no font is needed. It is not part of the icon files.

`scripts/Build-Icons.ps1` renders with resvg ([development.md](development.md)). The results are checked in; build and CI do not need resvg.

| File | Sizes in pixels | Use |
|---|---|---|
| `assets/netmorph.ico` | 16, 20, 24, 32, 40, 48, 64, 256 | Programs, windows, setup, uninstaller |
| `assets/netmorph-problem.ico` | 16, 20, 24, 32, 40, 48, 64 | Tray icon on a problem |
| `assets/wizard/netmorph-<n>.png` | 58, 77, 97, 116, 124, 143, 159 | Setup wizard top right, 100 % to 250 % |

The build scripts of app, command line and service compile, under Windows, a resource script into `OUT_DIR` with `embed-resource` via `rc.exe` from the Windows SDK. If it is missing, the build fails. Resource 1 is `netmorph.ico` in all three programs, resource 2 `netmorph-problem.ico` only in `netmorph-app.exe`. Explorer shows resource 1; GPUI uses it for windows and taskbar. `installer/netmorph.iss` sets `SetupIconFile` (also uninstaller) and `WizardSmallImageFile`; "Apps" shows the icon of `netmorph-app.exe` (`UninstallDisplayIcon`, [installer.md](installer.md)).

## Distinction

General interaction patterns are allowed (area bar, tree with editor, tab per subprofile, switch per setting, rare settings as a summary with detail view, large activate button, status line, info at the tray). Layout, texts, labels, icons, colors and file formats of other programs are not adopted.

## Not chosen

| Approach | Reason |
|---|---|
| App writes the profile file itself | Data folder writable only for SYSTEM and administrators; two writers would need a lock |
| `saveDocument` for all changes | Clients would overwrite each other; the log would not say what was changed |
| Separate switches for IPv4 and DNS | `ipv4` has one flag; two switches would require two types |
| Address field with four parts | No component in gpui-component; one text field accepts pasted addresses and masks |
| `sheet::Sheet`, `dialog` of gpui-component | Sheet takes the focus above the window root; dialog would be state next to `MainWindowState` |
| Tray menu as GPUI window, own `Shell_NotifyIcon` | Position, focus and closing error-prone; `unsafe` code for what `tray-icon` covers |
| Network info from `ipv4::read`, change notifications instead of polling | Without DHCP addresses; there is no notification for DNS servers |
| Red dot at runtime | Read the pixels of an `HICON` and recompose them |

## Tests

- `netmorph-ui`: main window, profile tree, editor, activation dialog, tray menu, click behavior, `place_near`, network info, autostart state. `netmorph-core`: tree operations, clipboard.
- `netmorph-platform`: autostart in a separate registry key, addresses on the test adapter `netmorph-test`, escaping of menu texts, size of a small icon.
- No automated tests for windows, tray menu and clicks.

## Limits

- Status line without IPv4 addresses. No "take current value" buttons per field of the IPv4 card.
- An adapter found again via MAC address or name cannot be reassigned with one click.
- If two clients change the same profile, the last one wins.
- Subprofiles cannot be copied between profiles, only their settings.
- Profile tree not virtualized, sufficient for a few hundred profiles.
- Local time in the log with the current offset from UTC: entries from the other half of the year are off by one hour.
- Activation dialog without keyboard operation (Escape, Enter), message of a step not copyable, no time limit for user steps.
- Tray icon without keyboard operation (Enter, Shift+F10), because `tray-icon` does not set `NOTIFYICON_VERSION_4`. Double-click entry not bold, because `muda` has no default entry. If the system scaling changes, Windows scales the icon until restart.
- Open: compact mode (R-47), logo with lettering.

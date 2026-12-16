<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Profile store

## Model

- A tree of nested **groups** and **profiles**. The top level holds groups and profiles without a group; inside a group, subgroups come before profiles.
- A **profile** is an ordered list of **subprofiles**, a subprofile an ordered list of **settings**.
- Subprofile and setting each have an `apply` flag. A setting is applied only if the flag is set on it and on its subprofile (`Profile::settings_to_apply`).
- Groups, profiles and subprofiles carry a UUID (`ItemId`) that stays the same on renaming and moving.
- The setting types are a closed set: `enum SettingKind` with one variant per type. In the file, `kind` names the type with a fixed short name.

## Storage

| Path under `%ProgramData%\netmorph\` | Content |
|---|---|
| `profiles.json` | All groups and profiles |
| `profiles.json.tmp` | Only while saving |
| `backup\profiles-<yyyyMMddTHHmmssZ>.json` | Rotating backups, at most one per day, the newest 14 |
| `backup\profiles-<yyyyMMddTHHmmssZ>-schema<n>.json` | State before a migration from schema version n, never deleted |

- Timestamps in UTC. The store ignores other files in `backup\` and does not delete them.
- The folder comes from `netmorph_platform::data_dir()`: on Windows the known folder `ProgramData` via `SHGetKnownFolderPath`, not the environment variable, which the caller can change; otherwise "not supported". `ProfileStore` receives it as a parameter.
- `central.json`: copy of the [central profiles](#central-profiles), same format.
- In the same folder, not part of the profile format: `statistics.json` ([user-interface.md](user-interface.md)), `settings.json` ([automation.md](automation.md)).

### Saving

- UTF-8, indented, properties in camelCase, via `serde_json` with `preserve_order` so that migrations keep the order.
- `ProfileStore::update` changes a copy, writes it and only then takes it over. No deferred writing. If writing fails, the file and the loaded state stay unchanged.
- Atomic: write to `profiles.json.tmp`, `sync_all`, then replace by renaming.
- Writing happens only after a successful load. An unreadable file stays unchanged, changes are rejected ([service.md](service.md)).

### Backup

- Before saving, the store copies the previous file to `backup\` if the newest backup is at least one day old or lies in the future (wrong clock). This gives at most one backup per day with changes, of the state before the first change.
- The newest 14 are kept. Backups made before migrations do not count.
- Interval and count: `StoreOptions` (`DEFAULT_BACKUP_INTERVAL`, `DEFAULT_BACKUP_COUNT`).

### Encryption

Optional, off initially, for the whole computer: the service encrypts `profiles.json`, the backups it made (rotating and before migrations) and the copy of the central profiles. Switch "Encrypt profiles" under "Settings", "Profiles", or `netmorph encryption on|off`.

- On Windows DPAPI (`CryptProtectData` without `CRYPTPROTECT_LOCAL_MACHINE`) in `netmorph_platform::data_protection`, with the key of the service account LocalSystem. Other users and other computers cannot decrypt the files. `ProfileStore` gets the encryption as a `Cipher` (`netmorph-core::cipher`).
- Encrypted file: the line `netmorph encrypted profiles 1`, then the DPAPI data of the content described below. The schema version counts for the content, not for the encryption.
- The file itself says whether it is encrypted; there is no setting next to it that could contradict it. Switching on therefore writes the file even without profiles.
- Every save, backup and migration keeps the state. Switching on encrypts the backups first and the profile file last; if one fails, the profile file stays readable and the switch off. Switching off decrypts the profile file first; a backup that cannot be decrypted stays encrypted, with a warning in the log.
- Any interactive user may switch it, like the [computer settings](automation.md#computer-setting), unless the [administration mode](service.md#administration-mode) protects the settings.

| Operation in the protocol | Effect |
|---|---|
| `getProfileEncryption` | Answers `{ "enabled": false }` |
| `saveProfileEncryption` with `{ "enabled": true }` | Encrypts or decrypts, answers with the state. Not part of `saveComputerSettings`, so that a client saving one setting does not overwrite the other |

It protects copies of the files, for example in a backup of the disk or on a removed drive. It does not protect against:

- users of the computer: they read all profiles through the service
- administrators: they can run programs as LocalSystem
- exports, the [log](architecture.md#log) with names of profiles and steps, and `statistics.json`, which stay readable
- remains of the readable files on the disk from before switching on

Without the Windows installation the files are lost. An [export](#export-and-import) is the way to another computer or past a new installation.

## Structure

```json
{
  "schemaVersion": 16,
  "groups": [{
    "id": "0b6f2a1e-6a43-4f7a-9d07-3a1d3c8f1e01", "name": "Customer A",
    "profiles": [{
      "id": "0b6f2a1e-6a43-4f7a-9d07-3a1d3c8f1e02", "name": "Machine 1",
      "subprofiles": [{
        "id": "0b6f2a1e-6a43-4f7a-9d07-3a1d3c8f1e03", "name": "LAN", "apply": true,
        "adapter": { "id": "1a2b3c4d-0000-4000-8000-000000000079", "name": "Ethernet 5" },
        "settings": [
          { "kind": "ipv4", "apply": true },
          { "kind": "start-programs", "apply": true, "delaySeconds": 10, "programs": [ … ] }
        ]
      }]
    }]
  }],
  "profiles": []
}
```

| Element | Properties |
|---|---|
| Root | `schemaVersion`, `groups`, `profiles` (without a group) |
| Group | `id`, `name`, `groups`, `profiles` |
| Profile | `id`, `name`, `note`, `automation` ([automation.md](automation.md)), `subprofiles` |
| Subprofile | `id`, `name`, `apply`, `adapter`, `settings` |
| Setting | `kind`, properties per type, `apply`, `delaySeconds` |

- `id`, `name` and `apply` are required, lists may be missing. IDs are UUIDs, no duplicates, none made of zeros.
- `delaySeconds`: −3600 to 3600, default 0, written only if not 0. Meaning: [architecture.md](architecture.md#activation-sequence).
- `adapter` has one of two forms; assignment and search in [network.md](network.md):

| Form | Properties |
|---|---|
| Fixed adapter | `id` (interface GUID), `name`, optional `description` and `macAddress` (`00-11-22-33-44-55`) |
| First connected adapter | `firstConnected`: list of `lan` and `wlan`, not empty, without duplicates |

### Schema versions

| Version | Change |
|---|---|
| 1 | First version |
| 2 | `delaySeconds` on every setting |
| 3 | `adapter` on the subprofile |
| 4 | `ipv4` |
| 5 | `adapter-state` |
| 6 | `ipv6` |
| 7 | `dns-suffix`, `netbios`, `interface-metric`, `routes`, `primary-dns-suffix`, `dns-search-list` |
| 8 | `driver-properties`, `mac-address`, `bindings`, `network-category` |
| 9 | `hosts` |
| 10 | `network-drives` |
| 11 | `default-printer` |
| 12 | `proxy`, `winhttp-proxy` |
| 13 | `script-before`, `script-after`, `stop-programs`, `start-programs` |
| 14 | `wifi-connection` |
| 15 | `automation` on the profile with the condition type `adapter` |
| 16 | Condition types `wifi`, `network`, `gateway`, `ping`, `vpn`, `time`, `user` |

Versions 4 to 14 add new setting types. So far no version has needed a migration step.

## Setting types

Execution context per type: [architecture.md](architecture.md#execution-context-of-the-settings).

| `kind` | Content |
|---|---|
| [`ipv4`](network.md#setting-ipv4) | DHCP or static addresses with prefix length, gateways with metric, DNS via DHCP or static, WINS servers |
| [`ipv6`](network.md#setting-ipv6) | Automatic or static addresses with prefix length, gateways with metric, DNS automatic or static |
| [`adapter-state`](network.md#setting-adapter-state) | `action`: `enable`, `disable` or `restart` |
| [`dns-suffix`](network.md#setting-dns-suffix) | DNS suffix of the adapter, registration of the addresses and with the suffix |
| [`netbios`](network.md#setting-netbios) | `mode`: `default` (from the DHCP server), `enabled`, `disabled` |
| [`interface-metric`](network.md#setting-interface-metric) | `metric` 1 to 9999, automatic if not given |
| [`routes`](network.md#setting-routes) | Routes with destination, gateway, metric and `persistent` |
| [`primary-dns-suffix`](network.md#setting-primary-dns-suffix) | Primary DNS suffix of the computer |
| [`dns-search-list`](network.md#setting-dns-search-list) | Search list of the DNS suffixes of the computer |
| [`driver-properties`](network.md#setting-driver-properties) | Driver properties with `keyword` and `value`, optional display names |
| [`mac-address`](network.md#setting-mac-address) | `address`, the hardware address if not given |
| [`bindings`](network.md#setting-bindings) | Protocol bindings with `component` and `enabled`, optional display name |
| [`network-category`](network.md#setting-network-category) | `category`: `private` or `public` |
| [`hosts`](network.md#setting-hosts) | Entries of the hosts file with `address`, `names` and `comment` |
| [`wifi-connection`](wifi.md#setting-wifi-connection) | Wi-Fi profile `profile`, optional `bssid`; without `profile`, disconnect |
| [`network-drives`](workplace.md#setting-network-drives) | Drives with `letter`, `path`, optional `userName` and `reconnect`, without password |
| [`default-printer`](workplace.md#setting-default-printer) | `printer`; if not given, Windows manages the default printer |
| [`proxy`](workplace.md#setting-proxy) | Proxy of the user: `autoDetect`, `script`, `server` with `exceptions` and `bypassLocal` |
| [`winhttp-proxy`](workplace.md#setting-winhttp-proxy) | WinHTTP proxy of the computer: `server` with `exceptions` and `bypassLocal` |
| [`script-before`](workplace.md#setting-script-before), `script-after` | `language` (`batch` or `powershell`), `script`, `timeoutSeconds` |
| [`stop-programs`](workplace.md#setting-stop-programs) | Per entry `process` (file name or path) and `graceSeconds` |
| [`start-programs`](workplace.md#setting-start-programs) | Per entry `path`, `arguments`, `workingDirectory`, `window`, `elevated`, `waitSeconds` |

The test types `test` and `test-user` (feature `test-kinds`) are not part of the format.

## Reading

Strict, so that an older program version never silently discards anything unknown. Errors are:

- invalid UTF-8 or JSON (with line and column), duplicate keys
- unknown properties or `kind` values, missing required values
- duplicate IDs or the nil UUID
- `delaySeconds` outside ±3600
- an error in the content of a setting (`SettingKind::validate`, rules with the type in the topic reference)
- `adapter` with both forms, without `id` or `name`, with an empty or duplicate `firstConnected` list
- missing or invalid `schemaVersion`, or one higher than known

A byte order mark is skipped. An older schema version is migrated ([Format change](#format-change)): saved beforehand as `backup\profiles-<time>-schema<n>.json`, written back immediately afterwards.

The service checks changes via IPC with the same rules; the operations are described in [user-interface.md](user-interface.md), `importItems` [below](#operation-in-the-protocol).

## Export and import

Module `netmorph-core::exchange`, commands in [command-line.md](command-line.md#export-and-import).

### Export file

Format of the profile file with the marker `"netmorph": "export"` before `schemaVersion`.

- Exported are chosen groups with their content and chosen profiles in tree order, or everything. An element inside a chosen group comes only with that group.
- The saved state is exported. No statistics; adapter assignments unchanged.
- Read like the profile file: strict, older schema versions migrated, newer ones rejected. The import also accepts a profile file without marker (such as a backup) and profiles copied to the clipboard (marker `profiles`), otherwise `the file holds no profiles of netmorph`. An [encrypted](#encryption) profile file or backup is rejected with the hint that only the service reads it.
- Files over 16 MiB (`MAX_FILE_SIZE`) are not read.

### Secrets

`SettingKind::remove_secrets` removes the secret part of a setting and reports whether there was one. `exchange::to_text` calls it per setting and counts; command line and app show the number so that passwords are set again after the import.

No type holds a secret; every password is encrypted or hashed outside the profiles:

| Password | Place |
|---|---|
| Network drives | Credential Manager of the user, which Windows encrypts with DPAPI ([workplace.md](workplace.md#passwords)) |
| Proxy | Not stored; Windows asks on access. A server with a password is an error, a setup script address with one a warning ([workplace.md](workplace.md#setting-proxy)) |
| Wi-Fi | Wi-Fi profile of Windows ([wifi.md](wifi.md)) |
| Administrator password | Argon2id hash in `administration.json` ([service.md](service.md#file)) |

Passwords typed into scripts, program arguments or notes are free text. Only the [encryption](#encryption) of the whole file covers them, and they are part of an export.

A type with a secret of its own has to keep it out of the profile file or encrypt it through `data_protection`. The function has no catch-all branch; a new type compiles only with its own branch. A test with a test type holding a secret checks that the secret is not in the file.

### Import

The content goes into a group or the top level: groups after the existing groups, profiles after the existing profiles.

- Every group, profile and subprofile gets a new ID (`exchange::renew_ids`), also on the source computer and on repeated import.
- `lastChanged` in `statistics.json` becomes the time of the import.
- Conflict: the name of an imported group or profile is already taken at the target, ignoring case (`exchange::conflicts`). Equal names within the file are not a conflict.

| Decision | Profile | Group |
|---|---|---|
| `replace` | replaces the existing one, whose ID stays (counters, shortcuts, tasks keep working) | content goes into the existing group |
| `keepBoth` | added as "<Name> 2" | added as "<Name> 2" |
| `skip` | left out | left out with its content |

- The content of a merged group can have conflicts of its own. They follow the group directly in the list and count only with `replace`.
- `exchange::merge` applies all or nothing. A conflict without decision or an ID already taken is an error.
- The client assigns the IDs, determines the conflicts against its own state and asks. If a new conflict has arisen in the service in the meantime, the service rejects the import.

### Operation in the protocol

| Operation | Arguments | Effect |
|---|---|---|
| `importItems` | `content`, `groupId` (optional), `decisions` (optional) | Inserts like `exchange::merge` |

- `content`: content like a profile file with `schemaVersion` and IDs not yet taken, read strictly. `decisions`: ID of an imported element → `replace`, `keepBoth` or `skip`.
- Conflict without decision, invalid content or an ID already taken: `invalidArguments`; unknown group: `notFound`. Nothing changes in that case.
- The response contains the whole document. Log for example `Import into group 'Plant A': 3 profiles added, 1 replaced`.

### User interface

- Menu "Import and export" in the header of the profile column: "Import…", "Export selection…", "Export all…". Context menu of a row: "Export…" for the selection if the row belongs to it, otherwise only the row.
- Windows file dialogs, suggested name `netmorph-profiles.json`, `.json` is appended if there is no extension. Reading and writing outside the GPUI thread.
- Import works like pasting into the group of the selection; unsaved changes trigger the confirmation question first.
- Dialog "Import profiles" on conflicts: per conflict kind, name, location with "Replace" (groups "Merge"), "Keep both", "Skip", above that "For all". Preselected is what overwrites nothing: merge groups, keep both profiles. Conflicts in groups that are not merged are greyed out.
- Afterwards the added and replaced profiles are selected, the status line reports for example "Imported: 2 profiles added, 1 replaced, 1 skipped". If everything is skipped, no request goes to the service.
- Logic in `netmorph-ui` (`ImportDialog` in `import.rs`, `MainWindowState`), precomputation with `exchange::merge` on the client's copy.

## Central profiles

An administrator provides groups and profiles for many computers in one file, an [export](#export-file). The policy `CentralProfiles` names it ([deployment.md](deployment.md#policies)); there is no other place to set it, so that no user points the service to a file.

- The tree shows the central items behind those of the computer (`CentralProfiles::append_to`). Activation, conditions, counters, export and the command line treat them like any other. A name can thus exist twice; the command line then needs the ID.
- **Read-only:** a change runs on the whole tree. `CentralProfiles::remove_from` then takes the central part out again and refuses with `readOnly` if it is not as it was. This covers every operation; `profiles.json` never contains central items.
- **IDs:** the service derives them from the IDs in the file, always the same, so a shortcut with an ID works on every computer. They differ from the IDs in the file, because the computer the file was exported on has profiles with those.
- `getProfiles` lists the IDs of the central items of the top level under `central`. `getServiceInfo` reports under `central` the file (`path`), the number of profiles, `lastRead` and `problem`.

`central::run` in the service:

| When | What |
|---|---|
| Start of the service | Loads the copy `central.json`, so that the profiles are there without the share, for example for the [activation before sign-in](automation.md#activation-before-sign-in) |
| Every minute | Reads the policy. Another path, or a reading that failed before: reads the file |
| Every 15 minutes | Reads the file |
| Content changed | Takes it over and writes the copy |
| File not reachable or invalid, path not absolute | The profiles read last stay; a warning in the log, once per problem |
| Policy removed | Removes profiles and copy |

- The file is read like an import: strict, older schema versions migrated, at most 16 MiB. It is read on a thread of its own, so that a share that does not answer holds up neither requests nor the stop of the service.
- Log category `central`.

## Modules

| Module in `netmorph-core` | Task |
|---|---|
| `profile` | `ProfileDocument`, `ProfileGroup`, `Profile`, `Subprofile`, `ItemId`; validation of IDs and delays |
| `adapter` | `AdapterReference` and its resolution, `NetworkAdapter`, type detection |
| `setting` | `Setting`, `SettingKind` with details and validation per type (`SettingIssue`), `apply_changes` |
| `format` | Reading and writing JSON, `SCHEMA_VERSION`, migrations |
| `store` | `ProfileStore`: load, save immediately and atomically, backups; `StoreOptions` |
| `central` | `CentralProfiles`: IDs, joining with the own profiles, check that nothing central changed |
| `deployment` | Settings file of the [deployment](deployment.md#settings-file) |
| `cipher` | `Cipher` for the [encryption](#encryption), header of an encrypted file |
| `exchange` | Export and import: file without secrets, selection, conflicts, merging |
| `clipboard` | Profiles and settings as text, read with the rules of the profile file |
| `tree` | Tree operations ([user-interface.md](user-interface.md)) |
| `statistics`, `computer_settings` | `statistics.json`, `settings.json` |
| `capture` | Capturing the current state via `StateReader` ([network.md](network.md)) |
| `automation`, `condition` | Conditions and engine of the automatic activation ([automation.md](automation.md)) |

One module per setting type with data, validation, comparison and `apply` against a trait of the platform. Network: `adapter_state` (`AdapterControl`), `ipv4` (`Ipv4Interface`, `Ipv4Setting::from_state`), `ipv6` (`Ipv6Interface`, `Ipv6Setting::from_state`), `dns` for `dns-suffix`, `primary-dns-suffix` and `dns-search-list` (`DnsSuffixInterface`, `SystemDns`, validation of DNS names), `netbios` (`NetbiosInterface`), `interface_metric` (`InterfaceMetricInterface`), `routes` (`RouteTable`, list `RouteLedger`), `driver` for `driver-properties` (`DriverInterface`, `DriverProperty` with value range), `mac_address` (`MacAddressInterface`), `bindings` (`BindingsInterface`), `network_category` (`NetworkCategoryInterface`), `hosts` (`HostsFile`, block of netmorph via `rewrite`).

The tests run without admin rights, files with `tempfile` in a folder of their own.

## New setting type

1. Struct with `#[serde(rename_all = "camelCase", deny_unknown_fields)]`.
2. Variant in `SettingKind`. The short name is the variant name in kebab-case (`Ipv4` → `ipv4`) and stays fixed after release.
3. Branches in `SettingKind::name`, `context`, `describe`, `uses_adapter`, `validate`, `remove_secrets` ([Secrets](#secrets)), `stage` (mostly `Configure`, [network.md](network.md)), `phase` and `category` ([administration mode](service.md#administration-mode)). Context according to [architecture.md](architecture.md#execution-context-of-the-settings).
4. Branch in `SettingHandler::apply` of the context: `SystemSettings` (`crates/service/src/system.rs`) or `UserSettings` (`crates/platform/src/client.rs`). Adapter types via `adapter::apply_to_adapter`, those that switch the adapter via `apply_to_present_adapter` ([network.md](network.md)).
5. Capturing from the state: branch in `capture_with` (`crates/core/src/capture.rs`), reading in `StateReader` and `netmorph_platform::capture::LocalState`, adapter types in `adapter_kinds` or `driver_kinds`; otherwise `NotSupported` ([network.md](network.md)).
6. Increase `SCHEMA_VERSION`, extend the tables [Setting types](#setting-types) and [Schema versions](#schema-versions).

## Format change

Every change to the format increases the schema version, including a new setting type or a new optional property. If existing content has to be reshaped (renaming, splitting, change of type), a migration step from n to n+1 is added; otherwise reading only raises the version number.

1. Function `fn(&mut serde_json::Map<String, Value>) -> Result<(), String>` that reshapes the root in place; the caller sets `schemaVersion`.
2. Enter it as `Migration { from: <previous version>, apply }` in `MIGRATIONS` (`crates/core/src/format.rs`), increase `SCHEMA_VERSION`.
3. Test with a file in the old format.

Migration steps that have been shipped are not changed any more. Two open pull requests with the same schema version: [development.md](development.md#workflow).

## Limits

- After a downgrade, the older version does not load the profiles; the backup made before the migration holds the old state.
- No restore from a backup within netmorph.
- No encrypted export.
- One central file per computer, the same for all its users; changes arrive after up to 15 minutes.
- On another computer, an exported adapter assignment takes effect via MAC address and name or not at all; the subprofile then reports the missing adapter.

## Not chosen

| Approach | Reason |
|---|---|
| Central profiles from a web address | Needs certificates, sign-in and proxy of the computer in the service; a share or a copied file does without |
| Copying central profiles into `profiles.json` | Own and central profiles could not be told apart after a change of the file |
| `CRYPTPROTECT_LOCAL_MACHINE` for the encryption | Every user of the computer could decrypt a copy of the file |
| Encryption with a password | The service needs the profiles before anybody has signed in |
| Switch for the encryption in `settings.json` | The file is read leniently; a damaged one would switch the encryption off at the next save |
| One file per profile | Groups and order would need an index file; changes across several profiles would not be atomic |
| Setting types as trait objects registered at runtime (`typetag`) | The compiler checks an `enum` exhaustively; every place that handles all types shows up when a type is added |
| Keeping unknown types and properties and writing them back | New properties of known types would still be lost |
| Import as a sequence of `saveGroup`, `addProfiles`, `saveProfile` | Not atomic; an interruption would leave half an import |
| Asking about conflicts in the service | The service would keep the profiles locked as long as a dialog is open |
| Keeping the IDs of the file or detecting conflicts by ID | A second import or an import on the source computer would fail on IDs already taken; equal profiles have different IDs after export on another computer |

<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# CLAUDE.md

Guidance for Claude Code in this repository.

## Project

netmorph switches network profiles (IP, DNS, adapters, Wi-Fi, drives, proxy …) on Windows 11 24H2 and later. GPL-2.0-or-later.

- Planning only in the issues: work packages R-01 to R-48 with the label `rust`, milestones R0–R7. The acceptance criteria are the measure. Effort: S up to 2 days, M up to 1 week, L more.
- Network settings that are used often come first, convenience features last.

## Status

R-01 to R-25, R-29 to R-46 and R-48 are done. Open work is in the issues, details in the reference of the topic.

## Documentation

Read the reference of a topic before working on it. New behavior goes into the section of its topic, not into a file of its own.

| File | Contents |
|---|---|
| [architecture.md](docs/architecture.md) | Technology, license, crates, service and IPC, activation, log, execution context |
| [profile-store.md](docs/profile-store.md) | Profile format, setting types, migration, export and import |
| [network.md](docs/network.md) | Adapters, IPv4, IPv6, TCP/IP, driver, hosts, reading current settings |
| [workplace.md](docs/workplace.md) | Network drives, printer, proxy, scripts and programs |
| [wifi.md](docs/wifi.md) | Scan, Wi-Fi profiles, `wifi-connection`, options |
| [automation.md](docs/automation.md) | Conditions, engine, activation before sign-in |
| [user-interface.md](docs/user-interface.md) | Main window, profile tree, activation dialog, tray, icon |
| [tools.md](docs/tools.md) | Adapter details, console, network scanner, connections, Windows settings |
| [development.md](docs/development.md) | Commands, tests, workflow, CI, releases |
| [service.md](docs/service.md), [command-line.md](docs/command-line.md), [installer.md](docs/installer.md) | Operating the service, command line, setup |
| [deployment.md](docs/deployment.md) | Silent installation with profiles and settings, policies, group policy and Intune |

## Commands

In the root folder, complete in [development.md](docs/development.md#commands).

- `cargo build --workspace`, `cargo test --workspace` (one crate: `-p netmorph-core`, one test: `cargo test -p netmorph-core <name>`)
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo deny check`, `reuse lint`
- `cargo run -p netmorph-cli -- <command>`, `cargo run -p netmorph-app` (`-- --tray`, `-- --activate <profile> … [--notify | --silent]`)
- Setup (PowerShell 7): `.\scripts\Build-Installer.ps1`, smoke test elevated and without an installed service: `.\scripts\Test-Installer.ps1`
- Service for development (elevated): `target\debug\netmorph-service.exe install --allow-unprotected-location` ([service.md](docs/service.md#development)). It locks `target\debug`: run `sc stop netmorph` before `cargo build` or `cargo test` for the workspace.

External versions only in `[workspace.dependencies]` of the root `Cargo.toml`. `gpui-kit` is pinned exactly; an update is a pull request of its own ([GPUI](docs/architecture.md#gpui)). New crates go under `crates/` with `[lints] workspace = true` and package fields via `.workspace = true`. `Cargo.lock` is checked in, the CI builds with `--locked`. A new Rust version goes into `rust-toolchain.toml`, `rust-version` in `Cargo.toml` and the containers of the Linux jobs in `.github/workflows/ci.yml` at once.

## Structure

Eight crates, dependencies point downwards only ([crates](docs/architecture.md#crates)): `netmorph-i18n` (texts in German and English), `netmorph-core` (data model, profile store, activation engine, one module per setting type, no system access), `netmorph-protocol` (IPC messages), `netmorph-platform` (system access, per topic `src/<topic>.rs` with `src/windows/` and `src/unsupported.rs`), `netmorph-ui` (state and logic of the user interface, tested), `netmorph-service` (service), `netmorph-cli` (`netmorph`), `netmorph-app` (GPUI views, tray, background threads). `i18n`, `core`, `protocol` and `ui` carry `#![forbid(unsafe_code)]`.

Activation is described in [activation](docs/architecture.md#activation-sequence): steps with `Context::Service` run in the service through `SystemSettings`, steps with `Context::User` in the client through `UserSettings`.

`MainWindowState` in `netmorph-ui` holds the state and collects `Effect`s; the view passes them to background threads. The GPUI thread never waits for the pipe. Tray, menu and a second program start send `Input`s to the entity `Shell` (`crates/app/src/gui/shell.rs`). What is readable without administrator rights, the app and the command line read themselves through `netmorph-platform`.

### New setting type

1. `crates/core/src/<type>.rs`: data, `validate`, comparison and `apply` against a trait of the platform (pattern: `hosts.rs` with `HostsFile`, `setting::apply_changes`), tests with a fake.
2. Variant in `SettingKind` (`crates/core/src/setting.rs`) with arms in `name`, `context`, `describe`, `uses_adapter`, `validate`, `remove_secrets`, `stage`, `phase` and `category`.
3. `crates/platform/src/<type>.rs`, implementation in `src/windows/<type>.rs`, counterpart in `src/unsupported.rs`.
4. Arm in `SystemSettings` or `UserSettings`.
5. Reading the state in `crates/core/src/capture.rs`.
6. Form in `netmorph-ui` (`editor.rs`, `*_form.rs`), view under `crates/app/src/gui/main_view/`.
7. Raise `SCHEMA_VERSION`, section in the reference of the topic, row in the tables of `architecture.md` and `profile-store.md`.

## Tests

- Unit tests in the module, integration tests under `crates/<name>/tests/`.
- Tests that need administrator rights report themselves as skipped on stderr without them; a green run without elevation did not run them.
- Tests on IP, adapter state and driver change only the loopback adapter `netmorph-test` (`scripts/Install-TestAdapter.ps1`) and report themselves as skipped without it.
- Tests that change what belongs to the computer or the session run only with `NETMORPH_TEST_…=1` ([list](docs/development.md#system-tests)) and restore the previous state. No test changes the Wi-Fi connection.
- The types `test` and `test-user` exist only with the feature `test-kinds` (only in `[dev-dependencies]`). A `match` over `SettingKind` outside the tests needs an arm `other` with `#[allow(unreachable_patterns)]`.
- Never copy a system file under another name and start it; the virus scanner reports that.
- Clippy runs in the CI on Linux and Windows; locally on Windows it does not check `unsupported.rs`.

## Rules

- **SPDX header in every new file** (`SPDX-FileCopyrightText: 2026 Christopher Anders`, `SPDX-License-Identifier: GPL-2.0-or-later`), files without comments in `REUSE.toml`.
- **Where possible, no dependency without a use:** new crates only for functions that are needed, unused default features off ([dependencies](docs/development.md#dependencies)).
- **Dependencies only with a compatible license**, `cargo deny check` green. New licenses in `deny.toml` only after checking them against GPL-2.0-or-later; GPL-2.0-only is incompatible with Apache-2.0 (GPUI).
- **Platform neutral:** `core`, `protocol` and `ui` without system access and without `unsafe`. System access only in `netmorph-platform` and the programs, behind `#[cfg(windows)]`, every function with a counterpart in `unsupported.rs`. Workspace and tests run on Linux.
- **`unsafe` with a `// SAFETY:` comment.**
- **No internal infrastructure in the repository:** no computer names, IP addresses, credentials or domains of real networks in code, docs, issues or commit messages. Publisher and copyright holder is Christopher Anders.
- **Version numbers:** `PROTOCOL_VERSION` (`crates/protocol/src/lib.rs`) on every change to a message, `SCHEMA_VERSION` (`crates/core/src/format.rs`) on every change to the profile format. Reshaped content needs a `Migration` ([format change](docs/profile-store.md#format-change)).
- **Keep the docs current:** a work package describes its behavior in the reference of its topic and adds components, setting types and commands to `architecture.md`, `development.md` and `command-line.md`. In this file only "Status" changes and what applies to all.
- **Guard rails:** the user interface runs without administrator rights; the service makes the system changes over a named pipe with an ACL, accepts only messages from `netmorph-protocol` and runs no programs or scripts of the user; the only programs it starts are the Setup of an update and then the app in the session of its user. What belongs to the user profile (`HKCU`, credentials, drive letters, printers, proxy, scripts) runs in the user process. Shared resources (hosts file, routes, network drives, radios) are changed only in entries netmorph created; netmorph keeps a list per resource. Secrets live in the Credential Manager, never in plain text or an export (`SettingKind::remove_secrets`).
- **Texts in both languages:** what users see goes into `crates/i18n/locales/en.json` and `de.json` and is used with `tr!`, never as a literal in the code ([texts](docs/development.md#texts)).
- **Own implementation:** design features from their purpose. General interaction patterns are allowed ([boundaries](docs/user-interface.md#distinction)); layout, texts, icons, labels, colors and file formats of other programs are not. Other programs are not named in the repository.

## Workflow

Details in [development.md](docs/development.md#workflow).

- One issue, one branch from the current `main` (`<number>-<short-description>`), one pull request to `main` with `Closes #<number>`. Repository `netmorph-app/netmorph` on GitHub, CI with GitHub Actions ([CI](docs/development.md#ci)).
- Before every push run formatting, Clippy, tests, `cargo deny check` and `reuse lint` locally. Red is not pushed.
- `gh pr create --base main`, then `gh pr merge <PR> --auto --merge`: GitHub merges once the required checks are green. Continue with the next issue; if the CI fails, fix it on the same branch. Pull requests from forks only after a review.
- A change that users notice gets a line under "Unreleased" in `CHANGELOG.md`. Releases: tag `v<version>` ([releases](docs/development.md#releases)), only on request.
- If two open pull requests raise the same version number: merge them one after the other and raise it again in the second after the rebase.
- When a CI job is added or renamed, adjust the required checks in the same pull request ([branch protection](docs/development.md#branch-protection)).

## Language

Docs, issues, pull requests, code, identifiers, comments and commit messages in English. Comments and docs are sober and compact: no first person, no addressing the reader (no "we", "our", "you", "I"), no filler. Exception: the "Support" section of the README speaks in the author's voice and may address the reader.

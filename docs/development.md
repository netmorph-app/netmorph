<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Development

Technology, license and crates: [architecture.md](architecture.md#technology).

## Prerequisites

- Windows 11 24H2 or later, x64. On Linux, the platform-neutral parts build and test with rustup alone.
- [rustup](https://rustup.rs/) (`winget install Rustlang.Rustup`); it fetches the compiler version from [rust-toolchain.toml](../rust-toolchain.toml) by itself.
- Visual Studio Build Tools with "Desktop development with C++" (MSVC, Windows SDK), without the IDE. From the SDK, the build needs `fxc.exe` for the GPUI shaders (outside the default path via `GPUI_FXC_PATH`) and `rc.exe` for the icons.
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) (`cargo install --locked cargo-deny`) and [REUSE](https://reuse.software/) via [pipx](https://pipx.pypa.io/): `python -m pip install --user pipx`, `python -m pipx install "reuse[charset-normalizer]"`, `python -m pipx ensurepath`. Versions as in the [CI](#ci).

## Layout

| Path | Content |
|---|---|
| [Cargo.toml](../Cargo.toml) | Workspace: package metadata, versions of all external dependencies, lints, release profile |
| [rust-toolchain.toml](../rust-toolchain.toml) | Compiler version with rustfmt and Clippy |
| [.cargo/config.toml](../.cargo/config.toml) | Statically linked C runtime on Windows |
| `crates/*` | One crate per component ([architecture.md](architecture.md#crates)). Unit tests in the same module, integration tests under `crates/<name>/tests/` |
| `crates/i18n/locales/` | [Texts](#texts) in German and English |
| [deny.toml](../deny.toml), [REUSE.toml](../REUSE.toml) | Rules for cargo-deny; license information for files without a comment header |
| `LICENSE`, `LICENSES/` | License text GPL-2.0 |
| `assets/` | Icon: SVG templates and generated ICO and PNG files ([user-interface.md](user-interface.md#icon)) |
| `installer/` | Setup script and license notice ([installer.md](installer.md)) |
| `scripts/` | Scripts: test adapter, setup, license texts, icons, release notes |
| [CHANGELOG.md](../CHANGELOG.md) | Changes per version, text of the [releases](#releases) |
| [CONTRIBUTING.md](../CONTRIBUTING.md), [SECURITY.md](../SECURITY.md) | Contributions with sign-off, reporting vulnerabilities |
| [.github/workflows/ci.yml](../.github/workflows/ci.yml) | [CI](#ci) |
| [.github/dependabot.yml](../.github/dependabot.yml) | [Dependency updates](#dependency-updates) |

Versions of external dependencies are kept only in `[workspace.dependencies]`; the crates write `name.workspace = true` and add features at most. `Cargo.lock` is checked in, the CI builds with `--locked`.

### Dependencies

Where possible, no dependency without a use:

- A new crate only if its functions are needed and neither the standard library nor a crate already in use covers them. The pull request names the reason and the number of added packages.
- If default features pull in packages that are not used, the crate is entered with `default-features = false` and the features in use.
- A crate that GPUI also uses gets the version of GPUI, so that only one copy is built.
- A dependency or feature that is no longer used is removed in the same pull request as its last use.

Not worth it: own code in place of cryptography, and patched copies of GPUI, which would have to be adapted with every update. `Cargo.lock` also lists packages for other systems that are never built; packages in the Windows build: `cargo tree --workspace --target x86_64-pc-windows-msvc -e normal,build --prefix none`.

## Commands

In the repository root.

| Purpose | Command |
|---|---|
| Build, test | `cargo build --workspace`, `cargo test --workspace` |
| One crate, one test | `cargo test -p netmorph-core`, `cargo test -p netmorph-core version_has_three_numeric_parts` |
| Check formatting, apply | `cargo fmt --all -- --check`, `cargo fmt --all` |
| Clippy as in the CI | `cargo clippy --workspace --all-targets -- -D warnings` |
| Licenses of the dependencies, of the files | `cargo deny check`, `reuse lint` |
| Command line | `cargo run -p netmorph-cli -- <command>`, commands in [command-line.md](command-line.md) |
| User interface (Windows only) | `cargo run -p netmorph-app`, activation: `-- --activate <profile> [--notify \| --silent]` |
| Install the service (elevated) | `target\debug\netmorph-service.exe install --allow-unprotected-location` ([service.md](service.md#development)) |
| Release | `cargo build --workspace --release`, programs in `target/release/` |
| Setup (PowerShell 7) | `.\scripts\Build-Installer.ps1`, result in `artifacts/installer/` ([installer.md](installer.md#building-the-setup)) |
| Icons after changing a template (PowerShell 7, `cargo install resvg --locked`) | `.\scripts\Build-Icons.ps1`, check in the result in `assets/` |

### System tests

Tests that need admin rights check the rights first and otherwise report themselves as skipped on stderr. Tests on adapters change only the loopback adapter `netmorph-test` ([network.md](network.md#test-adapter)). Tests on resources of the computer or the session run only with an environment variable set to `=1` and restore the previous state:

| Variable | Changes | Test section |
|---|---|---|
| `NETMORPH_TEST_SYSTEM_DNS` | Primary DNS suffix and search list of the computer | [network.md](network.md#test-adapter) |
| `NETMORPH_TEST_SYSTEM_HOSTS` | Hosts file (admin rights) | [network.md](network.md#test-adapter) |
| `NETMORPH_TEST_NETWORK_DRIVES` | Network drives of the session, credentials | [workplace.md](workplace.md#tests-network-drives) |
| `NETMORPH_TEST_DEFAULT_PRINTER` | Default printer, management by Windows | [workplace.md](workplace.md#tests-default-printer) |
| `NETMORPH_TEST_PROXY` | Proxy of the user | [workplace.md](workplace.md#tests-proxy) |
| `NETMORPH_TEST_WINHTTP_PROXY` | WinHTTP proxy (admin rights) | [workplace.md](workplace.md#tests-proxy) |
| `NETMORPH_TEST_WIFI_SCAN` | Starts a scan | [wifi.md](wifi.md#tests) |
| `NETMORPH_TEST_WIFI_PROFILES` | Wi-Fi profiles of the user | [wifi.md](wifi.md#tests) |
| `NETMORPH_TEST_WIFI_RADIO` | Radios of the Wi-Fi adapters | [wifi.md](wifi.md#tests) |

## Code

- rustfmt with default settings. Clippy warnings are errors in the CI; lints are set in `[workspace.lints]`, each crate takes them over with `[lints] workspace = true`.
- `unsafe` only in `netmorph-platform` and the programs, where system calls require it, each block with a `// SAFETY:` justification.
- Code, comments, documentation and commit messages in English. Documentation is sober, without first person or addressing the reader.
- The setting types `test` and `test-user` exist only with the feature `test-kinds` of `netmorph-core` (only in `[dev-dependencies]`). A `match` over `SettingKind` outside the tests covers them with an `other` arm and `#[allow(unreachable_patterns)]`.

### Texts

Texts that users see are in `crates/i18n/locales/en.json` and `de.json`, never in the code ([languages](architecture.md#languages)).

- A new text gets the same key in both files: the section is the module or area, the name repeats the first words. Texts used in several places are in the section `common`. The files are sorted by key.
- Commands and arguments: the documentation in the code and the same text below `help-<program>` in `en.json`, the translation in `de.json`. The test `command_line_definition_is_valid` of the program names differences.
- `cargo test -p netmorph-i18n` names texts that no code uses.
- Constants cannot hold texts, because the language can change: a function takes their place.
- Tests run in English; `netmorph_i18n::with_language` and `scope` set another language.

## License information

Each new file starts with the SPDX information in the comment form of its language (Markdown: HTML comment, TOML and YAML: `#`):

```rust
// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later
```

Files without comments (such as `Cargo.lock`, images) go into [REUSE.toml](../REUSE.toml). A new dependency must pass `cargo deny check`; a license outside the list in [deny.toml](../deny.toml) is added only after checking its compatibility with GPL-2.0-or-later, in the same pull request with a justification.

## Workflow

1. Branch from the current `main`, named after the issue (`<number>-<short-description>`).
2. Before each push, locally: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `reuse lint`.
3. Tick off fulfilled acceptance criteria in the issue. A change that users notice gets a line under "Unreleased" in [CHANGELOG.md](../CHANGELOG.md).
4. Pull request to `main` with the [GitHub CLI](https://cli.github.com/): `gh pr create --base main --title "<title>" --body "Closes #<number>"`, then `gh pr merge <PR> --auto --merge`. GitHub merges it as soon as all [required checks](#branch-protection) are green or [skipped](#skipped-windows-jobs) and deletes the branch.
5. Continue with the next issue without waiting for the CI. If it fails, fix it on the same branch.

Pull requests from forks: [CONTRIBUTING.md](../CONTRIBUTING.md). Before the merge, the review also checks the sign-off of each commit; no job checks it. Auto-merge is switched on only after the review.

The docs name work packages by their identifier R-xx, not by issue numbers.

If two open pull requests raise the same version number (`PROTOCOL_VERSION` in `netmorph-protocol` on every change to a message, `SCHEMA_VERSION` in `netmorph-core` on every change to the profile format, [profile-store.md](profile-store.md#format-change)), merge them one after the other, rebase the second onto `main` and set its version again to one above `main`.

## CI

[.github/workflows/ci.yml](../.github/workflows/ci.yml) runs for pull requests, `main`, tags and manually (`workflow_dispatch`), not for a push without a pull request. A new run for the same ref cancels the running one. All runners are hosted by GitHub.

| Job | Runner | Content | Artifact (2 weeks) |
|---|---|---|---|
| `changes` | `ubuntu-latest` | Decides whether the [Windows jobs run](#skipped-windows-jobs) | – |
| `linux-check` | `ubuntu-latest`, container `rust` in the version from `rust-toolchain.toml` | Formatting, Clippy, tests | – |
| `linux-deny` | `ubuntu-latest`, container `rust` | `cargo deny check`, binary with verified SHA-256 checksum | – |
| `linux-reuse` | `ubuntu-latest` | `reuse lint` in a pinned version via `pipx` | – |
| `windows-check` | `windows-2025` | Create the test adapter, Clippy, tests | – |
| `windows-build` | `windows-2025` | Release build with build time and sizes, setup, [smoke test](installer.md#smoke-test) | The three programs with license texts, setup, on a smoke test failure its logs |
| `release` | `ubuntu-latest` | Only for a tag `v<version>`, after all other jobs: [draft release](#releases) | – |

- Clippy runs on both systems, because code behind `#[cfg(windows)]` is not compiled on Linux.
- The container `rust` is the official image from its mirror `public.ecr.aws/docker/library`: Docker Hub limits downloads without an account, and the runners of GitHub run into that limit (429).
- `linux-reuse` does not run in the image `fsfe/reuse`: it lacks the CA certificates, so `actions/checkout` fails over HTTPS. The Linux jobs also check out with `actions/checkout` inside the container; the runner mounts Node.js.
- The license notice in the setup names the repository of the run as the address of the source code, also in a fork.
- Runs of first-time contributors from forks wait for approval. They get a read-only token and no secrets.
- A new Rust version is set in three places at once: `rust-toolchain.toml`, `rust-version` in `Cargo.toml`, the container of the Linux jobs. The Windows jobs install it via rustup.

### Skipped Windows jobs

`windows-check` and `windows-build` are skipped if all changed files are Markdown files or `.github/dependabot.yml`; none of them is part of the build. If a Markdown file becomes part of it (`include_str!`, setup), the condition in the job `changes` changes with it.

- Pull request: all files of the pull request. `main`: all files since the last successful run on `main`, so a change whose run was canceled or failed is still checked.
- Tags, manual runs and a failed job `changes` run everything.

### Windows runner

`windows-2025`: Windows Server 2025, build 26100 like Windows 11 24H2, with C++ tools, Windows SDK, rustup, Git, PowerShell 7. No self-hosted runner: maintenance effort, and in a public repository code from foreign forks would run on it.

- A fresh VM with admin rights per job: tests that need admin rights run, and the smoke test never finds an installed service. `Build-Installer.ps1` downloads Inno Setup into the temp folder every time.
- `Swatinem/rust-cache` keeps the dependencies, also after a failed run, with a separate cache per job.
- The VM runs in Azure. Tests over all adapters must allow for unusual adapters, such as the virtual function of accelerated networking without IPv4 and IPv6. Tests over all processes: an exited process stays in the process list as long as another process holds a handle to it, and does not count as running when programs are stopped.

### Run times

| Job | Without cache (after a change to `Cargo.lock`) | With cache |
|---|---|---|
| `windows-check` | 13 min | 5 min |
| `windows-build` | 17 min | 8 min |
| Whole run | 31 min | 13.5 min |

Linux jobs run in parallel, 1 to 3 min each. Every pull request pays for two runs: its own and the run on `main` after the merge, which fills the cache.

The runners used are [free of charge](https://docs.github.com/en/billing/concepts/product-billing/github-actions) for public repositories.

### Branch protection

Set under Settings → Branches for `main`:

- Changes only through a pull request, without a required approval. Force pushes and deleting the branch are blocked. Administrators may bypass the rules.
- Required checks: `changes`, `linux-check`, `linux-deny`, `linux-reuse`, `windows-check`, `windows-build`. A job with `needs` counts as pending until it finishes, a skipped job as passed. `release` is not required, because it runs only for tags.
- The branch need not be up to date with `main` before the merge; otherwise every merge would start the CI of all other pull requests again.
- If a job is added or renamed, adjust the list in the same pull request. A required check that no job reports any more blocks every merge.

## Releases

[Releases](https://github.com/netmorph-app/netmorph/releases) contain the setup, its SHA-256 checksum and the [signature](#signing) of the checksum. GitHub adds the source code of the tag.

1. Pull request that raises `version` in `[workspace.package]` of the root `Cargo.toml` (with `Cargo.lock`) and renames "Unreleased" in [CHANGELOG.md](../CHANGELOG.md) to `[<version>] - <date>`, with a new empty section "Unreleased" above. Check beforehand: `scripts/release-notes.sh v<version>` prints the text of the release.
2. After the merge, tag the merge commit: `git tag v<version> && git push origin v<version>`. The CI runs everything again and creates a draft release. It fails if the tag does not match the version in `Cargo.toml` or the changelog has no section for it.
3. Sign the draft: `.\scripts\Sign-Release.ps1 <version>` ([signing](#signing)). A release published without the signature would be offered to installed versions, and they would refuse it.
4. Check the draft, install the setup from it once and publish it.

A version with a suffix such as `0.2.0-beta` becomes a prerelease. The updates of installed versions find a release through `releases/latest` and load the setup, the `.sha256` and the `.sha256.sig` file by name ([installer.md](installer.md#updates-through-the-service)): tag, file names and the form of the checksum file stay, and publishing a release offers it to every computer within a day. A published version is not replaced; a fix gets a new version, because setups are told apart only by their version ([installer.md](installer.md#overview)).

### Signing

Installed versions start the setup of an update only if its checksum is signed ([installer.md](installer.md#signature)).

- **Keys:** two Ed25519 keys, the private parts only in the password manager of the maintainer, which is the SSH agent as well. Neither the repository nor GitHub has them. The public parts are `RELEASE_KEYS` in `crates/core/src/update.rs`.
- **`scripts/Sign-Release.ps1`** (PowerShell 7, `gh` signed in): loads setup and checksum from the draft, checks that the tag is the same commit here and on GitHub and that the checksum fits, signs through the agent, which asks for consent, checks the signature and adds it to the draft as `netmorph-<version>-setup.exe.sha256.sig`. `-Reserve` takes the reserve key. A published release is refused.
- **Key lost:** sign with the reserve key and release a version with a new reserve. If both are lost, installed versions take no update any more; everybody has to run a setup by hand.
- **Key stolen:** release a version signed with the reserve key that no longer contains the stolen one. Versions installed before keep trusting it until they are updated.

## Dependency updates

[.github/dependabot.yml](../.github/dependabot.yml) checks crates and GitHub Actions on the first of each month. A change to `Cargo.lock` runs the Windows jobs without cache ([run times](#run-times)), so updates come bundled.

| Pull request | Content |
|---|---|
| Group `compatible` | Minor and patch versions of all crates, transitive ones in `Cargo.lock` included. |
| Group `gpui` | `gpui-kit` with gpui-component and `gpui-pre`, procedure in [GPUI](architecture.md#gpui) |
| One per crate | New major versions, below 1.0 also new minor versions |
| Group `security` | Crates with a vulnerability from the GitHub Advisory Database, at once, without cooldown |
| Group `actions` | All actions in the workflows |

- A new release waits 7 days (`cooldown`); security updates do not.
- Versioning strategy `auto`, the only alternative for `cargo` is `lockfile-only`, which leaves out new major versions. Whether a pull request raises the requirement in `Cargo.toml` or changes only `Cargo.lock` is decided by Dependabot.
- The pull requests carry the label `dependencies`, not `rust`.
- `windows` gets patch versions and security updates only (`ignore`). It stays at the version GPUI and `wmi` use, because another one adds a second copy with 12 packages. It is raised by hand once both use a newer version; if a group `gpui` pull request brings that, in the same pull request.
- A new minor version below 1.0 is incompatible for Cargo and gets a pull request of its own, like a major version. If a pull request needs changes to the code, they are made on its branch.
- Dependabot pull requests are merged like any other, once all required checks are green or skipped ([workflow](#workflow)). A new vulnerability also fails `cargo deny check` in every pull request until the security update is merged.
- Dependabot alerts and security updates are enabled under Settings → Code security.
- Not covered, raised by hand: the Rust version (three places at once, [CI](#ci)), the container `rust` of the Linux jobs, `cargo-deny` with its checksum and `reuse` in [ci.yml](../.github/workflows/ci.yml).

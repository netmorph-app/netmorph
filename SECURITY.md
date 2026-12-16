<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Security

## Reporting a vulnerability

Vulnerabilities are reported privately through [Report a vulnerability](https://github.com/netmorph-app/netmorph/security/advisories/new) under the "Security" tab, not in a public issue. A GitHub account is required.

A report helps most with the version (`netmorph --version`), the Windows version, the rights of the attacker, the steps and the effect.

The report stays private until a fixed version is released. The advisory then names the affected versions and, if wanted, the reporter. netmorph is maintained by one person in their spare time; there is no guaranteed response time and no bounty.

## Supported versions

Only the latest release gets security fixes.

## Scope

The service runs as LocalSystem and takes messages from programs without administrator rights, so the boundary between them matters most:

- rights beyond those of the caller through the named pipe, the profile file or the data folder of the service
- programs or scripts that run with rights of the service
- an update that the service installs without a valid signature
- passwords in plain text in profiles, exports, logs or backups
- changes by Setup or uninstalling that other users can exploit

Intended behavior: every user signed in to the computer may change and activate profiles, and a profile may run scripts and programs with the rights of the user who activates it ([architecture.md](docs/architecture.md), [workplace.md](docs/workplace.md)).

Vulnerabilities in a dependency belong to its own project; a report here makes sense if netmorph is affected.

<!--
SPDX-FileCopyrightText: 2026 Christopher Anders
SPDX-License-Identifier: GPL-2.0-or-later
-->

# Contributing

Bug reports, ideas and pull requests are welcome. Issues, pull requests, code and documentation are in English.

## Issues

- Bugs and ideas go into the [issues](https://github.com/netmorph-app/netmorph/issues), vulnerabilities into a [private report](SECURITY.md) instead.
- A bug report names the version (`netmorph --version`), the Windows version, the steps and the messages from `netmorph log`.
- Issues are public: computer names, addresses, user names and Wi-Fi names are removed from logs and screenshots first.

## Pull requests

1. For anything beyond a small fix, an issue comes first, so that the approach is settled before the work starts.
2. Fork, branch from the current `main`, named `<issue>-<short-description>`.
3. Setup of the computer, commands, tests and rules for the code: [development.md](docs/development.md). The behavior of each topic is described in its reference under [docs/](docs/), and a change updates it.
4. Before pushing, formatting, Clippy, tests, `cargo deny check` and `reuse lint` are green ([commands](docs/development.md#commands)).
5. A change that users notice gets a line under "Unreleased" in [CHANGELOG.md](CHANGELOG.md).
6. The pull request goes to `main` and names its issue with `Closes #<number>`. It is merged when all required checks are green and the review is done.

New files carry the [license header](docs/development.md#license-information), with the name of their author. New dependencies need a license compatible with GPL-2.0-or-later.

The rules on layout, texts and icons of other programs apply to contributions as well ([boundaries](docs/user-interface.md#distinction)).

## Developer Certificate of Origin

Contributions are licensed under GPL-2.0-or-later like the project; the copyright stays with their authors. There is no contributor license agreement. Instead, each commit carries a sign-off that confirms the [Developer Certificate of Origin 1.1](https://developercertificate.org/): the contributor wrote the change or has the right to submit it under this license.

```text
Signed-off-by: Name <address@example.com>
```

`git commit --signoff` adds the line from `user.name` and `user.email`. `git rebase --signoff main` adds it to the commits of a branch afterwards. The address may be the [noreply address](https://docs.github.com/en/account-and-profile/reference/email-addresses-reference#your-noreply-email-address) of GitHub.

The sign-off also covers code written with the help of AI tools: the contributor has checked it and answers for it.

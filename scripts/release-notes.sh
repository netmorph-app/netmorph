#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Christopher Anders
# SPDX-License-Identifier: GPL-2.0-or-later

# Prints the section of a version from CHANGELOG.md as the text of its release.
# Fails if the tag does not match the version in Cargo.toml or the section is
# missing or empty. Used by the CI, see docs/development.md#releases.
#
# Usage: scripts/release-notes.sh v<version>

set -euo pipefail
cd "$(dirname "$0")/.."

tag="${1:?usage: release-notes.sh v<version>}"
version="${tag#v}"

cargo_version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
if [ "$tag" != "v$cargo_version" ]; then
    echo "Tag $tag does not match version $cargo_version in Cargo.toml." >&2
    exit 1
fi

# From the heading of the version to the next heading of the same level.
notes=$(awk -v heading="## [$version]" '
    /^## / { inside = index($0, heading) == 1; next }
    inside
' CHANGELOG.md)
if [ -z "${notes//[[:space:]]/}" ]; then
    echo "CHANGELOG.md has no section for version $version." >&2
    exit 1
fi
echo "$notes"

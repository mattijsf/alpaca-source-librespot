#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Applies the local patches to the librespot submodule, skipping any already in its
# tree, as the Android build does before it runs cargo. See app/third_party/PATCHES.md.
set -eu
cd "$(dirname "$0")/../.."
tree=app/third_party/librespot
if [ ! -f "$tree/Cargo.toml" ]; then
    echo "patch: the submodule is not checked out. Run: git submodule update --init" >&2
    exit 1
fi
for patch in app/third_party/patches/*.patch; do
    if git -C "$tree" apply --reverse --check "$PWD/$patch" 2>/dev/null; then
        continue
    fi
    git -C "$tree" apply "$PWD/$patch"
    echo "patch: applied $(basename "$patch")"
done

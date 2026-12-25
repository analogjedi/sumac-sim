#!/bin/sh
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Build Sumac.xcframework, compile smoke/main.swift against it with swiftc and
# run the program. Exit status 0 means Swift got the right numbers, and that the
# build script left the source tree alone.
#
#   tools/apple/smoke.sh [OUTDIR]
#
# OUTDIR defaults to apple/ under the cargo target directory. macOS on Apple
# silicon only; elsewhere it says "skipped" and exits with 0.
set -eu

here=$(cd "$(dirname "$0")" && pwd -P)
repo=$(cd "$here/../.." && pwd -P)
if [ "$(uname -s)" != Darwin ]; then
    echo "skipped: $0 needs macOS and Xcode, and this is $(uname -s)"
    exit 0
fi

out=${1:-${CARGO_TARGET_DIR:-$repo/target}/apple}

# An OUTDIR inside the source tree is refused, and is not created on the way.
if "$here/build-xcframework.sh" "$here/refused" 2>/dev/null || [ -e "$here/refused" ]; then
    echo "$0: an output folder inside the source tree was accepted or created" >&2
    exit 1
fi

"$here/build-xcframework.sh" "$out"
out=$(cd "$out" && pwd -P)
slice=$out/Sumac.xcframework/macos-arm64
swiftc -O -I "$slice/Headers" -module-cache-path "$out/module-cache" \
    "$here/smoke/main.swift" "$slice/libsumac_capi.a" -o "$out/smoke"
"$out/smoke"

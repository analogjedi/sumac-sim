#!/bin/sh
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Package the C interface for Xcode: Sumac.xcframework, holding a static
# library, sumac.h and a module map, so that Swift can `import Sumac`.
#
#   tools/apple/build-xcframework.sh [--target TRIPLE]... [OUTDIR]
#
# TRIPLE is one of aarch64-apple-darwin (the default), aarch64-apple-ios,
# aarch64-apple-ios-sim and aarch64-apple-ios-macabi, the last three only where
# the Rust standard library for them is installed. Give --target once for each
# slice wanted. OUTDIR defaults to apple/ under the cargo target directory.
# Needs cargo and Xcode; away from macOS it says "skipped", makes nothing and
# exits with 0.
set -eu

usage() {
    echo "usage: $0 [--target TRIPLE]... [OUTDIR]" >&2
    exit 2
}

repo=$(cd "$(dirname "$0")/../.." && pwd -P)
targets=""
out=""
while [ $# -gt 0 ]; do
    case $1 in
        --target)
            [ $# -ge 2 ] || usage
            case $2 in
                aarch64-apple-darwin | aarch64-apple-ios | aarch64-apple-ios-sim | aarch64-apple-ios-macabi) ;;
                *) echo "$0: unknown target '$2'" >&2; usage ;;
            esac
            targets="$targets $2"
            shift 2
            ;;
        -h | --help) usage ;;
        -*) usage ;;
        *)
            [ -z "$out" ] || usage
            out=$1
            shift
            ;;
    esac
done
[ -n "$targets" ] || targets=aarch64-apple-darwin

if [ "$(uname -s)" != Darwin ]; then
    echo "skipped: $0 needs macOS and Xcode, and this is $(uname -s)"
    exit 0
fi

# Ask for every target before building any, so that a missing one costs nothing.
for t in $targets; do
    lib=$(rustc --print target-libdir --target "$t")
    if ! ls "$lib"/libstd-*.rlib >/dev/null 2>&1; then
        echo "$0: the Rust standard library for $t is not installed (nothing in $lib)" >&2
        exit 1
    fi
done

target_dir=${CARGO_TARGET_DIR:-$repo/target}
mkdir -p "$target_dir"
target_dir=$(cd "$target_dir" && pwd -P)
[ -n "$out" ] || out=$target_dir/apple

# Stop if a folder lies in the source tree and not in the target directory.
outside_source() {
    case $(cd "$1" && pwd -P)/ in
        "$target_dir"/*) ;;
        "$repo"/*) echo "$0: $out is inside the source tree" >&2; exit 1 ;;
    esac
}
# Ask the nearest folder that exists first, so that a refused OUTDIR is not
# created; then OUTDIR itself, which may have reached the tree through `..`.
near=$out
while [ ! -d "$near" ]; do
    near=$(dirname "$near")
done
outside_source "$near"
mkdir -p "$out"
outside_source "$out"
out=$(cd "$out" && pwd -P)

headers=$out/headers
mkdir -p "$headers"
cp "$repo/crates/sumac-capi/include/sumac.h" "$headers/"
cat >"$headers/module.modulemap" <<'MAP'
module Sumac {
    header "sumac.h"
    export *
}
MAP

for t in $targets; do
    (cd "$repo" && CARGO_TARGET_DIR=$target_dir cargo build --release -p sumac-capi --target "$t")
done

# xcodebuild refuses to overwrite.
rm -rf "$out/Sumac.xcframework"
# The paths may hold blanks, so they are collected as arguments, not in a string.
set --
for t in $targets; do
    set -- "$@" -library "$target_dir/$t/release/libsumac_capi.a" -headers "$headers"
done
xcodebuild -create-xcframework "$@" -output "$out/Sumac.xcframework"
echo "wrote $out/Sumac.xcframework"

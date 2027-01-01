#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
# Cargo omits the package name when the checkout directory is named btrack-studio.
# Both #version and #btrack-studio@version identify the same package.
id=$(scripts/cargo.sh pkgid --locked -p btrack-studio)
printf '%s\n' "${id##*[@#]}"

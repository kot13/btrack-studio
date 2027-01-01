#!/bin/bash
# Include notices and exact source links for the app's macOS dependencies.
set -euo pipefail
shopt -s nullglob nocaseglob
target=aarch64-apple-darwin
packages=$(scripts/cargo.sh tree --locked -p btrack-studio --target "$target" -e normal --prefix none --format '{p}' |
    awk '{print $1 " " $2}' | LC_ALL=C sort -u)
printf 'BTrack Studio — Rust dependencies\n\nSource code for each dependency is available at the corresponding link below.\nMPL-2.0: https://mozilla.org/MPL/2.0/\n'
scripts/cargo.sh metadata --format-version 1 --locked --filter-platform "$target" |
    jq -r --arg packages "$packages" '
        ($packages | split("\n") | INDEX(.)) as $deps |
        .packages[] | select(.source != null and $deps[.name + " v" + .version]) |
        [.name, .version, (.license // "See license file"), .manifest_path] | @tsv' |
    while IFS=$'\t' read -r name version license manifest; do
        printf '\n\n----- %s %s (%s) -----\nhttps://crates.io/crates/%s/%s\n' "$name" "$version" "$license" "$name" "$version"
        dir=${manifest%/*}
        for notice in "$dir"/{license*,licence*,copying*,notice*,unlicense*}; do
            if [[ -f "$notice" ]]; then
                printf '\n'
                cat "$notice"
            fi
        done
    done

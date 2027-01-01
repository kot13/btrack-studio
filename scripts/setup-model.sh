#!/bin/sh
# Fetch and verify the two pinned releases. No interpreter or ML tools required.
set -eu
cd "$(dirname "$0")/.."
if [ "$(uname -s)-$(uname -m)" != Darwin-arm64 ]; then
    echo "This runtime package targets macOS on Apple Silicon." >&2
    exit 1
fi
mkdir -p .models
work=$(mktemp -d .models/_download.XXXXXX)
trap 'rm -rf "$work"' EXIT
verify() {
    [ -f "$1" ] && [ "$(shasum -a 256 "$1" | cut -d ' ' -f1)" = "$2" ]
}
fetch() {
    curl --retry 3 -fLsS "$1" -o "$work/archive.tgz"
    verify "$work/archive.tgz" "$2" || { echo "Checksum mismatch for $1" >&2; exit 1; }
}
model_sha=66b35751d6dbba858b78195a5d7d930169fef115f42fcb484d76bab647cfd46f
if ! verify .models/4stems.onnx "$model_sha"; then
    shard=.models/4stems/model.data-00000-of-00001
    if ! verify "$shard" 3823e0ef50835cca3907c386dc9667a6a9af77b40a20c3ab845a8d6c9592255d; then
        fetch https://github.com/deezer/spleeter/releases/download/v1.4.0/4stems.tar.gz \
            3adb4a50ad4eb18c7c4d65fcf4cf2367a07d48408a5eb7d03cd20067429dfaa8
        tar -xzf "$work/archive.tgz" -C "$work" model.data-00000-of-00001
        shard="$work/model.data-00000-of-00001"
    fi
    scripts/cargo.sh run --locked -p spleeter-onnx -- "$shard" "$work/4stems.onnx"
    verify "$work/4stems.onnx" "$model_sha" || { echo "Unexpected 4stems ONNX model" >&2; exit 1; }
    mv "$work/4stems.onnx" .models/4stems.onnx
fi
runtime=onnxruntime-osx-arm64-1.24.2
lib=lib/libonnxruntime.1.24.2.dylib
runtime_sha=87df6f94dd559ea958748adc80fd4c46d91c52bc025771f513291d155539590a
if ! verify ".models/runtime/$lib" "$runtime_sha" || [ ! -f .models/runtime/LICENSE ] || [ ! -f .models/runtime/ThirdPartyNotices.txt ]; then
    fetch "https://github.com/microsoft/onnxruntime/releases/download/v1.24.2/$runtime.tgz" \
        0af4fa503e8ea285245b47ee42d0a7461b8156a81270857da0c1d4ecf858abde
    tar -xzf "$work/archive.tgz" -C "$work" "$runtime/$lib" "$runtime/LICENSE" "$runtime/ThirdPartyNotices.txt"
    verify "$work/$runtime/$lib" "$runtime_sha" || { echo "Unexpected runtime" >&2; exit 1; }
    mkdir -p .models/runtime/lib
    for entry in "$lib" LICENSE ThirdPartyNotices.txt; do
        mv "$work/$runtime/$entry" ".models/runtime/$entry"
    done
fi

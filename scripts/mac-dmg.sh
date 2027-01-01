#!/bin/bash
# Package a clean bundle, then validate the copy inside the compressed image.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(scripts/cargo.sh pkgid --locked -p btrack-studio)
version=${version##*@}
if [[ -n ${1:-} && $1 != "v$version" ]]; then
    echo "Expected tag v$version, got $1" >&2
    exit 1
fi
name="BTrack-Studio-$version-macos-arm64.dmg"
mkdir -p target/dist
work=$(mktemp -d "$PWD/target/dmg.XXXXXX")
mounted=false
cleanup() {
    if $mounted; then hdiutil detach "$work/mount" || return; fi
    rm -rf "$work"
}
trap cleanup EXIT
mkdir "$work/image" "$work/mount"
BTRACK_BUNDLE_DIR="$work/image" scripts/mac-app.sh --release
ln -s /Applications "$work/image/Applications"
hdiutil create -volname "BTrack Studio $version" -srcfolder "$work/image" \
    -fs HFS+ -format UDZO "$work/$name"
hdiutil verify "$work/$name"
hdiutil attach -readonly -nobrowse -mountpoint "$work/mount" "$work/$name"
mounted=true
app="$work/mount/BTrack Studio.app"
codesign --verify --deep --strict "$app"
if LC_ALL=C grep -aFq "$HOME/" "$app/Contents/MacOS/BTrack Studio" "$app/Contents/Resources/Licenses/Rust.txt"; then
    echo "Local home directory found in release files" >&2
    exit 1
fi
lipo "$app/Contents/MacOS/BTrack Studio" -verify_arch arm64
lipo "$app/Contents/Frameworks/libonnxruntime.dylib" -verify_arch arm64
[[ $(readlink "$work/mount/Applications") == /Applications ]]
[[ $(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist") == "$version" ]]
cmp .models/4stems.onnx "$app/Contents/Resources/4stems.onnx"
hdiutil detach -quiet "$work/mount"
mounted=false
mv "$work/$name" target/dist/
(cd target/dist && shasum -a 256 "$name" > "$name.sha256" && shasum -a 256 -c "$name.sha256")
echo "target/dist/$name"

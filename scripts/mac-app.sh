#!/bin/sh
# Bundle the CPU runtime and converted model for offline separation.
set -eu
cd "$(dirname "$0")/.."
case "${1:-}" in
    "") profile=debug ;;
    --release) profile=release ;;
    *) echo "Usage: scripts/mac-app.sh [--release]" >&2; exit 2 ;;
esac
version=$(scripts/cargo.sh pkgid --locked -p btrack-studio)
version=${version##*@}
sh scripts/setup-model.sh
if [ "$profile" = release ]; then
    export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
fi
scripts/cargo.sh build --locked -p btrack-studio "$@"
app="${BTRACK_BUNDLE_DIR:-target}/BTrack Studio.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources/Licenses"
cp assets/BTrack.icns "$app/Contents/Resources/"
cp .models/4stems.onnx "$app/Contents/Resources/4stems.onnx"
cp .models/runtime/LICENSE "$app/Contents/Resources/Licenses/ONNXRuntime.txt"
cp .models/runtime/ThirdPartyNotices.txt licenses/Spleeter.txt "$app/Contents/Resources/Licenses/"
if [ "$profile" = release ]; then
    bash scripts/mac-licenses.sh > "$app/Contents/Resources/Licenses/Rust.txt"
fi
library="$app/Contents/Frameworks/libonnxruntime.dylib"
cp .models/runtime/lib/libonnxruntime.1.24.2.dylib "$library.next"
codesign --force --sign - "$library.next"
mv "$library.next" "$library"
cp "target/$profile/btrack-studio" "$app/Contents/MacOS/BTrack Studio.next"
mv "$app/Contents/MacOS/BTrack Studio.next" "$app/Contents/MacOS/BTrack Studio"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>BTrack Studio</string>
<key>CFBundleDisplayName</key><string>BTrack Studio</string>
<key>CFBundleExecutable</key><string>BTrack Studio</string>
<key>CFBundleIdentifier</key><string>studio.btrack.desktop</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>CFBundleIconFile</key><string>BTrack.icns</string>
<key>CFBundleDocumentTypes</key>
<array>
  <dict>
    <key>CFBundleTypeName</key><string>WAV and MP3 Audio</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key><array>
      <string>com.microsoft.waveform-audio</string>
      <string>public.mp3</string>
    </array>
  </dict>
</array>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

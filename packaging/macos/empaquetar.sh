#!/usr/bin/env bash
# Arma IureFiles.app en un zip, con una firma local: sirve para probar, no para distribuir.
set -euo pipefail
cd "$(dirname "$0")/../.."
out="$(mkdir -p "${1:-dist}" && cd "${1:-dist}" && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
app="$work/IureFiles.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources" "$work/i.iconset"
cp target/release/iurefiles "$app/MacOS/"
cp LICENSE NOTICE "$app/Resources/"
for s in 16 32 128 256; do
    sips -z "$s" "$s" apps/iurefiles/assets/iurefiles-256.png --out "$work/i.iconset/icon_${s}x${s}.png" > /dev/null
done
iconutil -c icns "$work/i.iconset" -o "$app/Resources/iurefiles.icns"
cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>IureFiles</string>
<key>CFBundleIdentifier</key><string>com.iurefficient.iurefiles</string>
<key>CFBundleExecutable</key><string>iurefiles</string>
<key>CFBundleIconFile</key><string>iurefiles</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Info.plist"
codesign --force --sign - "$work/IureFiles.app"
ditto -c -k --keepParent "$work/IureFiles.app" "$out/IureFiles_${version}_macos-arm64.zip"

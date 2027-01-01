#!/usr/bin/env bash
# Arma IureFiles.app para Apple e Intel, en un .dmg y en el .app.tar.gz que instala iureapps:
#   packaging/macos/empaquetar.sh [carpeta]     (por omisión, dist)
# Antes: cargo build --release -p iurefiles --target aarch64-apple-darwin --target x86_64-apple-darwin
# Lleva solo una firma local, sin certificado: macOS pide permiso la primera vez que se abre.
# Los nombres son los que busca iureapps: no cambiarlos.
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p "${1:-dist}"
out="$(cd "${1:-dist}" && pwd)"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
name="$out/IureFiles_${version}_2-macos-universal"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/disco"
bundle="$work/disco/IureFiles.app"
app="$bundle/Contents"
mkdir -p "$app/MacOS" "$app/Resources" "$work/i.iconset"
lipo -create -output "$app/MacOS/iurefiles" target/{aarch64,x86_64}-apple-darwin/release/iurefiles
cp LICENSE NOTICE "$app/Resources/"
for s in 16 32 128 256 512; do
    for x in 1 2; do
        [ "$x" = 2 ] && at=@2x || at=
        sips -z $((s * x)) $((s * x)) packaging/macos/icono-1024.png --out "$work/i.iconset/icon_${s}x${s}$at.png" > /dev/null
    done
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
<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Info.plist"
codesign --force --sign - "$bundle"
COPYFILE_DISABLE=1 tar -C "$work/disco" -czf "$name.app.tar.gz" IureFiles.app
ln -s /Applications "$work/disco/Applications"
hdiutil create -quiet -volname IureFiles -srcfolder "$work/disco" -fs HFS+ -format UDZO -ov "$name.dmg"

# Como la deja iureapps, y como la deja el disco.
mkdir "$work/tar" "$work/mnt"
tar -xzf "$name.app.tar.gz" -C "$work/tar"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/mnt" "$name.dmg"
for d in "$work/tar" "$work/mnt"; do
    codesign --verify --deep --strict "$d/IureFiles.app"
    lipo "$d/IureFiles.app/Contents/MacOS/iurefiles" -verify_arch arm64 x86_64
    [ "$("$d/IureFiles.app/Contents/MacOS/iurefiles" --version)" = "iurefiles $version" ]
done
hdiutil detach -quiet "$work/mnt" -force
ls -l "$out"

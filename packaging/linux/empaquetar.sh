#!/bin/bash
# Arma los paquetes de Linux con el programa ya compilado (cargo build --release -p iurefiles):
#   packaging/linux/empaquetar.sh [carpeta]     (por omisión, dist)
# Necesita cargo-deb, cargo-generate-rpm, mksquashfs y curl.
# Los nombres son los que busca iureapps (Packaging::Tauri en su src/catalog.rs): no cambiarlos.
set -euo pipefail
cd "$(dirname "$0")/../.."
salida=${1:-dist}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
nombre=IureFiles_${version}_3-linux-x64
programa=target/release/iurefiles
icono=apps/iurefiles/assets/iurefiles-256.png

# Arranque de AppImage que no necesita libfuse2. Versión y suma fijas: va dentro de lo que se publica.
runtime_url=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
runtime_sha=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

[ "$("$programa" --version)" = "iurefiles $version" ] || {
    echo "$programa no es la versión $version: compila primero." >&2
    exit 1
}
mkdir -p "$salida"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

cargo deb -p iurefiles --no-build --no-strip --output "$salida/$nombre.deb"
cargo generate-rpm -p apps/iurefiles --output "$salida/$nombre.rpm"

# .tar.gz: el programa suelto con su instalador para el usuario.
suelto=$tmp/iurefiles-$version
mkdir "$suelto"
cp "$programa" "$icono" packaging/linux/{instalar.sh,iurefiles.desktop} LICENSE NOTICE "$suelto/"
tar -C "$tmp" --owner=0 --group=0 -czf "$salida/$nombre.tar.gz" "iurefiles-$version"

# AppImage: el arranque seguido de la carpeta comprimida.
app=$tmp/AppDir
install -Dm755 "$programa" "$app/usr/bin/iurefiles"
install -Dm644 packaging/linux/iurefiles.desktop "$app/usr/share/applications/iurefiles.desktop"
install -Dm644 "$icono" "$app/usr/share/icons/hicolor/256x256/apps/iurefiles.png"
install -Dm644 -t "$app/usr/share/doc/iurefiles" LICENSE NOTICE
ln -s usr/bin/iurefiles "$app/AppRun"
ln -s usr/share/applications/iurefiles.desktop "$app/iurefiles.desktop"
ln -s usr/share/icons/hicolor/256x256/apps/iurefiles.png "$app/iurefiles.png"
ln -s iurefiles.png "$app/.DirIcon"
curl -fsSL --retry 3 -o "$tmp/runtime" "$runtime_url"
echo "$runtime_sha  $tmp/runtime" | sha256sum --check --quiet
mksquashfs "$app" "$tmp/app.squashfs" -root-owned -noappend -comp zstd -quiet -no-progress
cat "$tmp/runtime" "$tmp/app.squashfs" > "$salida/$nombre.AppImage"
chmod +x "$salida/$nombre.AppImage"

ls -l "$salida"

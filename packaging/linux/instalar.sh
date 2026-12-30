#!/bin/sh
# Instala IureFiles para este usuario, sin permisos de administrador. Con --quitar, lo desinstala
# (el índice se borra desde la aplicación: Ajustes, «Borrar todo el índice»).
set -eu
aqui=$(cd "$(dirname "$0")" && pwd)
datos=${XDG_DATA_HOME:-$HOME/.local/share}
bin=$HOME/.local/bin/iurefiles
menu=$datos/applications/iurefiles.desktop
icono=$datos/icons/hicolor/256x256/apps/iurefiles.png

if [ "${1:-}" = --quitar ]; then
    rm -f "$bin" "$menu" "$icono"
    echo "IureFiles se desinstaló."
    exit
fi

# En el paquete todo está junto; en el repositorio, cada cosa en su lugar.
if [ -f "$aqui/iurefiles" ]; then
    programa=$aqui/iurefiles png=$aqui/iurefiles-256.png
else
    raiz=$aqui/../..
    programa=$raiz/target/release/iurefiles png=$raiz/apps/iurefiles/assets/iurefiles-256.png
fi
[ -f "$programa" ] || { echo "Falta compilar: cargo build --release -p iurefiles" >&2; exit 1; }

install -Dm755 "$programa" "$bin"
install -Dm644 "$png" "$icono"
mkdir -p "$(dirname "$menu")"
sed "s|^Exec=.*|Exec=\"$bin\"|" "$aqui/iurefiles.desktop" > "$menu"
echo "IureFiles quedó en $bin y en el menú de aplicaciones."

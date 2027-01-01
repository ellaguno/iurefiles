#!/usr/bin/env bash
# Arma el instalador de Windows con el programa ya compilado; en Git Bash, con NSIS:
#   packaging/windows/empaquetar.sh [carpeta]     (por omisión, dist)
# Sale sin firmar: Windows advierte al abrirlo. El nombre es el que busca iureapps: no cambiarlo.
set -euo pipefail
cd "$(dirname "$0")/../.."
salida=${1:-dist}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
mkdir -p "$salida"
nsis=$(command -v makensis || echo "/c/Program Files (x86)/NSIS/makensis.exe")
# Las opciones van con «-» y las rutas ya convertidas: Git Bash confundiría «/D» con una ruta.
ruta() { if command -v cygpath > /dev/null; then cygpath -aw "$1"; else realpath -m "$1"; fi; }
"$nsis" -V2 -WX -INPUTCHARSET UTF8 "-DVERSION=$version" "-DRAIZ=$(ruta .)" \
    "-DSALIDA=$(ruta "$salida/IureFiles_${version}_1-windows-x64.exe")" packaging/windows/iurefiles.nsi
ls -l "$salida"

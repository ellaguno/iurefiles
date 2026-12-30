#!/bin/bash
# Comprueba que se puede publicar una versión y escribe sus notas, sacadas de CHANGELOG.md:
#   packaging/notas.sh v0.1.0
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1#v}
actual=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
if [ "$version" != "$actual" ]; then
    echo "La versión pedida ($version) no es la de Cargo.toml ($actual)." >&2
    exit 1
fi
notas=$(awk -v v="$version" '/^## /{ dentro = ($2 == v); next } dentro' CHANGELOG.md)
if [ -z "${notas//[[:space:]]/}" ]; then
    echo "CHANGELOG.md no tiene notas para la $version (falta «## $version»)." >&2
    exit 1
fi
printf '%s\n' "$notas" | sed '/./,$!d'

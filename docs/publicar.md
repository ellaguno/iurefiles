# Publicar una versión

1. En un PR: sube `version` en `Cargo.toml`, ejecuta `cargo check` (actualiza `Cargo.lock`) y escribe
   en `CHANGELOG.md` la sección `## X.Y.Z`. Es el texto que verá la gente en iureapps.
2. Integra el PR en `main`.
3. En GitHub, *Actions › Release › Run workflow*, desde `main`, con `vX.Y.Z`. También vale subir la
   etiqueta `vX.Y.Z`.

El flujo comprueba la versión y sus notas, corre las pruebas en los tres sistemas, arma los paquetes y
los publica. Una versión publicada no se reemplaza: si algo salió mal, se publica la siguiente.

## Números

`0.MENOR.PARCHE` hasta que se considere estable: sube MENOR con funciones nuevas o si hay que rehacer
el índice, y PARCHE con correcciones.

## Archivos

| Archivo | Para |
|---|---|
| `IureFiles_X.Y.Z_1-windows-x64.exe` | Windows 10 u 11; se instala para el usuario, sin administrador |
| `IureFiles_X.Y.Z_2-macos-universal.dmg` | macOS 12 o posterior, con chip Apple o Intel |
| `IureFiles_X.Y.Z_2-macos-universal.app.tar.gz` | Lo mismo, para iureapps |
| `IureFiles_X.Y.Z_3-linux-x64.AppImage` | Cualquier Linux x64; el que instala iureapps |
| `IureFiles_X.Y.Z_3-linux-x64.deb` | Debian y Ubuntu |
| `IureFiles_X.Y.Z_3-linux-x64.rpm` | Fedora y openSUSE |
| `IureFiles_X.Y.Z_3-linux-x64.tar.gz` | Programa suelto con `instalar.sh` |
| `SHA256SUMS` | iureapps comprueba con él cada descarga |

iureapps encuentra los instaladores por el final del nombre (`-linux-x64.AppImage`, `-windows-x64.exe`, `-macos-universal.app.tar.gz`) y toma la última
release que no sea preliminar. Los paquetes se pueden armar en local:

```bash
cargo build --release -p iurefiles && packaging/linux/empaquetar.sh
```

Los de Windows y macOS usan `packaging/windows/empaquetar.sh` (con NSIS) y `packaging/macos/empaquetar.sh`. Cada
corrida de CI deja todos en su página, para probar antes de publicar.

## Sin firma

Los de Windows y macOS salen sin certificado: el sistema advierte la primera vez, y el README dice cómo seguir.
Al tener certificados se firma en esos dos guiones, antes de calcular `SHA256SUMS`; en macOS además hay que notarizar.

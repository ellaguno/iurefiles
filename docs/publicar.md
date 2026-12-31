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
| `IureFiles_X.Y.Z_3-linux-x64.AppImage` | Cualquier Linux x64; el que instala iureapps |
| `IureFiles_X.Y.Z_3-linux-x64.deb` | Debian y Ubuntu |
| `IureFiles_X.Y.Z_3-linux-x64.rpm` | Fedora y openSUSE |
| `IureFiles_X.Y.Z_3-linux-x64.tar.gz` | Programa suelto con `instalar.sh` |
| `SHA256SUMS` | iureapps comprueba con él cada descarga |

iureapps encuentra los instaladores por el final del nombre (`-linux-x64.AppImage`) y toma la última
release que no sea preliminar. Los paquetes se pueden armar en local:

```bash
cargo build --release -p iurefiles && packaging/linux/empaquetar.sh
```

Cada corrida de CI también deja un ejecutable de Windows y una app de macOS para probar. No van en las
releases hasta tener certificados con que firmarlos.

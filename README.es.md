# IureFiles

[English](README.md) · **Español**

Recorre tus carpetas, mira y reproduce lo que hay en ellas, y encuentra cualquier archivo por nombre, tipo,
fecha o contenido. También los ordena: etiquetar, ligar a clientes y proyectos, crear carpetas, renombrar, copiar,
mover y enviar a la papelera, **solo cuando lo pides y con deshacer**. Todo ocurre en tu equipo: ni el texto ni
los nombres salen de él.

![La ventana de IureFiles](docs/screenshots/1.png)

> **Versión temprana.** Lo más probado es Linux; los paquetes de Windows y macOS son más nuevos y aún no van firmados.

El plan completo está en [docs/plan.md](docs/plan.md); las mediciones, en [fase 3](docs/fase-3.md), [fase 2](docs/fase-2.md),
[fase 1](docs/fase-1.md) y [fase 0](docs/fase-0.md).

## Instalar en Linux

Desde [iureapps](https://github.com/ellaguno/iureapps), el lanzador de la suite, o con los paquetes de la
[última versión](https://github.com/ellaguno/iurefiles/releases/latest): `.AppImage`, `.deb`, `.rpm` o
`.tar.gz` (descomprime y ejecuta `./instalar.sh`). Los cambios están en [CHANGELOG.md](CHANGELOG.md). O compila:

```bash
cargo build --release -p iurefiles && packaging/linux/instalar.sh
```

Necesita un llavero (GNOME Keyring o KWallet) y, para el sonido, PipeWire, PulseAudio o ALSA (`pw-cat`, `pacat`
o `aplay`). `instalar.sh --quitar` desinstala lo que puso `instalar.sh`.

## Instalar en Windows y macOS

También desde iureapps o la [última versión](https://github.com/ellaguno/iurefiles/releases/latest). **Todavía no van
firmados**, así que el sistema advierte la primera vez:

- **Windows 10 u 11** (`…windows-x64.exe`): si aparece SmartScreen, elige *Más información* y *Ejecutar de todas
  formas*. Se instala para tu usuario, sin permisos de administrador.
- **macOS 12 o posterior**, con chip Apple o Intel (`…macos-universal.dmg`): arrastra IureFiles a Aplicaciones y
  ábrelo; cuando macOS lo bloquee, ve a *Ajustes del Sistema › Privacidad y seguridad* y elige *Abrir de todos modos*.

El `SHA256SUMS` de cada versión sirve para comprobar lo que descargaste.

## Teclado

Se escribe directamente; las flechas recorren los resultados y Enter abre. Ctrl+K muestra todos los
comandos con sus atajos.

Al entrar a una carpeta se ve su contenido, y lo que se escribe se busca dentro de ella. Alt con las flechas
va atrás, adelante y arriba; Ctrl+H muestra lo oculto.

| Tecla | Qué hace |
|---|---|
| Ctrl+Mayús+N | Carpeta nueva |
| F2 | Renombrar |
| Ctrl+C, Ctrl+X, Ctrl+V | Copiar, cortar y pegar, también con otras aplicaciones |
| Supr | Enviar a la papelera; nada se borra |
| Ctrl+Z | Deshacer |
| Ctrl+T | Etiquetar o ligar |
| Ctrl+S | Guardar la búsqueda |
| Ctrl o Mayús con clic, Ctrl+A | Elegir varios |

Si ya hay algo con ese nombre, pregunta. Lo que se reemplaza va a la papelera.

## Etiquetas, clientes, proyectos y contactos

Se guardan cifrados junto al índice, nunca dentro de tus archivos, y **siguen al archivo** cuando cambia de nombre
o de lugar, aunque sea fuera de IureFiles. Si no es seguro cuál archivo es, pregunta en vez de adivinar. Se exportan
a JSON (respaldo completo, que se puede importar) o a CSV; el archivo exportado no va cifrado.

Las **sugerencias** proponen de quién es cada archivo y dicen por qué: su RFC está en el texto, está en una carpeta con
su nombre, los demás de su carpeta ya lo son. Pon en cada cliente, proyecto o contacto los datos con que se reconoce y
acéptalas de una en una o en bloque. Nada se liga solo y todo se calcula en tu equipo.

Una **regla por carpeta** liga sola lo que llegue a ella: liga la carpeta a su cliente y marca «También lo que llegue
después».

Si usas **Iurefficient**, trae de ahí tus clientes, contactos y proyectos: se enciende en los ajustes y usa la sesión de
tus otras apps de la suite. Es lo único que se conecta a internet, y de tus archivos no envía nada.

## Reuniones

Con IureTranscribe instalado, tus reuniones salen en la barra lateral: la grabación con su minuta, su resumen y su
transcripción. Se busca en lo que se dijo, y un clic en una frase la toca desde ahí.

## Anexos del correo

Con IureDesk instalado, los archivos que te mandaron se buscan por nombre, contenido, remitente o asunto, con vista
previa. Se abren, se ve su correo o se guardan en una carpeta; si ya tienes ese archivo, dice dónde.

Está **apagado por omisión** y se enciende buzón por buzón. Solo cuentan los mensajes que IureDesk ya descargó, su
texto se guarda cifrado en un índice aparte que los asistentes de IA no ven, y apagar un buzón lo borra.

En la próxima versión, IureDesk también podrá mostrar junto a cada correo los archivos que ligaste a esa persona, con
un permiso aparte.

## Asistentes de IA (MCP)

Un asistente puede buscar en tus archivos y leer su texto, si se lo permites en Ajustes › Asistentes de IA. Está
**apagado por omisión**, el permiso es carpeta por carpeta y de solo lectura, y queda un registro de lo consultado.
IureFiles no envía nada a ningún lado, pero **un asistente que trabaja en la nube sí recibe lo que lee**.

```json
{ "mcpServers": { "iurefiles": { "command": "iurefiles", "args": ["--mcp"] } } }
```

## Aspecto

En Ajustes se eligen la letra y su tamaño, el color de acento, los de la barra lateral, la barra de título, la
lista y la vista previa, o una de las combinaciones hechas.

## Línea de comandos

`iurefiles-cli` sirve para medir. Usa su propio índice, **sin cifrar**: solo con carpetas de prueba.

```bash
cargo run --release -p iurefiles-cli -- indexar ~/carpeta-de-prueba
```

```bash
cargo run --release -p iurefiles-cli -- buscar contrato '"por escrito"' tipo:pdf carpeta:acme -borrador
```

- **Operadores:** `tipo:`, `nombre:`, `carpeta:`, `contenido:`, `antes:`, `despues:`, `tamaño:`,
  `estado:`, `etiqueta:`, `cliente:`, `proyecto:`, `contacto:` y `sin:` (`sin:vinculo`, `sin:cliente`…); comillas
  para frases y `-` para excluir. No importan acentos ni mayúsculas.
- **Con palabras:** `todos los archivos midi`, `videos de ayer`, `*.mid`, `tamaño:>100mb`.
- **`informe`** da cifras sin nombres de archivos, para poder compartirlas. `informe --fallos` sí los muestra.
- **`indexar --iureocr <programa>`** reconoce los PDF escaneados con [IureOCR](https://github.com/ellaguno/iureocr),
  sin crear archivos junto a ellos. Necesita una versión **posterior a la 0.6.2**. Va al final, toma segundos por
  página y se puede interrumpir: la siguiente vez sigue con los archivos que falten.
  - `--imagenes` incluye fotos e imágenes sueltas.
  - `--paginas <n>` cambia el máximo por archivo (100).
- **`.iurefilesignore`** excluye archivos, con la sintaxis de `.gitignore`.

Lee PDF, Word, Excel, PowerPoint, OpenDocument, HTML y texto. De lo demás indexa el nombre. Las unidades
de red y los archivos que solo están en la nube se indexan por nombre, sin descargarlos.

## Organización

| Crate | Qué hace |
|---|---|
| `model` | Tipos comunes |
| `scan` | Recorre carpetas y decide qué no entra |
| `extract` | Saca el texto y prepara lo que se ve, en procesos separados con límite de tiempo y memoria |
| `media` | Reproduce audio y video, también en procesos separados |
| `crypt` | Cifrado del índice |
| `store` | Índice (redb y tantivy), búsqueda, etiquetas y vínculos |
| `ops` | Lo único que cambia archivos: carpeta nueva, renombrar, copiar, mover, papelera y deshacer |
| `engine` | Indexación continua, vigilancia, vínculos que siguen a su archivo, repetidos y miniaturas |
| `mcp` | Búsqueda de solo lectura para asistentes |
| `ui` | La ventana |
| `iurefiles` | La aplicación |
| `iurefiles-cli` | Línea de comandos para medir |

## Licencia

Apache-2.0. Ver [NOTICE](NOTICE).

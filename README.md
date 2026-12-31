# IureFiles

Recorre tus carpetas, mira y reproduce lo que hay en ellas, y encuentra cualquier archivo por nombre, tipo,
fecha o contenido. También los ordena: crear carpetas, renombrar, copiar, mover y enviar a la papelera, **solo
cuando lo pides y con deshacer**. Todo ocurre en tu equipo: ni el texto ni los nombres salen de él.

> **Fase 1.** Ya tiene ventana y el índice se guarda cifrado, pero es una versión temprana. Linux primero.

El plan completo está en [docs/plan.md](docs/plan.md); las mediciones, en [docs/fase-1.md](docs/fase-1.md) y
[docs/fase-0.md](docs/fase-0.md).

## Instalar en Linux

Desde [iureapps](https://github.com/ellaguno/iureapps), el lanzador de la suite, o con los paquetes de la
[última versión](https://github.com/ellaguno/iurefiles/releases/latest): `.AppImage`, `.deb`, `.rpm` o
`.tar.gz` (descomprime y ejecuta `./instalar.sh`). Los cambios están en [CHANGELOG.md](CHANGELOG.md). O compila:

```bash
cargo build --release -p iurefiles && packaging/linux/instalar.sh
```

Necesita un llavero (GNOME Keyring o KWallet) y, para el sonido, PipeWire, PulseAudio o ALSA (`pw-cat`, `pacat`
o `aplay`). `instalar.sh --quitar` desinstala lo que puso `instalar.sh`.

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
| Ctrl o Mayús con clic, Ctrl+A | Elegir varios |

Si ya hay algo con ese nombre, pregunta. Lo que se reemplaza va a la papelera.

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

- **Operadores:** `tipo:`, `nombre:`, `carpeta:`, `contenido:`, `antes:`, `despues:`, `tamaño:` y `estado:`; comillas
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
| `store` | Índice (redb y tantivy) y búsqueda |
| `ops` | Lo único que cambia archivos: carpeta nueva, renombrar, copiar, mover, papelera y deshacer |
| `engine` | Indexación continua, vigilancia, búsqueda y miniaturas en segundo plano |
| `ui` | La ventana |
| `iurefiles` | La aplicación |
| `iurefiles-cli` | Línea de comandos para medir |

## Licencia

Apache-2.0. Ver [NOTICE](NOTICE).

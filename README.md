# IureFiles

Encuentra cualquier archivo de tus carpetas por nombre, tipo, fecha o contenido, **sin moverlo ni
modificarlo**. Todo ocurre en tu equipo: ni el texto ni los nombres salen de él.

> **Fase 0: prototipo de línea de comandos.** El índice guarda el texto de los documentos **sin
> cifrar**. Úsalo solo con una carpeta de prueba o que no sea confidencial, y borra el índice al terminar.

El plan completo está en [docs/plan.md](docs/plan.md) y las mediciones en [docs/fase-0.md](docs/fase-0.md).

## Uso

```bash
cargo build --release
```

```bash
target/release/iurefiles-cli indexar ~/carpeta-de-prueba
```

```bash
target/release/iurefiles-cli buscar contrato '"por escrito"' tipo:pdf carpeta:acme -borrador
```

```bash
target/release/iurefiles-cli informe
```

```bash
target/release/iurefiles-cli borrar --si
```

- **Operadores:** `tipo:`, `nombre:`, `carpeta:`, `contenido:`, `antes:`, `despues:` y `estado:`; comillas
  para frases y `-` para excluir. No importan acentos ni mayúsculas.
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
| `extract` | Saca el texto, en procesos separados con límite de tiempo y memoria |
| `store` | Índice (redb y tantivy) y búsqueda |
| `iurefiles-cli` | El programa |

## Licencia

Apache-2.0. Ver [NOTICE](NOTICE).

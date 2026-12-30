# Fase 0: resultados

Medido el 2026-12-30 en un contenedor Linux de 4 núcleos, con 4 lectores. **Falta repetirlo con una
carpeta real**: todo lo de abajo es material público o generado.

## Criterios

| Criterio del plan | Resultado | ¿Cumple? |
|---|---|---|
| Texto de ≥ 95 % de los PDF con texto | 718 de 724 (99.2 %) | Sí |
| Texto de ≥ 95 % de Word, Excel y PowerPoint sin contraseña | Entre los que no están dañados, todos | Sí |
| Respuesta < 100 ms con 100 000 archivos | mediana 8 ms, máximo 18 ms (55 búsquedas) | Sí |
| Índice < 15 % de lo indexado | 9.9 % en la mezcla; **21 % en leyes en PDF; 113 % en notas `.txt`** | Depende |
| Ningún archivo detiene el proceso | 3 778 archivos, muchos dañados a propósito; ninguno | Sí |

«Leído» significa que se obtuvo texto, no que sea perfecto; la calidad está más abajo.

**Tamaño del índice.** Depende de cuánto texto hay por megabyte, no de cuántos archivos. Lo que más ocupa
es la copia del texto que se guarda para mostrar fragmentos (algo más de la mitad del índice en la prueba de 100 000).
Quitarla lo reduciría mucho, a cambio de releer el archivo para cada fragmento. Conviene decidirlo con
las cifras de una carpeta real.

**Dañados.** Fallaron 45 de 2 242 archivos leídos: 6 PDF, de los que poppler tampoco saca texto, y 39 de
Office truncados, vacíos o alterados a propósito para probar otros programas.

## Conjuntos

| Conjunto | Contenido |
|---|---|
| Mezcla | 1 136 PDF de prueba de pdf.js y los de Office de Apache POI, python-docx y python-pptx |
| Documentos | Constitución, Código Civil Federal, Ley Federal del Trabajo, BOE y dos artículos |
| Cien mil | 100 000 `.txt` generados con párrafos de esas leyes (364 MB) |

## Velocidad

| | Mezcla | Cien mil |
|---|---|---|
| Nombres (ya se puede buscar) | 0.1 s | 3.1 s |
| Contenido | 25.8 s | 11.8 s |
| Volver a indexar sin cambios | | 0.6 s |

Un solo PDF, `perf_text_labels.pdf`, tomó casi todo el tiempo de la mezcla (24.7 s); el límite es 30 s por archivo.

Matar el programa a media indexación y volver a correrlo dejó el mismo índice, sin releer lo ya hecho. En la
mezcla, los originales conservaron contenido y fecha; una prueba automática lo repite en cada cambio.

## Calidad del texto

Palabras de la referencia que aparecen en nuestro texto, en archivos con al menos 10 palabras.

| Tipo | Referencia | Comparados | Con ≥ 95 % | Palabras |
|---|---|---|---|---|
| Word | LibreOffice | 79 | 92.4 % | 99.8 % |
| Excel (textos distintos) | openpyxl | 103 | 100 % | 100 % |
| PowerPoint | python-pptx | 52 | 100 % | 100 % |
| PDF de pdf.js | poppler | 226 | 87.2 % | 94.2 % |

En Word revisamos 5 de los 6 que no llegan: LibreOffice agrega la numeración de las listas y el texto borrado
con control de cambios, o repite contenido. No encontramos texto perdido.

El conjunto de pdf.js reúne casos difíciles. En los seis documentos reales la coincidencia fue de 99.7 a 100 %.

## Las dos vías para PDF

IureOCR 0.6.2 publicado, llamado por `--mcp`.

| | Interno (PdfCraft) | IureOCR (PDFium) |
|---|---|---|
| Documentos reales | 99.7–100 % | 99.1–100 % |
| pdf.js con ≥ 95 % | 197 de 226 | 173 de 226 |
| Las 6 leyes y artículos, 2 lectores | 4.3 s | 28.3 s |
| Los 1 136 de pdf.js, 4 lectores | 25.9 s | 1.6 s |

**Recomendación:** motor interno por omisión. Usar IureOCR cuando el interno no encuentra texto apenas
suma 1 archivo de 226, así que como respaldo de texto no se justifica. Su lugar es el **OCR de
escaneados**, que el motor interno no hace. Para repetir la comparación: `--iureocr <programa> --pdf-con-iureocr`.

### Qué necesitaba IureOCR para eso

Hecho en IureOCR el 2026-12-30, todavía sin publicar:

1. **OCR que solo devuelve texto.** La herramienta nueva `ocr_text` no crea archivos. `ocr_file` siempre
   escribe junto al original, y IureFiles no puede hacerlo en las carpetas del usuario.
2. **`extract_text` más rápido en documentos largos.** Cada llamada extraía todas las páginas hasta el final y
   descartaba las que no cabían.
3. **Guiones de fin de renglón.** PDFium los marca con U+0002. Ahora se une la palabra partida y se
   conserva el guion de los compuestos.

## OCR de escaneados

`indexar --iureocr <programa>` agrega una tercera pasada, de lo más reciente a lo más antiguo:

- **Qué entra:** los PDF en los que más de la mitad de las páginas tiene menos de 100 letras, para incluir los
  que solo llevan un sello o un folio. Con `--imagenes`, también las imágenes sueltas.
- **Qué no entra:** un PDF con mayoría de páginas de texto y algunos anexos escaneados. Esos anexos siguen sin
  encontrarse.
- **Si falla,** el archivo conserva lo que ya se sabía de él y no se reintenta mientras no cambie.
- **Interrumpirlo** conserva los archivos terminados; el que iba a la mitad se empieza de nuevo.

Probado en Linux con la versión de IureOCR todavía sin publicar: 4 archivos y 8 páginas en 25.1 s (3.1 s por página), todos
con texto y los originales intactos. A ese ritmo, 1 000 páginas toman cerca de una hora.

**Hilos de Tesseract.** IureOCR le daba 4 por página y no ganaba nada: 2.8 s por página, contra 2.1 s con uno. Con el
equipo ocupado, 4 hilos no terminaron una página en 20 s; uno tomó 3.8 s. La versión nueva usa uno.

**Se puede acelerar.** Con un hilo por página cabe reconocer varias a la vez: 4 páginas en 4 procesos tomaron 3.0 s, contra
unos 9 s una tras otra. Es una sola medición y no está aplicado.

## Cambio respecto al plan

El plan proponía `craft-docx`, `craft-xlsx` y `craft-pptx`. El prototipo lee Word, Excel, PowerPoint y OpenDocument
con un lector propio (`zip` y `quick-xml`), porque solo hace falta el texto y así la memoria queda acotada. Los de
craft-libs siguen siendo candidatos para `.doc`, `.xls` y `.ppt` antiguos.

## Qué no se midió

- Una carpeta real de trabajo, ni discos mecánicos.
- La primera búsqueda con el índice fuera de la memoria del sistema.
- Windows y macOS, más allá de lo que corra la integración continua.
- Escaneados reales: los de prueba se generaron a partir de documentos limpios, sin manchas, torceduras ni letra a mano.

# Qué se puede ver de cada archivo

Análisis del 2026-12-31: qué muestra la vista previa, con qué lo hace y qué convendría agregar. Vale para
todos: lo lee el proceso separado, sin red ni permiso de escribir, con 3 GB de memoria y 20 segundos a lo más.
Nada se extrae al disco.

## Lo que ya se ve

| Archivo | Qué se muestra |
|---|---|
| PDF, Word, Excel, CSV, PowerPoint, Markdown, código, texto | Su contenido (desde la 0.2.0) |
| JPG, PNG, GIF, WebP, TIFF, BMP, AVIF, HEIC | La imagen |
| **SVG, SVGZ** | La imagen, no el texto. Sin abrir archivos ni direcciones que mencione |
| **ICO, ICNS, TGA, QOI, HDR, PNM** | La imagen |
| **PSD** | La imagen combinada que guarda Photoshop |
| **RAW de cámara** (CR2, NEF, ARW, DNG…) | El JPEG que la cámara deja dentro; no se revela |
| **AI** | Su PDF interno, si se guardó con él |
| **Tipos de letra** (TTF, OTF, TTC) | Una muestra con ñ y acentos |
| **MIDI** | Las notas dibujadas, duración, tempo, compás y pistas. No suena (ver abajo) |
| **IURP** | Barras del plan, avance, ruta crítica, fechas y recursos. No necesita IureProject |
| **MPP, MPT, MPX** | Lo mismo, **si IureProject está instalado**: lo convierte `iureproject-cli` |
| **ZIP, 7z, RAR, TAR y sus variantes** | Los archivos de dentro, con su tamaño, como árbol |
| **DEB** | Nombre, versión, descripción, requisitos, icono y contenido |
| **RPM** | Nombre, versión, licencia, descripción y contenido |
| **ISO** | Un CD, el nombre del volumen, si arranca un equipo y el contenido |
| **EXE, DLL** | Nombre, versión, fabricante, arquitectura e icono |
| **AppImage, MSI, DMG, Snap, Flatpak, discos virtuales** | Qué es, con su icono. Sin contenido todavía |
| **APK, JAR, MSIX, IPA** | Qué es y su contenido |
| **Blender** | La miniatura que guarda Blender, versión y cuántos objetos, mallas y materiales tiene |
| **STL, OBJ, PLY, GLB, 3MF** | El modelo dibujado, triángulos y medidas |
| **EPUB, CBZ** | La portada; del EPUB también título y autor |
| **Krita, OpenRaster, Sketch, Pages, Numbers, Keynote, FreeCAD, Visio** | La vista que guardan dentro, si la hay |

En negritas, lo nuevo. Lo desconocido se sigue mostrando como texto si lo es, o con el aviso de que es binario.

## Blender

Abrir la miniatura no cuesta: se leen los primeros bytes, mida lo que mida el archivo. Dibujar la escena sí puede
tardar, así que **nunca es automático**: hay un botón «Dibujar con Blender», solo si está instalado.

- Un cuadro de 800 × 600 con Workbench: sin luces, materiales ni efectos, y con las subdivisiones al mínimo.
- Se detiene al minuto, si pasa de 4 GB de memoria (en Linux) o si se elige otro archivo.
- No se ejecutan los guiones del archivo ni se usa la configuración del usuario.
- Con una escena de 14 objetos tomó 1.5 s sin tarjeta gráfica. **No se ha medido con una escena pesada.**

Blender no corre en el encierro del proceso lector: es otro programa, con los permisos del usuario.

## ¿Sculta o Bob para 3D?

No sirven para esto. Los dos **crean** piezas a partir de un guion de texto; ninguno anuncia que abra un `.blend`.

| Opción | Qué es | Conclusión |
|---|---|---|
| [Sculta](https://www.opensourcealternatives.to/item/sculta) | CAD por guiones; GPL-3.0, y MIT la biblioteca de npm | Podría dibujar sus propios guiones, nada más |
| [Bob](https://raw.githubusercontent.com/Bndrwe/bob/main/README.md) | Motor para que agentes de IA modelen, MIT | Igual |
| Dibujo propio (ya está) | STL, OBJ, PLY, GLB y 3MF, sin instalar nada | Cubre lo más común |
| [F3D](https://github.com/f3d-app/f3d) | Visor de línea de comandos, BSD-3 | **El que conviene** para STEP, IGES, FBX, USD y Alembic |
| Blender | GPL, varios cientos de MB | Solo si ya está; no conviene bajarlo para una vista previa |

Recomendación: si se quieren esos formatos, ofrecer F3D como complemento opcional. Bajar binarios pide decidir de
dónde, comprobar su suma y mantenerlos al día, y hoy IureFiles no usa la red. iureApps ya hace eso y sería su lugar.

## Mapa de tamaños

Es la tercera vista (Ctrl+3), como WinDirStat o GrandPerspective: cada archivo es un rectángulo tan grande como lo
que ocupa, del color de su tipo. Se agrupa por carpeta o por tipo; un clic en una carpeta entra en ella, y uno en
un tipo deja solo ese. Usa la misma búsqueda: `despues:2026 tipo:video` también se puede ver como mapa.

- Sale del índice, así que es inmediato, pero **solo cuenta las carpetas indexadas** y no lo que se excluye.
- Suma el tamaño de los archivos, no los bloques del disco: un archivo con huecos cuenta completo.
- Lo que no se alcanzaría a ver se junta en «archivos pequeños».
- Siguiente paso posible: recorrer cualquier carpeta o el disco entero al momento, con lo oculto y el espacio libre.

## Páginas HTML

Hoy se ve su texto. Para verlas como página no hace falta un navegador, basta con un motor que las dibuje:

| | Blitz 0.3.0-beta.8 | Servo 0.9 |
|---|---|---|
| Qué es | HTML y CSS a imagen, sin JavaScript | Un motor de navegador completo |
| Licencia | MIT o Apache-2.0 | MPL-2.0 |
| Madurez | Beta; sus autores lo llaman experimental | Versión cada mes |
| Rust que pide | 1.96 (aquí se usa 1.95) | 1.88 |
| Cómo iría | Dentro de IureFiles, en el proceso aislado | Complemento opcional, que habría que bajar |

Se probó Blitz con un programa aparte, dibujando por procesador una hoja de 1000 × 1300:

- El programa suelto pesa 19 MB. Dentro de IureFiles sería menos, porque comparten piezas; falta medirlo.
- De 12 páginas que ya estaban en el equipo de pruebas, todas salieron en menos de un segundo, con 22 a 154 MB.
- No ejecutó los scripts ni abrió conexiones: la imagen remota de la prueba no se pidió.
- Fallas vistas: no dibujó las rayas entre los renglones de una tabla, y las páginas que se arman con JavaScript
  salen vacías o a medias.
- Una tabla de 40 000 renglones tardó 2.9 s y usó 677 MB. Un archivo malicioso, con 60 000 `<div>` anidados, no
  terminó en 40 s; el límite de 20 s del proceso aislado lo cortaría y quedaría el texto.

Recomendación: Blitz, con el texto como respaldo y un botón para abrir la página en el navegador. Servo solo si
después hacen falta páginas con JavaScript. No se midió ni se probó.

## Lo que falta, por orden de utilidad

| Qué | Con qué | Esfuerzo |
|---|---|---|
| Páginas HTML dibujadas | `blitz` (ver arriba); subir a Rust 1.96 | Medio |
| Oír los MIDI | `rustysynth` y un banco de sonidos (de 6 a 30 MB, con licencia por elegir) | Medio |
| Buscar dentro de los comprimidos por nombre | La lista ya se lee; hay que guardarla en el índice | Medio |
| Contenido de AppImage, Snap y SquashFS | Un lector en Rust (`backhand`) | Bajo |
| Contenido de MSI y DMG | `msi` y un lector de HFS+/APFS | Medio / alto |
| Correos EML y MSG | `mail-parser` | Bajo |
| SQLite: tablas y primeros renglones | Un lector en Rust de solo lectura | Medio |
| STEP, IGES, FBX, USD | F3D opcional | Medio |
| G-code | Dibujar el recorrido | Bajo |
| DWG y DXF | DXF con el crate `dxf`; de DWG, solo la miniatura que guarda | Medio |
| DOC, XLS y PPT viejos | XLS con `calamine`; los otros, LibreOffice si está | Medio |
| Escaneos: su texto | IureOCR, ya previsto en el plan | Previsto |

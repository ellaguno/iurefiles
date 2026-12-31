# Qué se puede ver de cada archivo

Análisis del 2026-12-31: qué muestra la vista previa, con qué lo hace y qué convendría agregar. Vale para
todos: lo lee el proceso separado, sin red ni permiso de escribir, con 3 GB de memoria y 20 segundos a lo más.
Nada se extrae al disco.

## Lo que ya se ve

| Archivo | Qué se muestra |
|---|---|
| PDF, Word, Excel, CSV, PowerPoint, Markdown, código, texto | Su contenido (desde la 0.2.0) |
| **HTML** | La página dibujada, y su código (ver abajo) |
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

Se ven dibujadas, con su código a un clic, sin depender del navegador del equipo. Las dibuja
[Blitz](https://github.com/DioxusLabs/blitz) 0.3.0-beta.8 (MIT o Apache-2.0), que entiende HTML y CSS y no
ejecuta JavaScript. El CSS lo resuelve Stylo, el de Firefox (MPL-2.0).

- **Qué abre la página:** lo que lleva dentro (`data:`) y los archivos de su carpeta y subcarpetas, hasta 64 MB en
  total. Así se ve bien lo que un navegador deja con «Guardar página completa». Nada de otras carpetas, ni por
  enlaces, ni archivos que solo estén en la nube, ni la red.
- **Cómo se ve:** en una ventana imaginaria de 800 puntos, que se ensancha hasta 1600 si algo no cabe. Se dibuja por
  pedazos, conforme se recorre, hasta 40. De lo muy largo se ve el principio.
- **Cuándo queda el código:** si la página se arma con JavaScript y sin él no muestra nada, si anida más de 400
  niveles o si se pasa de los 20 segundos.
- **Si se llegó buscando,** se empieza por el código, donde se resalta lo buscado.
- **Letras:** las del equipo; en Linux se usa fontconfig si está. Si no hay, las incluidas.

Medido en Linux: la primera pantalla tarda de 0.05 a 0.3 s en páginas comunes y 1.5 s en una tabla de 40 000
renglones; las siguientes, menos de 0.1 s. El programa pasa de 75 a 102 MB, y su descarga (tar.gz) de 27 a 36 MB.

Fallas conocidas: Blitz es una versión beta. No dibuja las rayas entre los renglones de algunas tablas, y las páginas
que dependen de JavaScript pueden salir a medias. Para eso está «Abrir».

Si hicieran falta páginas con JavaScript, el camino sería Servo como complemento opcional. No se probó.

## Lo que falta, por orden de utilidad

| Qué | Con qué | Esfuerzo |
|---|---|---|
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

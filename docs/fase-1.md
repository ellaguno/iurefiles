# Fase 1: resultados

Medido el 2026-12-30 en un contenedor Linux de 4 núcleos, sin tarjeta gráfica, con material generado.
**Falta usarla en un equipo real**: eso son las dos semanas del punto de decisión.

## Qué hay

- Ventana con búsqueda, filtros por carpeta y tipo, orden, lista y miniaturas, y vista previa de PDF,
  imágenes y HEIC, o del texto con lo buscado resaltado.
- Navegación por carpetas, discos y unidades de IureDav, estén o no en el índice. Sin texto se ve la carpeta;
  al escribir se busca dentro de ella (fuera del índice, solo por nombre).
- Carpeta nueva, renombrar, copiar, mover y enviar a la papelera, con deshacer. Pregunta si ya hay algo con ese
  nombre, enseña el avance y se puede cancelar sin dejar nada a medias. Copia y pega con otras aplicaciones.
- Reproductor de audio y video: MP4, MOV, MKV y WebM (H.264, HEVC, VP8, VP9, AV1); MP3, M4A, AAC, FLAC, OGG,
  Opus y WAV. Los AVI y otros formatos se abren con otro programa.
- Lectura de cualquier archivo de texto, aunque no se conozca su extensión: se decide por el contenido. Código y
  configuración con colores y números de línea, Markdown con formato y, si es binario, el aviso y su formato.
  Se muestran los primeros 512 KB.
- Word (títulos, listas, tablas e imágenes), Excel y CSV como cuadrícula, y las láminas de PowerPoint dibujadas.
  Miniaturas de todos ellos y de texto, Markdown y código. Lo hace el proceso lector, sin Office ni LibreOffice.
- Contenido de comprimidos, paquetes e imágenes de disco, planes, modelos 3D y más, y un mapa de tamaños:
  [vistas.md](vistas.md).
- Tamaño de los archivos a elegir en la lista y en las miniaturas (Ctrl +, Ctrl −, Ctrl 0 o Ctrl y la rueda).
- La aplicación con que se abre cada archivo y su icono (en Windows solo el nombre; en macOS todavía no).
- Barra de título propia, letra y tamaño a elegir, colores por panel y secciones que se pliegan.
- Primero los nombres y luego el contenido. Se puede buscar desde la primera pasada.
- Vigila las carpetas: lo que se crea, cambia o borra se refleja en unos segundos.
- Índice cifrado con AES-256-XTS y su llave en el llavero del sistema. Sin llavero no indexa.
- «Quitar» una carpeta y «Borrar todo el índice» sí eliminan el texto y las miniaturas.
- Se pausa a mano o con batería. Si una unidad se desconecta, lo indexado se conserva.

## Medidas

| | Resultado |
|---|---|
| 16 búsquedas distintas en 100 000 archivos, índice cifrado | de 2 a 12 ms |
| Leer nombres de 100 000 archivos | 2 a 3 s |
| Leer su contenido, cifrado / sin cifrar | 12.5 s / 10.8 s |
| Índice cifrado / sin cifrar | 386 MB / 388 MB |
| Repaso sin cambios | 0.6 s |
| Memoria con 100 000 archivos, al abrir / justo después de la primera indexación | 200 MB / 665 MB |
| Decodificar 10 s de video 1080p: H.264 / HEVC | 2.3 s / 2.7 s |
| Decodificar 10 s de video 720p: VP9 / VP8 / AV1 | 2.1 s / 2.8 s / 3.1 s |

Los archivos originales se comparan antes y después, en contenido y fecha, en una prueba automática.

## Probado con la aplicación abierta

- Llavero (GNOME Keyring): primera vez, reabrir, segunda ventana, llave perdida y equipo sin llavero.
- Buscar mientras indexa; un archivo nuevo y uno borrado con la ventana abierta.
- La prueba `crates/ui/tests/window.rs` recorre la ventana completa sin pantalla.

## Pendiente o sin comprobar

- Una carpeta real, un escritorio real (Wayland, el selector de carpetas, arrastrar carpetas) y una batería.
- El sonido en un equipo real: el contenedor no tiene tarjeta. En Linux usa `pw-cat`, `pacat` o `aplay`.
- La barra de título propia en Windows, macOS y Wayland.
- Una unidad real de IureDav (se probó con una lista de perfiles de prueba).
- De Word no se respetan las páginas, los encabezados ni las letras del documento. De Excel, las fechas salen como
  `2026-12-31`, no hay gráficas, y se ven los primeros 2 000 renglones. De PowerPoint no hay sombras ni
  animaciones, y las letras son las de IureFiles.
- Los formatos viejos (.doc, .xls, .ppt) no se leen. De OpenDocument solo se ve su texto y la miniatura que traiga.
- Video en 4K: no se midió.
- KWallet. En Windows y macOS compila y pasa las pruebas en CI, pero no se ha usado.
- El proceso lector solo queda sin acceso a disco y red en Linux (Landlock).
- La primera indexación deja memoria reservada hasta cerrar la aplicación.
- La lista muestra los primeros 2 000 resultados; el total sí es completo.

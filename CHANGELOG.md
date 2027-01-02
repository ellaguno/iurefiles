# Cambios

Cada versión, de la más nueva a la más vieja. Cada sección es el texto de su release.

## Sin publicar

- **Reglas por carpeta.** Al etiquetar o ligar una carpeta, marca **También lo que llegue después a esta carpeta** y lo
  nuevo se liga solo, también en sus subcarpetas. Gana la carpeta más cercana, y lo que digas de un archivo en
  particular siempre manda.
- Las reglas se ven y se quitan en **Organizar › Reglas por carpeta**, con o sin los vínculos que pusieron. Si la
  carpeta cambia de nombre o de lugar, la regla la sigue.
- **Tus archivos, junto al correo.** IureDesk puede mostrar al lado de cada correo los archivos que ligaste a esa
  persona, su cliente o su proyecto, para abrirlos o adjuntarlos a la respuesta. Se enciende en **Ajustes › IureDesk**,
  está apagado por omisión y nada sale de tu equipo. Pide la próxima versión de IureDesk.

## 0.7.0

IureFiles reconoce de quién es cada archivo, y te dice por qué.

- **Sugerencias.** IureFiles propone de qué cliente, proyecto o contacto es cada archivo **y dice por qué**: su RFC está
  en el texto, está en una carpeta con su nombre, los demás de su carpeta ya lo son. Se aceptan de una en una o en
  bloque, se deshacen, y lo que digas que no es no se vuelve a sugerir. Todo se calcula en tu equipo.
- Un cliente, proyecto o contacto puede llevar **los datos con que se reconoce**: RFC, correo, número de expediente.
- **Tu catálogo de Iurefficient.** Trae tus clientes, contactos y proyectos, con su RFC, correo y número, para que las
  sugerencias funcionen sin capturar nada. Está **apagado por omisión**, se enciende en Ajustes y usa la sesión de tus
  otras apps de la suite, o la inicia ahí mismo. De tus archivos no se envía nada.
- Lo que cambies aquí de un cliente se respeta al actualizar, y lo que borres no vuelve. Los que todavía no tienen
  archivos no llenan la barra lateral: están en **Ver todos**.
- En una ventana angosta, la vista previa ya no aplasta la lista: aparece cuando cabe.
- El mapa de tamaños está en la barra lateral, en **Organizar › Qué ocupa espacio**. Antes solo era un icono de arriba.
- **Icono nuevo**, con la «e» de Iurefficient: su copa es ahora una carpeta con una lupa.

## 0.6.0

Tus reuniones y los archivos que te mandan por correo, junto a los demás. Y por primera vez, paquetes para Windows y
macOS.

- **Windows y macOS.** Un instalador para Windows 10 y 11, y una app para macOS con chip Apple o Intel. **Todavía no
  van firmados** y el sistema advierte la primera vez. En Windows: *Más información › Ejecutar de todas formas*. En
  macOS: *Ajustes del Sistema › Privacidad y seguridad › Abrir de todos modos*.
- **Reuniones de IureTranscribe.** Si está instalado, la barra lateral las muestra: un renglón por reunión, con
  su título, participantes y duración, y no cinco archivos sueltos.
- Al elegir una, la grabación con su **minuta, resumen y transcripción**. Un clic en una frase la toca desde ahí,
  y mientras suena se va señalando lo que se dice.
- Ahí se busca en lo que se dijo: cada reunión sale con la frase y su minuto.
- Copiar, etiquetar o mandar a la papelera una reunión lo hace con todos sus archivos. Un botón agrega su
  carpeta a tu índice, para que aparezcan también en cualquier otra búsqueda.
- **Anexos del correo de IureDesk.** Los archivos que te mandaron, sin abrir mensaje por mensaje: se buscan por
  nombre, contenido, remitente o asunto, y se filtran por buzón, persona y tipo. Cada uno con su miniatura y su
  vista previa.
- Desde ahí se abren, se ve el correo del que vienen o se guardan en una carpeta. Si ya tienes ese archivo, dice
  dónde.
- Está **apagado por omisión** y se enciende buzón por buzón. Solo cuentan los mensajes ya descargados, el texto se
  guarda cifrado en un índice aparte, los asistentes de IA no lo ven y apagar un buzón lo borra. Pide la versión de
  IureDesk que siga a esta.
- En un equipo sin salida de sonido, el audio avanza en silencio en lugar de saltar al final.

## 0.5.0

Las páginas HTML se ven como páginas, sin abrir el navegador.

- **Páginas HTML dibujadas** en la vista previa y en las miniaturas, con su código a un clic. Usa los estilos e
  imágenes guardados junto a la página, como los que deja «Guardar página completa».
- **Aislada:** no ejecuta JavaScript, no se conecta a la red y no abre nada fuera de la carpeta de la página.
- Las páginas que se arman con JavaScript no se pueden dibujar: se avisa y se muestra su código.

Al abrir esta versión se rehacen las miniaturas. La descarga crece unos 9 MB por el motor que dibuja las páginas.

## 0.4.1

Se usa desde que se abre, y el mapa de tamaños estrena aspecto.

- **El mapa de tamaños, rediseñado.** En mosaico, cada carpeta es un panel del color de lo que más tiene; al
  elegir un archivo sale su tarjeta para abrirlo, verlo en su carpeta o mandarlo a la papelera. Al entrar a
  una carpeta, crece desde su lugar.
- **Nueva vista en capas:** una por carpeta o por tipo, con sus partes de mayor a menor.
- Una dona resume cuánto ocupa cada tipo; con un clic, el mapa se queda solo con ese.
- Un reloj señala lo que ocupa bastante y casi no ha cambiado en más de 6 meses. Solo lo señala.
- Se puede usar en cuanto se abre: mientras se desbloquea el llavero y abre el índice ya recorres tus
  carpetas, abres archivos y escribes lo que buscas. Al terminar, sigue donde te quedaste.
- Ya no aparece un momento la pantalla de bienvenida antes de tus archivos.
- Si el equipo o la aplicación se cierran de golpe, la siguiente vez abre igual de rápido.
- Guarda aparte, sin cifrar, los colores y la letra que elegiste, para dibujar la ventana desde el
  primer momento. No lleva rutas ni nombres.

## 0.4.0

Tus archivos, organizados por cliente y proyecto sin moverlos de donde están.

- **Etiquetas, clientes, proyectos y contactos** (Ctrl+T). Siguen a su archivo aunque cambie de nombre o de lugar
  fuera de IureFiles; con dudas, pregunta. Se buscan con `cliente:`, `etiqueta:`, `sin:vinculo`…
- **Búsquedas guardadas** (Ctrl+S) en la barra lateral.
- **Archivos repetidos**, por su contenido, con un botón para elegir las copias.
- **Exportar e importar** etiquetas y vínculos.
- **Búsqueda para asistentes de IA** (MCP): de solo lectura, apagada por omisión y con permiso por carpeta. Se
  enciende en Ajustes, y ahí queda anotado lo que consultaron.
- El **mapa de tamaños** también se filtra por cliente o etiqueta, y Esc quita ese filtro.

Las etiquetas y los vínculos se guardan cifrados junto al índice, nunca dentro de tus archivos. Lo que exportas no va
cifrado. No hace falta volver a indexar.

## 0.3.0

Se ve qué hay dentro de casi cualquier archivo, y buscar es más fácil.

- **Busca como hablas:** «todos los archivos midi», «videos de ayer», `*.mid`, `tamaño:>100mb`. Se dice qué se
  entendió, y encuentra palabras en medio de un nombre: «orinoco» en `Enya.OrinocoFlow.mid`.
- **Los filtros ya no esconden:** el tipo elegido se ve sobre los resultados y se quita con un clic o con Esc. Si
  algo se queda fuera por un filtro, se avisa. También hay «Todos los tipos».
- **Mapa de tamaños** (Ctrl+3): qué ocupa tu espacio, por carpeta o por tipo.
- **Contenido de ZIP, 7z, RAR, TAR, DEB, RPM e ISO** sin extraer nada, y los datos de los instaladores.
- **Planes de IureProject** en la vista previa, y los de MS Project si IureProject está instalado.
- **3D:** STL, OBJ, PLY, GLB y 3MF dibujados. De Blender, su miniatura y lo que contiene; la escena se dibuja solo
  si lo pides y tienes Blender.
- **SVG como imagen**, y también PSD, RAW de cámara, iconos, tipos de letra, portadas de libros y MIDI.
- Dos tipos nuevos: instaladores y discos, y modelos 3D. MIDI ya cuenta como audio.

Al abrir esta versión se leen los archivos de tipos nuevos y se rehacen las miniaturas. El detalle, en
[docs/vistas.md](docs/vistas.md).

## 0.2.0

Ahora IureFiles también ordena tus archivos y muestra los documentos de Office. Es temprana y solo para Linux x64.

- **Ordena tus archivos:** carpeta nueva, renombrar, copiar, mover y enviar a la papelera, solo cuando lo pides.
  Nada se borra ni se sobrescribe sin preguntar, y todo se deshace con Ctrl+Z.
- **Elegir varios**, y copiar y pegar con otras aplicaciones.
- **Word, Excel, CSV y PowerPoint** en la vista previa, sin tener Office. Miniaturas también de texto, Markdown y
  código.
- **Agranda o achica los archivos** con Ctrl + y Ctrl −, o con Ctrl y la rueda del mouse. Ctrl 0 vuelve al normal.
- **Los datos de un archivo** al dejar el mouse encima.
- **Quitar una carpeta** con clic derecho en la barra lateral. Tus archivos no se tocan.

## 0.1.0

Primera versión de IureFiles: encuentra archivos por nombre y contenido, sin moverlos ni modificarlos.
Es temprana y solo para Linux x64.

- **Búsqueda** con operadores (`tipo:`, `carpeta:`, `antes:`…), frases y exclusiones, sin importar acentos.
- **Navegación** por carpetas, discos y unidades de IureDav, estén o no en el índice.
- **Vista previa** de PDF, imágenes, HEIC, código, Markdown y texto, con lo buscado resaltado.
- **Audio y video** dentro de la ventana.
- **Siempre al día:** vigila tus carpetas y refleja los cambios en segundos. Se pausa a mano o con batería.
- **Privada:** nada sale del equipo. El índice va cifrado, con su llave en el llavero del sistema.

Necesita un llavero (GNOME Keyring o KWallet) y, para el sonido, PipeWire, PulseAudio o ALSA. Todavía no lee el texto de documentos escaneados.

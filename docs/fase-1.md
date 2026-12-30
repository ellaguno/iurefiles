# Fase 1: resultados

Medido el 2026-12-30 en un contenedor Linux de 4 núcleos, sin tarjeta gráfica, con material generado.
**Falta usarla en un equipo real**: eso son las dos semanas del punto de decisión.

## Qué hay

- Ventana con búsqueda, filtros por carpeta y tipo, orden, lista y miniaturas, y vista previa de PDF,
  imágenes y HEIC, o del texto con lo buscado resaltado.
- Primero los nombres y luego el contenido. Se puede buscar desde la primera pasada.
- Vigila las carpetas: lo que se crea, cambia o borra se refleja en unos segundos.
- Índice cifrado con AES-256-XTS y su llave en el llavero del sistema. Sin llavero no indexa.
- «Olvidar» una carpeta y «Borrar todo el índice» sí eliminan el texto y las miniaturas.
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

Los archivos originales se comparan antes y después, en contenido y fecha, en una prueba automática.

## Probado con la aplicación abierta

- Llavero (GNOME Keyring): primera vez, reabrir, segunda ventana, llave perdida y equipo sin llavero.
- Buscar mientras indexa; un archivo nuevo y uno borrado con la ventana abierta.
- La prueba `crates/ui/tests/window.rs` recorre la ventana completa sin pantalla.

## Pendiente o sin comprobar

- Una carpeta real, un escritorio real (Wayland, el selector de carpetas, arrastrar carpetas) y una batería.
- KWallet. En Windows y macOS compila y pasa las pruebas en CI, pero no se ha usado.
- El proceso lector solo queda sin acceso a disco y red en Linux (Landlock).
- La primera indexación deja memoria reservada hasta cerrar la aplicación.
- La lista muestra los primeros 2 000 resultados; el total sí es completo.
- `iurefficient-ui` define el color `hover` del tema oscuro como blanco puro. Aquí se compensa en la
  lista y la barra lateral; en la paleta de comandos se sigue viendo un renglón blanco.

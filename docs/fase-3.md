# Fase 3: inteligencia y conexiones

En construcción. Lo que pide el [plan](plan.md) y cómo va.

| Parte | Estado |
|---|---|
| Reuniones de IureTranscribe (§7.2) | Lista, probada con datos de ejemplo |
| Anexos del correo de IureDesk (§7.3) | Lista, probada con correo de ejemplo; pide una versión de IureDesk con las operaciones nuevas |
| Catálogo, sugerencias con motivo y reglas por carpeta (§6) | Falta |
| Subir copia, panel en IureDesk y filtros de entidades por MCP | Falta |

## Reuniones

- La lista sale de las carpetas de grabaciones y de `jobs.json`, y **no depende del índice**: se ve sin haber agregado
  la carpeta. Nada de IureTranscribe se escribe, y todo lo suyo se lee como contenido hostil, con topes.
- Sin `jobs.json`, o con uno dañado, una reunión sale igual por el nombre de sus archivos.
- Buscar ahí recorre lo que se dijo, los títulos, los participantes, el resumen y la minuta. Ignora acentos y
  mayúsculas, como el resto.
- Una acción sobre una reunión vale para todos sus archivos. Renombrar es la excepción: se hace en IureTranscribe,
  porque `jobs.json` guarda la ruta.
- La transcripción sigue a la voz, salvo con el puntero encima: ahí alguien está leyendo a su paso.
- Desde una búsqueda cualquiera, una transcripción o minuta ofrece **Con su grabación**.

## Anexos del correo

- IureDesk ganó tres operaciones de solo lectura en su puente: `buzones`, `anexos` (por páginas) y `exportar` con
  `que: "anexo"`, que escribe el archivo donde se le diga. Así un anexo grande no pasa por el tope de 16 MB.
- Tienen **su propio índice cifrado**, en `correo/` dentro del principal y con la misma llave. Por eso no se mezclan
  con los archivos, no salen por MCP y apagar todos los buzones borra la carpeta entera.
- La lista completa se vuelve a pedir en cada repaso: un mensaje descargado tarde conserva su número viejo, y pedir
  solo lo nuevo se lo saltaría. Con la lista a la vista es cada minuto; si no, cada diez.
- El remitente y el asunto van al principio del texto: se buscan como lo demás.
- Las copias para leer, ver o abrir van a una carpeta temporal que solo ve el usuario, de solo lectura, y se borran
  al cerrar; si el cierre fue de golpe, al volver a abrir. Guardar una en una carpeta pasa por `ops`: no sobrescribe sin preguntar y se deshace.
- «Ya lo tienes en…» compara el contenido con los archivos del índice del mismo tamaño, al ver el anexo.
- Programas y documentos con macros no se abren desde aquí; se pueden guardar.
- Los nombres ajenos se limpian: sin diagonales ni marcas de escritura de derecha a izquierda, que disfrazan la
  extensión.

**Sin probar:** buzones reales grandes, macOS y Windows a mano. Los anexos de mensajes cifrados no salen.

## Lo que falta probar de las reuniones

Grabaciones reales de IureTranscribe, y el sonido de una reunión en un equipo con bocinas.

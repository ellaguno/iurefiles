# Fase 3: inteligencia y conexiones

En construcción. Lo que pide el [plan](plan.md) y cómo va.

| Parte | Estado |
|---|---|
| Reuniones de IureTranscribe (§7.2) | Lista, probada con datos de ejemplo |
| Anexos del correo de IureDesk (§7.3) | Falta; necesita dos operaciones nuevas en IureDesk |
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

**Sin probar:** grabaciones reales de IureTranscribe, y el sonido de una reunión en un equipo con bocinas.

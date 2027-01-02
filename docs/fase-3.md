# Fase 3: inteligencia y conexiones

En construcción. Lo que pide el [plan](plan.md) y cómo va.

| Parte | Estado |
|---|---|
| Reuniones de IureTranscribe (§7.2) | Lista, probada con datos de ejemplo |
| Anexos del correo de IureDesk (§7.3) | Lista, probada con correo de ejemplo; pide una versión de IureDesk con las operaciones nuevas |
| Sugerencias con motivo (§6.1) | Lista con los clientes, proyectos y contactos creados aquí; probada con archivos de ejemplo |
| Catálogo de Iurefficient (§6.1) | Lista con clientes, contactos y proyectos; probada con una instancia de mentira |
| Reglas por carpeta (§6.1) | Listas |
| Panel en IureDesk (§7) | Listo; pide una versión de IureDesk con el panel |
| Subir copia y filtros de entidades por MCP | Falta |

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

## Sugerencias

- Se calculan en el equipo, en `engine/src/suggest.rs`: una consulta al índice por cada nombre y dato, sin volver a
  leer los archivos. Nada se liga solo y las etiquetas sueltas no se sugieren: no son de nadie.
- Cada cliente, proyecto o contacto puede llevar los datos con que **se reconoce**: RFC, correo, número de expediente.
- **Seguras:** uno de esos datos en el texto, el nombre o la carpeta; una carpeta que se llama igual; una carpeta donde
  más de la mitad, y al menos tres, ya son suyos. **Las demás:** su nombre completo en el texto o en el nombre, o un
  número de menos de seis cifras. Un nombre de persona en el texto, o de una sola palabra, solo acompaña a otra razón.
- Un dato cuenta solo si está entero: `ana@x.com` no es `mariana@x.com`, ni `12/2024` es parte de `5/12/2024`. Un RFC
  vale con guiones o sin ellos, y `12/2024` también como `12-2024`.
- Lo que está en más de la mitad de los archivos no cuenta: son los datos del propio despacho.
- Si se sugiere un proyecto, no se repite su cliente. Si algo no es de un cliente, tampoco de sus proyectos.
- Un rechazo se guarda con el archivo, así que lo sigue si se mueve, y va en el respaldo. Quitar un vínculo a mano
  cuenta como rechazo.

**Falta:** medir el 90 % de aciertos que pide el plan con archivos reales, y usar a los participantes de una reunión y al
remitente de un correo como motivo.

## Catálogo de Iurefficient

- Vive en `crates/catalog`, **lo único que se conecta a internet**, y solo desde la ventana: ni los procesos que leen
  archivos ni el que contesta a los asistentes lo usan. Hace lecturas de tres listas; fuera de eso, entrar y renovar la
  sesión. Una prueba comprueba que no pide nada más.
- Apagado hasta que se enciende una cuenta en Ajustes. Las cuentas salen del registro de la suite y la sesión, de su
  entrada en el llavero; renovada, se deja ahí para las demás apps. También se puede entrar desde aquí, con código de
  dos pasos. La contraseña no se guarda.
- Se actualiza cada hora; sin red, cada cinco minutos.
- Una etiqueta del catálogo recuerda cómo llegó. Al actualizar se comparan las tres versiones (la anterior, la nueva y
  la del usuario) y manda lo que el usuario cambió. Una creada aquí con el mismo nombre se toma como la misma.
- Lo que deja de venir se quita solo si no tiene archivos ni cambios. Con la sesión vencida, sin red, sin permiso para
  una lista o con una respuesta dañada no se quita nada.
- De «Acme, S.A. de C.V.» también se busca «Acme». Los RFC genéricos no cuentan. Dos proyectos con el mismo título se
  distinguen por su número.
- Dos cuentas de la misma instancia no se encienden a la vez: verían cosas distintas.

**Falta:** una instancia real, y traer tickets, leads y oportunidades, que pide §6.1.

## Reglas por carpeta

- «Todo lo de `Clientes/Acme` es de Acme». La crea el usuario al ligar una carpeta; se aplica a lo que hay y, en cada
  repaso, a lo que llega.
- Cada vínculo recuerda si lo puso una regla. Por eso se pueden quitar juntos, y por eso la regla nunca toca lo que dijo
  el usuario: ni agrega un segundo cliente ni devuelve lo que se quitó.
- Por archivo hay un cliente y un proyecto por regla: gana la carpeta más cercana, y un proyecto ya dice de qué cliente
  es. Las etiquetas y los contactos se suman.
- Al salir de la carpeta el vínculo sigue al archivo. Si entra a la de otro cliente, cambia de dueño.
- Renombrar o mover la carpeta se lleva la regla. Por fuera de IureFiles, solo si la carpeta vieja ya no está y todo lo
  suyo apareció junto en otra.
- Lo que se borra y solo tenía vínculos de reglas no sale en «Sin encontrar», y no se lee entero para sacar su huella: si
  cambia de disco fuera de su carpeta, pierde ese vínculo.

## Panel en IureDesk

- IureDesk pregunta por el mismo paso que `iurefiles --mcp` (`crates/mcp/src/bridge.rs`), con `"app": "iuredesk"`, y
  tiene su propio permiso (`Config::desk`), apagado por omisión. Un asistente no llega ahí: nunca recibe rutas.
- Reconoce a la persona por su **correo completo** entre los datos de un cliente o contacto, y por la ficha que da
  Iurefficient (instancia y número; sin catálogo, el nombre completo). El nombre del remitente no se usa: cualquiera
  puede ponerse el de otro.
- Contesta hasta 4 grupos de 12 archivos, del más nuevo al más viejo, con el proyecto antes que su cliente y sin repetir.
- Solo con la ventana de IureFiles abierta. Con IureDesk en el equipo, el paso se abre aunque no haya permiso: así
  IureDesk sabe si ofrecer abrirla o encenderlo.

## Lo que falta probar de las reuniones

Grabaciones reales de IureTranscribe, y el sonido de una reunión en un equipo con bocinas.

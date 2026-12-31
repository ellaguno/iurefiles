# Fase 2: organizar

Construida el 2026-12-31. Lo que pedía el [plan](plan.md) y cómo salió.

## Que el vínculo siga a su archivo

Las etiquetas, los clientes, los proyectos, los contactos y las búsquedas guardadas van en `vinculos.redb`, cifrado
con su propia llave derivada y aparte del índice: el índice se puede rehacer y esto no. No hubo que volver a leer los
archivos de nadie.

Después de cada recorrido, cada archivo ligado se busca en este orden:

1. **Su ruta**, si el archivo de ahí sigue siendo el mismo.
2. **El número que le da el sistema de archivos**, con su fecha de creación, porque los números se reciclan. Si el disco
   no guarda esa fecha, hace falta que también coincidan el disco, el tamaño y la fecha de cambio.
3. **Su contenido** (SHA-256), solo si el archivo nuevo apareció después de que se perdió el otro.

Con cualquier duda queda «sin encontrar», con los candidatos a la vista, y decide el usuario.

`mil_archivos_ligados` renombra, mueve, copia a otra carpeta borrando el original, intercambia nombres, pone otro
archivo en el lugar de uno movido y guarda como lo hacen Word y LibreOffice, con 1 000 archivos ligados y en un disco
con fecha de creación y otro donde puede faltar. **Exige que ninguno quede ligado a otro archivo y que al menos 99 %
conserve su vínculo.**

Lo que no se reconoce solo: un archivo que se movió a otro disco **y además** cambió, y una copia que ya existía cuando
el original desapareció. En los dos casos pregunta.

## Búsqueda por MCP

`crates/mcp`, con las tres herramientas del plan (§7.1). Pruebas automáticas:

- `nada_sin_permiso`: decenas de consultas, 200 identificadores y el estado, con una carpeta permitida y otras no
  (una con un nombre que empieza igual). Nada de las otras aparece, ni en las cuentas, y pedir un archivo oculto se
  contesta igual que pedir uno que no existe.
- `con_la_ventana_cerrada_y_abierta`: el programa de verdad, con el mismo asistente conectado en los dos casos.
- `permiso_para_asistentes`: encender, elegir carpeta y apagar desde Ajustes.

Dos cosas distintas del plan: el protocolo es propio, porque `iurefficient-connect` traería un cliente HTTP, y las
carpetas se nombran desde la permitida («Trabajo › Acme»), nunca con su ruta completa.

Con la ventana cerrada, cada llamada abre el índice y pide la llave al llavero. Si el llavero está bloqueado, el
sistema puede pedir su contraseña.

## Archivos repetidos

Compara por contenido los que pesan lo mismo; lee enteros solo los que empiezan igual. No cuentan los vacíos, los de
la red ni los enlaces duros. «Elegir las copias» deja uno por grupo: el que tiene vínculos o, si no, el más antiguo.
Antes de enviar algo a la papelera comprueba que el que se queda siga ahí y no haya cambiado.

## Windows y macOS

Compila y pasa las pruebas en los dos. Cada cambio deja un ejecutable de Windows x64 y una app de macOS arm64 para
probar en la página de su corrida de CI. **Sin firmar**, así que el sistema advierte al abrirlos, y sin probar a mano en
un equipo de verdad. No van en las releases hasta tener certificados.

## Falta

- Uso diario con documentos de verdad.
- Probar a mano Windows, macOS, Wayland y una unidad de IureDav.
- Reglas por carpeta y sugerencias: fase 3.

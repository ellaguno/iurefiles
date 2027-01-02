//! `iurefiles --mcp`: que un asistente de IA pueda buscar en los archivos y leer su texto.
//!
//! - **Solo lee**, y solo lo que ya está en el índice: se piden archivos por número, nunca por ruta.
//! - **Apagado por omisión**, con permiso carpeta por carpeta. Lo demás no existe para el asistente: ni
//!   en los resultados, ni en las cuentas, ni al pedirlo por su número.
//! - redb admite un solo proceso: con la ventana abierta, las llamadas pasan por ella ([`bridge`]); con
//!   la ventana cerrada, el índice se abre solo mientras dura cada una.
//!
//! El protocolo (JSON-RPC por la entrada y la salida estándar) es propio y no el de
//! `iurefficient-connect`, que traería un cliente HTTP al proceso que contesta a un asistente.

pub mod bridge;
mod desk;
mod serve;
mod tools;

pub use desk::{Desk, Show};
pub use serve::{Backend, serve};
pub use tools::{Failure, call, list};

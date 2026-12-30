//! La papelera del sistema: enviar y traer de vuelta. Aquí nada se borra de verdad.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{Trash, Trashed};
#[cfg(target_os = "macos")]
pub use macos::{Trash, Trashed};
#[cfg(windows)]
pub use windows::{Trash, Trashed};

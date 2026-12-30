//! La ventana de IureFiles. Nunca espera al disco: pide las cosas al motor y dibuja lo que ya hay.
//!
//! Todo es un comando ([`commands::Cmd`]): el menú, los atajos y la paleta (Ctrl+K) ejecutan lo mismo.

mod app;
mod commands;
pub mod desktop;
mod grid;
mod kinds;
mod preview;
mod settings;
mod text;
mod thumbs;

pub use app::{Blocked, Core, FilesApp, Host};

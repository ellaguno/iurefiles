//! La ventana de IureFiles. Nunca espera al disco: pide las cosas al motor y dibuja lo que ya hay.
//!
//! Todo es un comando ([`commands::Cmd`]): el menú, los atajos y la paleta (Ctrl+K) ejecutan lo mismo.

mod account;
mod app;
mod apps;
mod assistants;
mod card;
mod clip;
mod commands;
mod desk;
pub mod desktop;
mod details;
mod doc;
mod early;
mod filters;
mod grid;
mod header;
mod hints;
mod kinds;
mod mail;
mod map;
mod media;
mod meet;
mod organize;
mod pane;
mod pathbar;
mod preview;
mod repeated;
mod rules;
mod settings;
mod sidebar;
mod strata;
mod talk;
mod text;
mod thumbs;
mod tiles;
mod work;

pub use app::{Blocked, Core, FilesApp, Host, Sisters};
pub use iurefiles_catalog::{SERVICE as SESSIONS, Suite, entry_user};
pub use iurefiles_engine::mail::{Home as Desk, destroy as forget_mail};
pub use iurefiles_engine::meetings::Homes;
pub use iurefiles_ops::Trash;
pub use mail::desk;
pub use meet::transcribe;

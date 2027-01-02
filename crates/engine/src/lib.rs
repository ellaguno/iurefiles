//! El motor: mantiene el índice al día y contesta búsquedas, siempre en hilos de fondo.
//!
//! [`Engine`] es el único que escribe en el índice; [`Organizer`], en los vínculos. La ventana le manda órdenes y lee su [`Status`]; nunca espera
//! al disco. [`Finder`] busca y [`Previews`] hace miniaturas, cada uno en sus propios hilos.

mod browse;
mod config;
mod desk;
mod finder;
mod indexer;
pub mod mail;
mod map;
pub mod meetings;
pub mod organize;
mod outside;
pub mod passes;
pub mod places;
mod power;
mod previews;
pub mod prints;
mod rules;
mod settle;
pub mod suggest;
mod watch;

pub use browse::{Listing, Look, is_indexed, list};
pub use config::{Assistants, Config, SourceError, clean};
pub use finder::{Answer, Ask, Finder, Row};
pub use indexer::{CHECKED, Command, Engine, Options, Pause, Phase, SourceState, SourceStatus, Status};
pub use map::{Map, Node, map};
pub use organize::Organizer;
pub use outside::blender;
pub use previews::{Image, Previews, Ready, Want, can_preview, can_read_now, can_thumb, can_view_now};

/// Avisa a la interfaz de que hay algo nuevo que dibujar. Se llama desde cualquier hilo.
pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;

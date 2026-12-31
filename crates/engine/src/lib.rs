//! El motor: mantiene el índice al día y contesta búsquedas, siempre en hilos de fondo.
//!
//! [`Engine`] es el único que escribe. La ventana le manda órdenes y lee su [`Status`]; nunca espera
//! al disco. [`Finder`] busca y [`Previews`] hace miniaturas, cada uno en sus propios hilos.

mod browse;
mod config;
mod finder;
mod indexer;
mod map;
mod outside;
pub mod passes;
pub mod places;
mod power;
mod previews;
mod watch;

pub use browse::{Listing, Look, is_indexed, list};
pub use config::{Config, SourceError, clean};
pub use finder::{Answer, Ask, Finder, Row};
pub use indexer::{Command, Engine, Options, Pause, Phase, SourceState, SourceStatus, Status};
pub use map::{Map, Node, map};
pub use outside::blender;
pub use previews::{Image, Previews, Ready, Want, can_preview, can_read_now, can_thumb, can_view_now};

/// Avisa a la interfaz de que hay algo nuevo que dibujar. Se llama desde cualquier hilo.
pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;

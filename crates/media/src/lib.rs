//! Audio y video de los archivos del usuario.
//!
//! Un video dañado puede colgar o tumbar a quien lo decodifica, así que eso ocurre en otro proceso
//! ([`worker`]), uno para la imagen y otro para el sonido. La ventana usa [`Player`]: nunca espera
//! y solo pregunta qué cuadro toca. Saltar a otro momento es empezar de nuevo desde ahí.

mod frame;
mod player;
mod resample;
mod sound;
mod source;
pub mod worker;

pub use frame::Picture;
pub use player::{Launch, Player, State};
pub use source::still;

/// ¿Hay algo que reproducir en un archivo con esta extensión?
pub fn can_play(ext: &str) -> bool {
    is_video(ext) || is_audio(ext)
}

/// Videos que se saben abrir. El formato por dentro puede no saberse; entonces se dice.
pub fn is_video(ext: &str) -> bool {
    matches!(ext, "mp4" | "m4v" | "mov" | "mkv" | "webm")
}

pub fn is_audio(ext: &str) -> bool {
    matches!(ext, "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac")
}

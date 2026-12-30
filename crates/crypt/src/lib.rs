//! Cifrado del índice local: archivos de redb y de tantivy.
//!
//! **Qué protege:** una copia de la carpeta del índice (respaldo, carpeta sincronizada, disco robado
//! con la sesión cerrada). La llave vive en el llavero del sistema y este crate solo la recibe. **No**
//! protege de quien ya usa la sesión del usuario.
//!
//! Viene de `iuredesk-store` (`cipher.rs`, `enc_dir.rs`; mismo autor y licencia). No depende de nada
//! de IureFiles, para que las dos apps puedan compartirlo.

mod cipher;
mod enc_dir;

pub use cipher::{EncBackend, Keys, STORE_KEY_LEN, StoreKey, Xts, is_encrypted, verify_marker, write_marker};
pub use enc_dir::EncDirectory;

/// Nombre del archivo que marca una carpeta cifrada y comprueba la llave.
pub const MARKER_FILE: &str = cipher::MARKER_FILE;

#[derive(Debug, thiserror::Error)]
pub enum CryptError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("la marca de cifrado está dañada")]
    Marker,
    #[error("el índice se cifró con una versión más nueva")]
    Newer,
    #[error("la llave del llavero no es la de este índice")]
    WrongKey,
}

pub type Result<T> = std::result::Result<T, CryptError>;

//! Por qué no se pudo. La interfaz le pone las palabras.

use std::io;

#[derive(Debug)]
pub enum Error {
    /// Ya hay algo con ese nombre.
    Exists,
    /// Ya no está donde estaba.
    Gone,
    /// Una carpeta dentro de sí misma, o en lugar de la que la contiene.
    IntoItself,
    /// Un disco, la carpeta personal o el índice de IureFiles.
    Protected,
    BadName(BadName),
    /// Cambió mientras se copiaba.
    Changed,
    /// Un enlace, un dispositivo u otra cosa que no es archivo ni carpeta.
    Special,
    /// La copia quedó completa, pero algo del original no se pudo quitar.
    Left,
    /// Una carpeta creada aquí que ya tiene algo.
    NotEmpty,
    /// El sistema no lo pudo enviar a la papelera. No se borró.
    NoTrash(String),
    Cancelled,
    Io(io::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadName {
    Empty,
    /// Lleva uno de los signos que no se permiten.
    Sign(char),
    TooLong,
    /// `.`, `..` o, en Windows, `CON`, `NUL` y compañía.
    Reserved,
    /// Termina en punto o espacio (Windows).
    Ending,
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => Error::Gone,
            io::ErrorKind::AlreadyExists => Error::Exists,
            _ => Error::Io(e),
        }
    }
}

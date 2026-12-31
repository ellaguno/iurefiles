//! Texto de un archivo.
//!
//! Los archivos son hostiles: un PDF dañado puede colgar o tumbar a quien lo lee. Por eso la
//! lectura ocurre en otro proceso ([`worker`]) y quien indexa solo habla con él ([`pool`]).
//! Aquí nunca se abre un archivo para escribir.

pub mod card;
mod graphic;
mod hyphens;
mod iureocr;
mod office;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod office_view_tests;
mod ooxml;
mod paper;
mod pdf;
mod picture;
mod plain;
pub mod pool;
mod sheets;
mod slides;
mod thumb;
pub mod view;
mod web;
mod word;
pub mod worker;

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use iurefiles_model::{Kind, Status};
use serde::{Deserialize, Serialize};

pub use iureocr::{Ocr, OcrRead};
pub use picture::{MAX_PX, Picture, PictureRequest, can_picture, can_thumb};
pub use web::{MAX_PAGES as MAX_WEB_PAGES, is_web};

/// Texto máximo por archivo, en bytes; lo que sigue no se busca.
pub const MAX_TEXT: usize = 4 * 1024 * 1024;
/// Archivo más grande que se lee.
pub const MAX_FILE: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Extracted {
    pub status: Status,
    pub text: String,
    pub truncated: bool,
    pub error: Option<String>,
    /// Parece un escaneo: casi ninguna página trae texto.
    #[serde(default)]
    pub scan: bool,
}

impl Extracted {
    pub(crate) fn failed(status: Status, error: impl Into<String>) -> Self {
        Self { status, text: String::new(), truncated: false, error: Some(error.into()), scan: false }
    }

    fn from_buf(b: TextBuf) -> Self {
        let status = if b.s.trim().is_empty() { Status::SinTexto } else { Status::Leido };
        Self { status, text: b.s, truncated: b.full, error: None, scan: b.scan }
    }
}

#[derive(Debug)]
pub(crate) enum ExtractError {
    Protected,
    Other(String),
}

impl<E: std::error::Error> From<E> for ExtractError {
    fn from(e: E) -> Self {
        ExtractError::Other(e.to_string())
    }
}

/// Quién lee los PDF.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum PdfEngine {
    /// PdfCraft, dentro de IureFiles.
    #[default]
    Interno,
    /// `IureOCR --mcp`, con esta ruta del programa.
    IureOcr(PathBuf),
}

/// Texto acumulado con tope.
#[derive(Default)]
pub(crate) struct TextBuf {
    pub s: String,
    pub full: bool,
    pub scan: bool,
}

impl TextBuf {
    pub fn push(&mut self, t: &str) {
        if self.full {
            return;
        }
        let room = MAX_TEXT.saturating_sub(self.s.len());
        if t.len() <= room {
            self.s.push_str(t);
            return;
        }
        let cut = (0..=room).rev().find(|i| t.is_char_boundary(*i)).unwrap_or(0);
        self.s.push_str(t.get(..cut).unwrap_or_default());
        self.full = true;
    }

    /// Fin de párrafo, celda o línea, sin repetir.
    pub fn line(&mut self) {
        if !self.s.is_empty() && !self.s.ends_with('\n') {
            self.push("\n");
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Pdf,
    Docx,
    Pptx,
    Xlsx,
    Odf,
    Html,
    Plain,
}

fn format_of(ext: &str) -> Option<Format> {
    Some(match ext {
        "pdf" => Format::Pdf,
        "docx" | "docm" | "dotx" => Format::Docx,
        "pptx" | "pptm" | "ppsx" | "potx" => Format::Pptx,
        "xlsx" | "xlsm" | "xltx" => Format::Xlsx,
        "odt" | "ott" | "ods" | "odp" => Format::Odf,
        "html" | "htm" | "xhtml" => Format::Html,
        "txt" | "md" | "markdown" | "text" | "log" | "srt" | "vtt" | "tex" | "rst" | "org" | "csv" | "tsv" | "rs"
        | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "java" | "go" | "rb" | "php" | "sh" | "sql"
        | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "conf" => Format::Plain,
        // Lo demás que se conozca como código o configuración.
        _ if Kind::of_ext(ext) == Kind::Codigo => Format::Plain,
        _ => return None,
    })
}

/// ¿Sabe IureFiles leer el contenido de esta extensión?
pub fn can_read(ext: &str) -> bool {
    format_of(ext).is_some()
}

/// ¿Se muestra por su contenido, sea lo que sea? No los formatos que tienen su propio lector.
pub fn can_view(ext: &str) -> bool {
    matches!(format_of(ext), None | Some(Format::Plain | Format::Html | Format::Docx | Format::Xlsx))
}

/// ¿Es una imagen que IureOCR sabe reconocer?
pub fn is_ocr_image(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "tif" | "tiff" | "bmp" | "webp" | "gif")
}

pub(crate) struct Extractor {
    engine: PdfEngine,
    iureocr: Option<iureocr::Client>,
}

impl Extractor {
    pub fn new(engine: PdfEngine) -> Self {
        Self { engine, iureocr: None }
    }

    pub fn extract(&mut self, path: &Path, ext: &str) -> Extracted {
        let Some(format) = format_of(ext) else {
            return Extracted {
                status: Status::SoloNombre,
                text: String::new(),
                truncated: false,
                error: None,
                scan: false,
            };
        };
        match self.read(path, format) {
            Ok(b) => Extracted::from_buf(b),
            Err(ExtractError::Protected) => Extracted::failed(Status::Protegido, "pide contraseña"),
            Err(ExtractError::Other(e)) => Extracted::failed(Status::Error, e.chars().take(300).collect::<String>()),
        }
    }

    fn read(&mut self, path: &Path, format: Format) -> Result<TextBuf, ExtractError> {
        match format {
            Format::Pdf => match &self.engine {
                PdfEngine::Interno => pdf::text(read_all(path)?),
                PdfEngine::IureOcr(bin) => {
                    let mut c = match self.iureocr.take() {
                        Some(c) => c,
                        None => iureocr::Client::start(bin)?,
                    };
                    let r = c.text(path);
                    if c.alive() {
                        self.iureocr = Some(c);
                    }
                    r
                }
            },
            Format::Docx => office::docx(File::open(path)?),
            Format::Pptx => office::pptx(File::open(path)?),
            Format::Xlsx => office::xlsx(File::open(path)?),
            Format::Odf => office::odf(File::open(path)?),
            Format::Html => Ok(plain::html(&plain::decode(&read_text(path)?))),
            Format::Plain => plain::text(&read_text(path)?),
        }
    }
}

fn read_all(path: &Path) -> io::Result<Vec<u8>> {
    read_head(path, MAX_FILE)
}

fn read_head(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let mut v = Vec::new();
    File::open(path)?.take(max).read_to_end(&mut v)?;
    Ok(v)
}

/// De un archivo de texto basta el principio: un registro de 200 MB no se busca entero.
fn read_text(path: &Path) -> io::Result<Vec<u8>> {
    read_head(path, MAX_TEXT as u64 * 2)
}

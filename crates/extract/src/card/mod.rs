//! La ficha de lo que no es texto ni imagen: qué es, sus datos y lo que lleva dentro, sin extraer nada.
//!
//! Se decide por los primeros bytes. Todo está acotado: cuántos archivos se listan, cuánto se
//! descomprime y cuánto se tarda, porque un comprimido pequeño puede inflarse a gigas.

mod blend;
mod disk;
mod exe;
mod inner;
mod mesh;
mod midi;
mod pack;
mod plan;
mod rar;
mod rpm;

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant};

use image::DynamicImage;
use image::codecs::png::PngEncoder;
use serde::{Deserialize, Serialize};

use crate::ExtractError;
use crate::view::{Photo, View, ViewKind};

/// Lo que se lista de un comprimido; lo demás solo se cuenta.
pub const MAX_ENTRIES: usize = 5_000;
const MAX_NAME: usize = 1_024;
const MAX_FACT: usize = 4_000;
/// Lo que se descomprime para encontrar los nombres.
const MAX_INFLATE: u64 = 4 * 1024 * 1024 * 1024;
const MAX_TIME: Duration = Duration::from_secs(8);
/// Lado de la imagen que acompaña a la ficha.
const IMAGE_PX: u32 = 1024;

/// Algo dentro de un comprimido, un paquete o un disco.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(rename = "p")]
    pub path: String,
    #[serde(rename = "s", default)]
    pub size: u64,
    #[serde(rename = "d", default, skip_serializing_if = "std::ops::Not::not")]
    pub dir: bool,
}

/// Una tarea de un plan. Las fechas, en segundos.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub name: String,
    pub level: u8,
    pub start: i64,
    pub finish: i64,
    /// De 0 a 100.
    pub done: u8,
    pub critical: bool,
    pub milestone: bool,
    /// Agrupa a las que siguen.
    pub summary: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    /// Dato y valor. El dato es una clave que la ventana traduce.
    pub facts: Vec<(String, String)>,
    pub entries: Vec<Entry>,
    /// Cuántos archivos hay, sin las carpetas, y cuánto miden ya descomprimidos.
    pub files: u64,
    pub bytes: u64,
    pub tasks: Vec<Task>,
    /// La imagen es el icono del programa, no una vista de lo que hay.
    pub icon: bool,
}

impl Card {
    fn fact(&mut self, key: &str, value: impl Into<String>) {
        let value: String = value.into();
        let value = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        if !value.is_empty() {
            let value = value.chars().filter(|c| !c.is_control() || *c == '\n').take(MAX_FACT).collect();
            self.facts.push((key.into(), value));
        }
    }
}

/// Lo que se junta mientras se recorre un archivo.
struct Found {
    card: Card,
    cut: bool,
    until: Instant,
    image: Option<DynamicImage>,
}

impl Found {
    fn new() -> Self {
        Self { card: Card::default(), cut: false, until: Instant::now() + MAX_TIME, image: None }
    }

    fn add(&mut self, path: &str, size: u64, dir: bool) {
        let path = path.trim_start_matches("./").trim_end_matches('/');
        if path.is_empty() || path == "." {
            return;
        }
        if !dir {
            self.card.files += 1;
            self.card.bytes = self.card.bytes.saturating_add(size);
        }
        if self.card.entries.len() < MAX_ENTRIES {
            let path = path.chars().map(|c| if c.is_control() { '\u{fffd}' } else { c }).take(MAX_NAME).collect();
            self.card.entries.push(Entry { path, size, dir });
        } else {
            self.cut = true;
        }
    }

    /// ¿Ya se tardó demasiado?
    fn late(&mut self) -> bool {
        let late = Instant::now() > self.until;
        self.cut |= late;
        late
    }

    fn view(mut self, format: &str) -> View {
        self.card.entries.sort_by_cached_key(|e| e.path.to_lowercase());
        let image = self.image.and_then(|i| png(&i));
        View {
            kind: ViewKind::Ficha,
            format: Some(format.into()),
            images: image.into_iter().map(Photo).collect(),
            cut: self.cut,
            card: Some(Box::new(self.card)),
            ..View::default()
        }
    }
}

fn png(i: &DynamicImage) -> Option<Vec<u8>> {
    let i = if i.width().max(i.height()) > IMAGE_PX { i.thumbnail(IMAGE_PX, IMAGE_PX) } else { i.clone() };
    let mut out = Vec::new();
    i.to_rgba8().write_with_encoder(PngEncoder::new(&mut out)).ok()?;
    Some(out)
}

type Res<T> = Result<T, ExtractError>;

fn bad(what: &str) -> ExtractError {
    ExtractError::Other(what.into())
}

/// La ficha de `path`, o `None` si no es algo que se sepa mirar por dentro.
pub(crate) fn view(path: &Path, ext: &str) -> Res<Option<View>> {
    let mut f = File::open(path)?;
    let mut head = Vec::new();
    f.by_ref().take(1024).read_to_end(&mut head)?;
    f.seek(SeekFrom::Start(0))?;
    let mut r = BufReader::new(f);
    let mut out = Found::new();
    let is = |m: &[u8]| head.starts_with(m);
    let format = match ext {
        "iurp" => {
            plan::read(r, &mut out)?;
            "iurp"
        }
        "mid" | "midi" | "kar" | "rmi" if is(b"MThd") || is(b"RIFF") => {
            midi::read(r, &mut out)?;
            "midi"
        }
        "stl" | "obj" | "glb" | "ply" => {
            out.image = Some(mesh::read(path, ext, IMAGE_PX, Some(&mut out.card))?);
            "3d"
        }
        _ if blend::is(&mut r)? => {
            blend::read(r, &mut out)?;
            "blend"
        }
        _ if inner::has(ext) && is(b"PK\x03\x04") => {
            inner::card(path, ext, &mut out)?;
            ext
        }
        _ if is(b"PK\x03\x04") || is(b"PK\x05\x06") => {
            pack::zip(r, &mut out)?;
            match ext {
                "jar" | "war" => "jar",
                "apk" | "apks" | "xapk" | "aab" => "apk",
                "ipa" => "ipa",
                "msix" | "appx" | "msixbundle" | "appxbundle" => "msix",
                _ => "zip",
            }
        }
        _ if is(b"!<arch>\ndebian-binary") => {
            pack::deb(r, &mut out)?;
            "deb"
        }
        _ if is(b"\xed\xab\xee\xdb") => {
            rpm::read(r, &mut out)?;
            "rpm"
        }
        _ if is(b"7z\xbc\xaf\x27\x1c") => {
            pack::seven(r, &mut out)?;
            "7z"
        }
        _ if is(b"Rar!\x1a\x07") => {
            rar::read(r, &mut out)?;
            "rar"
        }
        _ if head.get(257..262) == Some(b"ustar") => {
            pack::tar(r, &mut out)?;
            "tar"
        }
        _ if pack::packed(&head) => {
            pack::stream(r, path, &mut out)?;
            "comprimido"
        }
        _ if is(b"\x7fELF") && head.get(8..11) == Some(b"AI\x02") => {
            exe::elf(&head, &mut out);
            "appimage"
        }
        _ if is(b"MZ") => {
            exe::pe(r, &mut out)?;
            "exe"
        }
        _ if is(b"hsqs") => {
            if ext == "snap" {
                "snap"
            } else {
                "squashfs"
            }
        }
        "flatpak" => "flatpak",
        "msi" => "msi",
        "dmg" => "dmg",
        "vhd" | "vhdx" | "vmdk" | "vdi" | "qcow2" | "ova" => "disco-virtual",
        _ => {
            if !disk::read(&mut r, &mut out)? {
                return Ok(None);
            }
            "iso"
        }
    };
    Ok(Some(out.view(format)))
}

/// Formatos que traen dentro su propia imagen, o que se dibujan sin abrir otro programa.
pub(crate) fn has_image(ext: &str) -> bool {
    inner::has(ext) || matches!(ext, "blend" | "stl" | "obj" | "glb" | "ply")
}

pub(crate) fn image(path: &Path, ext: &str, px: u32) -> Res<DynamicImage> {
    match ext {
        "stl" | "obj" | "glb" | "ply" => mesh::read(path, ext, px, None),
        "blend" => {
            let mut out = Found::new();
            blend::read(BufReader::new(File::open(path)?), &mut out)?;
            out.image.ok_or_else(|| bad("sin miniatura"))
        }
        _ => {
            let mut out = Found::new();
            inner::card(path, ext, &mut out)?;
            out.image.ok_or_else(|| bad("sin miniatura"))
        }
    }
}

/// Bytes exactos, o error si se acaba antes.
fn take<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b)?;
    Ok(b)
}

/// Hasta `n` bytes, sin reservar de golpe lo que diga el archivo.
fn some(r: &mut impl Read, n: u64) -> io::Result<Vec<u8>> {
    let mut v = Vec::new();
    r.by_ref().take(n).read_to_end(&mut v)?;
    Ok(v)
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;

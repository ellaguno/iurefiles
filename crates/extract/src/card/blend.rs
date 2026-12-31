//! Un archivo de Blender, sin Blender: la imagen que guarda dentro y cuántas cosas tiene. No se
//! dibuja la escena, que puede tardar horas; solo se recorren sus bloques.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};

use image::{DynamicImage, RgbaImage};

use super::{Found, Res, le32, some, take};

const MAX_SIDE: usize = 2048;

/// ¿Es de Blender? También comprimido, que por fuera parece otra cosa.
pub fn is(r: &mut (impl BufRead + Seek)) -> io::Result<bool> {
    let mut head = Vec::new();
    r.by_ref().take(256 * 1024).read_to_end(&mut head)?;
    r.seek(SeekFrom::Start(0))?;
    if !super::pack::packed(&head) {
        return Ok(head.starts_with(b"BLENDER"));
    }
    let mut b = Vec::new();
    // Aquí solo está el principio, así que terminará en error; basta con lo que alcance.
    if let Ok(z) = super::pack::inflate(head.as_slice()) {
        let _ = z.take(7).read_to_end(&mut b);
    }
    Ok(b == b"BLENDER")
}

/// Avanzar sin leer, si se puede.
trait Source: Read {
    fn skip(&mut self, n: u64) -> io::Result<()>;
}

struct Plain<R>(R);
struct Packed<R>(R);

impl<R: Read> Read for Plain<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}

impl<R: Read> Read for Packed<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}

impl<R: Read + Seek> Source for Plain<BufReader<R>> {
    fn skip(&mut self, n: u64) -> io::Result<()> {
        self.0.seek_relative(i64::try_from(n).map_err(io::Error::other)?)
    }
}

impl<R: Read> Source for Packed<R> {
    fn skip(&mut self, n: u64) -> io::Result<()> {
        io::copy(&mut self.0.by_ref().take(n), &mut io::sink()).map(|_| ())
    }
}

pub fn read<R: Read + Seek>(mut r: BufReader<R>, out: &mut Found) -> Res<()> {
    if r.fill_buf()?.starts_with(b"BLENDER") {
        blocks(&mut Plain(r), out)
    } else {
        blocks(&mut Packed(BufReader::with_capacity(256 * 1024, super::pack::inflate(r)?)), out)
    }
}

fn blocks(r: &mut dyn Source, out: &mut Found) -> Res<()> {
    let h: [u8; 12] = take(&mut &mut *r)?;
    // Desde la 5.0 el encabezado dice cuánto mide, y los bloques admiten más de 2 GB.
    let new = h.get(7..9) == Some(b"17");
    let (version, pointer, big) = if new {
        let rest: [u8; 5] = take(&mut &mut *r)?;
        (String::from_utf8_lossy(&rest).parse::<u32>().unwrap_or(0), 8, false)
    } else {
        let v = String::from_utf8_lossy(h.get(9..12).unwrap_or_default()).parse().unwrap_or(0);
        (v, if h.get(7) == Some(&b'-') { 8 } else { 4 }, h.get(8) == Some(&b'V'))
    };
    out.card.fact("version", format!("{}.{}", version / 100, version % 100));
    let mut n: BTreeMap<&str, u32> = BTreeMap::new();
    while !out.late() {
        let size = if new { 32 } else { 16 + pointer };
        let b = some(&mut &mut *r, size)?;
        let Some(code) = b.get(..4).filter(|_| b.len() as u64 == size) else { break };
        let len = if new {
            b.get(16..24).and_then(|b| b.try_into().ok()).map_or(0, u64::from_le_bytes)
        } else if big {
            u64::from(super::be32(&b, 4).unwrap_or(0))
        } else {
            u64::from(le32(&b, 4).unwrap_or(0))
        };
        match code {
            b"ENDB" => break,
            b"TEST" if out.image.is_none() && len < (MAX_SIDE * MAX_SIDE * 4 + 8) as u64 => {
                let data = some(&mut &mut *r, len)?;
                out.image = picture(&data, big);
                continue;
            }
            b"SC\0\0" => *n.entry("escenas").or_default() += 1,
            b"OB\0\0" => *n.entry("objetos").or_default() += 1,
            b"ME\0\0" => *n.entry("mallas").or_default() += 1,
            b"MA\0\0" => *n.entry("materiales").or_default() += 1,
            b"IM\0\0" => *n.entry("imagenes").or_default() += 1,
            b"CA\0\0" => *n.entry("camaras").or_default() += 1,
            b"AC\0\0" => *n.entry("animaciones").or_default() += 1,
            _ => {}
        }
        r.skip(len)?;
    }
    for (k, v) in n {
        out.card.fact(k, v.to_string());
    }
    Ok(())
}

/// Ancho, alto y los pixeles, con el renglón de abajo primero.
fn picture(d: &[u8], big: bool) -> Option<DynamicImage> {
    let side = |at| if big { super::be32(d, at) } else { le32(d, at) };
    let (w, h) = (side(0)? as usize, side(4)? as usize);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let px = d.get(8..8 + w * h * 4)?;
    let up: Vec<u8> = px.chunks_exact(w * 4).rev().flatten().copied().collect();
    // Una imagen vacía no dice nada.
    if up.iter().all(|b| *b == 0) {
        return None;
    }
    RgbaImage::from_raw(w as u32, h as u32, up).map(DynamicImage::ImageRgba8)
}

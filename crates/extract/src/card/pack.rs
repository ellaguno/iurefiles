//! Comprimidos y paquetes: `.zip`, `.tar.*`, `.7z`, `.gz` y `.deb`.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use super::{Found, MAX_ENTRIES, MAX_INFLATE, Res, bad, some, take};
use crate::picture;

type File_ = BufReader<File>;

pub fn zip(r: File_, out: &mut Found) -> Res<()> {
    let mut z = zip::ZipArchive::new(r)?;
    if let Ok(c) = std::str::from_utf8(z.comment()) {
        out.card.fact("nota", c);
    }
    let mut locked = false;
    for i in 0..z.len() {
        if i < MAX_ENTRIES && !out.late() {
            let f = z.by_index_raw(i)?;
            locked |= f.encrypted();
            out.add(f.name(), f.size(), f.is_dir());
        } else {
            out.cut = true;
            out.card.files += u64::from(!z.name_for_index(i).is_some_and(|n| n.ends_with('/')));
        }
    }
    if locked {
        out.card.fact("protegido", "zip");
    }
    if let Ok(f) = z.by_name("META-INF/MANIFEST.MF") {
        manifest(&String::from_utf8_lossy(&some(&mut f.take(64 * 1024), u64::MAX)?), out);
    }
    Ok(())
}

/// El de un `.jar`.
fn manifest(text: &str, out: &mut Found) {
    for (from, to) in [
        ("Implementation-Title", "nombre"),
        ("Implementation-Version", "version"),
        ("Implementation-Vendor", "autor"),
        ("Main-Class", "programa"),
    ] {
        if let Some(v) = field(text, from) {
            out.card.fact(to, v);
        }
    }
}

/// `Clave: valor`, con sus renglones de continuación.
fn field(text: &str, key: &str) -> Option<String> {
    let mut lines = text.lines();
    let first = lines.find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
    let mut v = first.trim().to_string();
    for l in lines.take_while(|l| l.starts_with(' ')) {
        v.push('\n');
        // Un renglón vacío se escribe con un punto.
        v.push_str(if l.trim() == "." { "" } else { l.trim() });
    }
    Some(v)
}

pub fn seven(mut r: File_, out: &mut Found) -> Res<()> {
    let a = sevenz_rust2::Archive::read(&mut r, &sevenz_rust2::Password::empty());
    let a = match a {
        Ok(a) => a,
        Err(sevenz_rust2::Error::PasswordRequired | sevenz_rust2::Error::MaybeBadPassword(_)) => {
            out.card.fact("protegido", "nombres");
            return Ok(());
        }
        // Con los nombres cifrados no se sabe ni cuántos archivos son.
        Err(sevenz_rust2::Error::UnsupportedCompressionMethod(m)) if m.contains("AES") => {
            out.card.fact("protegido", "nombres");
            return Ok(());
        }
        Err(e) => return Err(bad(&e.to_string())),
    };
    for f in &a.files {
        out.add(&f.name().replace('\\', "/"), f.size(), f.is_directory());
    }
    Ok(())
}

/// ¿Es un solo archivo comprimido (`.gz`, `.xz`, `.zst`, `.bz2`)?
pub fn packed(head: &[u8]) -> bool {
    [&b"\x1f\x8b"[..], b"\xfd7zXZ\0", b"\x28\xb5\x2f\xfd", b"BZh"].iter().any(|m| head.starts_with(m))
}

pub fn inflate<'a>(mut r: impl BufRead + 'a) -> Res<Box<dyn Read + 'a>> {
    let head = r.fill_buf()?;
    Ok(if head.starts_with(b"\x1f\x8b") {
        Box::new(flate2::bufread::MultiGzDecoder::new(r).take(MAX_INFLATE))
    } else if head.starts_with(b"\xfd7zXZ\0") {
        Box::new(lzma_rust2::XzReader::new_mem_limit(r, true, 512 * 1024).take(MAX_INFLATE))
    } else if head.starts_with(b"\x28\xb5\x2f\xfd") {
        Box::new(Zstd { now: None, next: Some(r) }.take(MAX_INFLATE))
    } else if head.starts_with(b"BZh") {
        Box::new(bzip2::bufread::MultiBzDecoder::new(r).take(MAX_INFLATE))
    } else {
        Box::new(r)
    })
}

/// Varios bloques seguidos, como los que escribe Blender; el lector solo entiende uno.
struct Zstd<R: BufRead> {
    now: Option<ruzstd::decoding::StreamingDecoder<R, ruzstd::decoding::FrameDecoder>>,
    next: Option<R>,
}

impl<R: BufRead> Read for Zstd<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.now.is_none() {
                let Some(mut r) = self.next.take() else { return Ok(0) };
                // Lo que sigue puede ser el índice de bloques, que no lleva datos.
                if !r.fill_buf()?.starts_with(b"\x28\xb5\x2f\xfd") {
                    return Ok(0);
                }
                let d = ruzstd::decoding::StreamingDecoder::new(r).map_err(|e| io::Error::other(e.to_string()))?;
                self.now = Some(d);
            }
            let Some(d) = &mut self.now else { return Ok(0) };
            let n = d.read(buf)?;
            if n > 0 || buf.is_empty() {
                return Ok(n);
            }
            self.next = self.now.take().map(|d| d.into_inner());
        }
    }
}

/// Un `.tar.gz`, o un solo archivo comprimido.
pub fn stream(r: File_, path: &Path, out: &mut Found) -> Res<()> {
    let mut r = BufReader::with_capacity(64 * 1024, inflate(r)?);
    let mut head = Vec::new();
    r.by_ref().take(512).read_to_end(&mut head)?;
    let is_tar = head.get(257..262) == Some(b"ustar");
    let mut r = io::Cursor::new(head).chain(r);
    if is_tar {
        return tar(r, out);
    }
    let mut n = 0;
    let mut buf = vec![0; 256 * 1024];
    while !out.late() {
        match r.read(&mut buf)? {
            0 => break,
            k => n += k as u64,
        }
    }
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    out.add(&name, n, false);
    Ok(())
}

pub fn tar(r: impl Read, out: &mut Found) -> Res<()> {
    tar_with(r, out, |_, _, _| Ok(()))
}

/// Recorre un tar; `each` puede leer los que le interesen.
fn tar_with(
    r: impl Read,
    out: &mut Found,
    mut each: impl FnMut(&str, u64, &mut dyn Read) -> io::Result<()>,
) -> Res<()> {
    let mut a = tar::Archive::new(r);
    for e in a.entries()? {
        // Lo que alcanzó a leerse de un archivo cortado también sirve.
        let Ok(mut e) = e else {
            out.cut = true;
            break;
        };
        let name = String::from_utf8_lossy(&e.path_bytes()).into_owned();
        let (size, dir) = (e.size(), e.header().entry_type().is_dir());
        out.add(&name, size, dir);
        each(&name, size, &mut e)?;
        if out.late() {
            break;
        }
    }
    Ok(())
}

/// Un paquete de Debian: sus datos, sus archivos y el icono del programa.
pub fn deb(mut r: File_, out: &mut Found) -> Res<()> {
    let _magic: [u8; 8] = take(&mut r)?;
    let mut at = 8u64;
    while let Ok(h) = take::<60>(&mut r) {
        let text = |a: usize, b: usize| String::from_utf8_lossy(h.get(a..b).unwrap_or_default()).trim().to_string();
        let name = text(0, 16);
        let size: u64 = text(48, 58).parse().map_err(|_| bad("paquete dañado"))?;
        at += 60;
        if name.starts_with("control.tar") {
            let part = inflate(BufReader::new(r.by_ref().take(size)))?;
            let mut control = String::new();
            tar_with(part, &mut Found::new(), |n, _, r| {
                if n.trim_start_matches("./") == "control" {
                    control = String::from_utf8_lossy(&some(&mut &mut *r, 256 * 1024)?).into_owned();
                }
                Ok(())
            })?;
            control_facts(&control, out);
        } else if name.starts_with("data.tar") {
            let part = inflate(BufReader::with_capacity(64 * 1024, r.by_ref().take(size)))?;
            let mut best: Option<(u32, String, Vec<u8>)> = None;
            tar_with(part, out, |n, size, r| {
                let rank = icon_rank(n);
                if rank > best.as_ref().map_or(0, |b| b.0) && size < 4 * 1024 * 1024 {
                    best = Some((rank, n.to_string(), some(&mut &mut *r, size)?));
                }
                Ok(())
            })?;
            if let Some((_, name, data)) = best {
                out.image = if name.ends_with(".svg") {
                    crate::graphic::svg(&data, 256).ok()
                } else {
                    picture::bitmap(data).ok()
                };
                out.card.icon = out.image.is_some();
            }
        }
        at = at.saturating_add(size).saturating_add(size % 2);
        r.seek(SeekFrom::Start(at))?;
    }
    Ok(())
}

fn control_facts(text: &str, out: &mut Found) {
    for (from, to) in [
        ("Package", "nombre"),
        ("Version", "version"),
        ("Architecture", "arquitectura"),
        ("Maintainer", "autor"),
        ("Homepage", "sitio"),
        ("Description", "descripcion"),
        ("Depends", "requiere"),
    ] {
        if let Some(v) = field(text, from) {
            out.card.fact(to, v);
        }
    }
}

/// Qué tan bueno es un archivo del paquete como icono; 0, no lo es.
pub fn icon_rank(name: &str) -> u32 {
    let name = name.trim_start_matches("./").trim_start_matches('/');
    let Some(rest) = name.strip_prefix("usr/share/icons/hicolor/") else {
        let pix = name.starts_with("usr/share/pixmaps/") && (name.ends_with(".png") || name.ends_with(".svg"));
        return u32::from(pix);
    };
    if !rest.contains("/apps/") || rest.contains("symbolic") {
        return 0;
    }
    if rest.starts_with("scalable/") && rest.ends_with(".svg") {
        return 300;
    }
    let side: u32 = rest.split(['x', '/']).next().and_then(|s| s.parse().ok()).unwrap_or(0);
    // Más grande que 512 no se nota y tarda más.
    if rest.ends_with(".png") && side <= 512 { side.max(2) } else { 0 }
}

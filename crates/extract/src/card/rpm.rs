//! Paquetes de Fedora, openSUSE y parecidos. Los nombres van en el encabezado: no hay que descomprimir.

use std::io::{Read, Seek, SeekFrom};

use super::{Found, Res, bad, be32, some, take};

const MAX_HEADER: u64 = 64 * 1024 * 1024;

struct Header {
    /// Clave, tipo, posición y cuántos.
    index: Vec<(u32, u32, usize, usize)>,
    data: Vec<u8>,
}

impl Header {
    fn read(r: &mut impl Read) -> Res<Self> {
        let h: [u8; 16] = take(r)?;
        let (n, size) = (be32(&h, 8).unwrap_or(0) as u64, be32(&h, 12).unwrap_or(0) as u64);
        if !h.starts_with(b"\x8e\xad\xe8") || n * 16 + size > MAX_HEADER {
            return Err(bad("paquete dañado"));
        }
        let index = some(r, n * 16)?;
        let data = some(r, size)?;
        let index = index
            .chunks_exact(16)
            .filter_map(|c| Some((be32(c, 0)?, be32(c, 4)?, be32(c, 8)? as usize, be32(c, 12)? as usize)));
        Ok(Self { index: index.collect(), data })
    }

    fn find(&self, tag: u32) -> Option<(usize, usize)> {
        self.index.iter().find(|i| i.0 == tag).map(|i| (i.2, i.3))
    }

    fn texts(&self, tag: u32) -> impl Iterator<Item = String> {
        let (at, n) = self.find(tag).unwrap_or((usize::MAX, 0));
        let rest = self.data.get(at..).unwrap_or_default();
        rest.split(|b| *b == 0).take(n).map(|b| String::from_utf8_lossy(b).into_owned())
    }

    fn text(&self, tag: u32) -> String {
        self.texts(tag).next().unwrap_or_default()
    }

    fn numbers(&self, tag: u32, bytes: usize) -> Vec<u64> {
        let Some((at, n)) = self.find(tag) else { return Vec::new() };
        let all = self.data.get(at..).unwrap_or_default().chunks_exact(bytes).take(n);
        all.map(|c| c.iter().fold(0, |v, b| v << 8 | u64::from(*b))).collect()
    }
}

pub fn read(mut r: impl Read + Seek, out: &mut Found) -> Res<()> {
    r.seek(SeekFrom::Start(96))?;
    let _signature = Header::read(&mut r)?;
    // El siguiente empieza en un múltiplo de ocho.
    let at = r.stream_position()?;
    r.seek(SeekFrom::Start(at.next_multiple_of(8)))?;
    let h = Header::read(&mut r)?;
    let c = &mut out.card;
    c.fact("nombre", h.text(1000));
    c.fact("version", format!("{}-{}", h.text(1001), h.text(1002)));
    c.fact("arquitectura", h.text(1022));
    c.fact("autor", Some(h.text(1011)).filter(|v| !v.is_empty()).unwrap_or_else(|| h.text(1015)));
    c.fact("licencia", h.text(1014));
    c.fact("sitio", h.text(1020));
    c.fact("descripcion", format!("{}\n{}", h.text(1004), h.text(1005)));
    let dirs: Vec<String> = h.texts(1118).collect();
    let (index, sizes, modes) = (h.numbers(1116, 4), h.numbers(1028, 4), h.numbers(1030, 2));
    for (i, name) in h.texts(1117).enumerate() {
        let dir = index.get(i).and_then(|d| dirs.get(usize::try_from(*d).ok()?)).map_or("", String::as_str);
        let is_dir = modes.get(i).is_some_and(|m| m & 0o170_000 == 0o040_000);
        out.add(&format!("{dir}{name}"), sizes.get(i).copied().unwrap_or(0), is_dir);
    }
    Ok(())
}

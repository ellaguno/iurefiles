//! Imágenes de CD y DVD (ISO 9660, con los nombres largos de Joliet o Rock Ridge).

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};

use super::{Found, Res, le32, some};

const SECTOR: u64 = 2048;
const MAX_DIR: u64 = 16 * 1024 * 1024;

/// `false` si no es un disco.
pub fn read(r: &mut (impl Read + Seek), out: &mut Found) -> Res<bool> {
    let (mut root, mut joliet) = (None, false);
    let mut boots = false;
    for i in 16..32 {
        r.seek(SeekFrom::Start(i * SECTOR))?;
        let d = some(r, SECTOR)?;
        if d.len() < 2048 || d.get(1..6) != Some(b"CD001") {
            break;
        }
        let record = |d: &[u8]| Some((le32(d, 158)?, le32(d, 166)?));
        match d.first() {
            Some(0) => boots = true,
            Some(1) => {
                root = record(&d);
                let text = |a: usize, b: usize| String::from_utf8_lossy(d.get(a..b).unwrap_or_default()).into_owned();
                out.card.fact("volumen", text(40, 72));
                out.card.fact("autor", text(318, 446));
                out.card.fact("programa", text(574, 702));
                let day = text(813, 821);
                if let (Some(y), Some(m), Some(d)) = (day.get(..4), day.get(4..6), day.get(6..8))
                    && y.parse().is_ok_and(|y: u32| y > 1980)
                {
                    out.card.fact("creado", format!("{y}-{m}-{d}"));
                }
            }
            Some(2) if d.get(88..91).is_some_and(|e| e.starts_with(b"%/")) => {
                root = record(&d);
                joliet = true;
            }
            Some(255) => break,
            _ => {}
        }
    }
    let Some(root) = root else { return Ok(false) };
    if boots {
        out.card.fact("arranca", "si");
    }
    let mut seen = HashSet::new();
    let mut todo = vec![(String::new(), root.0, root.1)];
    while let Some((path, at, size)) = todo.pop() {
        if !seen.insert(at) || out.late() {
            continue;
        }
        r.seek(SeekFrom::Start(u64::from(at) * SECTOR))?;
        let d = some(r, u64::from(size).min(MAX_DIR))?;
        let mut i = 0;
        while i < d.len() {
            let n = usize::from(d.get(i).copied().unwrap_or(0));
            if n < 34 {
                // El resto del sector va vacío.
                i = (i / 2048 + 1) * 2048;
                continue;
            }
            let Some(e) = d.get(i..i + n) else { break };
            i += n;
            let (Some(at), Some(size)) = (le32(e, 2), le32(e, 10)) else { break };
            let raw = e.get(33..33 + usize::from(e.get(32).copied().unwrap_or(0))).unwrap_or_default();
            if matches!(raw, [0] | [1]) {
                continue;
            }
            let name = if joliet { wide(raw) } else { rock(e, raw).unwrap_or_else(|| plain(raw)) };
            let dir = e.get(25).is_some_and(|f| f & 2 != 0);
            let full = if path.is_empty() { name } else { format!("{path}/{name}") };
            out.add(&full, if dir { 0 } else { u64::from(size) }, dir);
            if dir {
                todo.push((full, at, size));
            }
        }
    }
    Ok(true)
}

fn wide(raw: &[u8]) -> String {
    let units = raw.chunks_exact(2).filter_map(|c| Some(u16::from_be_bytes(c.try_into().ok()?)));
    let s: String = char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect();
    unversioned(&s)
}

fn plain(raw: &[u8]) -> String {
    unversioned(&String::from_utf8_lossy(raw))
}

/// Sin el `;1` del final.
fn unversioned(s: &str) -> String {
    s.split(';').next().unwrap_or_default().trim_end_matches('.').to_string()
}

/// El nombre de Unix, si el disco lo trae.
fn rock(e: &[u8], raw: &[u8]) -> Option<String> {
    let mut i = 33 + raw.len() + usize::from(raw.len().is_multiple_of(2));
    let mut name = Vec::new();
    while let Some(h) = e.get(i..i + 4) {
        let n = usize::from(h.get(2).copied().unwrap_or(0));
        if n < 4 {
            break;
        }
        if h.starts_with(b"NM") {
            name.extend_from_slice(e.get(i + 5..i + n)?);
        }
        i += n;
    }
    (!name.is_empty()).then(|| String::from_utf8_lossy(&name).into_owned())
}

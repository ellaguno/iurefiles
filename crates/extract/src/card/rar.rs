//! Los nombres de un `.rar`, de sus encabezados. No se descomprime nada.

use std::io::{Read, Seek, SeekFrom};

use super::{Found, Res, le16, le32, some, take};

const MAX_HEADER: u64 = 2 * 1024 * 1024;

pub fn read(mut r: impl Read + Seek, out: &mut Found) -> Res<()> {
    let magic: [u8; 7] = take(&mut r)?;
    if magic.ends_with(&[1]) {
        let _zero: [u8; 1] = take(&mut r)?;
        five(r, out)
    } else {
        four(r, out)
    }
}

/// Un número de largo variable: siete bits por byte.
fn vint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let (first, rest) = b.split_first()?;
        *b = rest;
        v |= u64::from(first & 0x7f) << shift;
        if first & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

fn five(mut r: impl Read + Seek, out: &mut Found) -> Res<()> {
    while !out.late() {
        let at = r.stream_position()?;
        let head = some(&mut r, 16)?;
        // Suma de comprobación y tamaño del encabezado.
        let Some(mut b) = head.get(4..) else { break };
        let before = b.len();
        let Some(size) = vint(&mut b).filter(|s| (1..=MAX_HEADER).contains(s)) else { break };
        let start = at + 4 + (before - b.len()) as u64;
        r.seek(SeekFrom::Start(start))?;
        let block = some(&mut r, size)?;
        let Some((kind, data)) = entry(&block, out) else { break };
        match kind {
            // Cifrado desde los nombres.
            4 => {
                out.card.fact("protegido", "nombres");
                break;
            }
            5 => break,
            _ => {}
        }
        let next = start.saturating_add(size).saturating_add(data);
        if next <= at {
            break;
        }
        r.seek(SeekFrom::Start(next))?;
    }
    Ok(())
}

/// El tipo de un bloque y cuánto miden sus datos.
fn entry(mut b: &[u8], out: &mut Found) -> Option<(u64, u64)> {
    let (kind, flags) = (vint(&mut b)?, vint(&mut b)?);
    if flags & 1 != 0 {
        vint(&mut b)?;
    }
    let data = if flags & 2 != 0 { vint(&mut b)? } else { 0 };
    if kind == 2 {
        let file = vint(&mut b)?;
        let (size, _attributes) = (vint(&mut b)?, vint(&mut b)?);
        b = b.get(if file & 2 != 0 { 4 } else { 0 }..)?;
        b = b.get(if file & 4 != 0 { 4 } else { 0 }..)?;
        let (_method, _system) = (vint(&mut b)?, vint(&mut b)?);
        let n = usize::try_from(vint(&mut b)?).ok()?;
        out.add(&String::from_utf8_lossy(b.get(..n)?), size, file & 1 != 0);
    }
    Some((kind, data))
}

fn four(mut r: impl Read + Seek, out: &mut Found) -> Res<()> {
    while !out.late() {
        let at = r.stream_position()?;
        let Ok(h) = take::<7>(&mut r) else { break };
        let (kind, flags) = (h.get(2).copied().unwrap_or(0), le16(&h, 3).unwrap_or(0));
        let size = u64::from(le16(&h, 5).unwrap_or(0));
        let rest = some(&mut r, size.saturating_sub(7))?;
        let mut data = if flags & 0x8000 != 0 { u64::from(le32(&rest, 0).unwrap_or(0)) } else { 0 };
        if kind == 0x73 && flags & 0x80 != 0 {
            out.card.fact("protegido", "nombres");
            break;
        }
        if kind == 0x74 {
            let big = flags & 0x100 != 0;
            let high = |at| if big { u64::from(le32(&rest, at).unwrap_or(0)) << 32 } else { 0 };
            data |= high(25);
            let size = u64::from(le32(&rest, 4).unwrap_or(0)) | high(29);
            let (from, n) = (if big { 33 } else { 25 }, usize::from(le16(&rest, 19).unwrap_or(0)));
            let name = rest.get(from..from + n).unwrap_or_default();
            // Tras un cero viene el mismo nombre en Unicode, comprimido a su manera.
            let name = name.split(|b| *b == 0).next().unwrap_or_default();
            out.add(&String::from_utf8_lossy(name).replace('\\', "/"), size, flags & 0xe0 == 0xe0);
        }
        let next = at.saturating_add(size).saturating_add(data);
        if kind == 0x7b || next <= at {
            break;
        }
        r.seek(SeekFrom::Start(next))?;
    }
    Ok(())
}

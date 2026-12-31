//! Programas: qué son, de quién y para qué equipo. Nunca se ejecutan.

use std::io::{Read, Seek, SeekFrom};

use super::{Found, Res, le16, le32, some};

const MAX_RESOURCES: u64 = 32 * 1024 * 1024;

pub fn elf(head: &[u8], out: &mut Found) {
    let arch = match le16(head, 18) {
        Some(0x3e) => "x86-64",
        Some(0xb7) => "ARM64",
        Some(0x03) => "x86",
        Some(0x28) => "ARM",
        _ => "",
    };
    out.card.fact("arquitectura", arch);
}

pub fn pe(mut r: impl Read + Seek, out: &mut Found) -> Res<()> {
    let head = some(&mut r, 4096)?;
    let Some(at) = le32(&head, 0x3c).map(|a| a as usize).filter(|a| head.get(*a..a + 4) == Some(b"PE\0\0")) else {
        return Ok(());
    };
    let arch = match le16(&head, at + 4) {
        Some(0x8664) => "x86-64",
        Some(0xaa64) => "ARM64",
        Some(0x14c) => "x86",
        _ => "",
    };
    let (sections, optional) = (le16(&head, at + 6).unwrap_or(0), le16(&head, at + 20).unwrap_or(0));
    let table = at + 24 + usize::from(optional);
    let rsrc = (0..usize::from(sections)).find_map(|i| {
        let s = head.get(table + i * 40..table + (i + 1) * 40)?;
        s.starts_with(b".rsrc\0").then(|| Some((le32(s, 20)?, le32(s, 16)?)))?
    });
    if let Some((at, size)) = rsrc {
        r.seek(SeekFrom::Start(u64::from(at)))?;
        let data = some(&mut r, u64::from(size).min(MAX_RESOURCES))?;
        for (key, name) in [
            ("ProductName", "nombre"),
            ("ProductVersion", "version"),
            ("CompanyName", "autor"),
            ("FileDescription", "descripcion"),
        ] {
            if let Some(v) = version(&data, key) {
                out.card.fact(name, v);
            }
        }
        let has = |t: &[u8]| data.windows(t.len()).any(|w| w == t);
        if has(b"Nullsoft.NSIS") {
            out.card.fact("instalador", "NSIS");
        } else if has(b"JR.Inno.Setup") {
            out.card.fact("instalador", "Inno Setup");
        }
        out.image = crate::graphic::biggest_png(&data);
        out.card.icon = true;
    }
    out.card.fact("arquitectura", arch);
    Ok(())
}

/// Un texto de la información de versión: su nombre y su valor, en UTF-16.
fn version(data: &[u8], key: &str) -> Option<String> {
    let wide: Vec<u8> = key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let at = data.windows(wide.len()).position(|w| w == wide)? + wide.len();
    let units = data.get(at..)?.chunks_exact(2).filter_map(|c| Some(u16::from_le_bytes(c.try_into().ok()?)));
    let v: Vec<u16> = units.skip_while(|u| *u == 0).take_while(|u| *u != 0).take(300).collect();
    Some(String::from_utf16_lossy(&v))
}

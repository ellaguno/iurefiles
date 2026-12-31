//! Un MIDI no trae sonido, sino notas: se muestra cuánto dura, sus pistas y las notas dibujadas.

use std::io::Read;

use tiny_skia::{PathBuilder, Rect, Transform};

use super::{Found, Res, bad, some};
use crate::ooxml::Rgb;
use crate::paper::Canvas;

const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_NOTES: usize = 200_000;
const MAX_TRACKS: usize = 256;
const SIZE: (f32, f32) = (1000.0, 360.0);
const COLORS: [Rgb; 8] = [
    [0x2f, 0x6f, 0xed],
    [0xe0, 0x6c, 0x1f],
    [0x1f, 0x9d, 0x6b],
    [0xc2, 0x3b, 0x7a],
    [0x7a, 0x52, 0xd1],
    [0xb8, 0x8a, 0x00],
    [0x0e, 0x96, 0xa8],
    [0xc9, 0x3c, 0x37],
];

struct Note {
    from: u64,
    to: u64,
    key: u8,
    channel: u8,
}

#[derive(Default)]
struct Song {
    /// Desde qué momento, y cuántos microsegundos dura una negra.
    tempos: Vec<(u64, u32)>,
    notes: Vec<Note>,
    end: u64,
    names: Vec<String>,
    copyright: String,
    meter: String,
}

fn vint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for _ in 0..4 {
        let first = byte(b)?;
        v = v << 7 | u64::from(first & 0x7f);
        if first & 0x80 == 0 {
            break;
        }
    }
    Some(v)
}

fn byte(b: &mut &[u8]) -> Option<u8> {
    let (first, rest) = b.split_first()?;
    *b = rest;
    Some(*first)
}

pub fn read(mut r: impl Read, out: &mut Found) -> Res<()> {
    let data = some(&mut r, MAX_FILE)?;
    // Los hay envueltos en un RIFF.
    let start = data.windows(4).take(64).position(|w| w == b"MThd").ok_or_else(|| bad("no es un MIDI"))?;
    let data = data.get(start..).unwrap_or_default();
    let be16 = |at: usize| data.get(at..at + 2).map_or(0, |b| b.iter().fold(0u16, |v, b| v << 8 | u16::from(*b)));
    let division = be16(12);
    let mut song = Song::default();
    let mut rest = data.get(8 + super::be32(data, 4).unwrap_or(6) as usize..).unwrap_or_default();
    let mut tracks = 0;
    while let (Some(size), true) = (super::be32(rest, 4), tracks < MAX_TRACKS) {
        let body = rest.get(8..).unwrap_or_default();
        let size = (size as usize).min(body.len());
        if rest.starts_with(b"MTrk") {
            tracks += 1;
            // Una pista dañada se queda hasta donde se entendió.
            track(body.get(..size).unwrap_or_default(), &mut song);
        }
        rest = body.get(size..).unwrap_or_default();
    }
    if tracks == 0 {
        return Err(bad("sin pistas"));
    }
    song.tempos.sort_by_key(|t| t.0);
    let secs = song.seconds(division);
    let c = &mut out.card;
    c.fact("duracion", format!("{}:{:02}", secs as u64 / 60, secs as u64 % 60));
    let first = song.tempos.first().map_or(500_000, |t| t.1.max(1));
    c.fact("tempo", format!("{:.0} BPM", 60e6 / f64::from(first)));
    c.fact("compas", song.meter.clone());
    c.fact("notas", song.notes.len().to_string());
    c.fact("autor", song.copyright.clone());
    c.fact("pistas", if song.names.is_empty() { tracks.to_string() } else { song.names.join("\n") });
    out.image = draw(&song);
    Ok(())
}

fn track(mut b: &[u8], song: &mut Song) -> Option<()> {
    let (mut at, mut last) = (0u64, 0u8);
    let mut on: std::collections::HashMap<(u8, u8), u64> = std::collections::HashMap::new();
    let text = |b: &[u8]| {
        let (s, _, _) = encoding_rs::WINDOWS_1252.decode(b);
        std::str::from_utf8(b).map_or_else(|_| s.trim().to_string(), |s| s.trim().to_string())
    };
    loop {
        at += vint(&mut b)?;
        song.end = song.end.max(at);
        let mut status = *b.first()?;
        if status & 0x80 == 0 {
            // Se repite la orden anterior.
            status = last;
        } else {
            b = b.get(1..)?;
        }
        match status {
            0xff => {
                let kind = byte(&mut b)?;
                let n = usize::try_from(vint(&mut b)?).ok()?;
                let v = b.get(..n)?;
                b = b.get(n..)?;
                match (kind, v) {
                    (0x02, _) if song.copyright.is_empty() => song.copyright = text(v),
                    (0x03, _) => {
                        let name = text(v);
                        if !name.is_empty() && !song.names.contains(&name) {
                            song.names.push(name);
                        }
                    }
                    (0x51, [x, y, z]) => song.tempos.push((at, u32::from_be_bytes([0, *x, *y, *z]))),
                    (0x58, [n, d, ..]) if song.meter.is_empty() && *d < 8 => song.meter = format!("{n}/{}", 1u32 << d),
                    (0x2f, _) => return Some(()),
                    _ => {}
                }
            }
            0xf0 | 0xf7 => {
                let n = usize::try_from(vint(&mut b)?).ok()?;
                b = b.get(n..)?;
            }
            0x80..=0xef => {
                last = status;
                let one = byte(&mut b)?;
                let two = if matches!(status & 0xf0, 0xc0 | 0xd0) { 0 } else { byte(&mut b)? };
                let (channel, key) = (status & 0x0f, one & 0x7f);
                if matches!(status & 0xf0, 0x80 | 0x90)
                    && let Some(from) = on.remove(&(channel, key))
                    && song.notes.len() < MAX_NOTES
                {
                    song.notes.push(Note { from, to: at, key, channel });
                }
                if status & 0xf0 == 0x90 && two > 0 {
                    on.insert((channel, key), at);
                }
            }
            _ => return None,
        }
    }
}

impl Song {
    fn seconds(&self, division: u16) -> f64 {
        if division & 0x8000 != 0 {
            // Cuadros por segundo y pasos por cuadro.
            let [frames, ticks] = division.to_be_bytes();
            let per = f64::from(frames.wrapping_neg()) * f64::from(ticks.max(1));
            return self.end as f64 / per.max(1.0);
        }
        let per = f64::from(division.max(1));
        let (mut at, mut tempo, mut out) = (0u64, 500_000u32, 0.0);
        for (t, v) in self.tempos.iter().copied().chain([(self.end, 0)]) {
            out += (t.max(at) - at) as f64 / per * f64::from(tempo) / 1e6;
            (at, tempo) = (t.max(at), v);
        }
        out
    }
}

/// Las notas como en un rollo de pianola: de izquierda a derecha, las agudas arriba.
fn draw(s: &Song) -> Option<image::DynamicImage> {
    let (low, high) = s.notes.iter().fold((127, 0), |(l, h), n| (n.key.min(l), n.key.max(h)));
    if s.notes.is_empty() || s.end == 0 {
        return None;
    }
    let mut c = Canvas::new(SIZE.0 as u32, SIZE.1 as u32)?;
    let row = (SIZE.1 - 24.0) / f32::from(high - low + 1).max(12.0);
    let x = |t: u64| 12.0 + (t as f64 / s.end as f64) as f32 * (SIZE.0 - 24.0);
    for channel in 0..16u8 {
        let mut p = PathBuilder::new();
        for n in s.notes.iter().filter(|n| n.channel == channel) {
            let y = 12.0 + f32::from(high - n.key) * row;
            if let Some(r) = Rect::from_xywh(x(n.from), y, (x(n.to) - x(n.from)).max(1.5), (row * 0.85).max(1.5)) {
                p.push_rect(r);
            }
        }
        let color = COLORS.get(usize::from(channel) % COLORS.len()).copied().unwrap_or_default();
        if let Some(p) = p.finish() {
            c.fill(&p, color, 0.85, Transform::identity());
        }
    }
    c.image().map(image::DynamicImage::ImageRgba8)
}

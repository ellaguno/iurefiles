//! La pista de video de un MP4, MOV, MKV o WebM: sus paquetes y sus cuadros.

use std::path::Path;

use craft_media::{ByteSource, CodecParams, FileReader, isobmff, matroska};
use craft_video::TrackDecoder;
use craft_video::frame::VideoFrame;

use crate::frame::{Picture, convert};

pub(crate) type Res<T> = Result<T, String>;

/// Ningún paquete real de video se acerca a esto.
const MAX_PACKET: u32 = 64 * 1024 * 1024;

struct Packet {
    offset: u64,
    size: u32,
    /// Microsegundos desde el principio.
    at: i64,
    key: bool,
}

pub(crate) struct Video {
    file: FileReader,
    params: CodecParams,
    packets: Vec<Packet>,
    /// Bytes que el contenedor quitó del principio de cada paquete.
    prefix: Vec<u8>,
    /// Cuartos de vuelta a la derecha.
    pub turns: u8,
    /// Ancho de cada pixel respecto a su alto.
    pub aspect: f32,
    pub duration: f64,
}

impl Video {
    pub fn open(path: &Path) -> Res<Self> {
        let file = FileReader::open(path).map_err(|e| e.to_string())?;
        let mut head = [0; 4];
        file.read_at(0, &mut head).map_err(|e| e.to_string())?;
        if head == [0x1A, 0x45, 0xDF, 0xA3] { Self::matroska(file) } else { Self::mp4(file) }
    }

    fn mp4(file: FileReader) -> Res<Self> {
        let mut m = isobmff::open(&file).map_err(|e| e.to_string())?;
        let i = m.track_of_kind(isobmff::TrackKind::Video).ok_or("sin video")?;
        let t = m.tracks.swap_remove(i);
        let scale = i64::from(t.timescale.max(1));
        let micros = |v: i64| (i128::from(v) * 1_000_000 / i128::from(scale)) as i64;
        let packets = t.samples.iter().map(|s| Packet {
            offset: s.offset,
            size: s.size,
            at: micros(s.pts.saturating_add(t.edit_offset)),
            key: s.is_sync,
        });
        let aspect = t.video().and_then(|v| v.pixel_aspect).map_or(1.0, |(a, b)| a as f32 / b.max(1) as f32);
        Ok(Self {
            packets: packets.collect(),
            params: t.codec_params(),
            prefix: Vec::new(),
            turns: t.display_rotation().unwrap_or(0),
            aspect,
            duration: t.duration as f64 / scale as f64,
            file,
        })
    }

    fn matroska(file: FileReader) -> Res<Self> {
        let mut m = matroska::open(&file).map_err(|e| e.to_string())?;
        let i = m.tracks.iter().position(|t| t.kind == matroska::TrackKind::Video).ok_or("sin video")?;
        let t = m.tracks.swap_remove(i);
        if !t.frames_readable() {
            return Err("cifrado o comprimido".into());
        }
        let packets: Vec<Packet> = t
            .samples
            .iter()
            .map(|s| Packet { offset: s.offset, size: s.size, at: t.ticks_to_ns(s.pts) / 1000, key: s.keyframe })
            .collect();
        let last = packets.iter().map(|p| p.at).max().unwrap_or(0) as f64 / 1e6;
        let (a, b) = t.video.as_ref().map_or((1, 1), |v| v.pixel_aspect());
        Ok(Self {
            params: t.codec_params(),
            prefix: t.stripped_header().unwrap_or_default().to_vec(),
            turns: t.video.as_ref().and_then(|v| v.display_rotation()).unwrap_or(0),
            aspect: a as f32 / b.max(1) as f32,
            duration: last,
            packets,
            file,
        })
    }

    /// Decodifica desde el cuadro clave anterior a `start` y entrega los cuadros desde `start`, en
    /// orden, hasta que `each` diga que no.
    pub fn frames(&self, start: f64, mut each: impl FnMut(f64, VideoFrame) -> bool) -> Res<()> {
        let start = (start * 1e6) as i64;
        let mut dec = TrackDecoder::new(&self.params).map_err(|e| e.to_string())?;
        let from = self.packets.iter().rposition(|p| p.key && p.at <= start).unwrap_or(0);
        let (mut sent, mut failed) = (false, None);
        // El primero que se enseña puede empezar un poco antes: es el que se ve en ese instante.
        let mut give = |f: VideoFrame| {
            let at = f.pts.unwrap_or(0);
            if at < start - 40_000 {
                return true;
            }
            sent = true;
            each(at as f64 / 1e6, f)
        };
        let mut buf = Vec::new();
        for p in self.packets.get(from..).unwrap_or_default() {
            if p.size > MAX_PACKET {
                return Err("paquete enorme".into());
            }
            buf.clear();
            buf.extend_from_slice(&self.prefix);
            let n = buf.len();
            buf.resize(n + p.size as usize, 0);
            // Un archivo cortado se ve hasta donde llega.
            let Some(body) = buf.get_mut(n..) else { break };
            if self.file.read_at(p.offset, body).is_err() {
                break;
            }
            match dec.decode(&buf, p.at) {
                Ok(v) => {
                    for mut f in v {
                        // Los formatos sin cuadros intermedios no devuelven su hora.
                        f.pts = f.pts.or(Some(p.at));
                        if !give(f) {
                            return Ok(());
                        }
                    }
                }
                Err(e) => failed = Some(e.to_string()),
            }
        }
        for f in dec.flush().unwrap_or_default() {
            if !give(f) {
                return Ok(());
            }
        }
        match failed {
            Some(e) if !sent => Err(e),
            _ => Ok(()),
        }
    }
}

/// Un cuadro para la miniatura: hacia el principio, pero no el primero, que suele ser negro.
pub fn still(path: &Path, px: u32) -> Result<Picture, String> {
    let v = Video::open(path)?;
    let at = (v.duration * 0.1).min(10.0);
    let near = v.packets.iter().filter(|p| p.key && p.at <= (at * 1e6) as i64).map(|p| p.at).max().unwrap_or(0);
    let mut out = None;
    v.frames(near as f64 / 1e6, |_, f| {
        out = convert(&f, px, v.turns, v.aspect);
        out.is_none()
    })?;
    out.ok_or_else(|| "sin cuadros".into())
}

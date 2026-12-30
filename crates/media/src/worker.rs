//! El proceso que decodifica. Recibe una petición (un renglón de JSON) por la entrada estándar y
//! contesta por la salida un renglón con los datos y luego la imagen o el sonido sin comprimir. No
//! hay más órdenes: quien ya no lo quiere lo detiene, y si va lento, la tubería llena lo frena.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::sync_channel;

use craft_audio::{AudioBuffer, DecodeOptions, Decoder};
use craft_media::FileReader;
use serde::{Deserialize, Serialize};

use crate::frame::{Picture, convert};
use crate::source::Video;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Request {
    pub path: PathBuf,
    pub what: What,
    /// Segundos desde el principio.
    pub start: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum What {
    /// Cuadros con este lado mayor: la hora (f64), ancho y alto (u32) y RGBA, todo *little endian*.
    Video { px: u32 },
    /// Muestras de 16 bits, uno o dos canales entrelazados.
    Audio,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Info {
    pub duration: Option<f64>,
    pub rate: u32,
    pub channels: u16,
}

pub(crate) type Head = Result<Info, String>;

/// Atiende la petición que llegue por la entrada estándar.
pub fn serve() -> io::Result<()> {
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let r: Request = serde_json::from_str(&line)?;
    let mut out = io::stdout().lock();
    match r.what {
        What::Video { px } => video(&r.path, r.start, px, &mut out),
        What::Audio => audio(&r.path, r.start, &mut out),
    }
}

fn head(out: &mut impl Write, h: &Head) -> io::Result<()> {
    serde_json::to_writer(&mut *out, h)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn video(path: &Path, start: f64, px: u32, out: &mut impl Write) -> io::Result<()> {
    let v = match Video::open(path) {
        Ok(v) => v,
        Err(e) => return head(out, &Err(e)),
    };
    let info = Info { duration: Some(v.duration).filter(|d| *d > 0.0), ..Info::default() };
    // Convertir los pixeles en otro hilo, mientras se decodifica el cuadro siguiente.
    let (tx, rx) = sync_channel(3);
    std::thread::scope(|s| {
        let v = &v;
        let job = s.spawn(move || v.frames(start, |at, f| tx.send((at, f)).is_ok()));
        let mut said = false;
        for (at, f) in &rx {
            let Some(p) = convert(&f, px, v.turns, v.aspect) else { continue };
            if !std::mem::replace(&mut said, true) {
                head(out, &Ok(info))?;
            }
            write_frame(out, at, &p)?;
        }
        drop(rx);
        // Si no salió ningún cuadro, se dice por qué.
        match job.join().unwrap_or_else(|_| Err("el decodificador falló".into())) {
            Err(e) if !said => head(out, &Err(e)),
            _ if !said => head(out, &Ok(info)),
            _ => Ok(()),
        }
    })
}

fn write_frame(out: &mut impl Write, at: f64, p: &Picture) -> io::Result<()> {
    out.write_all(&at.to_le_bytes())?;
    out.write_all(&(p.width as u32).to_le_bytes())?;
    out.write_all(&(p.height as u32).to_le_bytes())?;
    out.write_all(&p.rgba)?;
    out.flush()
}

fn audio(path: &Path, start: f64, out: &mut impl Write) -> io::Result<()> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    let open = || -> Result<Decoder<'static>, String> {
        let file = FileReader::open(path).map_err(|e| e.to_string())?;
        let mut d = Decoder::open(file, ext.as_deref(), &DecodeOptions::default()).map_err(|e| e.to_string())?;
        let rate = d.info().sample_rate;
        if start > 0.0 {
            d.seek((start * f64::from(rate)) as u64).map_err(|e| e.to_string())?;
        }
        Ok(d)
    };
    let mut d = match open() {
        Ok(d) => d,
        Err(e) => return head(out, &Err(e)),
    };
    let mut info = None;
    loop {
        let b = match d.next_block() {
            Ok(Some(b)) => b,
            Ok(None) => break,
            Err(e) if info.is_none() => return head(out, &Err(e.to_string())),
            Err(_) => break,
        };
        let channels = if b.channels.len() == 1 { 1 } else { 2 };
        if info.is_none() {
            let i = d.info();
            let duration = d.length_known().then(|| i.duration_secs());
            info = Some(channels);
            head(out, &Ok(Info { duration, rate: b.sample_rate, channels }))?;
        }
        // Un archivo que cambia de canales a la mitad: se queda con los del principio.
        out.write_all(&samples(&b, info.unwrap_or(channels)))?;
    }
    if info.is_none() { head(out, &Err("sin audio".into())) } else { out.flush() }
}

/// Entrelaza en uno o dos canales. De más de dos (cine) se conservan las voces, que van al centro.
fn samples(b: &AudioBuffer, channels: u16) -> Vec<u8> {
    let at = |c: usize, i: usize| b.channels.get(c).and_then(|c| c.get(i)).copied().unwrap_or(0.0);
    let n = b.channels.len();
    let mut out = Vec::with_capacity(b.frames() * usize::from(channels) * 2);
    let mut put = |v: f32| out.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    for i in 0..b.frames() {
        let (l, r) = match n {
            0 => (0.0, 0.0),
            1 => (at(0, i), at(0, i)),
            2 => (at(0, i), at(1, i)),
            // Izquierdo, derecho, centro, graves y los de atrás, en el orden de WAV.
            _ => {
                let c = at(2, i) * 0.7;
                (
                    (at(0, i) + c + (4..n).step_by(2).map(|k| at(k, i) * 0.7).sum::<f32>()) * 0.6,
                    (at(1, i) + c + (5..n).step_by(2).map(|k| at(k, i) * 0.7).sum::<f32>()) * 0.6,
                )
            }
        };
        if channels == 1 {
            put(if n == 1 { l } else { (l + r) / 2.0 });
        } else {
            put(l);
            put(r);
        }
    }
    out
}

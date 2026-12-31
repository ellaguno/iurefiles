//! Textos: tamaños, fechas, estados y resaltado.

use chrono::{DateTime, Datelike, Local};
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};
use iurefficient_ui::{Lang, lang, pick};
use iurefiles_engine::{SourceState, SourceStatus};
use iurefiles_model::{FileRecord, Kind, Status};
use iurefiles_store::Marks;

pub fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Pdf => "PDF",
        Kind::Documento => pick("Documents", "Documentos"),
        Kind::Hoja => pick("Spreadsheets", "Hojas de cálculo"),
        Kind::Presentacion => pick("Presentations", "Presentaciones"),
        Kind::Imagen => pick("Images", "Imágenes"),
        Kind::Texto => pick("Text", "Texto"),
        Kind::Codigo => pick("Code and data", "Código y datos"),
        Kind::Audio => "Audio",
        Kind::Video => "Video",
        Kind::Comprimido => pick("Archives", "Comprimidos"),
        Kind::Instalador => pick("Installers and disks", "Instaladores y discos"),
        Kind::Modelo => pick("3D models", "Modelos 3D"),
        Kind::Otro => pick("Other", "Otros"),
    }
}

/// El tipo de un archivo, en singular.
pub fn file_label(r: &FileRecord) -> String {
    let label = match r.kind {
        Kind::Documento => pick("Document", "Documento"),
        Kind::Hoja => pick("Spreadsheet", "Hoja de cálculo"),
        Kind::Presentacion => pick("Presentation", "Presentación"),
        Kind::Imagen => pick("Image", "Imagen"),
        Kind::Codigo => pick("Code", "Código"),
        Kind::Comprimido => pick("Archive", "Comprimido"),
        Kind::Instalador if matches!(r.ext.as_str(), "iso" | "img" | "dmg") => pick("Disc image", "Imagen de disco"),
        Kind::Instalador => pick("Installer", "Instalador"),
        Kind::Modelo => pick("3D model", "Modelo 3D"),
        Kind::Otro => {
            let file = pick("File", "Archivo");
            return if r.ext.is_empty() { file.into() } else { format!("{file} {}", r.ext.to_uppercase()) };
        }
        k => kind_label(k),
    };
    label.into()
}

/// Separador de miles.
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// «1 archivo», «1,234 archivos».
pub fn files(n: u64) -> String {
    let one = n == 1;
    format!("{} {}", count(n), if one { pick("file", "archivo") } else { pick("files", "archivos") })
}

/// «2 carpetas · 3 archivos».
pub fn contents(dirs: u64, n: u64) -> String {
    let folders = if dirs == 1 { pick("folder", "carpeta") } else { pick("folders", "carpetas") };
    format!("{} {folders} · {}", count(dirs), files(n))
}

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut unit = "";
    for u in UNITS {
        v /= 1000.0;
        unit = u;
        if v < 999.5 {
            break;
        }
    }
    if v < 9.95 { format!("{v:.1} {unit}") } else { format!("{v:.0} {unit}") }
}

const MONTHS_ES: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];

/// Hoy, la hora; este año, día y mes; antes, también el año.
pub fn date(millis: i64, now: DateTime<Local>) -> String {
    let Some(d) = DateTime::from_timestamp_millis(millis).map(|d| d.with_timezone(&Local)) else {
        return String::new();
    };
    if d.date_naive() == now.date_naive() {
        return d.format("%H:%M").to_string();
    }
    let month = if lang::lang() == Lang::Es {
        MONTHS_ES.get(d.month0() as usize).copied().unwrap_or_default().to_string()
    } else {
        d.format("%b").to_string()
    };
    if d.year() == now.year() { format!("{} {month}", d.day()) } else { format!("{} {month} {}", d.day(), d.year()) }
}

pub fn full_date(millis: i64) -> String {
    DateTime::from_timestamp_millis(millis)
        .map(|d| d.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// Con puntos en medio si pasa de `max` letras: el final trae la extensión.
pub fn shortened(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let half = max / 2;
    s.chars().take(half).chain(['…']).chain(s.chars().skip(n - half)).collect()
}

/// La ruta con `~` en lugar de la carpeta personal.
pub fn short_path(path: &str) -> String {
    let home = directories::BaseDirs::new().map(|d| d.home_dir().to_string_lossy().into_owned());
    match home.and_then(|h| path.strip_prefix(h.as_str()).map(str::to_string)) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// Por qué no se puede buscar dentro de este archivo, si es el caso.
pub fn why_no_text(r: &FileRecord) -> Option<&'static str> {
    Some(match r.status {
        Status::Leido => return None,
        Status::Pendiente => pick("Its content has not been read yet.", "Todavía no se lee su contenido."),
        Status::SinTexto if r.ext == "pdf" => pick(
            "It is a scan or has no text: only its name can be searched.",
            "Es un escaneo o no tiene texto: solo se puede buscar por nombre.",
        ),
        Status::SinTexto => pick("It has no text.", "No tiene texto."),
        Status::Protegido => pick("It is password-protected.", "Está protegido con contraseña."),
        Status::SoloNombre => {
            pick("Only the name of this type of file is indexed.", "De este tipo de archivo solo se indexa el nombre.")
        }
        Status::Remoto => pick(
            "It is on a network drive: its content is not downloaded.",
            "Está en una unidad de red: no se descarga su contenido.",
        ),
        Status::MuyGrande => pick("It is too large to read.", "Es demasiado grande para leerlo."),
        Status::Error => pick("It could not be read; it may be damaged.", "No se pudo leer; quizá está dañado."),
        Status::Tiempo => pick("Reading it took too long and was stopped.", "Tardaba demasiado en leerse y se detuvo."),
        Status::Caido => pick(
            "The reader crashed with this file; it may be damaged.",
            "El lector falló con este archivo; quizá está dañado.",
        ),
    })
}

/// Lo que hay que saber de una carpeta, si algo anda mal.
pub fn source_note(s: &SourceStatus) -> Option<String> {
    match s.state {
        SourceState::Missing => Some(
            pick(
                "Not found. What was indexed is kept in case it comes back.",
                "No se encuentra. Lo indexado se conserva por si vuelve.",
            )
            .into(),
        ),
        SourceState::Emptied => Some(
            pick(
                "It is empty now; it may be a disconnected drive. What was indexed is kept.",
                "Ahora está vacía; quizá es una unidad desconectada. Lo indexado se conserva.",
            )
            .into(),
        ),
        SourceState::Ok if s.unreadable > 0 => Some(format!(
            "{} {}",
            count(s.unreadable),
            pick("folders could not be opened.", "carpetas no se pudieron abrir.")
        )),
        _ => None,
    }
}

/// `text` con lo buscado resaltado.
pub fn highlighted(
    text: &str,
    marks: &Marks,
    font: &FontId,
    strong: &FontId,
    ink: Color32,
    mark: Color32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let plain = TextFormat::simple(font.clone(), ink);
    let hit = TextFormat { background: mark, ..TextFormat::simple(strong.clone(), ink) };
    let mut at = 0;
    for m in marks {
        if m.start < at {
            continue;
        }
        job.append(text.get(at..m.start).unwrap_or_default(), 0.0, plain.clone());
        job.append(text.get(m.clone()).unwrap_or_default(), 0.0, hit.clone());
        at = m.end;
    }
    job.append(text.get(at..).unwrap_or_default(), 0.0, plain);
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn numeros() {
        assert_eq!([0, 999, 1000, 1234567].map(count), ["0", "999", "1,000", "1,234,567"]);
        assert_eq!(
            [0, 999, 1000, 12_345, 999_600, 5_300_000_000].map(size),
            ["0 B", "999 B", "1.0 KB", "12 KB", "1.0 MB", "5.3 GB"]
        );
    }

    #[test]
    fn fechas() {
        lang::set_lang(Lang::Es);
        let at = |y, m, d, h| Local.with_ymd_and_hms(y, m, d, h, 5, 0).unwrap();
        let now = at(2026, 12, 30, 18);
        assert_eq!(date(at(2026, 12, 30, 9).timestamp_millis(), now), "09:05");
        assert_eq!(date(at(2026, 1, 3, 9).timestamp_millis(), now), "3 ene");
        assert_eq!(date(at(2024, 8, 3, 9).timestamp_millis(), now), "3 ago 2024");
    }
}

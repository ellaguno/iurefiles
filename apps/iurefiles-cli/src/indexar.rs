//! Dos pasadas: primero todos los nombres, para poder buscar cuanto antes; luego el contenido.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use iurefiles_engine::clean;
use iurefiles_engine::passes::{Known, ReadOptions};
use iurefiles_extract::pool::WorkerCommand;
use iurefiles_extract::{MAX_FILE, Ocr, is_ocr_image};
use iurefiles_model::{FileRecord, Status};
use iurefiles_scan::scan;
use iurefiles_store::{Store, StoreKey};
use serde::{Deserialize, Serialize};

use crate::Res;

const SAY_EVERY: Duration = Duration::from_secs(10);
/// En el OCR cada página cuesta segundos: se guarda más seguido.
const COMMIT_OCR: Duration = Duration::from_secs(5);

pub struct Opciones {
    pub lectores: usize,
    pub espera: Duration,
    /// Programa de IureOCR para reconocer escaneados.
    pub iureocr: Option<PathBuf>,
    /// Leer también con IureOCR los PDF que ya tienen texto, para comparar.
    pub pdf_con_iureocr: bool,
    /// Reconocer también imágenes sueltas.
    pub imagenes: bool,
    /// Páginas máximas por escaneo.
    pub paginas: u64,
}

/// Lo que se midió en el último OCR.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CorridaOcr {
    pub archivos: u64,
    pub con_texto: u64,
    pub fallidos: u64,
    pub paginas: u64,
    pub segundos: f64,
}

/// Lo que se midió la última vez.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Corrida {
    pub motor_pdf: String,
    pub lectores: usize,
    pub vistos: u64,
    pub nuevos_o_cambiados: u64,
    pub quitados: u64,
    pub llaves_omitidas: u64,
    pub ilegibles: u64,
    pub s_recorrer: f64,
    pub s_primera_pasada: f64,
    pub leidos: u64,
    pub bytes_leidos: u64,
    pub s_segunda_pasada: f64,
}

pub fn indexar(dir: &Path, llave: Option<&StoreKey>, carpetas: &[PathBuf], op: &Opciones) -> Res<()> {
    let mut roots = Vec::new();
    for c in carpetas {
        let r = clean(std::fs::canonicalize(c).map_err(|e| format!("{}: {e}", c.display()))?);
        if !r.is_dir() {
            return Err(format!("{} no es una carpeta", c.display()).into());
        }
        roots.push(r);
    }
    // Antes que nada: si IureOCR no sirve, mejor saberlo ahora que al final.
    let ocr = op.iureocr.as_deref().map(Ocr::start).transpose()?;
    // El índice no se indexa a sí mismo.
    let store = Store::create(dir, llave)?;
    let own = clean(std::fs::canonicalize(dir)?);
    if llave.is_none() {
        eprintln!("Aviso: es un prototipo y el índice NO está cifrado. No lo uses con carpetas confidenciales.");
    }
    eprintln!("Índice en {}", dir.display());

    let mut run = Corrida {
        motor_pdf: if op.pdf_con_iureocr { "iureocr" } else { "interno" }.into(),
        lectores: op.lectores,
        ..Corrida::default()
    };
    let start = Instant::now();
    let scans: Vec<_> = roots.iter().map(|r| (r, scan(r, std::slice::from_ref(&own), &[]))).collect();
    run.s_recorrer = start.elapsed().as_secs_f64();
    let mut known = Known::load(&store)?;
    let mut seen: HashSet<String> = HashSet::new();
    for (root, s) in &scans {
        let c = known.names(&store, root, s)?;
        run.nuevos_o_cambiados += c.updated;
        run.quitados += c.removed;
        run.llaves_omitidas += s.secrets;
        run.ilegibles += s.unreadable.len() as u64;
        seen.extend(s.files.iter().map(|f| f.path.to_string_lossy().into_owned()));
    }
    run.vistos = seen.len() as u64;
    run.s_primera_pasada = start.elapsed().as_secs_f64();
    eprintln!(
        "{} archivos ({} nuevos o cambiados, {} quitados) en {:.1} s. Ya puedes buscar por nombre.",
        run.vistos, run.nuevos_o_cambiados, run.quitados, run.s_primera_pasada
    );
    contenido(&store, &mut known, op, &mut run)?;
    eprintln!("{} archivos leídos en {:.1} s.", run.leidos, run.s_segunda_pasada);
    // Una actualización sin cambios no pisa las cifras de la indexación completa.
    let key = if run.leidos > 0 { "corrida" } else { "corrida_sin_cambios" };
    store.set_meta(key, &serde_json::to_string(&run)?)?;
    match ocr {
        Some(ocr) => escaneados(&store, ocr, known, &seen, op),
        None => Ok(()),
    }
}

/// Tercera pasada: OCR de lo que no tiene texto. Va de uno en uno, porque Tesseract ya usa varios
/// núcleos, y se puede interrumpir: lo reconocido queda guardado y lo demás se retoma después.
fn escaneados(store: &Store, mut ocr: Ocr, known: Known, seen: &HashSet<String>, op: &Opciones) -> Res<()> {
    let mut jobs: Vec<(String, FileRecord)> = known
        .files
        .into_iter()
        .filter(|(p, r)| {
            // Solo lo de estas carpetas, y nada que haya que descargar.
            let here = seen.contains(p) && !r.remote;
            let scan = r.ext == "pdf" && (r.status == Status::SinTexto || (r.status == Status::Leido && r.scan));
            here && !r.ocr && (1..=MAX_FILE).contains(&r.size) && (scan || (op.imagenes && is_ocr_image(&r.ext)))
        })
        .collect();
    if jobs.is_empty() {
        return Ok(());
    }
    jobs.sort_by_key(|(_, r)| std::cmp::Reverse(r.mtime));
    let (total, start) = (jobs.len(), Instant::now());
    eprintln!("{total} archivos sin texto pasan a OCR. Puedes interrumpirlo y seguir otro día.");
    let mut run = CorridaOcr::default();
    let mut w = store.writer()?;
    let (mut last, mut said) = (Instant::now(), Instant::now());
    for (i, (path, mut r)) in jobs.into_iter().enumerate() {
        let t = Instant::now();
        let d = ocr.read(&path, op.paginas, |page, pages| {
            if said.elapsed() > SAY_EVERY {
                eprintln!("  OCR: archivo {} de {total}, página {page} de {pages}", i + 1);
                said = Instant::now();
            }
        });
        run.archivos += 1;
        run.paginas += d.ocr_pages;
        r.ocr = true;
        r.error = d.result.error;
        if d.result.status == Status::Leido {
            run.con_texto += 1;
            r.status = Status::Leido;
            r.chars = d.result.text.chars().count() as u64;
            r.truncated = d.result.truncated;
            r.ms = u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX);
            w.put(&path, &r, &d.result.text)?;
        } else {
            // Sin nada nuevo, se queda lo que ya se sabía de él.
            run.fallidos += u64::from(d.result.status == Status::Error);
            w.put_record(&path, &r);
        }
        if last.elapsed() > COMMIT_OCR {
            w.commit()?;
            last = Instant::now();
        }
    }
    w.finish()?;
    run.segundos = start.elapsed().as_secs_f64();
    eprintln!(
        "OCR: {} de {} con texto, {} páginas en {:.1} s.",
        run.con_texto, run.archivos, run.paginas, run.segundos
    );
    store.set_meta("corrida_ocr", &serde_json::to_string(&run)?)?;
    Ok(())
}

/// Segunda pasada: contenido, en procesos aparte.
fn contenido(store: &Store, known: &mut Known, op: &Opciones, run: &mut Corrida) -> Res<()> {
    let mut args = vec!["lector".into()];
    if let (true, Some(p)) = (op.pdf_con_iureocr, &op.iureocr) {
        args.extend(["--iureocr".into(), p.into()]);
    }
    let worker = WorkerCommand { program: std::env::current_exe()?, args };
    let leer = ReadOptions { readers: op.lectores, timeout: op.espera, ..ReadOptions::new(worker) };
    let (total, start) = (known.pending().len(), Instant::now());
    known.contents(store, &leer, &AtomicBool::new(false), |r, guardado| {
        run.leidos += 1;
        run.bytes_leidos += r.size;
        if guardado {
            eprintln!("  {} de {total}", run.leidos);
        }
    })?;
    if total > 0 {
        run.s_segunda_pasada = start.elapsed().as_secs_f64();
    }
    Ok(())
}

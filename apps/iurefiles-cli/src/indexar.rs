//! Dos pasadas: primero todos los nombres, para poder buscar cuanto antes; luego el contenido.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iurefiles_extract::pool::{self, Job, WorkerCommand};
use iurefiles_extract::{MAX_FILE, can_read};
use iurefiles_model::{FileRecord, Kind, Status};
use iurefiles_scan::{Found, ext_of, scan};
use iurefiles_store::Store;
use serde::{Deserialize, Serialize};

use crate::Res;

const COMMIT_FILES: usize = 5000;
const COMMIT_EVERY: Duration = Duration::from_secs(30);

pub struct Opciones {
    pub lectores: usize,
    pub espera: Duration,
    pub iureocr: Option<PathBuf>,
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

pub fn indexar(dir: &Path, carpetas: &[PathBuf], op: &Opciones) -> Res<()> {
    let mut roots = Vec::new();
    for c in carpetas {
        let r = std::fs::canonicalize(c).map_err(|e| format!("{}: {e}", c.display()))?;
        if !r.is_dir() {
            return Err(format!("{} no es una carpeta", c.display()).into());
        }
        roots.push(r);
    }
    // El índice no se indexa a sí mismo.
    let store = Store::create(dir)?;
    let own = std::fs::canonicalize(dir)?;
    eprintln!("Aviso: es un prototipo y el índice NO está cifrado. No lo uses con carpetas confidenciales.");
    eprintln!("Índice en {}", dir.display());

    let mut run = Corrida {
        motor_pdf: if op.iureocr.is_some() { "iureocr" } else { "interno" }.into(),
        lectores: op.lectores,
        ..Corrida::default()
    };
    let start = Instant::now();
    let mut found: HashMap<String, Found> = HashMap::new();
    let mut unreadable: Vec<PathBuf> = Vec::new();
    for r in &roots {
        let s = scan(r, std::slice::from_ref(&own));
        run.llaves_omitidas += s.secrets;
        unreadable.extend(s.unreadable);
        found.extend(s.files.into_iter().map(|f| (f.path.to_string_lossy().into_owned(), f)));
    }
    run.vistos = found.len() as u64;
    run.ilegibles = unreadable.len() as u64;
    run.s_recorrer = start.elapsed().as_secs_f64();

    let (jobs, records) = nombres(&store, &roots, &found, &unreadable, &mut run)?;
    run.s_primera_pasada = start.elapsed().as_secs_f64();
    eprintln!(
        "{} archivos ({} nuevos o cambiados, {} quitados) en {:.1} s. Ya puedes buscar por nombre.",
        run.vistos, run.nuevos_o_cambiados, run.quitados, run.s_primera_pasada
    );
    contenido(&store, jobs, records, op, &mut run)?;
    eprintln!("{} archivos leídos en {:.1} s.", run.leidos, run.s_segunda_pasada);
    // Una actualización sin cambios no pisa las cifras de la indexación completa.
    let key = if run.leidos > 0 { "corrida" } else { "corrida_sin_cambios" };
    store.set_meta(key, &serde_json::to_string(&run)?)?;
    Ok(())
}

type Pendientes = (Vec<Job>, HashMap<u64, (String, FileRecord)>);

/// Primera pasada: nombres, y qué hay que leer.
fn nombres(
    store: &Store,
    roots: &[PathBuf],
    found: &HashMap<String, Found>,
    unreadable: &[PathBuf],
    run: &mut Corrida,
) -> Res<Pendientes> {
    let known = store.files()?;
    let mut next = known.values().map(|r| r.id + 1).max().unwrap_or(1);
    let mut w = store.writer()?;
    let mut pending: Vec<(String, FileRecord)> = Vec::new();
    for (path, f) in found {
        let old = known.get(path);
        if let Some(o) = old {
            // «Remoto» puede cambiar sin que cambie el archivo: la unidad se desmontó o se descargó.
            let same = o.size == f.size
                && o.mtime == f.mtime
                && (o.status == Status::Remoto) == (f.remote && can_read(&o.ext));
            if same {
                if o.status == Status::Pendiente {
                    pending.push((path.clone(), o.clone()));
                }
                continue;
            }
        }
        let id = old.map_or_else(
            || {
                next += 1;
                next - 1
            },
            |o| o.id,
        );
        let rec = nuevo(id, f);
        w.put(path, &rec, "")?;
        run.nuevos_o_cambiados += 1;
        if rec.status == Status::Pendiente {
            pending.push((path.clone(), rec));
        }
    }
    let seen: HashSet<&String> = found.keys().collect();
    for (path, r) in &known {
        let p = Path::new(path);
        // Solo se quita lo que se buscó y no estaba; no lo que cuelga de algo que no se pudo abrir.
        if !seen.contains(path)
            && roots.iter().any(|r| p.starts_with(r))
            && !unreadable.iter().any(|u| p.starts_with(u))
        {
            w.remove(path, r.id);
            run.quitados += 1;
        }
    }
    w.finish()?;
    // Lo más reciente primero: es lo que más se busca.
    pending.sort_by_key(|(_, r)| std::cmp::Reverse(r.mtime));
    let jobs = pending.iter().map(|(p, r)| Job { id: r.id, path: PathBuf::from(p), ext: r.ext.clone() }).collect();
    Ok((jobs, pending.into_iter().map(|(p, r)| (r.id, (p, r))).collect()))
}

fn nuevo(id: u64, f: &Found) -> FileRecord {
    let ext = ext_of(&f.path);
    let status = if !can_read(&ext) {
        Status::SoloNombre
    } else if f.remote {
        Status::Remoto
    } else if f.size > MAX_FILE {
        Status::MuyGrande
    } else if f.size == 0 {
        Status::SinTexto
    } else {
        Status::Pendiente
    };
    let kind = Kind::of_ext(&ext);
    FileRecord { id, size: f.size, mtime: f.mtime, ext, kind, status, chars: 0, truncated: false, ms: 0, error: None }
}

/// Segunda pasada: contenido, en procesos aparte.
fn contenido(
    store: &Store,
    jobs: Vec<Job>,
    mut records: HashMap<u64, (String, FileRecord)>,
    op: &Opciones,
    run: &mut Corrida,
) -> Res<()> {
    if jobs.is_empty() {
        return Ok(());
    }
    let mut args = vec!["lector".into()];
    if let Some(p) = &op.iureocr {
        args.extend(["--iureocr".into(), p.into()]);
    }
    let cmd = WorkerCommand { program: std::env::current_exe()?, args };
    let (total, start) = (jobs.len(), Instant::now());
    let mut w = store.writer()?;
    let (mut n, mut last) = (0usize, Instant::now());
    pool::run(&cmd, op.lectores, op.espera, jobs, |d| -> Res<()> {
        let Some((path, mut r)) = records.remove(&d.id) else { return Ok(()) };
        r.status = d.result.status;
        r.chars = d.result.text.chars().count() as u64;
        r.truncated = d.result.truncated;
        r.error = d.result.error;
        r.ms = u64::try_from(d.elapsed.as_millis()).unwrap_or(u64::MAX);
        run.leidos += 1;
        run.bytes_leidos += r.size;
        w.put(&path, &r, &d.result.text)?;
        n += 1;
        if n >= COMMIT_FILES || last.elapsed() > COMMIT_EVERY {
            w.commit()?;
            eprintln!("  {} de {total}", run.leidos);
            (n, last) = (0, Instant::now());
        }
        Ok(())
    })?;
    w.finish()?;
    run.s_segunda_pasada = start.elapsed().as_secs_f64();
    Ok(())
}

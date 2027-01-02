//! Huellas del contenido: para reconocer un archivo que cambió de disco y para encontrar los repetidos.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use iurefiles_model::FileRecord;
use iurefiles_store::Store;
use sha2::{Digest, Sha256};

use crate::{Row, Wake};

/// Leer algo más grande tarda demasiado para una comodidad.
const MAX_PRINT: u64 = 4 << 30;
/// Los que empiezan distinto no hace falta leerlos enteros.
const HEAD: u64 = 64 * 1024;
const BLOCK: usize = 256 * 1024;
/// Candidatos del mismo tamaño que se comparan con una copia.
const MAX_SAME: usize = 50;
const SAVE_EVERY: Duration = Duration::from_secs(2);

/// SHA-256 de los primeros `max` bytes. `None` si no se puede leer o se detuvo.
fn digest(path: &Path, max: u64, stop: &AtomicBool) -> Option<String> {
    let mut f = File::open(path).ok()?.take(max);
    let (mut h, mut buf) = (Sha256::new(), vec![0; BLOCK]);
    loop {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        match f.read(&mut buf) {
            Ok(0) => return Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            Ok(n) => h.update(buf.get(..n)?),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// ¿Sigue siendo la misma versión del archivo?
fn unchanged(path: &Path, rec: &FileRecord) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_file() && m.len() == rec.size && iurefiles_scan::mtime(&m) == rec.mtime)
}

/// ¿Vale la pena sacarle la huella? Leer uno remoto lo descargaría, y todos los vacíos son iguales.
pub fn can_print(rec: &FileRecord) -> bool {
    !rec.remote && rec.size > 0 && rec.size <= MAX_PRINT
}

/// La huella de un archivo del índice, guardada o recién hecha.
pub fn of(store: &Store, path: &str, rec: &FileRecord, stop: &AtomicBool) -> Option<String> {
    if !can_print(rec) {
        return None;
    }
    if let Ok(Some(p)) = store.print(rec.id, rec) {
        return Some(p);
    }
    let path = Path::new(path);
    let p = digest(path, u64::MAX, stop).filter(|_| unchanged(path, rec))?;
    let _ = store.set_prints(&[(rec.id, rec.mtime, rec.size, p.clone())]);
    Some(p)
}

/// Los archivos del índice que tienen exactamente lo mismo que `copy`, que no está en él.
pub(crate) fn same(store: &Store, copy: &Path, stop: &AtomicBool) -> Vec<String> {
    let size = std::fs::metadata(copy).map_or(0, |m| m.len());
    let Ok(files) = store.files() else { return Vec::new() };
    let all: Vec<_> = files.into_iter().filter(|(_, r)| r.size == size && can_print(r)).take(MAX_SAME).collect();
    if all.is_empty() {
        return Vec::new();
    }
    let Some(print) = digest(copy, u64::MAX, stop) else { return Vec::new() };
    let mut out: Vec<String> =
        all.into_iter().filter(|(p, r)| of(store, p, r, stop).as_ref() == Some(&print)).map(|(p, _)| p).collect();
    out.sort();
    out
}

/// Archivos con exactamente el mismo contenido, del más viejo al más nuevo.
pub type Group = Vec<Row>;

/// Busca los repetidos en su propio hilo. Al soltarlo, se detiene.
pub struct Repeated {
    stop: Arc<AtomicBool>,
    /// Bytes leídos y por leer.
    progress: Arc<(AtomicU64, AtomicU64)>,
    pub found: Receiver<Result<Vec<Group>, String>>,
}

impl Repeated {
    pub fn start(store: Arc<Store>, wake: Wake) -> Self {
        let (tx, found) = channel();
        let (stop, progress) = (Arc::new(AtomicBool::new(false)), Arc::default());
        let (s, p) = (Arc::clone(&stop), Arc::clone(&progress));
        std::thread::spawn(move || {
            let r = repeated(&store, &s, &p).map_err(|e| e.to_string());
            let _ = tx.send(r);
            wake();
        });
        Self { stop, progress, found }
    }

    /// De 0 a 1.
    pub fn progress(&self) -> f32 {
        let (done, all) = &*self.progress;
        let (done, all) = (done.load(Ordering::Relaxed) as f64, all.load(Ordering::Relaxed) as f64);
        if all > 0.0 { (done / all).min(1.0) as f32 } else { 0.0 }
    }
}

impl Drop for Repeated {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn repeated(store: &Store, stop: &AtomicBool, bytes: &(AtomicU64, AtomicU64)) -> iurefiles_store::Result<Vec<Group>> {
    let mut sizes: HashMap<u64, Vec<(String, FileRecord)>> = HashMap::new();
    for (p, r) in store.files()?.into_iter().filter(|(_, r)| can_print(r)) {
        sizes.entry(r.size).or_default().push((p, r));
    }
    sizes.retain(|_, v| v.len() > 1);
    bytes.1.store(sizes.iter().map(|(s, v)| s * v.len() as u64).sum(), Ordering::Relaxed);
    let (mut out, mut fresh, mut saved) = (Vec::new(), Vec::new(), Instant::now());
    for (size, files) in sizes {
        // Primero lo ya calculado y el principio de los demás; enteros, solo los que siguen empatados.
        let mut known: HashMap<String, Vec<(String, FileRecord)>> = HashMap::new();
        let mut heads: HashMap<String, Vec<(String, FileRecord)>> = HashMap::new();
        let mut any = false;
        for (p, r) in files {
            any |= store.print(r.id, &r)?.is_some();
            match digest(Path::new(&p), HEAD, stop) {
                Some(h) => heads.entry(h).or_default().push((p, r)),
                None => continue,
            }
        }
        for (head, files) in heads {
            if files.len() < 2 && !any || stop.load(Ordering::Relaxed) {
                bytes.0.fetch_add(size * files.len() as u64, Ordering::Relaxed);
                continue;
            }
            for (p, r) in files {
                let print = match store.print(r.id, &r)? {
                    Some(h) => Some(h),
                    None if size <= HEAD => Some(head.clone()),
                    None => digest(Path::new(&p), u64::MAX, stop),
                };
                bytes.0.fetch_add(size, Ordering::Relaxed);
                let Some(print) = print.filter(|_| unchanged(Path::new(&p), &r)) else { continue };
                fresh.push((r.id, r.mtime, r.size, print.clone()));
                known.entry(print).or_default().push((p, r));
            }
        }
        if saved.elapsed() > SAVE_EVERY {
            store.set_prints(&std::mem::take(&mut fresh))?;
            saved = Instant::now();
        }
        out.extend(known.into_values().filter_map(group));
    }
    store.set_prints(&fresh)?;
    // Lo que más espacio desperdicia, primero.
    out.sort_by_cached_key(|g: &Group| {
        let size = g.first().map_or(0, |r| r.rec.size);
        (std::cmp::Reverse(size * (g.len() as u64 - 1)), g.first().map(|r| r.path.clone()))
    });
    Ok(out)
}

/// Dos nombres del mismo archivo (un enlace duro) no son una copia: no ocupan más.
fn group(files: Vec<(String, FileRecord)>) -> Option<Group> {
    if files.len() < 2 {
        return None;
    }
    let mut seen = HashSet::new();
    let mut g: Group = files
        .into_iter()
        .filter(|(p, _)| iurefiles_scan::file_id(Path::new(p)).is_none_or(|n| seen.insert((n.dev, n.ino))))
        .map(|(path, rec)| Row { path, rec, dir: false })
        .collect();
    g.sort_by(|a, b| (a.rec.mtime, &a.path).cmp(&(b.rec.mtime, &b.path)));
    (g.len() > 1).then_some(g)
}

/// Saca las huellas que les falten a los archivos ligados, hasta agotar `budget`. `true` si hizo algo.
pub(crate) fn linked(store: &Store, stop: &AtomicBool, budget: Duration) -> iurefiles_store::Result<bool> {
    let now = store.org().now();
    let start = Instant::now();
    let mut done = Vec::new();
    let missing =
        // Lo que solo liga una regla no se lee entero por si acaso: la regla lo vuelve a ligar.
        now.files.values().filter(|f| f.print.is_none() && !f.only_ruled()).filter_map(|f| Some((f, f.here()?)));
    for (f, at) in missing {
        if start.elapsed() > budget || stop.load(Ordering::Relaxed) {
            break;
        }
        // Si el índice todavía no lo tiene así, el próximo repaso lo pone al día.
        let Some((_, rec)) = store.records(&[at])?.into_iter().find(|(p, _)| *p == f.path) else { continue };
        let print = of(store, &f.path, &rec, stop);
        if print.is_none() && stop.load(Ordering::Relaxed) {
            break;
        }
        // Vacía: no se pudo, y no se insiste mientras no cambie.
        done.push((f.id, f.size, f.mtime, print.filter(|_| f.size == rec.size && f.mtime == rec.mtime)));
    }
    if done.is_empty() {
        return Ok(false);
    }
    store.org().change(|o| {
        for (id, size, mtime, print) in done {
            o.edit(id, |f| {
                if (f.size, f.mtime) == (size, mtime) {
                    f.print = Some(print.unwrap_or_default());
                }
            });
        }
    })?;
    Ok(true)
}

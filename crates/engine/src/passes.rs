//! Las dos pasadas: primero los nombres, para poder buscar cuanto antes; luego el contenido.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use iurefiles_extract::pool::{self, Job, WorkerCommand};
use iurefiles_extract::{MAX_FILE, can_read};
use iurefiles_model::{FileRecord, Kind, Status};
use iurefiles_scan::{Found, Scan, ext_of};
use iurefiles_store::{Result, Store};

/// Lo que ya está en el índice, en memoria.
#[derive(Debug, Default)]
pub struct Known {
    pub files: HashMap<String, FileRecord>,
    next: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Changes {
    pub updated: u64,
    pub removed: u64,
}

impl Known {
    pub fn load(store: &Store) -> Result<Self> {
        let files = store.files()?;
        let next = files.values().map(|r| r.id + 1).max().unwrap_or(1);
        Ok(Self { files, next })
    }

    /// El número que se le dará al próximo archivo nuevo.
    pub fn next_id(&self) -> u64 {
        self.next
    }

    /// Cuántos archivos cuelgan de `root`.
    pub fn count_under(&self, root: &Path) -> u64 {
        self.files.keys().filter(|p| Path::new(p).starts_with(root)).count() as u64
    }

    /// Primera pasada: guarda los nombres de lo nuevo o cambiado de `root` y quita lo que ya no está.
    pub fn names(&mut self, store: &Store, root: &Path, scan: &Scan) -> Result<Changes> {
        let mut c = Changes::default();
        let mut puts: Vec<(String, FileRecord)> = Vec::new();
        // Lo que ahora es de otro tipo conserva su texto.
        let mut kinds: Vec<(String, FileRecord, String)> = Vec::new();
        let mut seen = std::collections::HashSet::with_capacity(scan.files.len());
        for f in &scan.files {
            let path = f.path.to_string_lossy().into_owned();
            let old = self.files.get(&path);
            // «Remoto» puede cambiar sin que cambie el archivo: la unidad se desmontó o se descargó.
            // Y una versión nueva puede leer un formato del que antes solo se guardaba el nombre.
            let same = old.is_some_and(|o| {
                let learned = o.status == Status::SoloNombre && can_read(&o.ext);
                o.size == f.size && o.mtime == f.mtime && o.remote == f.remote && !learned
            });
            if same {
                if let Some(o) = old.filter(|o| o.kind != Kind::of_ext(&o.ext)) {
                    let rec = FileRecord { kind: Kind::of_ext(&o.ext), ..o.clone() };
                    let body = store.body(rec.id)?.unwrap_or_default();
                    kinds.push((path.clone(), rec, body));
                }
            } else {
                let id = old.map(|o| o.id).unwrap_or_else(|| {
                    self.next += 1;
                    self.next - 1
                });
                puts.push((path.clone(), fresh(id, f)));
            }
            seen.insert(path);
        }
        // Solo se quita lo que se buscó y no estaba; no lo que cuelga de algo que no se pudo abrir.
        let gone: Vec<String> = self
            .files
            .keys()
            .filter(|p| {
                let path = Path::new(p);
                !seen.contains(*p) && path.starts_with(root) && !scan.unreadable.iter().any(|u| path.starts_with(u))
            })
            .cloned()
            .collect();
        c.updated = (puts.len() + kinds.len()) as u64;
        c.removed = gone.len() as u64;
        if c == Changes::default() {
            return Ok(c);
        }
        let mut w = store.writer()?;
        for (path, rec) in puts {
            w.put(&path, &rec, "")?;
            self.files.insert(path, rec);
        }
        for (path, rec, body) in kinds {
            w.put(&path, &rec, &body)?;
            self.files.insert(path, rec);
        }
        for path in gone {
            if let Some(r) = self.files.remove(&path) {
                w.remove(r.id);
            }
        }
        w.finish()?;
        Ok(c)
    }

    /// Lo que cambió de lugar o de nombre sigue siendo el mismo: conserva su texto y su miniatura sin
    /// volver a leerlo. `inside` dice qué rutas se indexan. Devuelve cuántos siguió.
    pub fn moved(
        &mut self,
        store: &Store,
        moves: &[(PathBuf, PathBuf)],
        inside: impl Fn(&Path) -> bool,
    ) -> Result<u64> {
        let mut w = None;
        let mut n = 0;
        let moves: HashMap<&Path, &Path> = moves.iter().map(|(a, b)| (a.as_path(), b.as_path())).collect();
        let place = |old: &str| {
            let old = Path::new(old);
            let (from, to) = old.ancestors().find_map(|a| moves.get_key_value(a))?;
            let rest = old.strip_prefix(from).ok()?;
            // `join` con nada agregaría una diagonal al final.
            Some(if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) })
        };
        let all: Vec<(String, PathBuf)> = self.files.keys().filter_map(|p| Some((p.clone(), place(p)?))).collect();
        for (old, new) in all {
            let same_kind = self.files.get(&old).is_some_and(|r| r.ext == ext_of(&new));
            let new = new.to_string_lossy().into_owned();
            // Lo demás lo arregla el repaso, como cualquier cambio.
            if !same_kind || !inside(Path::new(&new)) || self.files.contains_key(&new) {
                continue;
            }
            let Some(rec) = self.files.remove(&old) else { continue };
            let body = store.body(rec.id)?.unwrap_or_default();
            let w = match &mut w {
                Some(w) => w,
                none => none.insert(store.writer()?),
            };
            w.put(&new, &rec, &body)?;
            self.files.insert(new, rec);
            n += 1;
        }
        if let Some(w) = w {
            w.finish()?;
        }
        Ok(n)
    }

    /// Quita lo que ya no está. Si volviera, el repaso lo encuentra.
    pub fn gone(&mut self, store: &Store, paths: &[PathBuf]) -> Result<()> {
        let paths: std::collections::HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let gone = |p: &String| Path::new(p).ancestors().any(|a| paths.contains(a));
        let gone: Vec<String> = self.files.keys().filter(|p| gone(p)).cloned().collect();
        if gone.is_empty() {
            return Ok(());
        }
        let mut w = store.writer()?;
        for p in gone {
            if let Some(r) = self.files.remove(&p) {
                w.remove(r.id);
            }
        }
        w.finish()
    }

    /// Olvida todo lo que cumpla `f` y rehace el índice para que no quede su texto en disco.
    pub fn forget(&mut self, store: &Store, f: impl Fn(&Path) -> bool) -> Result<u64> {
        let gone: Vec<String> = self.files.keys().filter(|p| f(Path::new(p))).cloned().collect();
        if gone.is_empty() {
            return Ok(0);
        }
        let mut w = store.writer()?;
        for path in &gone {
            if let Some(r) = self.files.remove(path) {
                w.remove(r.id);
            }
        }
        w.purge()?;
        Ok(gone.len() as u64)
    }

    /// Lo que falta leer, lo más reciente primero: es lo que más se busca.
    pub fn pending(&self) -> Vec<(String, u64)> {
        let mut v: Vec<_> = self
            .files
            .iter()
            .filter(|(_, r)| r.status == Status::Pendiente)
            .map(|(p, r)| (std::cmp::Reverse(r.mtime), p.clone(), r.id))
            .collect();
        v.sort_unstable();
        v.into_iter().map(|(_, p, id)| (p, id)).collect()
    }

    /// Segunda pasada: lee el contenido de lo pendiente, en procesos aparte. Se interrumpe al
    /// encender `stop`; lo que falte sigue pendiente. `on_file` recibe el tamaño de cada leído.
    pub fn contents(
        &mut self,
        store: &Store,
        o: &ReadOptions,
        stop: &AtomicBool,
        mut on_file: impl FnMut(&FileRecord, bool),
    ) -> Result<()> {
        let pending = self.pending();
        if pending.is_empty() {
            return Ok(());
        }
        let paths: HashMap<u64, String> = pending.iter().map(|(p, id)| (*id, p.clone())).collect();
        let jobs =
            pending.into_iter().map(|(p, id)| Job { id, ext: ext_of(Path::new(&p)), path: PathBuf::from(p) }).collect();
        let mut w = store.writer()?;
        let (mut n, mut last) = (0usize, Instant::now());
        pool::run(&o.worker, o.readers, o.timeout, jobs, stop, |d| -> Result<()> {
            let Some(path) = paths.get(&d.id) else { return Ok(()) };
            let Some(r) = self.files.get_mut(path) else { return Ok(()) };
            r.status = d.result.status;
            r.chars = d.result.text.chars().count() as u64;
            r.truncated = d.result.truncated;
            r.error = d.result.error;
            r.scan = d.result.scan;
            r.ms = u64::try_from(d.elapsed.as_millis()).unwrap_or(u64::MAX);
            w.put(path, r, &d.result.text)?;
            n += 1;
            let commit = n >= o.commit_files || last.elapsed() > o.commit_every;
            if commit {
                w.commit()?;
                (n, last) = (0, Instant::now());
            }
            on_file(r, commit);
            Ok(())
        })?;
        w.finish()
    }
}

/// Cómo leer el contenido.
#[derive(Clone, Debug)]
pub struct ReadOptions {
    pub worker: WorkerCommand,
    /// Procesos a la vez.
    pub readers: usize,
    /// Máximo por archivo.
    pub timeout: Duration,
    pub commit_files: usize,
    pub commit_every: Duration,
}

impl ReadOptions {
    pub fn new(worker: WorkerCommand) -> Self {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        Self {
            worker,
            readers: (cores / 2).max(1),
            timeout: Duration::from_secs(30),
            commit_files: 5000,
            commit_every: Duration::from_secs(30),
        }
    }
}

fn fresh(id: u64, f: &Found) -> FileRecord {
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
    FileRecord {
        id,
        size: f.size,
        mtime: f.mtime,
        kind: Kind::of_ext(&ext),
        ext,
        status,
        chars: 0,
        truncated: false,
        ms: 0,
        error: None,
        scan: false,
        ocr: false,
        remote: f.remote,
    }
}

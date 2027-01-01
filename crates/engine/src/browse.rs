//! El contenido de una carpeta tal como está en el disco, esté o no en el índice. Solo lee nombres y
//! metadatos, siempre en otro hilo: una unidad de red puede tardar en contestar.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use iurefiles_model::{FileRecord, Kind, Status};
use iurefiles_store::{NameFilter, Sort, Store};

use crate::{Row, Wake};

/// Entradas que se enseñan de una carpeta.
pub const MAX_ENTRIES: usize = 10_000;
/// Los identificadores de lo que no está en el índice llevan este bit.
const OUTSIDE: u64 = 1 << 63;

/// ¿Está en el índice?
pub fn is_indexed(rec: &FileRecord) -> bool {
    rec.id & OUTSIDE == 0
}

/// Qué carpeta y cómo verla.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub dir: PathBuf,
    /// Solo nombres que contengan esto.
    pub filter: String,
    pub kind: Option<Kind>,
    pub sort: Sort,
    pub hidden: bool,
    /// Se sabe que es de red, aunque el sistema no lo diga.
    pub remote: bool,
}

#[derive(Debug)]
pub struct Listing {
    pub look: Look,
    /// Las carpetas primero.
    pub rows: Vec<Row>,
    /// Tenía más de [`MAX_ENTRIES`].
    pub cut: bool,
}

/// Lee la carpeta en su propio hilo. Si el disco se cuelga, se cuelga ese hilo y nada más.
/// `store`: el índice, si ya está abierto.
pub fn list(store: Option<Arc<Store>>, look: Look, wake: Wake) -> Receiver<Result<Listing, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(read(store.as_deref(), look));
        wake();
    });
    rx
}

fn read(store: Option<&Store>, look: Look) -> Result<Listing, String> {
    let remote = look.remote || iurefiles_scan::is_remote(&look.dir);
    let mut filter = NameFilter::new(&look.filter);
    let (mut rows, mut cut) = (Vec::new(), false);
    for e in std::fs::read_dir(&look.dir).map_err(|e| e.to_string())? {
        let Ok(e) = e else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        // Un enlace se sigue para saber si es carpeta; uno roto se enseña como archivo vacío.
        let Ok(mut meta) = e.metadata() else { continue };
        if meta.is_symlink()
            && let Ok(m) = std::fs::metadata(e.path())
        {
            meta = m;
        }
        if !look.hidden && is_hidden(&name, &meta) {
            continue;
        }
        let path = e.path();
        let dir = meta.is_dir();
        let ext = if dir { String::new() } else { iurefiles_scan::ext_of(&path) };
        let kind = Kind::of_ext(&ext);
        let mtime = iurefiles_scan::mtime(&meta);
        if look.kind.is_some_and(|k| dir || k != kind) || !filter.fits(&name, &ext, mtime) {
            continue;
        }
        if rows.len() == MAX_ENTRIES {
            cut = true;
            break;
        }
        rows.push(row(&path, &meta, remote));
    }
    if let Some(s) = store {
        known(s, &look.dir, &mut rows);
    }
    rows.sort_by_cached_key(|r| Key::new(r, look.sort));
    Ok(Listing { look, rows, cut })
}

/// Un renglón con lo que dice el disco.
fn row(path: &Path, meta: &std::fs::Metadata, remote: bool) -> Row {
    let dir = meta.is_dir();
    let ext = if dir { String::new() } else { iurefiles_scan::ext_of(path) };
    let path = path.to_string_lossy().into_owned();
    let remote = remote || iurefiles_scan::only_online(meta);
    let rec = FileRecord {
        id: outside(&path),
        size: if dir { 0 } else { meta.len() },
        mtime: iurefiles_scan::mtime(meta),
        kind: Kind::of_ext(&ext),
        ext,
        status: if remote { Status::Remoto } else { Status::SoloNombre },
        chars: 0,
        truncated: false,
        ms: 0,
        error: None,
        scan: false,
        ocr: false,
        remote,
    };
    Row { path, rec, dir }
}

/// Los renglones de unos archivos sueltos, estén donde estén. Los que ya no existen faltan.
pub(crate) fn rows(store: &Store, paths: &[PathBuf]) -> HashMap<PathBuf, Row> {
    let mut by_dir: HashMap<&Path, Vec<(&PathBuf, Row)>> = HashMap::new();
    for p in paths {
        if let (Some(dir), Ok(meta)) = (p.parent(), std::fs::metadata(p)) {
            by_dir.entry(dir).or_default().push((p, row(p, &meta, false)));
        }
    }
    let mut out = HashMap::new();
    for (dir, all) in by_dir {
        let remote = iurefiles_scan::is_remote(dir);
        let (paths, mut rows): (Vec<&PathBuf>, Vec<Row>) = all.into_iter().unzip();
        rows.iter_mut().filter(|_| remote).for_each(|r| (r.rec.remote, r.rec.status) = (true, Status::Remoto));
        known(store, dir, &mut rows);
        out.extend(paths.into_iter().cloned().zip(rows));
    }
    out
}

/// Lo que ya está en el índice conserva su identificador: así tiene texto y miniatura guardada.
fn known(store: &Store, dir: &Path, rows: &mut [Row]) {
    let dirs: Vec<&str> = rows.iter().filter(|r| r.dir).map(|r| r.path.as_str()).collect();
    let Ok(found) = store.children(&dir.to_string_lossy(), &dirs, MAX_ENTRIES) else { return };
    let mut found: HashMap<String, FileRecord> = found.into_iter().collect();
    for r in rows.iter_mut().filter(|r| !r.dir) {
        if let Some(k) = found.remove(&r.path) {
            // La fecha y el tamaño son los del disco, que pudieron cambiar.
            r.rec = FileRecord { size: r.rec.size, mtime: r.rec.mtime, remote: r.rec.remote || k.remote, ..k };
        }
    }
}

fn outside(path: &str) -> u64 {
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    h.finish() | OUTSIDE
}

#[cfg(windows)]
fn is_hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    name.starts_with('.') || meta.file_attributes() & HIDDEN != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _: &std::fs::Metadata) -> bool {
    name.starts_with('.')
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    file: bool,
    by: i128,
    name: Name,
}

impl Key {
    fn new(r: &Row, sort: Sort) -> Self {
        let by = match sort {
            Sort::Newest => -i128::from(r.rec.mtime),
            Sort::Oldest => i128::from(r.rec.mtime),
            Sort::Largest => -i128::from(r.rec.size),
            Sort::Smallest => i128::from(r.rec.size),
            Sort::Best | Sort::Name | Sort::NameDesc => 0,
        };
        Self { file: !r.dir, by, name: Name { parts: parts(r.name()), down: sort == Sort::NameDesc } }
    }
}

/// Un nombre partido en letras y números, para que «Acta 2» vaya antes que «Acta 10».
#[derive(PartialEq, Eq)]
struct Name {
    parts: Vec<(u64, String)>,
    down: bool,
}

impl Ord for Name {
    fn cmp(&self, o: &Self) -> Ordering {
        let c = self.parts.cmp(&o.parts);
        if self.down { c.reverse() } else { c }
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

fn parts(name: &str) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = Vec::new();
    let mut digits = false;
    for c in name.chars() {
        let d = c.is_ascii_digit();
        if out.is_empty() || d != digits {
            out.push((0, String::new()));
        }
        digits = d;
        let Some((n, s)) = out.last_mut() else { continue };
        match c.to_digit(10).filter(|_| d) {
            Some(v) => *n = n.saturating_mul(10).saturating_add(u64::from(v)),
            None => s.extend(c.to_lowercase().map(plain)),
        }
    }
    // Un número nunca vale cero frente a una letra: `1` antes que `a`.
    out.iter_mut().filter(|(_, s)| !s.is_empty()).for_each(|(n, _)| *n = u64::MAX);
    out
}

/// Las vocales con acento van junto a las que no lo llevan.
fn plain(c: char) -> char {
    match c {
        'á' | 'à' | 'ä' | 'â' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn look(dir: &Path) -> Look {
        Look { dir: dir.into(), filter: String::new(), kind: None, sort: Sort::Best, hidden: false, remote: false }
    }

    fn names(l: &Listing) -> Vec<&str> {
        l.rows.iter().map(Row::name).collect()
    }

    #[test]
    fn carpeta() {
        let d = tempfile::tempdir().unwrap();
        let (p, store) = (d.path().join("x"), Store::create(&d.path().join("i"), None).unwrap());
        fs::create_dir_all(p.join("Zeta")).unwrap();
        for n in ["Acta 10.pdf", "acta 2.pdf", "Ábaco.txt", "árbol.png", ".oculto", "zorro.pdf"] {
            fs::write(p.join(n), n).unwrap();
        }
        let l = read(Some(&store), look(&p)).unwrap();
        assert_eq!(names(&l), ["Zeta", "Ábaco.txt", "acta 2.pdf", "Acta 10.pdf", "árbol.png", "zorro.pdf"]);
        assert!(l.rows[0].dir && !l.rows[1].dir && !is_indexed(&l.rows[1].rec));
        let l = read(Some(&store), Look { sort: Sort::NameDesc, ..look(&p) }).unwrap();
        assert_eq!(names(&l), ["Zeta", "zorro.pdf", "árbol.png", "Acta 10.pdf", "acta 2.pdf", "Ábaco.txt"]);
        let l = read(Some(&store), Look { filter: "ACTA".into(), hidden: true, ..look(&p) }).unwrap();
        assert_eq!(l.rows.len(), 2);
        let l = read(Some(&store), Look { kind: Some(Kind::Pdf), hidden: true, remote: true, ..look(&p) }).unwrap();
        assert!(l.rows.len() == 3 && l.rows.iter().all(|r| r.rec.remote));
        assert!(read(Some(&store), look(&p.join("no"))).is_err());
    }

    #[test]
    fn lo_indexado_conserva_su_identificador() {
        let d = tempfile::tempdir().unwrap();
        let (p, store) = (d.path().join("x"), Store::create(&d.path().join("i"), None).unwrap());
        fs::create_dir_all(p.join("sub")).unwrap();
        fs::write(p.join("a.txt"), "hola").unwrap();
        fs::write(p.join("sub/a.txt"), "hola").unwrap();
        let rec = |id| FileRecord {
            id,
            size: 1,
            mtime: 5,
            ext: "txt".into(),
            kind: Kind::Texto,
            status: Status::Leido,
            chars: 4,
            truncated: false,
            ms: 0,
            error: None,
            scan: false,
            ocr: false,
            remote: false,
        };
        let mut w = store.writer().unwrap();
        w.put(&p.join("a.txt").to_string_lossy(), &rec(7), "hola").unwrap();
        w.put(&p.join("sub/a.txt").to_string_lossy(), &rec(8), "hola").unwrap();
        w.commit().unwrap();
        let l = read(Some(&store), look(&p)).unwrap();
        let a = &l.rows[1].rec;
        assert_eq!((a.id, a.status, a.size), (7, Status::Leido, 4));
        assert!(is_indexed(a) && a.mtime > 5);
    }
}

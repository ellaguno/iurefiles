//! Cuánto espacio ocupa cada carpeta y cada archivo, para dibujarlo. Sale del índice: no recorre el
//! disco.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use iurefiles_model::{FileRecord, Kind};
use iurefiles_store::{Search, Sort, Store};

use crate::{Row, Wake};

/// Lo que sea menor que esta parte del total no se alcanzaría a ver.
const TINY: u64 = 40_000;
/// Días sin cambios para contarse como olvidado: unos seis meses.
pub const IDLE_DAYS: i64 = 183;
/// Archivos que se cuentan.
const MAX_FILES: usize = 2_000_000;

/// Una carpeta, un archivo o la suma de lo que no cabe.
#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    /// Su ruta completa; vacía en lo que solo agrupa.
    pub path: String,
    pub size: u64,
    pub files: u64,
    /// El de un archivo, o el que más ocupa en una carpeta.
    pub kind: Option<Kind>,
    /// Si es un archivo, sus datos.
    pub rec: Option<Box<FileRecord>>,
    /// De mayor a menor.
    pub kids: Vec<Node>,
    /// Muchos archivos chicos juntos.
    pub rest: bool,
    /// Cuánto de `size` no se ha modificado en [`IDLE_DAYS`].
    pub idle: u64,
}

impl Node {
    pub fn row(&self) -> Option<Row> {
        let rec = self.rec.as_deref()?.clone();
        Some(Row { path: self.path.clone(), rec, dir: false })
    }
}

#[derive(Debug)]
pub struct Map {
    pub search: Search,
    pub by_kind: bool,
    pub root: Node,
    /// Cuánto ocupa cada tipo, y cuántos archivos son, sin contar el filtro por tipo.
    pub kinds: BTreeMap<Kind, (u64, u64)>,
}

/// Lo hace en su propio hilo. `by_kind`: primero por tipo y luego por carpeta.
pub fn map(store: Arc<Store>, search: Search, by_kind: bool, wake: Wake) -> Receiver<Result<Map, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(make(&store, search, by_kind));
        wake();
    });
    rx
}

fn make(store: &Store, search: Search, by_kind: bool) -> Result<Map, String> {
    let mut all = Search { kinds: Vec::new(), sort: Sort::Largest, limit: 1, ..search.clone() };
    // Se aparta memoria para tantos como se piden.
    all.limit = store.find(&all).map_err(|e| e.to_string())?.total.min(MAX_FILES);
    let ids = store.find(&all).map_err(|e| e.to_string())?.ids;
    let mut files = store.records(&ids).map_err(|e| e.to_string())?;
    let mut kinds: BTreeMap<Kind, (u64, u64)> = BTreeMap::new();
    for (_, r) in &files {
        let k = kinds.entry(r.kind).or_default();
        *k = (k.0 + r.size, k.1 + 1);
    }
    if !search.kinds.is_empty() {
        files.retain(|(_, r)| search.kinds.contains(&r.kind));
    }
    let since = crate::indexer::now_millis() - IDLE_DAYS * 86_400_000;
    let root = if by_kind {
        let mut groups: BTreeMap<Kind, Vec<(String, FileRecord)>> = BTreeMap::new();
        for f in files {
            groups.entry(f.1.kind).or_default().push(f);
        }
        let total = groups.values().flatten().map(|f| f.1.size).sum::<u64>();
        let kids = groups.into_iter().map(|(k, f)| Node {
            name: String::new(),
            path: String::new(),
            kind: Some(k),
            ..tree(f, total, since)
        });
        gather(String::new(), kids.collect(), 0)
    } else {
        let total = files.iter().map(|f| f.1.size).sum();
        tree(files, total, since)
    };
    Ok(Map { search, by_kind, root, kinds })
}

fn add(kids: &[Node]) -> (u64, u64, u64) {
    kids.iter().fold((0, 0, 0), |(s, n, o), k| (s + k.size, n + k.files, o + k.idle))
}

/// Suma lo de dentro.
fn gather(path: String, mut kids: Vec<Node>, floor: u64) -> Node {
    kids.sort_by_key(|k| Reverse(k.size));
    let (size, files, idle) = add(&kids);
    let mut by: BTreeMap<Kind, u64> = BTreeMap::new();
    for k in &kids {
        if let Some(kind) = k.kind {
            *by.entry(kind).or_default() += k.size;
        }
    }
    let kind = by.into_iter().max_by_key(|(_, s)| *s).map(|(k, _)| k);
    let small = kids.partition_point(|k| k.size >= floor.max(1));
    let rest = kids.split_off(small);
    if !rest.is_empty() {
        let (size, files, idle) = add(&rest);
        let kind = rest.first().and_then(|k| k.kind);
        kids.push(Node { size, files, idle, kind, rest: true, ..Node::default() });
    }
    let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Node { name, path, size, files, idle, kind, kids, ..Node::default() }
}

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    files: Vec<Node>,
}

fn tree(files: Vec<(String, FileRecord)>, total: u64, since: i64) -> Node {
    let mut top = Dir::default();
    for (path, rec) in files {
        let mut at = &mut top;
        let mut parts = path.split_inclusive(['/', '\\']).peekable();
        let mut name = String::new();
        while let Some(p) = parts.next() {
            if parts.peek().is_none() {
                name = p.to_string();
                break;
            }
            at = at.dirs.entry(p.to_string()).or_default();
        }
        let (size, kind) = (rec.size, Some(rec.kind));
        let idle = if rec.mtime < since { size } else { 0 };
        at.files.push(Node { name, path, size, files: 1, idle, kind, rec: Some(Box::new(rec)), ..Node::default() });
    }
    // Lo que tienen todos en común no se dibuja.
    let mut prefix = String::new();
    while top.files.is_empty() && top.dirs.len() == 1 {
        let Some((name, d)) = top.dirs.pop_first() else { break };
        prefix.push_str(&name);
        top = d;
    }
    close(prefix, top, total / TINY)
}

fn close(path: String, d: Dir, floor: u64) -> Node {
    let mut kids = d.files;
    kids.extend(d.dirs.into_iter().map(|(name, d)| close(format!("{path}{name}"), d, floor)));
    let trimmed = path.trim_end_matches(['/', '\\']);
    gather(if trimmed.is_empty() { path } else { trimmed.to_string() }, kids, floor)
}

#[cfg(test)]
mod tests {
    use iurefiles_model::Status;

    use super::*;

    #[test]
    fn suma_por_carpeta_y_por_tipo() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::create(&d.path().join("i"), None).unwrap();
        let mut w = store.writer().unwrap();
        let files = [("/c/v/a.mp4", 900_000), ("/c/v/b.mp4", 500_000), ("/c/t/n.txt", 40_000), ("/c/t/m.txt", 2)];
        for (id, (path, size)) in (1..).zip(files) {
            let ext = path.rsplit('.').next().unwrap().to_string();
            let rec = FileRecord {
                id,
                size,
                mtime: if size == 500_000 { crate::indexer::now_millis() } else { 1 },
                kind: Kind::of_ext(&ext),
                ext,
                status: Status::SoloNombre,
                chars: 0,
                truncated: false,
                ms: 0,
                error: None,
                scan: false,
                ocr: false,
                remote: false,
            };
            w.put(path, &rec, "").unwrap();
        }
        w.finish().unwrap();
        let m = make(&store, Search::default(), false).unwrap();
        assert_eq!((m.root.path.as_str(), m.root.size, m.root.files), ("/c", 1_440_002, 4));
        assert_eq!(m.kinds[&Kind::Video], (1_400_000, 2));
        // Todos son de 1970 menos uno, de hoy.
        assert_eq!((m.root.idle, m.root.kids[0].idle), (940_002, 900_000));
        let v = &m.root.kids[0];
        assert_eq!((v.name.as_str(), v.kind, v.kids[0].name.as_str()), ("v", Some(Kind::Video), "a.mp4"));
        // Lo que no se vería queda junto.
        let t = &m.root.kids[1];
        assert!(t.kids[1].rest && t.kids[1].size == 2);
        let m = make(&store, Search { kinds: vec![Kind::Texto], ..Search::default() }, true).unwrap();
        assert_eq!((m.root.kids.len(), m.root.size, m.kinds.len()), (1, 40_002, 2));
        // Un tipo no lleva el nombre de la carpeta en la que casualmente está todo.
        assert!(m.root.kids[0].name.is_empty() && m.root.kids[0].path.is_empty());
    }
}

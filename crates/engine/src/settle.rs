//! Que un vínculo siga a su archivo cuando cambia de nombre o de lugar fuera de IureFiles.
//!
//! En orden: la misma ruta; el número que le da el sistema de archivos; el contenido, si llegó después
//! de que el otro se perdió. Con cualquier duda el vínculo se queda como «no encontrado» y se pregunta:
//! es peor pasarlo a otro archivo que preguntar.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use iurefiles_model::{FileId, FileRecord, Linked, Place};
use iurefiles_scan::{Found, Scan, file_id};
use iurefiles_store::{Result, Store};

use crate::passes::Known;
use crate::{prints, rules};

/// Candidatos que se ofrecen.
const MAX_MAYBE: usize = 8;
/// Archivos nuevos que se abren en Windows para saber su número.
const MAX_LOOK: usize = 20_000;

/// ¿Es el mismo archivo? Sin fecha de creación hace falta que todo lo demás coincida: los números se
/// reciclan.
fn same(f: &Linked, id: FileId, size: u64, mtime: i64) -> bool {
    f.node.is_some_and(|n| match (n.born, id.born) {
        (Some(a), Some(b)) => n.ino == id.ino && a == b,
        _ => (n.dev, n.ino) == (id.dev, id.ino) && (f.size, f.mtime) == (size, mtime),
    })
}

/// Los programas que guardan una copia de seguridad renombran el original y escriben uno nuevo con su
/// nombre: el bueno es el nuevo.
fn is_backup(of: &str, at: &str) -> bool {
    let (of, at) = (Path::new(of), Path::new(at));
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    of.parent() == at.parent() && name(at).contains(&name(of))
}

struct Seen<'a> {
    found: HashMap<&'a str, (&'a Found, Option<FileId>)>,
    by_ino: HashMap<u64, Vec<&'a str>>,
}

impl<'a> Seen<'a> {
    fn new(scan: &'a [(String, &'a Found)]) -> Self {
        let mut s = Self { found: HashMap::with_capacity(scan.len()), by_ino: HashMap::new() };
        for (p, f) in scan {
            s.add(p, f, f.node);
        }
        s
    }

    fn add(&mut self, p: &'a str, f: &'a Found, node: Option<FileId>) {
        self.found.insert(p, (f, node));
        if let Some(n) = node {
            self.by_ino.entry(n.ino).or_default().push(p);
        }
    }

    fn node(&self, p: &str) -> Option<FileId> {
        let (_, n) = self.found.get(p)?;
        n.or_else(|| file_id(Path::new(p)))
    }

    /// Dónde está ahora el archivo de este vínculo, por su número.
    fn whereabouts(&self, f: &Linked) -> Option<&'a str> {
        let all = self.by_ino.get(&f.node?.ino)?;
        let hit = |p: &&&str| self.found.get(**p).is_some_and(|(g, n)| n.is_some_and(|n| same(f, n, g.size, g.mtime)));
        // Con enlaces duros hay varios: cualquiera es el mismo archivo.
        all.iter().find(hit).copied()
    }
}

/// Pone al día los vínculos después de recorrer `root`. `mark`: el primer número que se dio a lo nuevo
/// de este recorrido.
pub fn settle(store: &Store, known: &Known, root: &Path, scan: &Scan, mark: u64) -> Result<()> {
    let now = store.org().now();
    let mine = |f: &&Linked| {
        let p = Path::new(&f.path);
        f.here().is_none() || p.starts_with(root) && !scan.unreadable.iter().any(|u| p.starts_with(u))
    };
    let mine: Vec<&Linked> = now.files.values().filter(mine).collect();
    if mine.is_empty() {
        return Ok(());
    }
    let paths: Vec<(String, &Found)> = scan.files.iter().map(|f| (f.path.to_string_lossy().into_owned(), f)).collect();
    let mut seen = Seen::new(&paths);

    // Los que siguen en su sitio sin ninguna duda, y los que hay que buscar.
    let mut to: HashMap<u64, String> = HashMap::new();
    let mut claimed: HashSet<String> = HashSet::new();
    let mut look: Vec<&Linked> = Vec::new();
    for f in mine {
        let stays = seen.found.get(f.path.as_str()).is_some_and(|(g, n)| match (f.node, n) {
            (Some(_), Some(n)) => same(f, *n, g.size, g.mtime),
            _ => (f.size, f.mtime) == (g.size, g.mtime),
        });
        if stays && claimed.insert(f.path.clone()) {
            to.insert(f.id, f.path.clone());
        } else {
            look.push(f);
        }
    }
    let quiet = AtomicBool::new(false);
    if !look.is_empty() {
        if cfg!(windows) {
            let fresh = paths.iter().filter(|(p, _)| known.files.get(p).is_some_and(|r| r.id >= mark));
            // Los que cambiaron en su sitio también pueden ser otro que llegó ahí.
            let swapped = look.iter().filter_map(|f| paths.iter().find(|(p, _)| *p == f.path));
            let all: Vec<_> = fresh.take(MAX_LOOK).chain(swapped).collect();
            for (p, f) in all {
                seen.add(p, f, file_id(&f.path));
            }
        }
        // Lo que está en otras carpetas del índice y pesa lo mismo.
        let sizes: HashSet<u64> = look.iter().map(|f| f.size).collect();
        let mut alike: HashMap<u64, Vec<(&str, &FileRecord)>> = HashMap::new();
        for (p, r) in known.files.iter().filter(|(_, r)| sizes.contains(&r.size)) {
            alike.entry(r.size).or_default().push((p, r));
        }

        // Por su número. Antes que nada, para que dos que intercambiaron nombres no se confundan.
        look.retain(|f| {
            let at = seen.whereabouts(f).map(str::to_string).or_else(|| {
                let others = alike.get(&f.size)?.iter().filter(|(p, _)| !seen.found.contains_key(p));
                let hit = |(p, r): &&(&str, &FileRecord)| {
                    !r.remote && file_id(Path::new(p)).is_some_and(|n| same(f, n, r.size, r.mtime))
                };
                Some(others.clone().find(hit)?.0.to_string())
            });
            let Some(at) = at else { return true };
            let still = f.here().is_some() && seen.found.contains_key(f.path.as_str());
            if still && at != f.path && is_backup(&f.path, &at) || !claimed.insert(at.clone()) {
                return true;
            }
            to.insert(f.id, at);
            false
        });

        // Los demás: su ruta si el archivo se guardó encima, o su contenido si llegó a otro lado.
        let taken: HashSet<&str> = now.files.values().filter(|f| f.here().is_some()).map(|f| f.path.as_str()).collect();
        let mut lost: Vec<(u64, Place)> = Vec::new();
        for f in look {
            let there = seen.found.get(f.path.as_str()).filter(|_| !claimed.contains(&f.path));
            let print = |p: &str| {
                let want = f.print.as_ref().filter(|p| !p.is_empty())?;
                Some(prints::of(store, p, known.files.get(p)?, &quiet)? == *want)
            };
            if let Some((g, _)) = there {
                // Guardar deja una fecha más nueva; una más vieja es de otro que llegó a ocupar su nombre.
                let saved_over = f.here().is_some() && g.mtime >= f.mtime;
                if saved_over || g.size == f.size && print(&f.path) == Some(true) {
                    claimed.insert(f.path.clone());
                    to.insert(f.id, f.path.clone());
                    continue;
                }
            }
            let since = match f.place {
                Place::Lost { mark, .. } => mark,
                _ => mark,
            };
            let mut alike: Vec<&(&str, &FileRecord)> = alike.get(&f.size).into_iter().flatten().collect();
            alike.retain(|(p, _)| *p != f.path && !claimed.contains(*p) && !taken.contains(p));
            alike.retain(|(p, _)| print(p) == Some(true));
            if let [(p, r)] = alike.as_slice()
                && r.id >= since
            {
                claimed.insert((*p).to_string());
                to.insert(f.id, (*p).to_string());
                continue;
            }
            // Lo que ocupa su nombre también se ofrece, aunque esté en otra carpeta del índice.
            let elsewhere = !Path::new(&f.path).starts_with(root) && known.files.contains_key(&f.path);
            let same_name = there.is_some() || elsewhere && !taken.contains(f.path.as_str());
            let mut maybe: Vec<String> = same_name.then(|| f.path.clone()).into_iter().collect();
            maybe.extend(alike.iter().map(|(p, _)| (*p).to_string()));
            maybe.sort();
            maybe.truncate(MAX_MAYBE);
            let mine = Path::new(&f.path).starts_with(root);
            let on_disk = || !known.files.contains_key(&f.path) && Path::new(&f.path).symlink_metadata().is_ok();
            let place = if f.place == Place::Trashed {
                Place::Trashed
            } else if mine && on_disk() || !mine && f.place == Place::Outside {
                // Sigue ahí, pero se dejó de indexar.
                Place::Outside
            } else {
                Place::Lost { mark: since, maybe }
            };
            lost.push((f.id, place));
        }
        if !lost.is_empty() {
            store.org().change(|o| lost.into_iter().for_each(|(id, place)| o.edit(id, |f| f.place = place)))?;
        }
    }

    let moved = to.into_iter().filter_map(|(id, path)| {
        let r = known.files.get(&path)?;
        let old = now.files.get(&id)?;
        let mut f = old.clone();
        if (f.size, f.mtime) != (r.size, r.mtime) {
            // Es otra versión: su huella ya no vale.
            f.print = None;
        }
        (f.size, f.mtime, f.place) = (r.size, r.mtime, Place::Here(r.id));
        if f.path != path || f.print.is_none() || f.node.is_none() {
            f.node = seen.node(&path).or(f.node);
        }
        f.path = path;
        (f != *old).then_some(f)
    });
    let moved: Vec<Linked> = moved.collect();
    if !moved.is_empty() {
        let went: Vec<(&Linked, &str)> = moved
            .iter()
            .filter_map(|f| Some((now.files.get(&f.id)?, f.path.as_str())))
            .filter(|(old, new)| old.path != *new)
            .collect();
        rules::follow(store, &went)?;
        store.org().change(|o| {
            for new in moved {
                // Las etiquetas pudieron cambiar mientras tanto.
                o.edit(new.id, |f| {
                    let (labels, refused, ruled) = (f.labels.clone(), f.refused.clone(), f.ruled.clone());
                    *f = Linked { labels, refused, ruled, ..new };
                });
            }
        })?;
    }
    Ok(())
}

/// Lo movido desde IureFiles, que se sabe con certeza. Se llama después de poner al día el índice.
pub fn moved(store: &Store, known: &Known, moves: &[(PathBuf, PathBuf)]) -> Result<()> {
    let now = store.org().now();
    let place = |old: &Path| {
        let (from, to) = moves.iter().filter(|(a, _)| old.starts_with(a)).max_by_key(|(a, _)| a.as_os_str().len())?;
        let rest = old.strip_prefix(from).ok()?;
        Some(if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) })
    };
    rules::moved(store, place)?;
    let here = |f: &&Linked| matches!(f.place, Place::Here(_) | Place::Outside);
    let all: Vec<(u64, String)> = now
        .files
        .values()
        .filter(here)
        .filter_map(|f| Some((f.id, place(Path::new(&f.path))?.to_string_lossy().into_owned())))
        .collect();
    if all.is_empty() {
        return Ok(());
    }
    store.org().change(|o| {
        let ids: HashSet<u64> = all.iter().map(|(id, _)| *id).collect();
        for (_, to) in &all {
            // Lo que se reemplazó se fue a la papelera.
            if let Some(old) = o.at_path(to).map(|f| f.id).filter(|id| !ids.contains(id)) {
                o.edit(old, |f| f.place = Place::Trashed);
            }
        }
        // Primero todos sueltan su lugar, para que dos puedan intercambiarlo.
        for (id, _) in &all {
            o.edit(*id, |f| f.place = Place::Outside);
        }
        for (id, to) in all {
            let node = file_id(Path::new(&to));
            o.edit(id, |f| {
                if let Some(r) = known.files.get(&to) {
                    f.place = Place::Here(r.id);
                }
                (f.path, f.node) = (to, node.or(f.node));
            });
        }
    })
}

/// Lo enviado a la papelera desde IureFiles.
pub fn trashed(store: &Store, paths: &[PathBuf]) -> Result<()> {
    set_place(store, Place::Trashed, |f| {
        let p = Path::new(&f.path);
        paths.iter().any(|a| p.starts_with(a)) && p.symlink_metadata().is_err()
    })
}

/// Lo de una carpeta que se quitó del índice: conserva sus vínculos por si vuelve.
pub fn outside(store: &Store, root: &Path) -> Result<()> {
    set_place(store, Place::Outside, |f| Path::new(&f.path).starts_with(root))
}

fn set_place(store: &Store, place: Place, f: impl Fn(&Linked) -> bool) -> Result<()> {
    let now = store.org().now();
    let ids: Vec<u64> = now.files.values().filter(|x| x.here().is_some() && f(x)).map(|x| x.id).collect();
    if ids.is_empty() {
        return Ok(());
    }
    store.org().change(|o| ids.into_iter().for_each(|id| o.edit(id, |f| f.place = place.clone())))
}

#[cfg(test)]
#[path = "settle_tests.rs"]
mod tests;

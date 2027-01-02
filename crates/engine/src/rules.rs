//! Aplica las reglas por carpeta a lo que llega y a lo que se mueve.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use iurefiles_model::{FileRecord, Linked};
use iurefiles_scan::file_id;
use iurefiles_store::org::Target;
use iurefiles_store::{Result, Store};

/// Cuántos cambiaron.
pub(crate) fn apply<'a>(store: &Store, files: impl Iterator<Item = (&'a String, &'a FileRecord)>) -> Result<u64> {
    let now = store.org().now();
    if now.rules.is_empty() {
        return Ok(0);
    }
    let folders: HashSet<&Path> = now.rules.values().map(|r| Path::new(&r.folder)).collect();
    let covered = |p: &str| Path::new(p).ancestors().skip(1).any(|d| folders.contains(d));
    let due = files.filter(|(p, _)| covered(p) && now.needs_rules(p));
    // El número de cada uno, antes: con el cambio abierto no se toca el disco.
    let all: Vec<Target> = due
        .map(|(p, r)| {
            let node =
                if r.remote { None } else { now.at_path(p).and_then(|f| f.node).or_else(|| file_id(Path::new(p))) };
            Target { at: r.id, path: p.clone(), size: r.size, mtime: r.mtime, node }
        })
        .collect();
    if all.is_empty() {
        return Ok(0);
    }
    store.org().change(|s| all.iter().filter(|t| s.apply_rules(t)).count() as u64)
}

/// Si la carpeta de una regla ya no está y lo suyo apareció, todo, en otra, la regla va con ello.
pub(crate) fn follow(store: &Store, moved: &[(&Linked, &str)]) -> Result<()> {
    let now = store.org().now();
    let mut to: Vec<(u64, String)> = Vec::new();
    for r in now.rules.values() {
        let old = Path::new(&r.folder);
        let mine =
            moved.iter().filter_map(|(f, new)| Some((Path::new(&f.path).strip_prefix(old).ok()?, Path::new(*new))));
        let mut votes: HashMap<Option<PathBuf>, usize> = HashMap::new();
        for (rest, new) in mine {
            let n = rest.components().count();
            let at = new.ends_with(rest).then(|| new.ancestors().nth(n)).flatten();
            *votes.entry(at.map(Path::to_path_buf)).or_default() += 1;
        }
        let mut votes = votes.into_iter();
        let (Some((Some(at), _)), None) = (votes.next(), votes.next()) else { continue };
        if old.symlink_metadata().is_err() && at.is_dir() {
            to.push((r.id, at.to_string_lossy().into_owned()));
        }
    }
    if to.is_empty() {
        return Ok(());
    }
    store.org().change(|s| to.iter().for_each(|(id, at)| s.move_rule(*id, at)))
}

/// Lo que se movió desde IureFiles.
pub(crate) fn moved(store: &Store, place: impl Fn(&Path) -> Option<PathBuf>) -> Result<()> {
    let now = store.org().now();
    let to: BTreeMap<u64, String> = now
        .rules
        .values()
        .filter_map(|r| Some((r.id, place(Path::new(&r.folder))?.to_string_lossy().into_owned())))
        .collect();
    if to.is_empty() {
        return Ok(());
    }
    store.org().change(|s| to.iter().for_each(|(id, at)| s.move_rule(*id, at)))
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;

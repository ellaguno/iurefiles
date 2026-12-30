//! Avisos del sistema cuando algo cambia en las carpetas.
//!
//! Un aviso solo dice «repasa esta carpeta»: los vigilantes pierden eventos, así que nunca se confía
//! en su detalle. En Linux se vigila carpeta por carpeta, solo las que se indexan; en Windows y macOS
//! el sistema vigila la rama completa.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Carpeta raíz → primer y último aviso sin atender.
type Dirty = Arc<Mutex<HashMap<PathBuf, (Instant, Instant)>>>;

pub(crate) struct Watch {
    watcher: Option<RecommendedWatcher>,
    roots: Arc<Mutex<Vec<PathBuf>>>,
    dirty: Dirty,
    watched: HashMap<PathBuf, HashSet<PathBuf>>,
}

impl Watch {
    /// `own` es la carpeta del índice: sus cambios no cuentan.
    pub fn new(enabled: bool, own: PathBuf) -> Self {
        let roots: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let dirty = Dirty::default();
        let (r, d) = (Arc::clone(&roots), Arc::clone(&dirty));
        let handler = move |e: notify::Result<Event>| {
            let Ok(e) = e else { return };
            // Leer un archivo también avisa; IureFiles los lee todos.
            if matches!(e.kind, EventKind::Access(_)) {
                return;
            }
            let now = Instant::now();
            let roots = r.lock().unwrap_or_else(PoisonError::into_inner);
            let mut dirty = d.lock().unwrap_or_else(PoisonError::into_inner);
            for p in e.paths.iter().filter(|p| !p.starts_with(&own)) {
                if let Some(root) = roots.iter().find(|r| p.starts_with(r)) {
                    dirty.entry(root.clone()).or_insert((now, now)).1 = now;
                }
            }
        };
        let watcher = enabled.then(|| notify::recommended_watcher(handler).ok()).flatten();
        Self { watcher, roots, dirty, watched: HashMap::new() }
    }

    /// Vigila `dirs`, las carpetas de `root` que se indexan. Devuelve `false` si alguna no se pudo.
    pub fn set(&mut self, root: &Path, dirs: &[PathBuf]) -> bool {
        let Some(w) = &mut self.watcher else { return false };
        let want: HashSet<PathBuf> = if cfg!(target_os = "linux") {
            dirs.iter().cloned().collect()
        } else {
            // Si la raíz es de red no hay carpetas que vigilar.
            dirs.first().map(|_| root.to_path_buf()).into_iter().collect()
        };
        let mode = if cfg!(target_os = "linux") { RecursiveMode::NonRecursive } else { RecursiveMode::Recursive };
        let have = self.watched.entry(root.to_path_buf()).or_default();
        for d in have.difference(&want) {
            let _ = w.unwatch(d);
        }
        have.retain(|d| want.contains(d));
        let mut ok = true;
        for d in &want {
            if !have.contains(d) {
                match w.watch(d, mode) {
                    Ok(()) => {
                        have.insert(d.clone());
                    }
                    // Lo normal es que se borró entre tanto; si se acabaron los vigilantes, también
                    // fallan las demás y no tiene caso insistir.
                    Err(_) if !d.exists() => {}
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
        }
        *self.roots.lock().unwrap_or_else(PoisonError::into_inner) = self.watched.keys().cloned().collect();
        ok && !want.is_empty()
    }

    pub fn drop_root(&mut self, root: &Path) {
        self.set(root, &[]);
        self.watched.remove(root);
        self.roots.lock().unwrap_or_else(PoisonError::into_inner).retain(|r| r != root);
        self.dirty.lock().unwrap_or_else(PoisonError::into_inner).remove(root);
    }

    /// Avisos sin atender de `root`.
    pub fn dirty(&self, root: &Path) -> Option<(Instant, Instant)> {
        self.dirty.lock().unwrap_or_else(PoisonError::into_inner).get(root).copied()
    }

    /// Se va a repasar `root`: lo que llegue desde ahora es nuevo.
    pub fn taken(&self, root: &Path) {
        self.dirty.lock().unwrap_or_else(PoisonError::into_inner).remove(root);
    }
}

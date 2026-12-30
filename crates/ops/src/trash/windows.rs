//! La Papelera de reciclaje, con el crate `trash`. Lo que no cabe o está en una unidad de red se queda
//! donde está y se dice por qué: nunca se borra en su lugar.

use std::fs;
use std::path::{Path, PathBuf};

use trash::TrashItem;
use trash::os_limited::{list, restore_all};

use crate::Ctl;
use crate::error::{Error, Result};
use crate::files::{exists, real};

#[derive(Debug)]
pub struct Trash;

#[derive(Debug)]
pub struct Trashed {
    item: Option<TrashItem>,
    original: PathBuf,
}

fn no_trash(e: &trash::Error) -> Error {
    Error::NoTrash(e.to_string())
}

/// Como la escribe la papelera, para comparar.
fn plain(p: &Path) -> String {
    let p = p.to_string_lossy();
    p.strip_prefix(r"\\?\").unwrap_or(&p).to_lowercase()
}

impl Trash {
    pub fn system() -> Self {
        Self
    }

    pub fn put(&self, path: &Path, _: &Ctl) -> Result<Trashed> {
        // Completa: la papelera no la guarda con nombres abreviados (`ANALUC~1`).
        let original = real(path)?;
        fs::symlink_metadata(&original)?;
        let want = plain(&original);
        let same = || {
            let all = list().unwrap_or_default().into_iter();
            all.filter(|i| plain(&i.original_path()) == want).collect::<Vec<_>>()
        };
        // Con el mismo nombre puede haber otros: el nuestro es el que no estaba.
        let before: Vec<_> = same().into_iter().map(|i| i.id).collect();
        trash::delete(&original).map_err(|e| no_trash(&e))?;
        let item = same().into_iter().find(|i| !before.contains(&i.id));
        Ok(Trashed { item, original })
    }

    pub fn restore(&self, t: &Trashed, _: &Ctl) -> Result<()> {
        let item = t.item.clone().ok_or(Error::Gone)?;
        if exists(&t.original)? {
            return Err(Error::Exists);
        }
        if let Some(d) = t.original.parent() {
            fs::create_dir_all(d)?;
        }
        restore_all([item]).map_err(|e| no_trash(&e))
    }
}

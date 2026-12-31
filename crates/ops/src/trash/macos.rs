//! La papelera del Finder. El sistema dice cómo quedó llamándose ahí, y con eso se trae de vuelta.

use std::fs;
use std::path::{Path, PathBuf};

use objc2_foundation::{NSFileManager, NSURL};

use crate::Ctl;
use crate::error::{Error, Result};
use crate::files::{real, relocate};

#[derive(Debug)]
pub struct Trash;

#[derive(Debug)]
pub struct Trashed {
    file: Option<PathBuf>,
    original: PathBuf,
}

impl Trash {
    pub fn system() -> Self {
        Self
    }

    pub fn put(&self, path: &Path, _: &Ctl) -> Result<Trashed> {
        let original = real(path)?;
        fs::symlink_metadata(&original)?;
        let url = NSURL::from_file_path(&original).ok_or(Error::Gone)?;
        let mut at = None;
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, Some(&mut at))
            .map_err(|e| Error::NoTrash(e.localizedDescription().to_string()))?;
        Ok(Trashed { file: at.and_then(|u| u.to_file_path()), original })
    }

    pub fn restore(&self, t: &Trashed, ctl: &Ctl) -> Result<()> {
        if let Some(d) = t.original.parent() {
            fs::create_dir_all(d)?;
        }
        relocate(t.file.as_deref().ok_or(Error::Gone)?, &t.original, ctl)
    }
}

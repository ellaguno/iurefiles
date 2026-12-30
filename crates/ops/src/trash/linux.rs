//! La especificación de freedesktop.org, la misma que usan GNOME, KDE y los demás: lo que se envía
//! desde aquí se ve y se restaura en cualquiera de ellos.
//!
//! <https://specifications.freedesktop.org/trash-spec/latest/>

use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::Ctl;
use crate::error::{Error, Result};
use crate::files::{real, relocate};

#[derive(Debug)]
pub struct Trash {
    /// Normalmente `~/.local/share/Trash`.
    home: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Trashed {
    file: PathBuf,
    info: PathBuf,
    original: PathBuf,
}

impl Trash {
    pub fn system() -> Self {
        let absolute = |v: &str| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_absolute());
        let data = absolute("XDG_DATA_HOME").or_else(|| Some(absolute("HOME")?.join(".local/share")));
        Self { home: data.map(|d| d.join("Trash")) }
    }

    /// Para pruebas: otra papelera.
    pub fn at(home: PathBuf) -> Self {
        Self { home: Some(home) }
    }

    pub fn put(&self, path: &Path, ctl: &Ctl) -> Result<Trashed> {
        let path = real(path)?;
        let dev = fs::symlink_metadata(&path)?.dev();
        let home = self.home.as_ref().ok_or_else(|| Error::NoTrash("HOME".into()))?;
        private_dir(home).map_err(no_trash)?;
        let home = fs::canonicalize(home).map_err(no_trash)?;
        if home.starts_with(&path) || path.starts_with(&home) {
            return Err(Error::Protected);
        }
        if fs::metadata(&home).map_err(no_trash)?.dev() != dev {
            let top = top_dir(&path, dev);
            // En una unidad de red, la papelera aparecería en el servidor, a la vista de los demás.
            if !iurefiles_scan::is_remote(&top)
                && let Some(t) = disk_trash(&top)
            {
                match put_in(&t, &path, Some(&top), ctl) {
                    Err(Error::NoTrash(_)) => {}
                    r => return r,
                }
            }
        }
        put_in(&home, &path, None, ctl)
    }

    pub fn restore(&self, t: &Trashed, ctl: &Ctl) -> Result<()> {
        if let Some(d) = t.original.parent() {
            fs::create_dir_all(d)?;
        }
        relocate(&t.file, &t.original, ctl)?;
        let _ = fs::remove_file(&t.info);
        Ok(())
    }
}

fn no_trash(e: io::Error) -> Error {
    Error::NoTrash(e.to_string())
}

/// `base`: desde dónde se cuenta la ruta que se anota; en la papelera personal va completa.
fn put_in(trash: &Path, path: &Path, base: Option<&Path>, ctl: &Ctl) -> Result<Trashed> {
    let (files, infos) = (trash.join("files"), trash.join("info"));
    private_dir(&files).and_then(|()| private_dir(&infos)).map_err(no_trash)?;
    let name = path.file_name().ok_or(Error::Protected)?;
    let noted = base.and_then(|b| path.strip_prefix(b).ok()).unwrap_or(path);
    let text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        encode(noted),
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S")
    );
    for n in 1..100_000u32 {
        let name = numbered(name.as_bytes(), n);
        let mut info_name = name.clone();
        info_name.push(".trashinfo");
        let (file, info) = (files.join(&name), infos.join(info_name));
        // La nota va primero: aparta el nombre.
        let mut f = match OpenOptions::new().write(true).create_new(true).open(&info) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(no_trash(e)),
        };
        let moved = f.write_all(text.as_bytes()).map_err(no_trash).and_then(|()| relocate(path, &file, ctl));
        match moved {
            Ok(()) => return Ok(Trashed { file, info, original: path.to_path_buf() }),
            Err(e) => {
                // Con una copia completa en la papelera, la nota se queda: es de donde se restaura.
                if !matches!(e, Error::Left) {
                    let _ = fs::remove_file(&info);
                }
                if !matches!(e, Error::Exists) {
                    return Err(e);
                }
            }
        }
    }
    Err(Error::Exists)
}

/// `nota.txt`, `nota.2.txt`… sin pasarse del largo que admite el disco con `.trashinfo`.
fn numbered(name: &[u8], n: u32) -> OsString {
    const MAX: usize = 255 - ".trashinfo".len();
    let dot = name.iter().rposition(|b| *b == b'.').filter(|d| *d > 0 && name.len() - d < 20).unwrap_or(name.len());
    let (stem, ext) = name.split_at(dot);
    let mut tail = if n > 1 { format!(".{n}").into_bytes() } else { Vec::new() };
    tail.extend_from_slice(ext);
    let mut out = stem.get(..MAX.saturating_sub(tail.len())).unwrap_or(stem).to_vec();
    out.extend(tail);
    OsString::from_vec(out)
}

/// La raíz del disco donde está `path`.
fn top_dir(path: &Path, dev: u64) -> PathBuf {
    let same = |p: &&Path| fs::metadata(p).is_ok_and(|m| m.dev() == dev);
    path.ancestors().skip(1).take_while(same).last().unwrap_or(path).to_path_buf()
}

/// La papelera de otro disco: `.Trash/<uid>` si el administrador la preparó, o `.Trash-<uid>`.
fn disk_trash(top: &Path) -> Option<PathBuf> {
    let uid = fs::metadata("/proc/self").ok()?.uid();
    let shared = top.join(".Trash");
    let sticky = fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o1000 != 0);
    let mine = [sticky.then(|| shared.join(uid.to_string())), Some(top.join(format!(".Trash-{uid}")))];
    mine.into_iter().flatten().find(|p| private_dir(p).is_ok())
}

/// La crea si falta; no acepta un enlace.
fn private_dir(p: &Path) -> io::Result<()> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(io::ErrorKind::NotADirectory.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => DirBuilder::new().recursive(true).mode(0o700).create(p),
        Err(e) => Err(e),
    }
}

fn encode(p: &Path) -> String {
    let mut out = String::new();
    for b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(b) {
            out.push(char::from(*b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn nombres_en_la_papelera() {
        assert_eq!(numbered(b"nota.txt", 1), "nota.txt");
        assert_eq!(numbered(b"nota.txt", 2), "nota.2.txt");
        assert_eq!(numbered(b".perfil", 2), ".perfil.2");
        assert_eq!(numbered("a".repeat(255).as_bytes(), 12).len(), 245);
    }

    #[test]
    fn anota_la_ruta() {
        let d = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(d.path()).unwrap();
        let t = Trash::at(root.join("papelera"));
        let f = root.join("año 1%.txt");
        for _ in 0..2 {
            fs::write(&f, "x").unwrap();
            t.put(&f, &Ctl::default()).unwrap();
        }
        assert!(!f.exists());
        let info = fs::read_to_string(root.join("papelera/info/año 1%.2.txt.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/"), "{info}");
        assert!(info.contains("/a%C3%B1o%201%25.txt\nDeletionDate=2"), "{info}");
        assert_eq!(fs::metadata(root.join("papelera")).unwrap().permissions().mode() & 0o777, 0o700);
        // La papelera misma no se tira, ni lo que ya está en ella.
        assert!(matches!(t.put(&root.join("papelera/files/año 1%.txt"), &Ctl::default()), Err(Error::Protected)));
        assert!(matches!(t.put(&root.join("papelera"), &Ctl::default()), Err(Error::Protected)));
    }
}

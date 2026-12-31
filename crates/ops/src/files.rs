//! Mover y copiar sin pisar nada y sin seguir enlaces.
//!
//! Lo que se copia se arma con un nombre provisional y oculto junto a su destino, y solo al final toma
//! su nombre: si algo falla o se cancela, no queda nada a medias.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use crate::Ctl;
use crate::error::{Error, Result};

/// Cuánto se copia entre una mirada y otra a si se canceló.
#[cfg(target_os = "linux")]
const CHUNK: u64 = 8 << 20;

/// ¿Hay algo ahí? Un enlace roto cuenta.
pub fn exists(p: &Path) -> Result<bool> {
    match fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// La ruta sin enlaces en las carpetas; el último nombre se queda como está.
pub fn real(p: &Path) -> io::Result<PathBuf> {
    match (p.parent(), p.file_name()) {
        (Some(d), Some(n)) => Ok(fs::canonicalize(d)?.join(n)),
        _ => fs::canonicalize(p),
    }
}

/// Cambia el nombre sin pisar lo que haya. El sistema lo garantiza donde puede; donde no (Windows,
/// unidades de red), se mira justo antes.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            // El sistema de archivos no lo sabe hacer.
            Err(e) if [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&e) => {}
            Err(e) => return Err(e.into()),
        }
    }
    match fs::symlink_metadata(to) {
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    fs::rename(from, to)
}

/// Cambia el nombre en la misma carpeta. De `acta` a `Acta` pasa por un nombre provisional: donde no
/// se distinguen mayúsculas parecería que ya existe.
pub fn rename(from: &Path, to: &Path) -> Result<()> {
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    if from != to && lower(from) == lower(to) {
        let tmp = temp_beside(to)?;
        rename_new(from, &tmp)?;
        return rename_new(&tmp, to).map_err(|e| {
            let _ = rename_new(&tmp, from);
            e.into()
        });
    }
    Ok(rename_new(from, to)?)
}

/// Mueve. Entre discos copia, comprueba y solo entonces quita el original.
pub fn relocate(from: &Path, to: &Path, ctl: &Ctl) -> Result<()> {
    match rename_new(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
        r => return Ok(r?),
    }
    measure(from, ctl)?;
    let done = copy(from, to, true, ctl)?;
    remove_copied(from, &done)
}

/// Suma al avance lo que pesa.
pub fn measure(p: &Path, ctl: &Ctl) -> Result<()> {
    ctl.check()?;
    let m = fs::symlink_metadata(p)?;
    if m.is_dir() {
        for e in fs::read_dir(p)? {
            measure(&e?.path(), ctl)?;
        }
    } else {
        ctl.expect(m.len());
    }
    Ok(())
}

/// Lo copiado, con lo que hace falta para saber si el original sigue igual.
pub struct Copied {
    path: PathBuf,
    dir: bool,
    len: u64,
    mtime: Option<SystemTime>,
}

/// Copia un archivo o una carpeta entera a `to`, que no debe existir. Con `sure`, espera a que esté
/// en el disco: después se quitará el original.
pub fn copy(from: &Path, to: &Path, sure: bool, ctl: &Ctl) -> Result<Vec<Copied>> {
    if exists(to)? {
        return Err(Error::Exists);
    }
    let tmp = temp_beside(to)?;
    let mut done = Vec::new();
    let mut dirs = Vec::new();
    let r = copy_tree(from, &tmp, sure, ctl, &mut done, &mut dirs).and_then(|()| {
        // Al final: en una carpeta de solo lectura no se habría podido escribir.
        for (p, m) in dirs.iter().skip(1).rev() {
            like(p, m);
        }
        rename_new(&tmp, to)?;
        // La de arriba, ya con su nombre: macOS no renombra una carpeta de solo lectura.
        if let Some((_, m)) = dirs.first() {
            like(to, m);
        }
        Ok(())
    });
    if let Err(e) = r {
        clean(&tmp, &dirs);
        return Err(e);
    }
    Ok(done)
}

fn temp_beside(to: &Path) -> Result<PathBuf> {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = to.parent().ok_or(Error::Protected)?;
    loop {
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = dir.join(format!(".iurefiles-{}-{n}.parte", std::process::id()));
        if !exists(&p)? {
            return Ok(p);
        }
    }
}

/// Quita la copia a medias, que es nuestra.
fn clean(tmp: &Path, dirs: &[(PathBuf, Metadata)]) {
    #[cfg(unix)]
    for (p, _) in dirs {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o700));
    }
    let _ = if dirs.is_empty() { fs::remove_file(tmp) } else { fs::remove_dir_all(tmp) };
}

fn copy_tree(
    from: &Path,
    to: &Path,
    sure: bool,
    ctl: &Ctl,
    done: &mut Vec<Copied>,
    dirs: &mut Vec<(PathBuf, Metadata)>,
) -> Result<()> {
    ctl.check()?;
    let m = fs::symlink_metadata(from)?;
    let kind = m.file_type();
    let entry = Copied { path: from.to_path_buf(), dir: kind.is_dir(), len: m.len(), mtime: m.modified().ok() };
    if kind.is_dir() {
        fs::create_dir(to)?;
        dirs.push((to.to_path_buf(), m));
        // Antes que su contenido: se quitan en el orden contrario.
        done.push(entry);
        for e in fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()), sure, ctl, done, dirs)?;
        }
        return Ok(());
    }
    if kind.is_symlink() {
        copy_link(from, to)?;
        ctl.advance(m.len());
    } else if kind.is_file() {
        ctl.name(from);
        copy_file(from, to, sure, ctl)?;
        // ¿Es el mismo que se empezó a copiar, y llegó completo?
        let now = fs::symlink_metadata(from)?;
        if now.len() != entry.len || now.modified().ok() != entry.mtime {
            return Err(Error::Changed);
        }
        if fs::metadata(to)?.len() != entry.len {
            return Err(Error::Io(io::ErrorKind::UnexpectedEof.into()));
        }
    } else {
        return Err(Error::Special);
    }
    done.push(entry);
    Ok(())
}

#[cfg(unix)]
fn copy_link(from: &Path, to: &Path) -> Result<()> {
    Ok(std::os::unix::fs::symlink(fs::read_link(from)?, to)?)
}

#[cfg(not(unix))]
fn copy_link(_: &Path, _: &Path) -> Result<()> {
    Err(Error::Special)
}

#[cfg(target_os = "linux")]
fn copy_file(from: &Path, to: &Path, sure: bool, ctl: &Ctl) -> Result<()> {
    use std::io::Read;
    let src = File::open(from)?;
    let dst = OpenOptions::new().write(true).create_new(true).open(to)?;
    loop {
        ctl.check()?;
        // El núcleo copia solo (y en btrfs o XFS, sin ocupar más espacio).
        let n = io::copy(&mut (&src).take(CHUNK), &mut &dst)?;
        if n == 0 {
            break;
        }
        ctl.advance(n);
    }
    let m = src.metadata()?;
    copy_attributes(&src, &dst);
    like(to, &m);
    if sure {
        to_disk(&dst)?;
    }
    Ok(())
}

/// Etiquetas y demás que otros programas dejan en el archivo.
#[cfg(target_os = "linux")]
fn copy_attributes(src: &File, dst: &File) {
    use rustix::fs::{XattrFlags, fgetxattr, flistxattr, fsetxattr};
    let mut names = vec![0u8; 64 << 10];
    let Ok(n) = flistxattr(src, names.as_mut_slice()) else { return };
    let mut value = vec![0u8; 64 << 10];
    for name in names.get(..n).unwrap_or_default().split(|b| *b == 0).filter(|n| n.starts_with(b"user.")) {
        if let Ok(n) = fgetxattr(src, name, value.as_mut_slice()) {
            let _ = fsetxattr(dst, name, value.get(..n).unwrap_or_default(), XattrFlags::empty());
        }
    }
}

/// El sistema copia también lo que no es contenido: atributos, flujos de NTFS, etiquetas de macOS.
#[cfg(not(target_os = "linux"))]
fn copy_file(from: &Path, to: &Path, sure: bool, ctl: &Ctl) -> Result<()> {
    let n = fs::copy(from, to)?;
    ctl.advance(n);
    let m = fs::symlink_metadata(from)?;
    if sure && !m.permissions().readonly() {
        to_disk(&OpenOptions::new().write(true).open(to)?)?;
    }
    like(to, &m);
    Ok(())
}

/// Una unidad que no sabe esperar al disco no es motivo para no copiar.
fn to_disk(f: &File) -> Result<()> {
    match f.sync_all() {
        Err(e) if !matches!(e.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput) => Err(e.into()),
        _ => Ok(()),
    }
}

/// Con sus permisos y su fecha, hasta donde el destino los sepa guardar.
fn like(p: &Path, m: &Metadata) {
    let times = fs::FileTimes::new();
    let times = m.modified().map_or(times, |t| times.set_modified(t));
    // Abierto para leer basta en Unix; Windows quiere permiso de escritura, y una carpeta no se puede.
    let f = if cfg!(windows) { OpenOptions::new().write(true).open(p) } else { File::open(p) };
    if let Ok(f) = f {
        let _ = f.set_times(times);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(p, fs::Permissions::from_mode(m.permissions().mode() & 0o777));
    }
    #[cfg(not(unix))]
    let _ = fs::set_permissions(p, m.permissions());
}

/// Quita el original de lo que ya se copió; lo que cambió o apareció entretanto se queda.
fn remove_copied(from: &Path, done: &[Copied]) -> Result<()> {
    for c in done.iter().rev() {
        let Ok(m) = fs::symlink_metadata(&c.path) else { continue };
        if c.dir {
            let _ = fs::remove_dir(&c.path);
        } else if m.len() == c.len && m.modified().ok() == c.mtime {
            let _ = fs::remove_file(&c.path);
        }
    }
    if exists(from)? { Err(Error::Left) } else { Ok(()) }
}

//! Recorre carpetas. Solo lee nombres y metadatos: nunca abre un archivo.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ignore::WalkBuilder;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use iurefiles_model::FileId;

/// Exclusiones del usuario, con la sintaxis de `.gitignore`.
pub const IGNORE_FILE: &str = ".iurefilesignore";

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "__pycache__",
    "venv",
    "$RECYCLE.BIN",
    "System Volume Information",
    "lost+found",
    #[cfg(target_os = "macos")]
    "Library",
    #[cfg(windows)]
    "AppData",
];
/// Marca estándar de carpeta de caché (la pone Cargo en `target/`, entre otros).
const CACHE_TAG: &str = "CACHEDIR.TAG";
/// Llaves y almacenes de contraseñas: ni siquiera el nombre entra al índice.
const SECRET_EXTS: &[&str] = &["pem", "pfx", "p12", "kdbx", "kdb", "jks", "keystore", "ppk", "gpg", "asc"];
/// Una presentación de Keynote también termina en `.key`, pero nunca es tan pequeña.
const KEYNOTE_MIN: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub size: u64,
    /// Milisegundos desde 1970 (UTC).
    pub mtime: i64,
    /// Leer el contenido lo descargaría.
    pub remote: bool,
    /// En Windows hay que abrir cada archivo para saberlo: se deja para cuando haga falta ([`file_id`]).
    pub node: Option<FileId>,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub files: Vec<Found>,
    /// Carpetas visitadas que no son de red: las que se pueden vigilar.
    pub dirs: Vec<PathBuf>,
    /// La carpeta existe pero no tiene nada: quizá es una unidad que se desconectó.
    pub empty: bool,
    /// Carpetas o archivos que no se pudieron mirar. Lo que cuelga de ellos **no** se da por borrado.
    pub unreadable: Vec<PathBuf>,
    /// Archivos omitidos por parecer llaves o contraseñas.
    pub secrets: u64,
}

/// Extensión en minúsculas, sin punto.
pub fn ext_of(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn looks_secret(path: &Path, size: u64) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ext = ext_of(path);
    SECRET_EXTS.contains(&ext.as_str())
        || (ext == "key" && size < KEYNOTE_MIN)
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
}

/// Comprueba una exclusión del usuario; devuelve qué tiene de malo.
pub fn check_exclude(line: &str) -> Result<(), String> {
    let mut b = GitignoreBuilder::new("/");
    b.add_line(None, line).map_err(|e| e.to_string())?;
    b.build().map(|_| ()).map_err(|e| e.to_string())
}

fn excludes(root: &Path, lines: &[String]) -> Gitignore {
    let mut b = GitignoreBuilder::new(root);
    for l in lines {
        // Las malas ya se rechazaron al escribirlas.
        let _ = b.add_line(None, l);
    }
    b.build().unwrap_or_else(|_| Gitignore::empty())
}

/// Recorre `root`. `skip` son carpetas que no se visitan (la del propio índice) y `exclude`, las
/// exclusiones del usuario, con la sintaxis de `.gitignore`.
///
/// No sigue enlaces simbólicos ni entra en carpetas ocultas.
pub fn scan(root: &Path, skip: &[PathBuf], exclude: &[String]) -> Scan {
    let mut out = Scan { empty: std::fs::read_dir(root).is_ok_and(|mut d| d.next().is_none()), ..Scan::default() };
    let exclude = excludes(root, exclude);
    let mut mounts = Mounts::load();
    let skip = skip.to_vec();
    let walker = WalkBuilder::new(root)
        .standard_filters(false)
        .hidden(true)
        .follow_links(false)
        .add_custom_ignore_filename(IGNORE_FILE)
        .filter_entry(move |e| {
            if e.depth() == 0 {
                return true;
            }
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            if exclude.matched(e.path(), is_dir).is_ignore() {
                return false;
            }
            if !is_dir {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            !SKIP_DIRS.contains(&name.as_ref())
                && !skip.iter().any(|s| s == e.path())
                && !e.path().join(CACHE_TAG).exists()
        })
        .build();
    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                out.unreadable.push(error_path(&e).unwrap_or_else(|| root.to_path_buf()));
                continue;
            }
        };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            if entry.file_type().is_some_and(|t| t.is_dir()) && !mounts.is_remote(entry.path()) {
                out.dirs.push(entry.into_path());
            }
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            out.unreadable.push(entry.path().to_path_buf());
            continue;
        };
        if looks_secret(entry.path(), meta.len()) {
            out.secrets += 1;
            continue;
        }
        let mtime = mtime(&meta);
        let remote = only_online(&meta) || entry.path().parent().is_some_and(|p| mounts.is_remote(p));
        let node = node_of(&meta);
        out.files.push(Found { path: entry.into_path(), size: meta.len(), mtime, remote, node });
    }
    out
}

/// Última modificación, en milisegundos desde 1970.
pub fn mtime(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().map(millis).unwrap_or(0)
}

/// Lo que distingue a este archivo de otro, aunque cambien de nombre.
pub fn file_id(path: &Path) -> Option<FileId> {
    let meta = std::fs::symlink_metadata(path).ok().filter(std::fs::Metadata::is_file)?;
    #[cfg(windows)]
    {
        // Abrir un archivo que solo está en la nube podría descargarlo.
        if only_online(&meta) {
            return None;
        }
        let f = winapi_util::Handle::from_path(path).ok()?;
        let i = winapi_util::file::information(&f).ok()?;
        Some(FileId { dev: i.volume_serial_number(), ino: i.file_index(), born: born(&meta) })
    }
    #[cfg(not(windows))]
    node_of(&meta)
}

#[cfg(unix)]
fn node_of(meta: &std::fs::Metadata) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    Some(FileId { dev: meta.dev(), ino: meta.ino(), born: born(meta) })
}

#[cfg(not(unix))]
fn node_of(_: &std::fs::Metadata) -> Option<FileId> {
    None
}

fn born(meta: &std::fs::Metadata) -> Option<i64> {
    let d = meta.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(d.as_nanos()).ok().filter(|n| *n > 0)
}

/// ¿Está en una unidad de red? Solo en Linux se sabe.
pub fn is_remote(dir: &Path) -> bool {
    Mounts::load().is_remote(dir)
}

/// Dónde hay algo montado. Vacío fuera de Linux.
pub fn mount_points() -> Vec<PathBuf> {
    Mounts::load().points.into_iter().map(|(p, _)| p).collect()
}

fn millis(t: std::time::SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

fn error_path(e: &ignore::Error) -> Option<PathBuf> {
    match e {
        ignore::Error::WithPath { path, .. } => Some(path.clone()),
        ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => error_path(err),
        ignore::Error::Partial(v) => v.iter().find_map(error_path),
        _ => None,
    }
}

/// OneDrive y compañía marcan así los archivos que solo están en la nube.
#[cfg(windows)]
pub fn only_online(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    meta.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

/// OneDrive y compañía marcan así los archivos que solo están en la nube.
#[cfg(not(windows))]
pub fn only_online(_: &std::fs::Metadata) -> bool {
    false
}

/// Puntos de montaje de Linux. En los demás sistemas queda vacío: ahí el prototipo todavía no
/// distingue las unidades de red.
struct Mounts {
    points: Vec<(PathBuf, bool)>,
    cache: HashMap<PathBuf, bool>,
}

impl Mounts {
    fn load() -> Self {
        Self::parse(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())
    }

    fn parse(mountinfo: &str) -> Self {
        let mut points: Vec<(PathBuf, bool)> = mountinfo
            .lines()
            .filter_map(|l| {
                let (left, right) = l.split_once(" - ")?;
                let point = unescape(left.split(' ').nth(4)?);
                Some((PathBuf::from(point), is_remote_fs(right.split(' ').next()?)))
            })
            .collect();
        points.sort_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
        Self { points, cache: HashMap::new() }
    }

    fn is_remote(&mut self, dir: &Path) -> bool {
        if let Some(r) = self.cache.get(dir) {
            return *r;
        }
        let r = self.points.iter().find(|(p, _)| dir.starts_with(p)).is_some_and(|(_, r)| *r);
        self.cache.insert(dir.to_path_buf(), r);
        r
    }
}

fn is_remote_fs(fs: &str) -> bool {
    // `fuseblk` es un disco local (NTFS, exFAT). Un `fuse.*` desconocido se trata como remoto: es
    // mejor no leer un archivo que descargar una unidad entera.
    matches!(fs, "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs" | "9p" | "davfs" | "afs" | "ceph")
        || fs.starts_with("fuse.")
}

/// `mountinfo` escribe el espacio, el tabulador, el salto y la diagonal inversa en octal.
fn unescape(s: &str) -> String {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn names(s: &Scan) -> Vec<String> {
        let mut v: Vec<_> =
            s.files.iter().filter_map(|f| f.path.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn omite_lo_que_no_debe_entrar() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for dir in ["a", "node_modules", ".oculta", "indice", "privado"] {
            fs::create_dir(p.join(dir)).unwrap();
            fs::write(p.join(dir).join(format!("en_{dir}.txt")), "x").unwrap();
        }
        fs::create_dir(p.join("cache")).unwrap();
        fs::write(p.join("cache").join(CACHE_TAG), "x").unwrap();
        fs::write(p.join("cache/no.txt"), "x").unwrap();
        fs::create_dir(p.join("a/b")).unwrap();
        for n in ["a/b/no.txt", "a/x.tmp", "solo.txt", "a/solo.txt"] {
            fs::write(p.join(n), "x").unwrap();
        }
        fs::write(p.join("llave.pem"), "x").unwrap();
        fs::write(p.join("servidor.key"), "x").unwrap();
        fs::write(p.join("id_rsa"), "x").unwrap();
        fs::write(p.join("charla.key"), vec![0u8; 70_000]).unwrap();
        fs::write(p.join(IGNORE_FILE), "privado/\n").unwrap();
        let s = scan(p, &[p.join("indice")], &["/a/b/".into(), "*.tmp".into(), "/solo.txt".into()]);
        assert_eq!(names(&s), ["charla.key", "en_a.txt", "solo.txt"]);
        assert_eq!(s.dirs, [p.to_path_buf(), p.join("a")]);
        assert_eq!(s.secrets, 3);
    }

    #[cfg(unix)]
    #[test]
    fn no_sigue_enlaces() {
        let d = tempfile::tempdir().unwrap();
        let fuera = tempfile::tempdir().unwrap();
        fs::write(fuera.path().join("ajeno.txt"), "x").unwrap();
        std::os::unix::fs::symlink(fuera.path(), d.path().join("enlace")).unwrap();
        assert!(scan(d.path(), &[], &[]).files.is_empty());
    }

    #[test]
    fn reconoce_unidades_de_red() {
        let mut m = Mounts::parse(
            "1 0 8:1 / / rw - ext4 /dev/sda rw\n\
             2 1 0:5 / /home/ana/Mi\\040nube rw - fuse.rclone x: rw\n\
             3 1 8:2 / /media/usb rw - fuseblk /dev/sdb rw\n",
        );
        assert!(m.is_remote(Path::new("/home/ana/Mi nube/Clientes")));
        assert!(!m.is_remote(Path::new("/home/ana/Mi nube2")));
        assert!(!m.is_remote(Path::new("/media/usb/x")));
    }

    #[test]
    fn carpeta_que_no_existe() {
        let s = scan(Path::new("/no/existe/iurefiles"), &[], &[]);
        assert!(!s.empty);
        assert!(scan(tempfile::tempdir().unwrap().path(), &[], &[]).empty);
        assert!(s.files.is_empty());
        assert_eq!(s.unreadable.len(), 1);
    }
}

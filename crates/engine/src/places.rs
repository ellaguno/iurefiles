//! Los lugares del equipo: discos y memorias conectados, y las unidades de IureDav.
//!
//! De IureDav solo se lee su lista de perfiles, que está en este equipo; ni contraseñas ni red.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use serde::Deserialize;

use crate::Wake;

/// Una unidad de IureDav.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub name: String,
    pub path: PathBuf,
    pub mounted: bool,
    pub writable: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    pub disks: Vec<PathBuf>,
    /// Vacío si IureDav no está configurado.
    pub drives: Vec<Drive>,
}

/// Los busca en otro hilo: una unidad de red desconectada puede tardar mucho en contestar.
/// `iuredav`: la carpeta de configuración de IureDav.
pub fn find(iuredav: Option<PathBuf>, wake: Wake) -> Receiver<Places> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(read(iuredav.as_deref()));
        wake();
    });
    rx
}

fn read(iuredav: Option<&Path>) -> Places {
    let points = iurefiles_scan::mount_points();
    let profiles = iuredav.and_then(|d| std::fs::read_to_string(d.join("perfiles.json")).ok());
    let mut drives = profiles.map(|t| parse(&t)).unwrap_or_default();
    for d in &mut drives {
        d.mounted = is_mounted(&d.path, &points);
    }
    let mut disks = disks(&points);
    disks.retain(|d| !drives.iter().any(|v| v.path == *d));
    disks.sort();
    Places { disks, drives }
}

#[derive(Deserialize)]
struct Profile {
    #[serde(default)]
    nombre: String,
    #[serde(default)]
    punto_montaje: PathBuf,
    #[serde(default)]
    escritura: bool,
}

/// Un perfil que no se entiende no estorba a los demás.
fn parse(text: &str) -> Vec<Drive> {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let list = v.as_array().or_else(|| v.get("perfiles")?.as_array());
    let one = |p: &serde_json::Value| {
        let p = Profile::deserialize(p).ok().filter(|p| !p.punto_montaje.as_os_str().is_empty())?;
        let path = drive_root(p.punto_montaje);
        let name = if p.nombre.is_empty() { path.display().to_string() } else { p.nombre };
        Some(Drive { name, path, mounted: false, writable: p.escritura })
    };
    list.into_iter().flatten().filter_map(one).collect()
}

/// En Windows `X:` es la carpeta actual de esa unidad; la raíz es `X:\`.
fn drive_root(p: PathBuf) -> PathBuf {
    match p.to_str() {
        Some(s) if s.len() == 2 && s.ends_with(':') => PathBuf::from(format!("{s}\\")),
        _ => p,
    }
}

/// En Linux basta la lista del sistema, sin tocar la unidad.
fn is_mounted(path: &Path, points: &[PathBuf]) -> bool {
    if cfg!(target_os = "linux") {
        points.iter().any(|p| p == path)
    } else {
        std::fs::read_dir(path).is_ok_and(|mut d| d.next().is_some())
    }
}

fn disks(points: &[PathBuf]) -> Vec<PathBuf> {
    if cfg!(windows) {
        (b'A'..=b'Z').map(|l| PathBuf::from(format!("{}:\\", char::from(l)))).filter(|p| p.is_dir()).collect()
    } else if cfg!(target_os = "macos") {
        let all = std::fs::read_dir("/Volumes").into_iter().flatten().flatten();
        // El disco de arranque es un enlace a la raíz.
        all.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
    } else {
        let user = ["/media", "/run/media", "/mnt"];
        points.iter().filter(|p| user.iter().any(|u| p.starts_with(u) && *p != Path::new(u))).cloned().collect()
    }
}

/// La carpeta de configuración de IureDav en este equipo.
pub fn iuredav_config(config: &Path) -> PathBuf {
    if cfg!(windows) {
        config.join("Iurefficient").join("IureDav").join("config")
    } else if cfg!(target_os = "macos") {
        config.join("com.Iurefficient.IureDav")
    } else {
        config.join("iuredav")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perfiles() {
        let one = r#"{"id":"a","nombre":"Despacho","url":"https://x","usuario":"ana","punto_montaje":"/home/ana/Despacho","escritura":true}"#;
        let bare = r#"{"id":"b","punto_montaje":"/home/ana/Otra"}"#;
        for text in [format!("[{one},{bare},{{}},7]"), format!(r#"{{"perfiles":[{one},{bare}]}}"#)] {
            let d = parse(&text);
            assert_eq!(d.len(), 2);
            assert!(d[0].name == "Despacho" && d[0].writable && !d[0].mounted);
            assert_eq!(d[1].name, "/home/ana/Otra");
        }
        assert!(parse("").is_empty() && parse("{").is_empty() && parse("3").is_empty());
        assert_eq!(drive_root("Z:".into()), PathBuf::from("Z:\\"));
    }

    #[test]
    fn sin_iuredav() {
        let d = tempfile::tempdir().unwrap();
        assert!(read(Some(d.path())).drives.is_empty());
        std::fs::write(d.path().join("perfiles.json"), r#"[{"nombre":"X","punto_montaje":"/no/existe"}]"#).unwrap();
        let p = read(Some(d.path()));
        assert!(p.drives.len() == 1 && !p.drives[0].mounted);
    }
}

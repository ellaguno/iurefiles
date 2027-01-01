//! Lo que se le pide al sistema: abrir un archivo, mostrarlo en su carpeta, elegir una carpeta.
//! IureFiles no abre los archivos por su cuenta.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

use iurefficient_ui::pick;

/// Abre con el programa predeterminado.
pub fn open(path: &Path) -> std::io::Result<()> {
    // Rutas absolutas siempre: un nombre que empiece con «-» no se confunde con una opción.
    let path = std::path::absolute(path)?;
    if !path.exists() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    if cfg!(target_os = "macos") {
        launch(Command::new("open").arg(path))
    } else if cfg!(windows) {
        launch(Command::new("explorer").arg(path))
    } else {
        launch(Command::new("xdg-open").arg(path))
    }
}

/// Un enlace de otra de nuestras aplicaciones.
pub fn open_link(link: &str) -> std::io::Result<()> {
    if cfg!(target_os = "macos") {
        launch(Command::new("open").arg(link))
    } else if cfg!(windows) {
        launch(Command::new("explorer").arg(link))
    } else {
        launch(Command::new("xdg-open").arg(link))
    }
}

/// Muestra el archivo seleccionado en el administrador de archivos.
pub fn reveal(path: &Path) -> std::io::Result<()> {
    let path = std::path::absolute(path)?;
    if cfg!(target_os = "macos") {
        return launch(Command::new("open").arg("-R").arg(path));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        launch(Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())))
    }
    #[cfg(target_os = "linux")]
    if show_items(&path).is_ok() {
        return Ok(());
    }
    #[cfg(not(windows))]
    open(path.parent().unwrap_or(&path))
}

/// La interfaz común de los administradores de archivos de Linux (Nautilus, Dolphin, Nemo…).
#[cfg(target_os = "linux")]
fn show_items(path: &Path) -> zbus::Result<()> {
    let c =
        zbus::blocking::connection::Builder::session()?.method_timeout(std::time::Duration::from_secs(3)).build()?;
    c.call_method(
        Some("org.freedesktop.FileManager1"),
        "/org/freedesktop/FileManager1",
        Some("org.freedesktop.FileManager1"),
        "ShowItems",
        &(vec![file_uri(path)], ""),
    )?;
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn launch(c: &mut Command) -> std::io::Result<()> {
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    // Se le espera aparte para que no quede como proceso zombi.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Abre el selector de carpetas del sistema sin detener la ventana.
pub fn pick_folder(ctx: &egui::Context) -> Receiver<Option<PathBuf>> {
    in_dialog(ctx, || rfd::FileDialog::new().set_title(pick("Choose a folder", "Elige una carpeta")).pick_folder())
}

/// Elige dónde guardar, sin detener la ventana.
pub fn save_file(ctx: &egui::Context, name: String) -> Receiver<Option<PathBuf>> {
    in_dialog(ctx, move || {
        let d = rfd::FileDialog::new().set_title(pick("Export to", "Exportar a")).set_file_name(name);
        let backup = pick("Full backup (JSON)", "Respaldo completo (JSON)");
        let sheet = pick("Spreadsheet (CSV)", "Hoja de cálculo (CSV)");
        d.add_filter(backup, &["json"]).add_filter(sheet, &["csv"]).save_file()
    })
}

/// Elige un archivo. `ext`: solo de esa extensión.
pub fn pick_file(ctx: &egui::Context, ext: Option<&'static str>) -> Receiver<Option<PathBuf>> {
    in_dialog(ctx, move || {
        let d = rfd::FileDialog::new().set_title(pick("Choose a file", "Elige un archivo"));
        ext.map_or(d.clone(), |e| d.add_filter(e.to_uppercase(), &[e])).pick_file()
    })
}

fn in_dialog(ctx: &egui::Context, ask: impl FnOnce() -> Option<PathBuf> + Send + 'static) -> Receiver<Option<PathBuf>> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(ask());
        ctx.request_repaint();
    });
    rx
}

#[cfg(test)]
mod tests {
    #[test]
    fn uri() {
        assert_eq!(super::file_uri("/a b/ñ#1%.pdf".as_ref()), "file:///a%20b/%C3%B1%231%25.pdf");
    }
}

//! IureFiles: encuentra tus archivos por nombre y contenido, sin moverlos de donde están.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod key;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use iurefficient_ui::{lang, pick};
use iurefiles_engine::Wake;
use iurefiles_engine::passes::ReadOptions;
use iurefiles_extract::PdfEngine;
use iurefiles_extract::pool::WorkerCommand;
use iurefiles_store::{Store, StoreError, StoreKey};
use iurefiles_ui::{Blocked, Core, FilesApp, Host};

/// Para pruebas: otra carpeta para el índice, y una llave que no sale del llavero.
const DIR_VAR: &str = "IUREFILES_DATOS";
const KEY_VAR: &str = "IUREFILES_LLAVE";

struct Computer {
    dir: PathBuf,
    test_key: Option<String>,
}

impl Host for Computer {
    fn open(&self, wake: Wake) -> Result<Core, Blocked> {
        let key = match &self.test_key {
            Some(h) => StoreKey::from_hex(h).ok_or_else(|| Blocked::Other(format!("{KEY_VAR} no es una llave")))?,
            None => key::get(Store::exists(&self.dir))?,
        };
        let store = Store::create(&self.dir, Some(&key)).map_err(blocked)?;
        let program = std::env::current_exe().map_err(other)?;
        let read = ReadOptions::new(WorkerCommand { program, args: vec!["lector".into()] });
        Core::start(store, &self.dir, read, wake).map_err(other)
    }

    fn wipe(&self) -> Result<(), String> {
        match Store::destroy(&self.dir) {
            Ok(()) | Err(StoreError::Missing(_)) => {}
            Err(e) => return Err(e.to_string()),
        }
        if self.test_key.is_none() {
            key::delete()?;
        }
        Ok(())
    }

    fn index_dir(&self) -> PathBuf {
        self.dir.clone()
    }
}

fn other(e: std::io::Error) -> Blocked {
    Blocked::Other(e.to_string())
}

fn blocked(e: StoreError) -> Blocked {
    match e {
        StoreError::Redb(redb::Error::DatabaseAlreadyOpen) => Blocked::InUse,
        StoreError::Version | StoreError::Plain => Blocked::OldVersion,
        StoreError::Crypt(iurefiles_crypt::CryptError::WrongKey) => Blocked::LostKey,
        e => Blocked::Other(e.to_string()),
    }
}

struct App(FilesApp);

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.0.ui(ui);
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    // Antes que nada: el proceso lector no debe abrir ni la pantalla ni el llavero.
    if first.as_deref() == Some("lector") {
        return match iurefiles_extract::worker::serve(PdfEngine::Interno) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    lang::set_lang(lang::detect());
    match first.as_deref() {
        Some("--version" | "-V") => {
            println!("iurefiles {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            println!("{}", pick("Usage: iurefiles [--search TEXT]", "Uso: iurefiles [--buscar TEXTO]"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let search = match first.as_deref() {
        Some("--search" | "--buscar") => args.collect::<Vec<_>>().join(" "),
        _ => String::new(),
    };
    let dir = std::env::var_os(DIR_VAR).map(PathBuf::from).or_else(|| {
        let d = directories::ProjectDirs::from("com", "Iurefficient", "IureFiles")?;
        Some(d.data_local_dir().join("indice"))
    });
    let Some(dir) = dir else {
        eprintln!("{}", pick("Your data folder was not found.", "No se encontró tu carpeta de datos."));
        return ExitCode::FAILURE;
    };
    let host = Arc::new(Computer { dir, test_key: std::env::var(KEY_VAR).ok() });
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("IureFiles")
        .with_app_id("iurefiles")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([640.0, 420.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/iurefiles-256.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, ..Default::default() };
    let app = App(FilesApp::new(host, search));
    match eframe::run_native("IureFiles", options, Box::new(|_| Ok(Box::new(app)))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{} {e}", pick("The window could not be opened:", "No se pudo abrir la ventana:"));
            ExitCode::FAILURE
        }
    }
}

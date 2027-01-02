//! IureFiles: encuentra tus archivos por nombre y contenido, sin moverlos de donde están, y los ordena cuando se lo pides.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assistant;
mod key;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iurefficient_ui::window::WindowChrome;
use iurefficient_ui::{lang, pick};
use iurefiles_engine::Wake;
use iurefiles_engine::passes::ReadOptions;
use iurefiles_extract::PdfEngine;
use iurefiles_extract::pool::WorkerCommand;
use iurefiles_media::Launch;
use iurefiles_store::{Store, StoreError, StoreKey};
use iurefiles_ui::{Blocked, Core, FilesApp, Host, Sisters, Trash};

/// Para pruebas: otra carpeta para el índice, y una llave que no sale del llavero.
const DIR_VAR: &str = "IUREFILES_DATOS";
const KEY_VAR: &str = "IUREFILES_LLAVE";

struct Computer {
    dir: PathBuf,
    test_key: Option<String>,
}

/// Lo que dura abierto el índice mientras contesta a un asistente, con holgura.
const SHORT_USE: Duration = Duration::from_secs(4);

impl Computer {
    fn key(&self) -> Result<StoreKey, Blocked> {
        match &self.test_key {
            Some(h) => StoreKey::from_hex(h).ok_or_else(|| Blocked::Other(format!("{KEY_VAR} no es una llave"))),
            None => key::get(Store::exists(&self.dir)),
        }
    }
}

impl Host for Computer {
    fn open(&self, wake: Wake) -> Result<Core, Blocked> {
        let key = self.key()?;
        let limit = Instant::now() + SHORT_USE;
        let store = loop {
            match Store::create(&self.dir, Some(&key)).map_err(blocked) {
                // Quizá solo lo tiene un asistente mientras contesta.
                Err(Blocked::InUse) if Instant::now() < limit => std::thread::sleep(Duration::from_millis(50)),
                r => break r?,
            }
        };
        let program = std::env::current_exe().map_err(other)?;
        let read = ReadOptions::new(WorkerCommand { program: program.clone(), args: vec!["lector".into()] });
        let media = Launch { program, args: vec!["reproductor".into()] };
        let desk = iurefiles_ui::desk(self.dir.clone(), Some(key));
        let suite = Some(key::sessions(self.test_key.is_some()));
        let sisters = Sisters { transcribe: iurefiles_ui::transcribe(), desk, suite };
        Core::start(store, &self.dir, read, media, Trash::system(), sisters, wake).map_err(other)
    }

    fn wipe(&self) -> Result<(), String> {
        iurefiles_ui::forget_mail(&self.dir)?;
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

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        FilesApp::raw_input_hook(ctx, raw);
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let first = args.next();
    // Antes que nada: los procesos que leen archivos no deben abrir ni la pantalla ni el llavero.
    if first.as_deref() == Some("lector") {
        return match iurefiles_extract::worker::serve(PdfEngine::Interno) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if first.as_deref() == Some("reproductor") {
        return match iurefiles_extract::worker::serve_media() {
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
            println!("{}", pick("Usage: iurefiles [--search TEXT | --mcp]", "Uso: iurefiles [--buscar TEXTO | --mcp]"));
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
    let computer = Computer { dir, test_key: std::env::var(KEY_VAR).ok() };
    if first.as_deref() == Some("--mcp") {
        return match assistant::serve(&computer) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let host = Arc::new(computer);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("IureFiles")
        .with_app_id("iurefiles")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([640.0, 420.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/iurefiles-256.png")) {
        viewport = viewport.with_icon(icon);
    }
    // La cabecera de la aplicación es la barra de título. En macOS se quedan los botones del sistema.
    viewport = if cfg!(target_os = "macos") {
        viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false)
    } else {
        viewport.with_decorations(false).with_transparent(false)
    };
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, ..Default::default() };
    let app = App(FilesApp::new(host, search).with_chrome(WindowChrome::detect()));
    match eframe::run_native("IureFiles", options, Box::new(|_| Ok(Box::new(app)))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{} {e}", pick("The window could not be opened:", "No se pudo abrir la ventana:"));
            ExitCode::FAILURE
        }
    }
}

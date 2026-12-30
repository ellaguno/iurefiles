//! La ventana: búsqueda, filtros, resultados y vista previa.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui::{Align, Context, Key, KeyboardShortcut, Layout, Modifiers, RichText, Ui, vec2};
use iurefficient_ui::list::{Column, ListState, ListView, SortDir};
use iurefficient_ui::palette::CommandPalette;
use iurefficient_ui::split::{self, PaneKind};
use iurefficient_ui::{
    Banner, Density, EmptyState, Icon, Lang, SearchField, Severity, ThemeMode, Toasts, icons, lang, pick,
    primary_button, section_label, sidebar_item, system, theme,
};
use iurefiles_engine::passes::ReadOptions;
use iurefiles_engine::{
    Answer, Ask, Command, Engine, Finder, Options, Pause, Phase, Previews, Row, SourceError, Status, Wake, Want,
};
use iurefiles_model::Kind;
use iurefiles_store::{Marks, Search, Sort, Store};
use serde::{Deserialize, Serialize};

use crate::commands::{self, Cmd};
use crate::preview::Preview;
use crate::settings::SettingsPage;
use crate::thumbs::Thumbs;
use crate::{desktop, kinds, text};

/// Resultados que se listan; el total sí se cuenta completo.
const MAX_ROWS: usize = 2000;
/// Mientras se indexa, los resultados a la vista no se rehacen más seguido que esto.
const REFRESH: Duration = Duration::from_secs(2);
const PREFS: &str = "interfaz";

/// El índice abierto y lo que trabaja sobre él.
pub struct Core {
    pub engine: Engine,
    pub finder: Finder,
    pub previews: Previews,
    pub store: Arc<Store>,
}

impl Core {
    pub fn start(store: Store, own: &Path, read: ReadOptions, wake: Wake) -> std::io::Result<Self> {
        let store = Arc::new(store);
        let worker = read.worker.clone();
        let op = Options { read, own: own.to_path_buf(), watch: true };
        Ok(Self {
            engine: Engine::start(Arc::clone(&store), op, Arc::clone(&wake))?,
            finder: Finder::start(Arc::clone(&store), Arc::clone(&wake))?,
            previews: Previews::start(Arc::clone(&store), worker, wake)?,
            store,
        })
    }
}

/// Por qué no se pudo abrir el índice.
#[derive(Clone, Debug, PartialEq)]
pub enum Blocked {
    /// El sistema no tiene llavero, o no contestó.
    NoKeyring(String),
    /// Hay un índice cifrado, pero su llave ya no está.
    LostKey,
    /// Otra ventana lo tiene abierto.
    InUse,
    /// Es de una versión anterior: hay que rehacerlo.
    OldVersion,
    Other(String),
}

/// Lo que pone el programa: dónde está el índice y su llave.
pub trait Host: Send + Sync {
    /// Puede tardar: el llavero quizá le pide su contraseña al usuario.
    fn open(&self, wake: Wake) -> Result<Core, Blocked>;
    /// Borra el índice y su llave. Se llama con el índice cerrado.
    fn wipe(&self) -> Result<(), String>;
    fn index_dir(&self) -> PathBuf;
}

enum State {
    Opening(Receiver<Result<Core, Blocked>>),
    Blocked(Blocked),
    Ready(Box<Main>),
}

pub struct FilesApp {
    host: Arc<dyn Host>,
    state: Option<State>,
    /// Búsqueda con la que se abre.
    initial: String,
}

impl FilesApp {
    pub fn new(host: Arc<dyn Host>, initial: String) -> Self {
        Self { host, state: None, initial }
    }

    fn open(&self, ctx: &Context) -> State {
        self.in_background(ctx, |host, wake| host.open(wake))
    }

    /// Borra el índice y abre uno nuevo, cuando ya nadie use el anterior (`old`).
    fn wipe(&self, ctx: &Context, old: Option<Core>) -> State {
        self.in_background(ctx, move |host, wake| {
            let left = old.map(|c| Arc::downgrade(&c.store));
            // Los hilos de búsqueda y vistas terminan lo que tengan a la mitad.
            let limit = Instant::now() + Duration::from_secs(10);
            while left.as_ref().is_some_and(|s| s.strong_count() > 0) && Instant::now() < limit {
                std::thread::sleep(Duration::from_millis(20));
            }
            host.wipe().map_err(Blocked::Other)?;
            host.open(wake)
        })
    }

    fn in_background(
        &self,
        ctx: &Context,
        work: impl FnOnce(&dyn Host, Wake) -> Result<Core, Blocked> + Send + 'static,
    ) -> State {
        let (tx, rx) = channel();
        let (host, ctx) = (Arc::clone(&self.host), ctx.clone());
        std::thread::spawn(move || {
            let c = ctx.clone();
            let _ = tx.send(work(&*host, Arc::new(move || c.request_repaint())));
            ctx.request_repaint();
        });
        State::Opening(rx)
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let state = match self.state.take() {
            Some(s) => s,
            None => {
                system::watch_system_theme(&ctx);
                system::install_fonts(&ctx, true);
                theme::apply(&ctx, ThemeMode::System, Density::Compact);
                self.open(&ctx)
            }
        };
        theme::refresh(&ctx);
        self.state = Some(match state {
            State::Opening(rx) => match rx.try_recv() {
                Ok(Ok(core)) => {
                    let mut m = Main::new(&ctx, core, self.host.index_dir(), std::mem::take(&mut self.initial));
                    m.ui(ui);
                    State::Ready(Box::new(m))
                }
                Ok(Err(b)) => State::Blocked(b),
                Err(TryRecvError::Disconnected) => State::Blocked(Blocked::Other("se detuvo al abrir".into())),
                Err(TryRecvError::Empty) => {
                    split::center(ui, PaneKind::Content, |ui| {
                        EmptyState::new(Icon::Lock, pick("Opening your index…", "Abriendo tu índice…"))
                            .body(pick(
                                "Your system may ask you to unlock its keyring.",
                                "Quizá tu sistema te pida desbloquear su llavero.",
                            ))
                            .show(ui)
                    });
                    State::Opening(rx)
                }
            },
            State::Blocked(b) => self.blocked(ui, b),
            State::Ready(mut m) => {
                m.ui(ui);
                if m.wipe { self.wipe(&ctx, Some(m.core)) } else { State::Ready(m) }
            }
        });
    }

    fn blocked(&self, ui: &mut Ui, b: Blocked) -> State {
        let (title, body) = match &b {
            Blocked::NoKeyring(_) => (
                pick("The system keyring did not answer", "El llavero del sistema no contestó"),
                pick(
                    "IureFiles keeps the key of your index there. Without it nothing is indexed, so your documents’ text is never stored unprotected. On Linux, install or unlock GNOME Keyring or KWallet.",
                    "IureFiles guarda ahí la llave de tu índice. Sin él no indexa nada, para no dejar sin protección el texto de tus documentos. En Linux, instala o desbloquea GNOME Keyring o KWallet.",
                ),
            ),
            Blocked::LostKey => (
                pick("The key of your index is missing", "Falta la llave de tu índice"),
                pick(
                    "It is no longer in the system keyring, so the index cannot be opened. Your files are intact: you can delete the index and build it again.",
                    "Ya no está en el llavero del sistema y el índice no se puede abrir. Tus archivos están intactos: puedes borrar el índice y rehacerlo.",
                ),
            ),
            Blocked::InUse => (
                pick("IureFiles is already open", "IureFiles ya está abierto"),
                pick("Another window is using your index.", "Otra ventana está usando tu índice."),
            ),
            Blocked::OldVersion => (
                pick("The index has to be rebuilt", "Hay que rehacer el índice"),
                pick(
                    "It was created by a different version of IureFiles. Your files are intact.",
                    "Se creó con otra versión de IureFiles. Tus archivos están intactos.",
                ),
            ),
            Blocked::Other(_) => (pick("The index could not be opened", "No se pudo abrir el índice"), ""),
        };
        let mut next = None;
        split::center(ui, PaneKind::Content, |ui| {
            ui.vertical_centered(|ui| {
                ui.set_max_width(ui.available_width().min(460.0));
                ui.add_space((ui.available_height() / 3.0).max(16.0));
                let c = theme::colors(ui);
                let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
                icons::paint(ui.painter(), r, Icon::Lock, c.text_muted, c.accent);
                ui.add_space(8.0);
                ui.heading(title);
                ui.add_space(4.0);
                ui.label(RichText::new(body).color(c.text_muted));
                if let Blocked::NoKeyring(e) | Blocked::Other(e) = &b {
                    ui.add_space(4.0);
                    ui.label(RichText::new(e).small().color(c.text_muted));
                }
                ui.add_space(12.0);
                let wipe = matches!(b, Blocked::LostKey | Blocked::OldVersion);
                if wipe
                    && primary_button(
                        ui,
                        pick("Delete the index and start again", "Borrar el índice y empezar de nuevo"),
                    )
                    .clicked()
                {
                    next = Some(self.wipe(ui.ctx(), None));
                }
                if ui.button(pick("Try again", "Volver a intentar")).clicked() {
                    next = Some(self.open(ui.ctx()));
                }
            });
        });
        next.unwrap_or(State::Blocked(b))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum View {
    #[default]
    List,
    Grid,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: String,
    pub density: String,
    /// `es`, `en` o vacío: el del sistema.
    pub lang: String,
    pub view: View,
    pub preview: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System.key().into(),
            density: Density::Compact.key().into(),
            lang: String::new(),
            view: View::List,
            preview: true,
        }
    }
}

impl Prefs {
    fn apply(&self, ctx: &Context) {
        lang::set_lang(match self.lang.as_str() {
            "es" => Lang::Es,
            "en" => Lang::En,
            _ => lang::detect(),
        });
        theme::apply(
            ctx,
            ThemeMode::from_key(&self.theme),
            Density::from_key(&self.density).unwrap_or(Density::Compact),
        );
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Search,
    Settings,
}

struct Found {
    search: Search,
    total: usize,
    rows: Vec<Row>,
    took: Duration,
}

pub(crate) enum Confirm {
    Forget(PathBuf),
    Wipe,
}

pub(crate) struct Main {
    pub core: Core,
    pub prefs: Prefs,
    saved: Prefs,
    to_save: Arc<Mutex<Option<String>>>,
    pub index_dir: PathBuf,
    page: Page,
    text: String,
    kind: Option<Kind>,
    under: Option<PathBuf>,
    sort: Sort,
    /// Lo último que se pidió, con qué versión del índice y cuándo.
    asked: Option<(Search, u64, Instant)>,
    found: Option<Found>,
    error: Option<String>,
    list: ListState,
    columns: Vec<Column>,
    snippets: HashMap<u64, Option<(String, Marks)>>,
    thumbs: Thumbs,
    preview: Preview,
    palette: CommandPalette,
    pub toasts: Toasts,
    picking: Option<Receiver<Option<PathBuf>>>,
    pub confirm: Option<Confirm>,
    settings: SettingsPage,
    pub wipe: bool,
    focus_search: bool,
    /// Comando para el próximo cuadro.
    pending: Option<Cmd>,
}

fn columns() -> Vec<Column> {
    vec![
        Column::new("", 30.0).fixed().not_sortable(),
        Column::new(pick("Name", "Nombre"), 300.0).grow().min_width(160.0),
        Column::new(pick("Folder", "Carpeta"), 170.0).min_width(60.0).not_sortable(),
        Column::new(pick("Modified", "Modificado"), 92.0).right().min_width(60.0),
        Column::new(pick("Size", "Tamaño"), 76.0).right().min_width(50.0),
    ]
}

const COL_NAME: usize = 1;
const COL_DATE: usize = 3;
const COL_SIZE: usize = 4;

impl Main {
    fn new(ctx: &Context, core: Core, index_dir: PathBuf, text: String) -> Self {
        let prefs: Prefs =
            core.store.meta(PREFS).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        prefs.apply(ctx);
        Self {
            settings: SettingsPage::new(&core.engine.config()),
            core,
            saved: prefs.clone(),
            prefs,
            to_save: Arc::default(),
            index_dir,
            page: Page::Search,
            text,
            kind: None,
            under: None,
            sort: Sort::Best,
            asked: None,
            found: None,
            error: None,
            list: ListState::default(),
            columns: columns(),
            snippets: HashMap::new(),
            thumbs: Thumbs::default(),
            preview: Preview::default(),
            palette: CommandPalette::default(),
            toasts: Toasts::default(),
            picking: None,
            confirm: None,
            wipe: false,
            focus_search: true,
            pending: None,
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let status = self.core.engine.status();
        self.receive(&ctx);
        let modal = self.confirm.is_some() || self.palette.is_open();
        if !modal {
            self.shortcuts(&ctx);
        }
        if let Some(c) = self.pending.take() {
            self.run(&ctx, c);
        }
        self.dropped(&ctx);
        split::top_bar(ui, "arriba", |ui| self.top(ui, modal));
        split::bottom_bar(ui, "abajo", |ui| self.status_bar(ui, &status));
        match self.page {
            Page::Settings => {
                let mut close = false;
                split::center(ui, PaneKind::Detail, |ui| close = self.settings_ui(ui, &status));
                if close {
                    self.page = Page::Search;
                    self.focus_search = true;
                }
            }
            Page::Search if status.sources.is_empty() => {
                split::center(ui, PaneKind::Content, |ui| self.welcome(ui));
            }
            Page::Search => {
                split::left(ui, "filtros", PaneKind::Sidebar, 210.0, 150.0..=360.0, |ui| self.sidebar(ui, &status));
                if self.prefs.preview {
                    split::right(ui, "vista", PaneKind::Detail, 360.0, 240.0..=900.0, |ui| self.preview_ui(ui));
                }
                split::center(ui, PaneKind::Content, |ui| self.results(ui, &status));
            }
        }
        self.search(&status, &ctx);
        self.palette.handle_shortcut(&ctx);
        let items = commands::palette_items(&ctx, self.current().is_some());
        if let Some(c) = self.palette.show(&ctx, &items).as_deref().and_then(Cmd::from_id) {
            self.run(&ctx, c);
        }
        self.confirm_ui(&ctx);
        self.toasts.show(&ctx);
        if self.prefs != self.saved {
            if self.prefs.lang != self.saved.lang {
                self.prefs.apply(&ctx);
                self.columns = columns();
            } else {
                self.prefs.apply(&ctx);
            }
            self.save_prefs();
            self.saved = self.prefs.clone();
            ctx.request_repaint();
        }
    }

    /// En otro hilo: el índice solo admite una escritura a la vez y puede estar indexando.
    fn save_prefs(&self) {
        let Ok(text) = serde_json::to_string(&self.prefs) else { return };
        let (last, store) = (Arc::clone(&self.to_save), Arc::clone(&self.core.store));
        *last.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
        std::thread::spawn(move || {
            // Con el candado puesto, para que la última elección sea la última que se escribe.
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(text) = last.take() {
                let _ = store.set_meta(PREFS, &text);
            }
        });
    }

    /// Recoge lo que terminaron los hilos de fondo.
    fn receive(&mut self, ctx: &Context) {
        while let Ok(a) = self.core.finder.answers.try_recv() {
            let latest = |s: &Search| self.asked.as_ref().is_some_and(|(a, _, _)| a == s);
            match a {
                Answer::Found { search, total, rows, took } if latest(&search) => {
                    self.found(Found { search, total, rows, took });
                }
                Answer::Failed { search, error } if latest(&search) => self.error = Some(error),
                Answer::Snippet { text, id, found } if self.shown_text() == Some(text.as_str()) => {
                    self.snippets.insert(id, found);
                }
                Answer::Body { text, id, body, marks, cut } => self.preview.body(&text, id, body, marks, cut),
                _ => {}
            }
        }
        while let Ok(r) = self.core.previews.ready.try_recv() {
            match r.want {
                Want::Thumb => self.thumbs.put(ctx, r.id, r.mtime, r.image),
                Want::Page { page, px } => self.preview.image(ctx, r.id, page, px, r.image),
            }
        }
        if let Some(rx) = &self.picking {
            match rx.try_recv() {
                Ok(dir) => {
                    self.picking = None;
                    if let Some(d) = dir {
                        self.add_folder(&d);
                    }
                }
                Err(TryRecvError::Disconnected) => self.picking = None,
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    fn found(&mut self, f: Found) {
        let same = self.found.as_ref().is_some_and(|o| o.search == f.search);
        self.error = None;
        let keep = self.list.selection.cursor().and(self.list.selection.keys().next());
        let at = keep.and_then(|k| f.rows.iter().position(|r| r.rec.id == k));
        // Un fragmento sin nada se vuelve a pedir: quizá su contenido se acaba de leer.
        self.snippets.retain(|_, s| same && s.is_some());
        match (at, f.rows.first()) {
            (Some(i), Some(_)) if same => {
                let key = keep.unwrap_or_default();
                self.list.selection.select_only(i, key);
            }
            // Al escribir, el primero queda listo para abrirse con Enter.
            (_, Some(first)) if !same && !f.search.text.trim().is_empty() => {
                self.list.selection.select_only(0, first.rec.id);
                self.list.scroll_to(0);
            }
            _ if !same => {
                self.list.selection.clear();
                self.list.scroll_to(0);
            }
            _ => self.list.selection.clear(),
        }
        self.found = Some(f);
    }

    /// Pide la búsqueda si cambió lo que se quiere, o el índice.
    fn search(&mut self, status: &Status, ctx: &Context) {
        let want = Search {
            text: self.text.clone(),
            kinds: self.kind.into_iter().collect(),
            under: self.under.as_ref().map(|u| u.to_string_lossy().into_owned()),
            sort: self.sort,
            limit: MAX_ROWS,
        };
        if let Some((asked, generation, at)) = &self.asked
            && *asked == want
        {
            if *generation == status.generation {
                return;
            }
            let left = REFRESH.saturating_sub(at.elapsed());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
                return;
            }
        }
        self.asked = Some((want.clone(), status.generation, Instant::now()));
        self.core.finder.ask(Ask::Find(want));
    }

    fn shown_text(&self) -> Option<&str> {
        self.found.as_ref().map(|f| f.search.text.as_str())
    }

    /// El archivo elegido.
    fn current(&self) -> Option<&Row> {
        self.list.selection.cursor()?;
        let key = self.list.selection.keys().next()?;
        self.found.as_ref()?.rows.iter().find(|r| r.rec.id == key)
    }

    fn move_by(&mut self, step: isize) {
        let Some(f) = &self.found else { return };
        let Some(last) = f.rows.len().checked_sub(1) else { return };
        let to = self.list.selection.cursor().map_or(0, |c| c.saturating_add_signed(step).min(last));
        if let Some(r) = f.rows.get(to) {
            self.list.selection.select_only(to, r.rec.id);
            self.list.scroll_to(to);
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        for c in Cmd::ALL {
            if c.shortcut().is_some_and(|s| ctx.input_mut(|i| i.consume_shortcut(&s))) {
                self.run(ctx, c);
            }
        }
    }

    pub fn run(&mut self, ctx: &Context, c: Cmd) {
        let file = self.current().map(|r| PathBuf::from(&r.path));
        match (c, file) {
            (Cmd::Open, Some(p)) => {
                if let Err(e) = desktop::open(&p) {
                    self.failed_open(&e);
                }
            }
            (Cmd::Reveal, Some(p)) => {
                // El administrador de archivos puede tardar en contestar.
                std::thread::spawn(move || desktop::reveal(&p));
            }
            (Cmd::CopyPath, Some(p)) => {
                ctx.copy_text(p.to_string_lossy().into_owned());
                self.toasts.push(Severity::Success, pick("Path copied", "Ruta copiada"), None, 2.5);
            }
            (Cmd::OnlyThisFolder, Some(p)) => self.under = p.parent().map(Path::to_path_buf),
            (Cmd::Open | Cmd::Reveal | Cmd::CopyPath | Cmd::OnlyThisFolder, None) => {}
            (Cmd::AddFolder, _) => self.pick_folder(ctx),
            (Cmd::Rescan, _) => self.core.engine.send(Command::Rescan),
            (Cmd::TogglePause, _) => {
                let paused = self.core.engine.config().paused;
                self.core.engine.send(Command::Pause(!paused));
            }
            (Cmd::ViewList, _) => self.prefs.view = View::List,
            (Cmd::ViewGrid, _) => self.prefs.view = View::Grid,
            (Cmd::TogglePreview, _) => self.prefs.preview = !self.prefs.preview,
            (Cmd::ClearFilters, _) => {
                self.text.clear();
                (self.kind, self.under, self.sort, self.list.sort) = (None, None, Sort::Best, None);
                self.focus_search = true;
            }
            (Cmd::Settings, _) => {
                self.page = if self.page == Page::Settings { Page::Search } else { Page::Settings };
            }
        }
    }

    fn failed_open(&mut self, e: &std::io::Error) {
        let msg = if e.kind() == std::io::ErrorKind::NotFound {
            pick("The file is no longer there.", "El archivo ya no está ahí.").to_string()
        } else {
            format!("{} {e}", pick("It could not be opened:", "No se pudo abrir:"))
        };
        self.toasts.push(Severity::Error, msg, None, 6.0);
    }

    pub fn pick_folder(&mut self, ctx: &Context) {
        if self.picking.is_none() {
            self.picking = Some(desktop::pick_folder(ctx));
        }
    }

    pub fn add_folder(&mut self, dir: &Path) {
        match self.core.engine.check(dir) {
            Ok(p) => self.core.engine.send(Command::Add(p)),
            Err(e) => {
                let msg = match e {
                    SourceError::NotAFolder => pick("It is not a folder.", "No es una carpeta.").to_string(),
                    SourceError::Inside(p) => {
                        format!("{} {}", pick("Already covered by", "Ya está incluida en"), p.display())
                    }
                    SourceError::OwnIndex => {
                        pick("That is IureFiles’ own index.", "Es el índice del propio IureFiles.").to_string()
                    }
                };
                self.toasts.push(Severity::Warning, msg, None, 5.0);
            }
        }
    }

    /// Carpetas arrastradas a la ventana.
    fn dropped(&mut self, ctx: &Context) {
        let dirs: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for d in dirs {
            self.add_folder(&d);
        }
    }

    fn top(&mut self, ui: &mut Ui, modal: bool) {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for c in [Cmd::Settings, Cmd::TogglePreview, Cmd::ViewGrid, Cmd::ViewList] {
                    let tip = match c.shortcut() {
                        Some(s) => format!("{} ({})", c.label(), ui.ctx().format_shortcut(&s)),
                        None => c.label().to_string(),
                    };
                    if icons::icon_button(ui, c.icon(), &tip, true).clicked() {
                        self.run(&ui.ctx().clone(), c);
                    }
                }
                let focus = std::mem::take(&mut self.focus_search);
                let text = &mut self.text;
                let room = vec2((ui.available_width() - 6.0).max(80.0), ui.available_height());
                let layout = Layout::left_to_right(Align::Center);
                let (r, keys) = ui
                    .allocate_ui_with_layout(room, layout, |ui| {
                        let id = ui.make_persistent_id(egui::Id::unique("buscar"));
                        if focus && !modal {
                            ui.memory_mut(|m| m.request_focus(id));
                        }
                        // Con el cursor en el texto, las flechas y Enter son de los resultados.
                        let mine = !modal && ui.memory(|m| m.has_focus(id));
                        let keys = [Key::ArrowDown, Key::ArrowUp, Key::Enter]
                            .map(|k| mine && ui.input_mut(|i| i.consume_key(Modifiers::NONE, k)));
                        let field = SearchField::new(text)
                            .id_salt("buscar")
                            .hint(pick(
                                "Search by name or content: contract type:pdf after:2026-01",
                                "Busca por nombre o contenido: contrato tipo:pdf despues:2026-01",
                            ))
                            .shortcut(KeyboardShortcut::new(Modifiers::COMMAND, Key::F));
                        (field.show(ui), keys)
                    })
                    .inner;
                let [down, up, enter] = keys;
                if down || up {
                    self.move_by(if down { 1 } else { -1 });
                }
                if enter {
                    self.run(&ui.ctx().clone(), Cmd::Open);
                }
                if r.changed() {
                    self.page = Page::Search;
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut Ui, s: &Status) {
        let c = theme::colors(ui);
        let small = |t: String| RichText::new(t).font(theme::small_font(ui.ctx())).color(c.text_muted);
        let left = match (s.phase, s.paused) {
            (Phase::Purging, _) => pick("Deleting from the index…", "Borrando del índice…").to_string(),
            (_, Some(p)) if s.pending > 0 => {
                let why = match p {
                    Pause::User => pick("Paused", "En pausa"),
                    Pause::Battery => pick("Paused to save battery", "En pausa para cuidar la batería"),
                };
                format!("{why} · {} {}", text::count(s.pending), pick("left to read", "por leer"))
            }
            (Phase::Reading, _) if s.pending > 0 => format!(
                "{} {} {} {}",
                pick("Reading:", "Leyendo:"),
                text::count(s.done),
                pick("of", "de"),
                text::count(s.done + s.pending)
            ),
            (Phase::Scanning, _) => pick("Checking folders…", "Repasando carpetas…").to_string(),
            _ => pick("Up to date", "Al día").to_string(),
        };
        let left = small(left);
        let total = small(format!("{} {}", text::files(s.files), pick("indexed", "en el índice")));
        let shown = self.found.as_ref().filter(|_| self.page == Page::Search).map(|f| {
            let n = text::count(f.total as u64);
            let what = if f.total == 1 { pick("result", "resultado") } else { pick("results", "resultados") };
            let some = if f.total > f.rows.len() {
                format!(" · {} {}", pick("showing", "se muestran"), text::count(f.rows.len() as u64))
            } else {
                String::new()
            };
            small(format!("{n} {what}{some} · {:.0} ms", f.took.as_secs_f64() * 1000.0))
        });
        ui.horizontal(|ui| {
            ui.label(left);
            if s.pending > 0 {
                let on = s.paused == Some(Pause::User);
                if ui.small_button(if on { pick("Resume", "Continuar") } else { pick("Pause", "Pausar") }).clicked() {
                    self.core.engine.send(Command::Pause(!on));
                }
                if s.paused == Some(Pause::Battery)
                    && ui.small_button(pick("Read anyway", "Leer de todos modos")).clicked()
                {
                    self.core.engine.send(Command::SpareBattery(false));
                }
            }
            if let Some(e) = &s.error {
                ui.label(RichText::new(format!("{} {e}", pick("Index error:", "Error del índice:"))).color(c.danger));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(total);
                if let Some(t) = shown {
                    ui.separator();
                    ui.label(t).on_hover_text(pick("Matches and time", "Coincidencias y tiempo"));
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let c = theme::colors(ui);
        ui.vertical_centered(|ui| {
            ui.set_max_width(ui.available_width().min(480.0));
            ui.add_space((ui.available_height() / 5.0).max(16.0));
            let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
            icons::paint(ui.painter(), r, Icon::Folder, c.text_muted, c.accent);
            ui.add_space(8.0);
            ui.heading(pick("Which folders do you want to search?", "¿En qué carpetas quieres buscar?"));
            ui.add_space(4.0);
            ui.label(
                RichText::new(pick(
                    "Your files stay where they are and are never modified. The index is encrypted and does not leave this computer.",
                    "Tus archivos se quedan donde están y nunca se modifican. El índice se guarda cifrado y no sale de este equipo.",
                ))
                .color(c.text_muted),
            );
            ui.add_space(12.0);
            for d in crate::settings::suggested(&[]) {
                let label = format!("{} {}", pick("Add", "Agregar"), text::short_path(&d.to_string_lossy()));
                if icons::menu_item(ui, Some(Icon::Folder), &label).clicked() {
                    self.add_folder(&d);
                }
            }
            ui.add_space(8.0);
            if primary_button(ui, pick("Choose another folder…", "Elegir otra carpeta…")).clicked() {
                self.pick_folder(&ui.ctx().clone());
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(pick("You can also drop folders here.", "También puedes arrastrar carpetas aquí."))
                    .small()
                    .color(c.text_muted),
            );
        });
    }

    fn sidebar(&mut self, ui: &mut Ui, s: &Status) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            section_label(ui, pick("Folders", "Carpetas"));
            let all = self.under.is_none();
            if side_row(ui, |p, r, i, a| icons::paint(p, r, Icon::Inbox, i, a), pick("All", "Todas"), s.files, all)
                .clicked()
            {
                self.under = None;
            }
            let mut inside = false;
            for src in &s.sources {
                let on = self.under.as_ref() == Some(&src.path);
                inside |= on;
                let note = text::source_note(src);
                let icon = if note.is_some() { Icon::Warning } else { Icon::Folder };
                let r =
                    side_row(ui, |p, r, i, a| icons::paint(p, r, icon, i, a), &folder_name(&src.path), src.files, on);
                if r.clicked() {
                    self.under = (!on).then(|| src.path.clone());
                }
                let tip = src.path.display().to_string();
                r.on_hover_text(note.map_or(tip.clone(), |n| format!("{tip}\n{n}")));
            }
            // Una carpeta de adentro, elegida desde un archivo.
            if let Some(u) = self.under.clone().filter(|_| !inside)
                && sidebar_item(ui, Some(Icon::Filter), &folder_name(&u), 0, true)
                    .on_hover_text(format!("{}\n{}", u.display(), pick("Click to remove", "Clic para quitarla")))
                    .clicked()
            {
                self.under = None;
            }
            if sidebar_item(ui, Some(Icon::Plus), Cmd::AddFolder.label(), 0, false).clicked() {
                self.pick_folder(&ui.ctx().clone());
            }
            ui.add_space(12.0);
            section_label(ui, pick("Types", "Tipos"));
            for k in Kind::ALL {
                let n = s.kinds.get(&k).copied().unwrap_or(0);
                let on = self.kind == Some(k);
                if (n > 0 || on)
                    && side_row(ui, |p, r, i, a| kinds::paint(p, r, k, i, a), text::kind_label(k), n, on).clicked()
                {
                    self.kind = (!on).then_some(k);
                }
            }
        });
    }

    fn results(&mut self, ui: &mut Ui, status: &Status) {
        if let Some(e) = &self.error {
            egui::Frame::new().inner_margin(8.0).show(ui, |ui| Banner::new(Severity::Warning, e).show(ui));
        }
        let Some(found) = self.found.take() else { return };
        if found.rows.is_empty() {
            let reading = status.pending > 0 || status.phase == Phase::Scanning;
            let body = if reading {
                pick(
                    "Files are still being read; it may show up later.",
                    "Todavía se están leyendo archivos; puede aparecer después.",
                )
            } else {
                pick("Try fewer words or remove filters.", "Prueba con menos palabras o quita filtros.")
            };
            let action = pick("Clear search and filters", "Quitar búsqueda y filtros");
            let mut e = EmptyState::new(Icon::Search, pick("Nothing found", "No se encontró nada")).body(body);
            if !self.text.is_empty() || self.kind.is_some() || self.under.is_some() {
                e = e.action(action);
            }
            if e.show(ui) {
                self.run(&ui.ctx().clone(), Cmd::ClearFilters);
            }
            self.found = Some(found);
            return;
        }
        match self.prefs.view {
            View::List => self.list_ui(ui, &found),
            View::Grid => {
                let act = crate::grid::show(ui, &found.rows, &mut self.list, &mut self.thumbs, &self.core.previews);
                self.after(ui, act.open, act.menu);
            }
        }
        self.found = Some(found);
    }

    fn list_ui(&mut self, ui: &mut Ui, found: &Found) {
        let d = theme::density(ui.ctx());
        let searching = !found.search.text.trim().is_empty();
        let line = d.row_height();
        let row_h = if searching { line * 1.75 } else { line };
        let (font, strong) = (theme::small_font(ui.ctx()), theme::semibold_font(ui.ctx(), d.small_size()));
        let now = chrono::Local::now();
        let sources = self.core.engine.config().sources;
        let ctx = ui.ctx().clone();
        let (ui_clip, covered) = (ui.clip_rect(), self.palette.is_open() || self.confirm.is_some());
        let under_mouse = |r: egui::Rect| {
            let area = ui_clip.intersect(r);
            !covered && ctx.pointer_hover_pos().is_some_and(|p| area.contains(p))
        };
        let (snippets, finder) = (&mut self.snippets, &self.core.finder);
        let rows = &found.rows;
        let out = ListView::new("resultados", &mut self.columns, rows.len())
            .row_height(row_h)
            .label(pick("Results", "Resultados"))
            .show(
                ui,
                &mut self.list,
                |i| rows.get(i).map_or(0, |r| r.rec.id),
                |row| {
                    let Some(r) = rows.get(row.index) else { return };
                    let c = *row.colors();
                    if !row.selected && under_mouse(row.rect) {
                        row.painter().rect_filled(row.rect, 0.0, kinds::hover(&c));
                    }
                    kinds::paint(row.painter(), kinds::centered(row.cell(0), 18.0), r.rec.kind, c.text_muted, c.accent);
                    let name = r.path.rsplit(['/', '\\']).next().unwrap_or(&r.path);
                    let cell = row.cell(COL_NAME);
                    let id = r.rec.id;
                    let snippet = if searching {
                        let known = snippets.entry(id).or_insert_with(|| {
                            finder.ask(Ask::Snippet { text: found.search.text.clone(), id });
                            None
                        });
                        known.as_ref()
                    } else {
                        None
                    };
                    match snippet {
                        Some((s, marks)) => {
                            let top = cell.with_max_y(cell.top() + line * 0.95);
                            row.text_in(top, Align::Min, name, theme::body_font(&ctx), c.text);
                            // El fragmento sigue por debajo de la carpeta.
                            let below = egui::Rect::from_min_max(
                                egui::pos2(cell.left(), top.bottom() - 2.0),
                                egui::pos2(row.cell(2).right(), cell.bottom()),
                            );
                            let mut job = text::highlighted(s, marks, &font, &strong, c.text_muted, kinds::mark(&c));
                            job.wrap = egui::text::TextWrapping::truncate_at_width(below.width());
                            let g = row.painter().layout_job(job);
                            row.painter().with_clip_rect(below).galley(below.min, g, c.text_muted);
                            row.describe(s);
                        }
                        None => row.text(COL_NAME, name),
                    }
                    let folder = short_folder(&r.path, &sources);
                    let f = row.cell(2);
                    let f = if snippet.is_some() { f.with_max_y(f.top() + line * 0.95) } else { f };
                    row.text_in(f, Align::Min, &folder, font.clone(), c.text_muted);
                    for (col, t) in [(COL_DATE, text::date(r.rec.mtime, now)), (COL_SIZE, text::size(r.rec.size))] {
                        row.text_muted_tabular(col, &t);
                    }
                },
            );
        if let Some((col, dir)) = out.sort {
            // Fecha y tamaño empiezan por lo más nuevo y lo más grande, que es lo que se busca.
            let up = dir == SortDir::Ascending;
            self.sort = match (col, up) {
                (COL_NAME, true) => Sort::Name,
                (COL_NAME, false) => Sort::NameDesc,
                (COL_DATE, true) => Sort::Oldest,
                (COL_DATE, false) => Sort::Newest,
                (_, true) => Sort::Smallest,
                (_, false) => Sort::Largest,
            };
        }
        self.after(ui, out.activated.is_some(), Some(out.response));
    }

    /// Abrir con doble clic y el menú contextual, iguales en las dos vistas. Va con los resultados
    /// fuera de `self`, así que el comando se ejecuta en el cuadro siguiente si los necesita.
    fn after(&mut self, ui: &Ui, open: bool, menu: Option<egui::Response>) {
        let mut cmd = open.then_some(Cmd::Open);
        if let Some(r) = menu {
            r.context_menu(|ui| {
                for c in [Cmd::Open, Cmd::Reveal, Cmd::CopyPath, Cmd::OnlyThisFolder] {
                    if icons::menu_item(ui, Some(c.icon()), c.label()).clicked() {
                        cmd = Some(c);
                        ui.close();
                    }
                }
            });
        }
        if let Some(c) = cmd {
            self.pending = Some(c);
            ui.ctx().request_repaint();
        }
    }

    fn preview_ui(&mut self, ui: &mut Ui) {
        let Some(row) = self.current().cloned() else {
            EmptyState::new(Icon::Eye, pick("Choose a file to see it here", "Elige un archivo para verlo aquí"))
                .show(ui);
            return;
        };
        let text = self.shown_text().unwrap_or_default().to_string();
        if let Some(c) = self.preview.show(ui, &row, &text, &self.core) {
            self.run(&ui.ctx().clone(), c);
        }
    }

    fn settings_ui(&mut self, ui: &mut Ui, status: &Status) -> bool {
        let mut page = std::mem::take(&mut self.settings);
        let close = page.show(ui, self, status);
        self.settings = page;
        close
    }

    fn confirm_ui(&mut self, ctx: &Context) {
        let Some(c) = &self.confirm else { return };
        let (title, body, yes) = match c {
            Confirm::Forget(p) => (
                pick("Forget this folder?", "¿Olvidar esta carpeta?"),
                format!(
                    "{}\n\n{}",
                    p.display(),
                    pick(
                        "Everything about it is deleted from the index. Your files are not touched.",
                        "Se borra del índice todo lo suyo. Tus archivos no se tocan."
                    )
                ),
                pick("Forget", "Olvidar"),
            ),
            Confirm::Wipe => (
                pick("Delete the whole index?", "¿Borrar todo el índice?"),
                pick(
                    "The text, thumbnails, folder list and preferences are deleted, along with their key. Your files are not touched.",
                    "Se borran el texto, las miniaturas, la lista de carpetas y las preferencias, junto con su llave. Tus archivos no se tocan.",
                )
                .to_string(),
                pick("Delete everything", "Borrar todo"),
            ),
        };
        let (mut accept, mut cancel) = (false, false);
        let r = egui::Modal::new(egui::Id::unique("confirmar")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(title);
            ui.add_space(6.0);
            ui.label(body);
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let danger = theme::colors(ui).danger;
                accept = ui.button(RichText::new(yes).color(danger)).clicked();
                cancel = ui.button(pick("Cancel", "Cancelar")).clicked();
            });
        });
        if accept {
            match self.confirm.take() {
                Some(Confirm::Forget(p)) => {
                    if self.under.as_ref().is_some_and(|u| u.starts_with(&p)) {
                        self.under = None;
                    }
                    self.core.engine.send(Command::Forget(p));
                }
                Some(Confirm::Wipe) => self.wipe = true,
                None => {}
            }
        } else if cancel || r.should_close() {
            self.confirm = None;
        }
    }
}

/// Renglón de la barra lateral con su cuenta en gris a la derecha.
fn side_row(
    ui: &mut Ui,
    icon: impl FnOnce(&egui::Painter, egui::Rect, egui::Color32, egui::Color32),
    label: &str,
    n: u64,
    on: bool,
) -> egui::Response {
    let c = theme::colors(ui);
    let d = theme::density(ui.ctx());
    let size = vec2(ui.available_width(), d.row_height().max(24.0));
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    let p = ui.painter();
    if on || r.hovered() {
        p.rect_filled(rect, 5.0, if on { c.selection } else { kinds::hover(&c) });
    }
    if r.has_focus() {
        p.rect_stroke(rect, 5.0, egui::Stroke::new(2.0, c.focus), egui::StrokeKind::Inside);
    }
    let side = d.icon_size();
    let at = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.center().y - side / 2.0), vec2(side, side));
    icon(p, at, if on { c.accent } else { c.text_muted }, c.accent);
    let font = theme::tabular_font(ui.ctx(), d.small_size());
    let g = p.layout_no_wrap(text::count(n), font, c.text_muted);
    let (left, right) = (at.right() + 8.0, rect.right() - 8.0 - g.size().x);
    p.galley(egui::pos2(right, rect.center().y - g.size().y / 2.0), g, c.text_muted);
    let mut job = egui::text::LayoutJob::simple_singleline(label.into(), theme::body_font(ui.ctx()), c.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - left - 8.0).max(0.0));
    let g = p.layout_job(job);
    p.galley(egui::pos2(left, rect.center().y - g.size().y / 2.0), g, c.text);
    let spoken = format!("{label} ({n})");
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &spoken));
    r
}

pub(crate) fn folder_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// La carpeta de un archivo, contada desde la que eligió el usuario: «Documentos › Acme › 2026».
fn short_folder(path: &str, sources: &[PathBuf]) -> String {
    let dir = Path::new(path).parent().unwrap_or(Path::new(""));
    let base = sources.iter().find(|s| dir.starts_with(s)).and_then(|s| s.parent());
    let rel = base.and_then(|b| dir.strip_prefix(b).ok()).unwrap_or(dir);
    rel.iter().map(|c| c.to_string_lossy()).collect::<Vec<_>>().join(" › ")
}

#[cfg(test)]
mod tests {
    use super::short_folder;

    #[cfg(unix)]
    #[test]
    fn carpetas_cortas() {
        let s = ["/home/ana/Documentos".into()];
        assert_eq!(short_folder("/home/ana/Documentos/Acme/2026/a.pdf", &s), "Documentos › Acme › 2026");
        assert_eq!(short_folder("/home/ana/Documentos/a.pdf", &s), "Documentos");
        assert_eq!(short_folder("/x/y/a.pdf", &s), "/ › x › y");
    }
}

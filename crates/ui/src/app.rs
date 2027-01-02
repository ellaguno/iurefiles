//! La ventana: búsqueda, filtros, resultados y vista previa.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui::{Align, Context, Key, KeyboardShortcut, Layout, Modifiers, PointerButton, RichText, Ui, vec2};
use iurefficient_ui::fonts::{self, FontChoice};
use iurefficient_ui::list::{Column, ListState, ListView, SortDir};
use iurefficient_ui::palette::CommandPalette;
use iurefficient_ui::split::{self, PaneKind};
use iurefficient_ui::window::{self, WindowChrome};
use iurefficient_ui::{
    Banner, Density, EmptyState, Icon, Lang, SearchField, Severity, ThemeMode, Toasts, icons, lang, pick,
    primary_button, system, theme,
};
use iurefiles_catalog::{Catalog, Suite};
use iurefiles_engine::mail::{self as post, Mail, Shelf as MailShelf};
use iurefiles_engine::meetings::{Homes, Meeting, Meetings};
use iurefiles_engine::organize::Order;
use iurefiles_engine::passes::ReadOptions;
use iurefiles_engine::suggest::Suggester;
use iurefiles_engine::{
    Answer, Ask, Command, Engine, Finder, Listing, Look, Options, Organizer, Pause, Phase, Previews, Row, SourceError,
    Status, Wake, Want,
};
use iurefiles_mcp::bridge::{self, Bridge};
use iurefiles_mcp::{Desk, Show};
use iurefiles_media::Launch;
use iurefiles_model::{FileRecord, Kind};
use iurefiles_ops::{Guard, Ops, Trash};
use iurefiles_store::{Marks, Search, Sort, Store};
use serde::{Deserialize, Serialize};

use crate::apps::Apps;
use crate::clip::Clip;
use crate::commands::{self, Cmd};
use crate::early::Early;
use crate::hints::{Hints, Told};
use crate::mail::{self, MailUi};
use crate::map::MapView;
use crate::meet::{self, Meet};
use crate::organize::{Shelf, paint_dots};
use crate::pane::{self, Rgb};
use crate::preview::Preview;
use crate::repeated::Copies;
use crate::settings::SettingsPage;
use crate::sidebar::Known;
use crate::thumbs::Thumbs;
use crate::work::{Dialog, buttons, modal};
use crate::{desktop, header, kinds, text};

/// Resultados que se listan; el total sí se cuenta completo.
const MAX_ROWS: usize = 2000;
/// Mientras se indexa, los resultados a la vista no se rehacen más seguido que esto.
const REFRESH: Duration = Duration::from_secs(2);
/// Cada cuánto se vuelve a mirar la carpeta abierta; menos seguido si está en la red.
const LOOK_AGAIN: Duration = Duration::from_secs(3);
const LOOK_AGAIN_REMOTE: Duration = Duration::from_secs(20);
/// Carpetas que se recuerdan para «Atrás».
const MAX_BACK: usize = 100;
const PREFS: &str = "interfaz";

/// El índice abierto y lo que trabaja sobre él.
pub struct Core {
    pub engine: Engine,
    finder: Finder,
    pub previews: Previews,
    pub mail: Mail,
    /// Busca y dibuja los anexos del correo, si hay algún buzón encendido.
    pub shelf: Option<MailShelf>,
    pub store: Arc<Store>,
    /// Cómo arrancar el reproductor.
    pub media: Launch,
    /// Lo único que cambia archivos.
    pub ops: Ops,
    pub org: Organizer,
    pub suggester: Suggester,
    /// Lo único que se conecta a internet, si el usuario lo enciende.
    pub catalog: Option<Catalog>,
    /// Contesta a los asistentes mientras tengan permiso.
    pub meetings: Meetings,
    bridge: Option<Bridge>,
    /// IureDesk está en este equipo: aunque no tenga permiso, se le contesta que no lo tiene.
    desk_here: bool,
    /// Lo que IureDesk pide mostrar aquí.
    pub(crate) shows: Receiver<Show>,
    show: Arc<dyn Fn(Show) + Send + Sync>,
    pub bridge_error: Option<String>,
    own: PathBuf,
}

/// Dónde están nuestras otras aplicaciones, si dejan algo que se pueda ver aquí.
#[derive(Default)]
pub struct Sisters {
    pub transcribe: Option<Homes>,
    pub desk: Option<post::Home>,
    pub suite: Option<Arc<dyn Suite>>,
}

impl Core {
    pub fn start(
        store: Store,
        own: &Path,
        read: ReadOptions,
        media: Launch,
        trash: Trash,
        sisters: Sisters,
        wake: Wake,
    ) -> std::io::Result<Self> {
        let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
        let ops = Ops::start(Guard { own: Some(own.to_path_buf()), home }, trash, Arc::clone(&wake))?;
        let store = Arc::new(store);
        let worker = read.worker.clone();
        let op = Options { read: read.clone(), own: own.to_path_buf(), watch: true };
        let desk_here = sisters.desk.as_ref().is_some_and(|d| d.data.exists());
        let (tx, shows) = channel();
        let (tx, wake2) = (std::sync::Mutex::new(tx), Arc::clone(&wake));
        let show = Arc::new(move |s| {
            let _ = tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(s);
            wake2();
        });
        let mut me = Self {
            org: Organizer::start(Arc::clone(&store), Arc::clone(&wake))?,
            suggester: Suggester::start(Arc::clone(&store), Arc::clone(&wake))?,
            catalog: sisters.suite.map(|s| Catalog::start(&store, s, Arc::clone(&wake))).transpose()?,
            meetings: Meetings::start(sisters.transcribe, Arc::clone(&store), Arc::clone(&wake))?,
            mail: Mail::start(sisters.desk, Arc::clone(&store), read.clone(), Arc::clone(&wake))?,
            shelf: None,
            bridge: None,
            desk_here,
            shows,
            show,
            bridge_error: None,
            own: own.to_path_buf(),
            engine: Engine::start(Arc::clone(&store), op, Arc::clone(&wake))?,
            finder: Finder::start(Arc::clone(&store), Arc::clone(&wake))?,
            previews: Previews::start(Arc::clone(&store), worker, wake)?,
            store,
            media,
            ops,
        };
        // Para saber desde el principio si hay reuniones.
        me.meetings.list("", true);
        bridge::clean(own);
        me.sync_bridge();
        Ok(me)
    }

    /// Quién busca en el texto de un archivo: los anexos del correo tienen su propio índice.
    pub fn finder(&self, rec: &FileRecord) -> &Finder {
        self.shelf.as_ref().filter(|_| post::is_mail(rec)).map_or(&self.finder, |s| &s.finder)
    }

    /// Abre o cierra el paso a los asistentes y a IureDesk. Cada pregunta mira además su permiso.
    pub fn sync_bridge(&mut self) {
        let config = self.engine.config();
        let on = config.assistants.on || config.desk || self.desk_here;
        if !on {
            self.bridge = None;
        } else if self.bridge.is_none() {
            let desk = Desk { on: self.engine.desk_allowed(), show: Arc::clone(&self.show) };
            let r = Bridge::start(&self.store, &self.own, self.engine.allowed(), desk);
            self.bridge_error = r.as_ref().err().map(ToString::to_string);
            self.bridge = r.ok();
        }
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
    /// Sin [`Early`] si es la primera vez: todavía no hay qué abrir.
    Opening(Receiver<Result<Core, Blocked>>, Option<Box<Early>>),
    Blocked(Blocked),
    Ready(Box<Main>),
}

pub struct FilesApp {
    host: Arc<dyn Host>,
    state: Option<State>,
    /// Búsqueda con la que se abre.
    initial: String,
    /// Botones y bordes de la ventana, si no los pone el sistema.
    chrome: Option<WindowChrome>,
}

impl FilesApp {
    pub fn new(host: Arc<dyn Host>, initial: String) -> Self {
        Self { host, state: None, initial, chrome: None }
    }

    /// La ventana se abrió sin la barra del sistema: su lugar lo ocupa la cabecera.
    pub fn with_chrome(mut self, chrome: WindowChrome) -> Self {
        self.chrome = Some(chrome);
        self
    }

    /// Se llama desde `eframe::App::raw_input_hook`.
    pub fn raw_input_hook(ctx: &Context, raw: &mut egui::RawInput) {
        window::release_after_os_drag(ctx, raw);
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
        let (host, ctx2, ctx) = (Arc::clone(&self.host), ctx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let c = ctx.clone();
            let _ = tx.send(work(&*host, Arc::new(move || c.request_repaint())));
            ctx.request_repaint();
        });
        let early = Store::exists(&self.host.index_dir())
            .then(|| Box::new(Early::new(&ctx2, Prefs::seen(&self.host.index_dir()), self.initial.clone())));
        State::Opening(rx, early)
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let state = match self.state.take() {
            Some(s) => s,
            None => {
                system::watch_system_theme(&ctx);
                // El tamaño del texto se elige en los ajustes; las teclas de zoom lo desharían.
                ctx.options_mut(|o| o.zoom_with_keyboard = false);
                fonts::install_choice(&ctx, &FontChoice::Bundled);
                theme::apply(&ctx, ThemeMode::System, Density::Compact);
                self.open(&ctx)
            }
        };
        theme::refresh(&ctx);
        if !matches!(state, State::Ready(_) | State::Opening(_, Some(_))) {
            // Aunque no haya índice, la ventana se tiene que poder mover y cerrar.
            header::show(ui, self.chrome.as_ref(), None, |_| {}, |_| {});
        }
        self.state = Some(match state {
            State::Opening(rx, early) => match rx.try_recv() {
                Ok(Ok(core)) => {
                    let text = std::mem::take(&mut self.initial);
                    let text = early.as_ref().map_or(text, |e| e.text().to_string());
                    let mut m = Main::new(&ctx, core, self.host.index_dir(), text, self.chrome.clone());
                    if let Some(e) = early {
                        e.hand_over(&mut m);
                    }
                    ctx.request_repaint();
                    State::Ready(Box::new(m))
                }
                Ok(Err(b)) => State::Blocked(b),
                Err(TryRecvError::Disconnected) => State::Blocked(Blocked::Other("se detuvo al abrir".into())),
                Err(TryRecvError::Empty) => {
                    if let Some(mut e) = early {
                        e.ui(ui, self.chrome.as_ref());
                        self.state = Some(State::Opening(rx, Some(e)));
                        self.frame(ui);
                        return;
                    }
                    split::center(ui, PaneKind::Content, |ui| {
                        EmptyState::new(Icon::Lock, pick("Opening your index…", "Abriendo tu índice…"))
                            .body(pick(
                                "Your system may ask you to unlock its keyring.",
                                "Quizá tu sistema te pida desbloquear su llavero.",
                            ))
                            .show(ui)
                    });
                    State::Opening(rx, None)
                }
            },
            State::Blocked(b) => self.blocked(ui, b),
            State::Ready(mut m) => {
                m.ui(ui);
                if m.wipe { self.wipe(&ctx, Some(m.core)) } else { State::Ready(m) }
            }
        });
        self.frame(ui);
    }

    fn frame(&self, ui: &mut Ui) {
        let native = match &self.state {
            Some(State::Ready(m)) => m.prefs.native_frame,
            Some(State::Opening(_, Some(e))) => e.native_frame(),
            _ => false,
        };
        if let Some(c) = self.chrome.as_ref().filter(|_| !native) {
            window::frame(ui, c, egui::Id::unique("iurefiles-marco"));
        }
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
    /// Cuánto ocupa cada archivo.
    Map,
}

/// Lado del icono en la lista. Desde el segundo caben miniaturas.
const LIST_ICONS: [f32; 5] = [18.0, 28.0, 40.0, 56.0, 80.0];
const GRID_ZOOM: usize = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: String,
    pub density: String,
    /// `es`, `en` o vacío: el del sistema.
    pub lang: String,
    pub view: View,
    /// Tamaño de los archivos en cada vista: índices de [`LIST_ICONS`] y [`crate::grid::SIDES`].
    pub list_zoom: usize,
    pub grid_zoom: usize,
    pub map_by_kind: bool,
    /// El mapa en capas, en lugar de mosaico.
    pub map_layers: bool,
    pub preview: bool,
    /// Como la escribe [`FontChoice::key`].
    pub font: String,
    pub text_pct: u32,
    pub crisp: bool,
    pub accent: Rgb,
    pub sidebar_color: Rgb,
    pub header_color: Rgb,
    pub list_color: Rgb,
    pub preview_color: Rgb,
    /// Con la barra de título del sistema.
    pub native_frame: bool,
    /// Secciones plegadas de la barra lateral.
    pub collapsed: Vec<String>,
    pub hidden: bool,
    pub volume: u8,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System.key().into(),
            density: Density::Compact.key().into(),
            lang: String::new(),
            view: View::List,
            list_zoom: 0,
            grid_zoom: GRID_ZOOM,
            map_by_kind: false,
            map_layers: false,
            preview: true,
            font: FontChoice::Bundled.key(),
            text_pct: 100,
            crisp: false,
            accent: None,
            sidebar_color: None,
            header_color: None,
            list_color: None,
            preview_color: None,
            native_frame: false,
            collapsed: Vec::new(),
            hidden: false,
            volume: 80,
        }
    }
}

/// Una copia de cómo se ve la ventana, junto al índice, para dibujarla así antes de
/// abrirlo. Solo lleva colores, letra y secciones; ninguna ruta.
fn look_file(index_dir: &Path) -> PathBuf {
    index_dir.join("apariencia.json")
}

impl Prefs {
    /// Las de la última vez.
    fn seen(index_dir: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(look_file(index_dir)).ok()?).ok()
    }

    /// `old`: lo que ya estaba puesto. Cambiar la letra cuesta; no se repite sin motivo.
    pub(crate) fn apply(&self, ctx: &Context, old: Option<&Prefs>) {
        if old.is_none_or(|o| o.font != self.font || o.crisp != self.crisp) {
            fonts::set_crisp_text(ctx, self.crisp);
            fonts::install_choice(ctx, &FontChoice::from_key(&self.font));
        }
        system::set_text_scale(ctx, self.text_pct.clamp(80, 150) as f32 / 100.0);
        theme::set_accent(ctx, self.accent.map(|[r, g, b]| egui::Color32::from_rgb(r, g, b)));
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
pub(crate) enum Page {
    Search,
    Settings,
}

/// Lo que hay en la lista: el resultado de una búsqueda, o el contenido de una carpeta (`look`).
struct Found {
    search: Search,
    look: Option<Look>,
    total: usize,
    /// Cuántos habría sin filtros.
    wide: usize,
    rows: Vec<Row>,
    took: Duration,
    /// El grupo de cada renglón, si son archivos repetidos.
    groups: Vec<usize>,
    /// La reunión de cada renglón, si son reuniones.
    talks: Vec<Meeting>,
    /// Por qué se sugiere cada renglón, si son sugerencias.
    told: Vec<Told>,
    /// Son anexos del correo.
    mail: bool,
}

pub(crate) enum Confirm {
    Forget(PathBuf),
    RemoveLabel(u64),
    Wipe,
}

/// Para qué se está eligiendo un archivo o una carpeta.
#[derive(Clone, Copy)]
pub(crate) enum Picking {
    Folder,
    Export,
    Import,
    /// El archivo que faltaba.
    Found(u64),
    /// Donde se guardan unos anexos.
    Mail,
}

pub(crate) struct Main {
    pub core: Core,
    pub prefs: Prefs,
    saved: Prefs,
    to_save: Arc<Mutex<Option<String>>>,
    pub index_dir: PathBuf,
    page: Page,
    pub text: String,
    /// Lo que se entendió de una búsqueda.
    pub understood: (String, iurefiles_store::Understood),
    pub map: MapView,
    pub kind: Option<Kind>,
    /// Solo lo que tenga esta etiqueta, cliente, proyecto o contacto.
    pub label: Option<u64>,
    pub shelf: Shelf,
    /// Con los archivos repetidos a la vista.
    pub repeated: Option<Copies>,
    pub hints: Hints,
    pub meet: Meet,
    pub mail: MailUi,
    /// La carpeta actual. Sin nada que buscar, se enseña lo que tiene en el disco.
    pub under: Option<PathBuf>,
    pub back: Vec<Option<PathBuf>>,
    pub fwd: Vec<Option<PathBuf>>,
    /// Rutas por elegir cuando aparezcan en la lista.
    pub select: Vec<String>,
    /// Si lo elegido desaparece, se elige lo que quede en su renglón.
    pub keep_place: Option<usize>,
    pub clip: Clip,
    pub dialog: Option<Dialog>,
    /// Quién recibe el teclado en la lista.
    list_id: Option<egui::Id>,
    /// Avisos con «Deshacer», y qué deshace cada uno.
    pub undo_toasts: HashMap<u64, u64>,
    /// Lo mismo, de sugerencias contestadas.
    pub hint_toasts: HashMap<u64, Vec<(PathBuf, u64)>>,
    /// Y de reglas recién creadas: su carpeta y su etiqueta.
    pub rule_toasts: HashMap<u64, (PathBuf, String)>,
    pub known: Known,
    chrome: Option<WindowChrome>,
    sort: Sort,
    /// Lo último que se pidió, con qué versión del índice y cuándo.
    asked: Option<(Search, u64, Instant)>,
    /// La carpeta que se está leyendo o ya se leyó, igual.
    pub looked: Option<(Look, u64, Instant)>,
    pub reading: Option<Receiver<Result<Listing, String>>>,
    found: Option<Found>,
    error: Option<String>,
    pub list: ListState,
    columns: Vec<Column>,
    /// Las de una carpeta: el tipo en lugar de la ruta.
    look_columns: Vec<Column>,
    meet_columns: Vec<Column>,
    mail_columns: Vec<Column>,
    snippets: HashMap<u64, Option<(String, Marks)>>,
    pub thumbs: Thumbs,
    apps: Apps,
    pub preview: Preview,
    palette: CommandPalette,
    pub toasts: Toasts,
    picking: Option<(Picking, Receiver<Option<PathBuf>>)>,
    pub confirm: Option<Confirm>,
    settings: SettingsPage,
    /// Los ajustes se abren en las cuentas.
    pub to_accounts: bool,
    /// O en el permiso de IureDesk.
    pub to_desk: bool,
    pub wipe: bool,
    pub focus_search: bool,
    /// Comando para el próximo cuadro.
    pending: Option<Cmd>,
    menu_on_dir: bool,
    /// Lo girado de la rueda con Ctrl que aún no llega a un paso.
    wheel: f32,
}

pub(crate) fn columns(look: bool) -> Vec<Column> {
    vec![
        Column::new("", 30.0).fixed().not_sortable(),
        Column::new(pick("Name", "Nombre"), 300.0).grow().min_width(160.0),
        Column::new(
            if look { pick("Type", "Tipo") } else { pick("Folder", "Carpeta") },
            if look { 120.0 } else { 170.0 },
        )
        .min_width(60.0)
        .not_sortable(),
        Column::new(pick("Modified", "Modificado"), 92.0).right().min_width(60.0),
        Column::new(pick("Size", "Tamaño"), 76.0).right().min_width(50.0),
    ]
}

const COL_NAME: usize = 1;
const COL_DATE: usize = 3;
const COL_SIZE: usize = 4;

impl Main {
    fn new(ctx: &Context, core: Core, index_dir: PathBuf, text: String, chrome: Option<WindowChrome>) -> Self {
        let prefs: Prefs =
            core.store.meta(PREFS).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        prefs.apply(ctx, None);
        if prefs.native_frame && chrome.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
        }
        if Prefs::seen(&index_dir).as_ref() != Some(&prefs)
            && let Ok(t) = serde_json::to_string(&prefs)
        {
            let _ = std::fs::write(look_file(&index_dir), t);
        }
        Self {
            settings: SettingsPage::new(&core.engine.config()),
            core,
            saved: prefs.clone(),
            prefs,
            to_save: Arc::default(),
            index_dir,
            page: Page::Search,
            text,
            understood: Default::default(),
            map: MapView::default(),
            kind: None,
            label: None,
            shelf: Shelf::default(),
            repeated: None,
            hints: Hints::default(),
            meet: Meet::default(),
            mail: MailUi::default(),
            under: None,
            back: Vec::new(),
            fwd: Vec::new(),
            select: Vec::new(),
            keep_place: None,
            clip: Clip::new(),
            dialog: None,
            list_id: None,
            undo_toasts: HashMap::new(),
            hint_toasts: HashMap::new(),
            rule_toasts: HashMap::new(),
            known: Known::new(),
            chrome,
            sort: Sort::Best,
            asked: None,
            looked: None,
            reading: None,
            found: None,
            error: None,
            list: ListState::default(),
            columns: columns(false),
            look_columns: columns(true),
            meet_columns: meet::columns(),
            mail_columns: mail::columns(),
            snippets: HashMap::new(),
            thumbs: Thumbs::default(),
            apps: Apps::default(),
            preview: Preview::default(),
            palette: CommandPalette::default(),
            toasts: Toasts::default(),
            picking: None,
            confirm: None,
            to_accounts: false,
            to_desk: false,
            wipe: false,
            focus_search: true,
            pending: None,
            menu_on_dir: false,
            wheel: 0.0,
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let status = self.core.engine.status();
        self.receive(&ctx);
        self.receive_work();
        self.receive_org();
        self.receive_repeated();
        self.receive_meetings();
        self.receive_mail(&ctx, &status);
        self.receive_desk(&ctx, &status);
        self.shelf.refresh(self.core.store.org());
        self.refresh_hints(&ctx, &status);
        let modal = self.confirm.is_some() || self.dialog.is_some() || self.palette.is_open();
        if !modal {
            self.shortcuts(&ctx);
        }
        if let Some(c) = self.pending.take() {
            self.run(&ctx, c);
        }
        self.dropped(&ctx);
        self.known.refresh(&ctx);
        let chrome = self.chrome.clone().filter(|_| !self.prefs.native_frame);
        let color = self.prefs.header_color;
        {
            // Los dos lados de la cabecera usan la ventana entera, uno después del otro.
            let me = std::cell::RefCell::new(&mut *self);
            header::show(
                ui,
                chrome.as_ref(),
                color,
                |ui| me.borrow_mut().buttons(ui),
                |ui| me.borrow_mut().search_field(ui, modal),
            );
        }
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
            Page::Search => {
                let p = &self.prefs;
                let (side, detail, list) = (p.sidebar_color, p.preview_color, p.list_color);
                let empty = status.sources.is_empty() && self.under.is_none();
                pane::left(ui, "filtros", (210.0, 150.0..=360.0), side, |ui| self.sidebar(ui, &status));
                // Primero la lista: en una ventana angosta, la vista previa espera a que quepa.
                let room = ui.available_width() - 300.0;
                if self.prefs.preview && !empty && room >= 240.0 {
                    pane::right(ui, "vista", (360.0, 240.0..=room.min(1100.0)), detail, |ui| self.preview_ui(ui));
                }
                pane::center(ui, PaneKind::Content, list, |ui| {
                    if empty {
                        self.welcome(ui);
                    } else {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let indexed = self.under.as_ref().is_some_and(|u| self.is_indexed(u, &status));
                        if self.repeated.is_some() {
                            self.repeated_bar(ui);
                        } else if self.hints.on {
                            self.hints_bar(ui);
                        } else if self.meet.on {
                            self.meetings_bar(ui, &status);
                        } else if self.mail.on {
                            self.mail_bar(ui);
                        } else {
                            self.path_bar(ui, indexed);
                        }
                        self.results(ui, &status);
                    }
                });
            }
        }
        self.search(&status, &ctx);
        self.palette.handle_shortcut(&ctx);
        let items = commands::palette_items(&ctx, self.current().is_some(), self.mail.on);
        if let Some(c) = self.palette.show(&ctx, &items).as_deref().and_then(Cmd::from_id) {
            self.run(&ctx, c);
        }
        self.focus_list(&ctx, modal);
        self.confirm_ui(&ctx);
        self.dialog_ui(&ctx);
        if let Some(t) = self.toasts.show(&ctx) {
            if let Some(op) = self.undo_toasts.remove(&t) {
                self.core.ops.undo(Some(op));
            } else if let Some(pairs) = self.hint_toasts.remove(&t) {
                self.unanswer(pairs);
            } else if let Some((folder, label)) = self.rule_toasts.remove(&t) {
                self.undo_rule(&folder, &label);
            }
        }
        if self.prefs != self.saved {
            self.prefs.apply(&ctx, Some(&self.saved));
            if self.prefs.lang != self.saved.lang {
                (self.columns, self.look_columns) = (columns(false), columns(true));
                (self.meet_columns, self.mail_columns) = (meet::columns(), mail::columns());
            }
            if self.prefs.native_frame != self.saved.native_frame {
                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(self.prefs.native_frame));
            }
            self.save_prefs();
            self.saved = self.prefs.clone();
            ctx.request_repaint();
        }
    }

    /// Si nada tiene el teclado, las flechas y Mayús son de la lista.
    fn focus_list(&self, ctx: &Context, modal: bool) {
        let free = !modal && self.page == Page::Search && ctx.memory(|m| m.focused().is_none());
        if let Some(id) = self.list_id.filter(|_| free && !ctx.any_popup_open()) {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    /// En otro hilo: el índice solo admite una escritura a la vez y puede estar indexando.
    fn save_prefs(&self) {
        let Ok(text) = serde_json::to_string(&self.prefs) else { return };
        let (last, store) = (Arc::clone(&self.to_save), Arc::clone(&self.core.store));
        let look = look_file(&self.index_dir);
        *last.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
        std::thread::spawn(move || {
            // Con el candado puesto, para que la última elección sea la última que se escribe.
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(text) = last.take() {
                let _ = std::fs::write(look, &text);
                let _ = store.set_meta(PREFS, &text);
            }
        });
    }

    /// Recoge lo que terminaron los hilos de fondo.
    fn receive(&mut self, ctx: &Context) {
        let found = |f: &Finder| f.answers.try_iter().collect::<Vec<_>>();
        let mut answers = found(&self.core.finder);
        answers.extend(self.core.shelf.iter().flat_map(|s| found(&s.finder)));
        for a in answers {
            let latest = |s: &Search| self.asked.as_ref().is_some_and(|(a, _, _)| a == s);
            match a {
                Answer::Found { search, total, wide, rows, took } if latest(&search) => {
                    self.found(Found {
                        search,
                        look: None,
                        total,
                        wide,
                        rows,
                        took,
                        groups: Vec::new(),
                        talks: Vec::new(),
                        told: Vec::new(),
                        mail: self.mail.on,
                    });
                }
                Answer::Failed { search, error } if latest(&search) => self.error = Some(error),
                Answer::Snippet { text, id, found } if self.shown_text() == Some(text.as_str()) => {
                    self.snippets.insert(id, found);
                }
                Answer::Body { text, id, mut body, mut marks, cut } => {
                    if let Some(l) = self.mail.letter(id) {
                        l.strip(&mut body, &mut marks);
                    }
                    self.preview.body(&text, id, body, marks, cut);
                }
                _ => {}
            }
        }
        let made = |p: &Previews| p.ready.try_iter().collect::<Vec<_>>();
        let mut ready = made(&self.core.previews);
        ready.extend(self.core.shelf.iter().flat_map(|s| made(&s.previews)));
        for r in ready {
            match r.want {
                Want::Thumb => self.thumbs.put(ctx, r.id, r.mtime, r.image),
                Want::Page { page, px } => self.preview.image(ctx, r.id, page, px, r.image),
                Want::View => self.preview.doc(r.id, r.view, r.photos, r.image.is_err()),
                Want::Blender => self.preview.drawn(ctx, r.id, r.image),
                Want::Text => self.preview.loose_text(r.id, r.text, r.image.is_err()),
            }
        }
        if let Some(rx) = &self.reading {
            match rx.try_recv() {
                Ok(r) => {
                    self.reading = None;
                    match r {
                        Ok(l) => self.listed(l),
                        Err(e) => {
                            self.error = Some(e);
                            self.found = None;
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => self.reading = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some((what, rx)) = &self.picking {
            match (rx.try_recv(), *what) {
                (Ok(None), _) | (Err(TryRecvError::Disconnected), _) => self.picking = None,
                (Ok(Some(p)), what) => {
                    self.picking = None;
                    match what {
                        Picking::Folder => self.add_folder(&p),
                        Picking::Export => self.core.org.send(Order::Export(p)),
                        Picking::Import => self.core.org.send(Order::Import(p)),
                        Picking::Mail => self.save_mail_to(p),
                        Picking::Found(file) => {
                            let path = p.to_string_lossy().into_owned();
                            self.core.org.send(Order::Found { file, path });
                        }
                    }
                }
                (Err(TryRecvError::Empty), _) => {}
            }
        }
    }

    pub(crate) fn listed(&mut self, l: Listing) {
        let search = Search { sort: l.look.sort, ..Search::default() };
        let total = l.rows.len();
        let (look, took) = (Some(l.look), Duration::ZERO);
        self.found(Found {
            search,
            look,
            total,
            wide: total,
            rows: l.rows,
            took,
            groups: Vec::new(),
            talks: Vec::new(),
            told: Vec::new(),
            mail: false,
        });
    }

    pub(crate) fn found_meetings(&mut self, text: String, talks: Vec<Meeting>) {
        let search = Search { text, limit: 0, ..Search::default() };
        let rows: Vec<Row> = talks.iter().map(|m| m.row.clone()).collect();
        let (total, took) = (rows.len(), Duration::ZERO);
        self.found(Found {
            search,
            look: None,
            total,
            wide: total,
            rows,
            took,
            groups: Vec::new(),
            talks,
            told: Vec::new(),
            mail: false,
        });
    }

    fn found(&mut self, f: Found) {
        let same = self.found.as_ref().is_some_and(|o| o.search == f.search && o.look == f.look);
        let made = !self.select.is_empty();
        self.error = None;
        let select = std::mem::take(&mut self.select);
        let ids = |f: &Found| f.rows.iter().map(|r| r.rec.id).collect::<Vec<_>>();
        if select.is_empty() && same && self.found.as_ref().is_some_and(|o| ids(o) == ids(&f)) {
            // Los mismos renglones: lo elegido se queda como está.
            self.snippets.retain(|_, s| s.is_some());
            self.found = Some(f);
            return;
        }
        // Por su ruta: el identificador cambia cuando un archivo entra al índice.
        let main = self.current().map(|r| r.path.clone());
        let mut keep: Vec<String> = if same { self.chosen_paths() } else { Vec::new() };
        if !select.is_empty() {
            keep = select;
        } else if let Some(m) = main {
            // El del cursor al final, para que siga siéndolo.
            keep.sort_by_key(|p| *p == m);
        }
        let mut at: Vec<usize> = if keep.len() == 1 {
            f.rows.iter().position(|r| r.path == keep[0]).into_iter().collect()
        } else {
            let place: HashMap<&str, usize> = f.rows.iter().enumerate().map(|(i, r)| (r.path.as_str(), i)).collect();
            keep.iter().filter_map(|p| place.get(p.as_str()).copied()).collect()
        };
        if let Some(i) = self.keep_place.take_if(|_| at.is_empty() && same) {
            at.extend(f.rows.len().checked_sub(1).map(|last| i.min(last)));
        }
        // Un fragmento sin nada se vuelve a pedir: quizá su contenido se acaba de leer.
        self.snippets.retain(|_, s| same && s.is_some());
        // También si antes no había nada: los resultados pueden llegar mientras se sigue indexando.
        let none = !same || self.list.selection.is_empty();
        let first = (none && !f.search.text.trim().is_empty()).then_some(0);
        // Al escribir, el primero queda listo para abrirse con Enter.
        at.extend(first.filter(|_| at.is_empty() && !f.rows.is_empty()));
        let key = |i: usize| f.rows.get(i).map_or(0, |r| r.rec.id);
        self.list.selection.clear();
        for (n, i) in at.iter().enumerate() {
            let mods = if n == 0 { Modifiers::NONE } else { Modifiers::COMMAND };
            self.list.selection.click(*i, mods, &key);
        }
        if !same || made {
            self.list.scroll_to(at.last().copied().unwrap_or(0));
        }
        self.found = Some(f);
    }

    pub fn is_indexed(&self, p: &Path, status: &Status) -> bool {
        status.sources.iter().any(|s| p.starts_with(&s.path))
    }

    /// Va a una carpeta; `None` es todo el índice.
    pub fn go(&mut self, to: Option<PathBuf>) {
        self.page = Page::Search;
        self.leave_lists();
        if to != self.under {
            let old = std::mem::replace(&mut self.under, to);
            self.back.push(old);
            if self.back.len() > MAX_BACK {
                self.back.remove(0);
            }
            self.fwd.clear();
        }
    }

    pub fn can_go_up(&self) -> bool {
        self.under.as_ref().is_some_and(|u| u.parent().is_some())
    }

    /// La carpeta que hay que leer del disco, si no se está buscando en el índice.
    fn look(&self, status: &Status) -> Option<Look> {
        let dir = self.under.clone()?;
        let searching = !self.text.trim().is_empty() || self.kind.is_some();
        if self.label.is_some() || searching && self.is_indexed(&dir, status) {
            return None;
        }
        Some(Look {
            remote: self.known.is_drive(&dir),
            dir,
            filter: self.text.clone(),
            kind: self.kind,
            sort: self.sort,
            hidden: self.prefs.hidden,
        })
    }

    fn read_folder(&mut self, want: Look, generation: u64, ctx: &Context) {
        let every = if want.remote { LOOK_AGAIN_REMOTE } else { LOOK_AGAIN };
        if let Some((look, seen, at)) = &self.looked
            && *look == want
        {
            let wait = if *seen == generation { every } else { REFRESH };
            let left = wait.saturating_sub(at.elapsed());
            if self.reading.is_some() || !left.is_zero() || !ctx.input(|i| i.focused) {
                ctx.request_repaint_after(left.max(Duration::from_millis(200)));
                return;
            }
        }
        self.looked = Some((want.clone(), generation, Instant::now()));
        let ctx = ctx.clone();
        let wake = Arc::new(move || ctx.request_repaint());
        self.reading = Some(iurefiles_engine::list(Some(Arc::clone(&self.core.store)), want, wake));
    }

    fn wanted(&self) -> Search {
        Search {
            text: self.text.clone(),
            kinds: self.kind.into_iter().collect(),
            under: self.under.as_ref().map(|u| u.to_string_lossy().into_owned()),
            sort: self.sort,
            limit: MAX_ROWS,
            label: self.label,
            within: None,
        }
    }

    /// Los repetidos son siempre una lista, aunque la vista elegida sea el mapa.
    pub(crate) fn on_map(&self) -> bool {
        self.prefs.view == View::Map && !self.on_list()
    }

    /// ¿Se ve una lista especial en lugar de los archivos?
    pub(crate) fn on_list(&self) -> bool {
        self.repeated.is_some() || self.meet.on || self.mail.on || self.hints.on
    }

    /// Pide la búsqueda si cambió lo que se quiere, o el índice.
    fn search(&mut self, status: &Status, ctx: &Context) {
        if self.kind.is_none() && self.label.is_none() && self.search_meetings(ctx) {
            (self.asked, self.looked, self.reading) = (None, None, None);
            return;
        }
        if self.mail.on && self.kind.is_none() && self.label.is_none() {
            (self.looked, self.reading) = (None, None);
            if self.core.shelf.is_some() && self.mail.now.on().next().is_some() {
                let want = self.mail.narrow(Search {
                    text: self.text.clone(),
                    sort: self.sort,
                    limit: MAX_ROWS,
                    ..Search::default()
                });
                self.ask(want, self.mail.now.rev, ctx);
            } else {
                (self.found, self.asked) = (None, None);
            }
            return;
        }
        // Buscar o filtrar algo es dejar de ver los repetidos.
        if !self.text.trim().is_empty() || self.kind.is_some() || self.label.is_some() {
            self.leave_lists();
        }
        if let Some(c) = &mut self.repeated {
            (self.asked, self.looked, self.reading) = (None, None, None);
            if std::mem::take(&mut c.changed) {
                let (rows, groups) = c.rows();
                let search = Search { text: String::new(), limit: 0, ..Search::default() };
                let total = rows.len();
                self.found(Found {
                    search,
                    look: None,
                    total,
                    wide: total,
                    rows,
                    took: Duration::ZERO,
                    groups,
                    talks: Vec::new(),
                    told: Vec::new(),
                    mail: false,
                });
            }
            return;
        }
        if self.hints.on {
            (self.asked, self.looked, self.reading) = (None, None, None);
            if std::mem::take(&mut self.hints.changed) {
                let (rows, groups, told) = self.list_hints();
                let search = Search { text: String::new(), limit: 0, ..Search::default() };
                let total = rows.len();
                self.found(Found {
                    search,
                    look: None,
                    total,
                    wide: total,
                    rows,
                    took: Duration::ZERO,
                    groups,
                    talks: Vec::new(),
                    told,
                    mail: false,
                });
            }
            return;
        }
        if self.on_map() {
            if self.page == Page::Search {
                let want = Search { sort: Sort::Best, ..self.wanted() };
                self.ask_map(want, status, ctx);
            }
            return;
        }
        if let Some(look) = self.look(status) {
            self.asked = None;
            self.read_folder(look, status.generation, ctx);
            return;
        }
        (self.looked, self.reading) = (None, None);
        let want = self.wanted();
        self.ask(want, status.generation.wrapping_add(self.core.store.org().rev()), ctx);
    }

    /// `generation`: cambia cuando el índice ya puede contestar otra cosa.
    fn ask(&mut self, want: Search, generation: u64, ctx: &Context) {
        if let Some((asked, seen, at)) = &self.asked
            && *asked == want
        {
            if *seen == generation {
                return;
            }
            let left = REFRESH.saturating_sub(at.elapsed());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
                return;
            }
        }
        self.asked = Some((want.clone(), generation, Instant::now()));
        let mail = self.core.shelf.as_ref().filter(|_| self.mail.on);
        mail.map_or(&self.core.finder, |s| &s.finder).ask(Ask::Find(want));
    }

    fn shown_text(&self) -> Option<&str> {
        self.found.as_ref().map(|f| f.search.text.as_str())
    }

    /// El archivo elegido.
    pub fn current(&self) -> Option<&Row> {
        if self.on_map() {
            return self.map.picked.as_ref();
        }
        let rows = &self.found.as_ref()?.rows;
        let s = &self.list.selection;
        // Entre varios, el último que se tocó.
        if let Some(r) = rows.get(s.cursor()?).filter(|r| s.is_selected(r.rec.id)) {
            return Some(r);
        }
        let key = s.keys().next()?;
        rows.iter().find(|r| r.rec.id == key)
    }

    /// Las rutas de todo lo elegido, en el orden de la lista.
    fn chosen_paths(&self) -> Vec<String> {
        if self.on_map() {
            return self.map.picked.iter().map(|r| r.path.clone()).collect();
        }
        let rows = self.found.iter().flat_map(|f| &f.rows);
        rows.filter(|r| self.list.selection.is_selected(r.rec.id)).map(|r| r.path.clone()).collect()
    }

    /// Los renglones elegidos de la lista.
    pub fn chosen_rows(&self) -> impl Iterator<Item = &Row> {
        self.found.iter().flat_map(|f| &f.rows).filter(|r| self.list.selection.is_selected(r.rec.id))
    }

    fn chosen_count(&self) -> usize {
        if self.on_map() { usize::from(self.map.picked.is_some()) } else { self.list.selection.len() }
    }

    /// Lo elegido, para hacer algo con ello. De una reunión, todos sus archivos.
    pub fn chosen(&self) -> Vec<PathBuf> {
        if let Some(f) = self.found.as_ref().filter(|f| !f.talks.is_empty()) {
            let on = |m: &&Meeting| self.list.selection.is_selected(m.row.rec.id);
            return f.talks.iter().filter(on).flat_map(|m| m.parts.all().cloned()).collect();
        }
        self.chosen_paths().into_iter().map(PathBuf::from).collect()
    }

    /// ¿Todo lo elegido son carpetas?
    pub fn chosen_dirs(&self) -> bool {
        if self.on_map() {
            return self.map.picked.as_ref().is_some_and(|r| r.dir);
        }
        let mut rows = self.chosen_rows().peekable();
        rows.peek().is_some() && rows.all(|r| r.dir)
    }

    /// El renglón de arriba de lo elegido.
    pub fn first_chosen(&self) -> Option<usize> {
        self.found.as_ref()?.rows.iter().position(|r| self.list.selection.is_selected(r.rec.id))
    }

    /// ¿Está a la vista en la lista?
    pub fn is_shown(&self, p: &Path) -> bool {
        self.found.iter().flat_map(|f| &f.rows).any(|r| Path::new(&r.path) == p)
    }

    pub fn on_settings(&self) -> bool {
        self.page == Page::Settings
    }

    /// Sale de los ajustes.
    pub(crate) fn in_settings(&self) -> bool {
        self.page == Page::Settings
    }

    pub fn show_results(&mut self) {
        self.page = Page::Search;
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
        let pressed = |b| ctx.input(|i| i.pointer.button_pressed(b));
        if pressed(PointerButton::Extra1) {
            self.run(ctx, Cmd::Back);
        }
        if pressed(PointerButton::Extra2) {
            self.run(ctx, Cmd::Forward);
        }
        if self.page == Page::Search
            && !ctx.text_edit_focused()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace))
        {
            self.run(ctx, Cmd::Up);
        }
        // egui ya le quitó el foco a la búsqueda. Esc quita primero lo buscado y luego el tipo.
        if self.page == Page::Search
            && !ctx.text_edit_focused()
            && !ctx.any_popup_open()
            && (self.kind.is_some() || self.label.is_some() || !self.text.is_empty())
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            if self.text.is_empty() {
                (self.kind, self.label) = (None, None);
            }
            self.text.clear();
            self.focus_search = true;
        }
        // En la búsqueda vacía no hay texto que cambiar: la tecla es para los archivos.
        let typing = self.page != Page::Search || ctx.text_edit_focused() && !self.text.is_empty();
        self.clip_keys(ctx, typing);
        // El «+» comparte tecla con el «=», y no siempre se pulsa Mayús.
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Equals)) {
            self.run(ctx, Cmd::ZoomIn);
        }
        for c in Cmd::ALL {
            if typing && c.is_text_key() {
                continue;
            }
            if c.shortcut().is_some_and(|s| ctx.input_mut(|i| i.consume_shortcut(&s))) {
                self.run(ctx, c);
            }
        }
    }

    pub fn run(&mut self, ctx: &Context, c: Cmd) {
        if self.mail.on && self.page == Page::Search && self.run_mail(ctx, c) {
            return;
        }
        let dir = self.current().is_some_and(|r| r.dir);
        let file = self.current().map(|r| PathBuf::from(&r.path));
        match (c, file) {
            (Cmd::Open, Some(p)) if dir => {
                self.text.clear();
                (self.kind, self.label) = (None, None);
                self.go(Some(p));
            }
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
                let all = self.chosen_paths();
                let one = all.len() < 2;
                ctx.copy_text(if one { p.to_string_lossy().into_owned() } else { all.join("\n") });
                let msg =
                    if one { pick("Path copied", "Ruta copiada") } else { pick("Paths copied", "Rutas copiadas") };
                self.toasts.push(Severity::Success, msg, None, 2.5);
            }
            (Cmd::OnlyThisFolder, Some(p)) => self.go(p.parent().map(Path::to_path_buf)),
            (Cmd::GoToFolder, Some(p)) => {
                self.text.clear();
                (self.kind, self.label) = (None, None);
                self.select = vec![p.to_string_lossy().into_owned()];
                if self.prefs.view == View::Map {
                    self.prefs.view = View::List;
                }
                self.go(p.parent().map(Path::to_path_buf));
            }
            (Cmd::Open | Cmd::Reveal | Cmd::CopyPath | Cmd::OnlyThisFolder | Cmd::GoToFolder, None) => {}
            (Cmd::NewFolder, _) => self.ask_new_folder(),
            (Cmd::Rename, _) => self.ask_rename(),
            (Cmd::Copy, _) => self.copy_chosen(ctx, false),
            (Cmd::Cut, _) => self.copy_chosen(ctx, true),
            (Cmd::Paste, _) => self.paste_from_menu(ctx),
            (Cmd::Trash, _) => self.trash_chosen(ctx),
            (Cmd::Undo, _) => self.core.ops.undo(None),
            (Cmd::SelectAll, _) => {
                if let Some(f) = &self.found {
                    self.list.selection.select_all(f.rows.len(), &|i| f.rows.get(i).map_or(0, |r| r.rec.id));
                }
            }
            (Cmd::Assign, _) => self.ask_assign(),
            (Cmd::NewLabel, _) => self.ask_new_label(),
            (Cmd::SaveSearch, _) => self.ask_save_search(),
            (Cmd::Repeated, _) => self.find_repeated(ctx),
            (Cmd::Hints, _) => self.show_hints(),
            (Cmd::Accounts, _) => self.show_accounts(ctx),
            (Cmd::Meetings, _) => self.show_meetings(),
            (Cmd::Mail, _) => self.show_mail(),
            (Cmd::SeeMail | Cmd::SaveTo, _) => {}
            (Cmd::Lost, _) => {
                if self.shelf.now.lost > 0 {
                    self.dialog = Some(Dialog::Lost);
                } else {
                    let msg = pick("Every linked file is in its place.", "Todo lo ligado está en su lugar.");
                    self.toasts.push(Severity::Success, msg, None, 3.0);
                }
            }
            (Cmd::Rules, _) => self.show_rules(ctx),
            (Cmd::ExportLinks, _) => self.pick(ctx, Picking::Export),
            (Cmd::ImportLinks, _) => self.pick(ctx, Picking::Import),
            (Cmd::IndexHere, p) => {
                if let Some(d) = p.filter(|_| dir).or_else(|| self.under.clone()) {
                    self.add_folder(&d);
                }
            }
            (Cmd::Back, _) => {
                if !self.leave_lists()
                    && let Some(p) = self.back.pop()
                {
                    self.page = Page::Search;
                    self.fwd.push(std::mem::replace(&mut self.under, p));
                }
            }
            (Cmd::Forward, _) => {
                if let Some(p) = self.fwd.pop() {
                    self.page = Page::Search;
                    self.back.push(std::mem::replace(&mut self.under, p));
                }
            }
            (Cmd::Up, _) => {
                if let Some(u) = self.under.clone().filter(|_| self.can_go_up()) {
                    self.select = vec![u.to_string_lossy().into_owned()];
                    self.go(u.parent().map(Path::to_path_buf));
                }
            }
            (Cmd::ToggleHidden, _) => self.prefs.hidden = !self.prefs.hidden,
            (Cmd::AddFolder, _) => self.pick_folder(ctx),
            (Cmd::Rescan, _) => {
                self.looked = None;
                self.core.engine.send(Command::Rescan);
            }
            (Cmd::TogglePause, _) => {
                let paused = self.core.engine.config().paused;
                self.core.engine.send(Command::Pause(!paused));
            }
            (Cmd::ViewList, _) => self.prefs.view = View::List,
            (Cmd::ViewGrid, _) => self.prefs.view = View::Grid,
            (Cmd::ViewMap, _) => {
                self.leave_lists();
                self.prefs.view = View::Map;
            }
            (Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ZoomReset, _) => {
                let p = &mut self.prefs;
                let (z, n, normal) = match p.view {
                    View::List => (&mut p.list_zoom, LIST_ICONS.len(), 0),
                    View::Grid => (&mut p.grid_zoom, crate::grid::SIDES.len(), GRID_ZOOM),
                    View::Map => return,
                };
                *z = match c {
                    Cmd::ZoomIn => (*z + 1).min(n - 1),
                    Cmd::ZoomOut => z.saturating_sub(1).min(n - 1),
                    _ => normal,
                };
            }
            (Cmd::TogglePreview, _) => self.prefs.preview = !self.prefs.preview,
            (Cmd::ClearFilters, _) => {
                self.text.clear();
                (self.kind, self.label) = (None, None);
                (self.sort, self.list.sort) = (Sort::Best, None);
                self.go(None);
                self.focus_search = true;
            }
            (Cmd::Settings, _) => {
                if let Some(c) = &self.core.catalog {
                    // Quizá otra app inició sesión mientras tanto.
                    c.send(iurefiles_catalog::Order::Look);
                }
                self.page =
                    if self.page == Page::Settings && !self.to_accounts { Page::Search } else { Page::Settings };
            }
        }
    }

    pub fn failed_open(&mut self, e: &std::io::Error) {
        let msg = if e.kind() == std::io::ErrorKind::NotFound {
            pick("The file is no longer there.", "El archivo ya no está ahí.").to_string()
        } else {
            format!("{} {e}", pick("It could not be opened:", "No se pudo abrir:"))
        };
        self.toasts.push(Severity::Error, msg, None, 6.0);
    }

    pub fn pick_folder(&mut self, ctx: &Context) {
        self.pick(ctx, Picking::Folder);
    }

    pub fn pick(&mut self, ctx: &Context, what: Picking) {
        if self.picking.is_none() {
            let rx = match what {
                Picking::Folder | Picking::Mail => desktop::pick_folder(ctx),
                Picking::Export => {
                    let name = pick("iurefiles-links", "iurefiles-vinculos");
                    let day = chrono::Local::now().format("%Y-%m-%d");
                    desktop::save_file(ctx, format!("{name}-{day}.json"))
                }
                Picking::Import => desktop::pick_file(ctx, Some("json")),
                Picking::Found(_) => desktop::pick_file(ctx, None),
            };
            self.picking = Some((what, rx));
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

    /// Los botones de la cabecera, de derecha a izquierda.
    fn buttons(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut run = None;
        let mut button = |ui: &mut Ui, c: Cmd, on: bool| {
            let r = kinds::cmd_button(ui, c);
            if on {
                let line = r.rect.shrink2(vec2(6.0, 0.0));
                ui.painter().hline(
                    line.x_range(),
                    r.rect.bottom() - 1.0,
                    egui::Stroke::new(2.0, theme::colors(ui).accent),
                );
            }
            if r.clicked() {
                run = Some(c);
            }
        };
        button(ui, Cmd::Settings, self.page == Page::Settings);
        crate::settings::quick_menu(ui, &mut self.prefs);
        button(ui, Cmd::TogglePreview, self.prefs.preview);
        ui.add_space(6.0);
        button(ui, Cmd::ViewMap, self.prefs.view == View::Map);
        button(ui, Cmd::ViewGrid, self.prefs.view == View::Grid);
        button(ui, Cmd::ViewList, self.prefs.view == View::List);
        if let Some(c) = run {
            self.run(&ctx, c);
        }
    }

    /// La búsqueda y, si cabe, el botón de la paleta de comandos.
    fn search_field(&mut self, ui: &mut Ui, modal: bool) {
        let ctx = ui.ctx().clone();
        let commands = ui.available_width() > 420.0;
        let id = ui.make_persistent_id(egui::Id::unique("buscar"));
        if std::mem::take(&mut self.focus_search) && !modal {
            ui.memory_mut(|m| m.request_focus(id));
        }
        // Con el cursor en el texto, las flechas y Enter son de los resultados.
        let mine = !modal && ui.memory(|m| m.has_focus(id));
        let [down, up, enter] = [Key::ArrowDown, Key::ArrowUp, Key::Enter]
            .map(|k| mine && ui.input_mut(|i| i.consume_key(Modifiers::NONE, k)));
        let hint = match &self.under {
            _ if self.meet.on => pick(
                "Search what was said, by whom, or in the minutes",
                "Busca lo que se dijo, quién estuvo o en las minutas",
            )
            .to_string(),
            _ if self.mail.on => {
                pick("Search by name, sender, subject or content", "Busca por nombre, remitente, asunto o contenido")
                    .to_string()
            }
            Some(u) => format!("{} {}", pick("Search in", "Buscar en"), self.place_label(u)),
            None => pick(
                "Search by name or content: contract type:pdf after:2026-01",
                "Busca por nombre o contenido: contrato tipo:pdf despues:2026-01",
            )
            .to_string(),
        };
        let field = SearchField::new(&mut self.text)
            .id_salt("buscar")
            .hint(hint)
            .desired_width(ui.available_width() - if commands { 130.0 } else { 0.0 })
            .shortcut(KeyboardShortcut::new(Modifiers::COMMAND, Key::F));
        let r = field.show(ui);
        // egui le quita el foco con Esc antes de que el campo alcance a vaciarse.
        if r.lost_focus() && !self.text.is_empty() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.text.clear();
            r.request_focus();
        }
        if commands {
            let keys = ctx.format_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::K));
            let b = egui::Button::new(pick("Commands", "Comandos"))
                .min_size(vec2(112.0, theme::density(&ctx).control_height()));
            if ui.add(b.shortcut_text(keys)).clicked() {
                self.palette.open();
            }
        }
        if down || up {
            self.move_by(if down { 1 } else { -1 });
        }
        if enter {
            // Al filtrar una carpeta no hay nada elegido: se abre lo primero.
            if self.list.selection.is_empty() {
                self.move_by(1);
            }
            self.run(&ctx, Cmd::Open);
        }
        if r.changed() {
            self.page = Page::Search;
        }
    }

    /// Cómo se le dice a una carpeta: «Inicio», el nombre de la unidad o el suyo.
    fn place_label(&self, p: &Path) -> String {
        self.known.root_of(p).filter(|(r, _)| r == p).map_or_else(|| folder_name(p), |(_, n)| n)
    }

    fn status_bar(&mut self, ui: &mut Ui, s: &Status) {
        let c = theme::colors(ui);
        let small = |t: String| RichText::new(t).font(theme::small_font(ui.ctx())).color(c.text_muted);
        let left = match (s.phase, s.paused) {
            _ if !s.ready => pick("Opening your index…", "Abriendo tu índice…").to_string(),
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
        let map = self
            .map
            .total()
            .filter(|_| self.on_map())
            .map(|(n, bytes)| small(format!("{} · {}", text::files(n), text::size(bytes))));
        let shown = self.found.as_ref().filter(|_| map.is_none() && self.page == Page::Search).map(|f| {
            if !f.groups.is_empty() {
                return small(text::files(f.total as u64));
            }
            if !f.talks.is_empty() {
                return small(Self::meetings_count(f.total));
            }
            if f.mail {
                return small(mail::count(f.total));
            }
            if f.look.is_some() {
                let dirs = f.rows.iter().filter(|r| r.dir).count();
                let n = (f.rows.len() - dirs) as u64;
                return small(text::contents(dirs as u64, n));
            }
            let n = text::count(f.total as u64);
            let what = if f.total == 1 { pick("result", "resultado") } else { pick("results", "resultados") };
            let some = if f.total > f.rows.len() {
                format!(" · {} {}", pick("showing", "se muestran"), text::count(f.rows.len() as u64))
            } else {
                String::new()
            };
            small(format!("{n} {what}{some} · {:.0} ms", f.took.as_secs_f64() * 1000.0))
        });
        let shown = map.filter(|_| self.page == Page::Search).or(shown);
        ui.horizontal(|ui| {
            let busy = self.progress_ui(ui);
            if !busy {
                ui.label(left);
            }
            if s.pending > 0 && !busy {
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
                if s.ready {
                    ui.label(total);
                }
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
                    "Your files stay where they are; they only change when you ask for it. The index is encrypted and does not leave this computer.",
                    "Tus archivos se quedan donde están; solo cambian cuando tú lo pides. El índice se guarda cifrado y no sale de este equipo.",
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

    fn results(&mut self, ui: &mut Ui, status: &Status) {
        let more =
            self.found.as_ref().filter(|f| f.search.text == self.text).map_or(0, |f| f.wide - f.total.min(f.wide));
        if !self.meet.on && !self.mail.on {
            self.filters(ui, if self.on_map() { 0 } else { more });
        }
        let error = if self.on_map() { &self.map.error } else { &self.error };
        if let Some(e) = error {
            egui::Frame::new().inner_margin(8.0).show(ui, |ui| Banner::new(Severity::Warning, e).show(ui));
        }
        if self.on_map() {
            self.map_ui(ui);
            return;
        }
        if self.repeated_empty(ui) || self.hints_empty(ui) || self.meetings_empty(ui) || self.mail_empty(ui) {
            return;
        }
        let Some(found) = self.found.take() else { return };
        if found.rows.is_empty() && found.look.is_some() && self.text.trim().is_empty() && self.kind.is_none() {
            let r =
                ui.interact(ui.available_rect_before_wrap(), egui::Id::unique("carpeta-vacia"), egui::Sense::click());
            let title = pick("This folder is empty", "Esta carpeta está vacía");
            let make = EmptyState::new(Icon::Folder, title).action(Cmd::NewFolder.label()).show(ui);
            self.found = Some(found);
            self.list.selection.clear();
            self.after(ui, false, Some(r));
            if make {
                self.pending = Some(Cmd::NewFolder);
            }
            return;
        }
        if found.rows.is_empty() {
            let reading = status.pending > 0 || status.phase == Phase::Scanning || !status.ready;
            let body = if reading {
                pick(
                    "Files are still being read; it may show up later.",
                    "Todavía se están leyendo archivos; puede aparecer después.",
                )
            } else {
                pick("Try fewer words or remove filters.", "Prueba con menos palabras o quita filtros.")
            };
            let hidden = found.wide > 0 && found.look.is_none();
            let (body, action) = if hidden {
                let n = text::count(found.wide as u64);
                (
                    format!(
                        "{} {n}.",
                        pick("Without the filters there are results:", "Sin los filtros sí hay resultados:")
                    ),
                    pick("Search everything", "Buscar en todo"),
                )
            } else {
                (body.into(), pick("Clear search and filters", "Quitar búsqueda y filtros"))
            };
            let mut e = EmptyState::new(Icon::Search, pick("Nothing found", "No se encontró nada")).body(&body);
            if !self.text.is_empty() || self.kind.is_some() || self.label.is_some() || self.mail.filtered() {
                e = e.action(action);
            }
            if e.show(ui) {
                if hidden && !self.mail.on {
                    self.search_everywhere()
                } else {
                    self.run(&ui.ctx().clone(), Cmd::ClearFilters)
                }
            }
            self.found = Some(found);
            return;
        }
        self.wheel_zoom(ui);
        // En miniaturas no se distinguirían los grupos ni las reuniones.
        let view = if found.groups.is_empty() && found.talks.is_empty() { self.prefs.view } else { View::List };
        match view {
            View::List | View::Map => self.list_ui(ui, &found),
            View::Grid => {
                let mail = self.core.shelf.as_ref().filter(|_| found.mail);
                let previews = mail.map_or(&self.core.previews, |s| &s.previews);
                let act = crate::grid::show(
                    ui,
                    self.prefs.grid_zoom,
                    &found.rows,
                    &mut self.list,
                    (&mut self.thumbs, previews),
                    &mut self.apps,
                    (&self.clip, &self.shelf.now, &self.mail),
                );
                self.note_dir(&found.rows);
                self.after(ui, act.open, act.menu);
            }
        }
        self.found = Some(found);
    }

    /// Ctrl y la rueda sobre los archivos, o pellizcar, los agranda o achica por pasos.
    fn wheel_zoom(&mut self, ui: &Ui) {
        if !ui.rect_contains_pointer(ui.max_rect()) {
            return;
        }
        let (turned, held) = ui.input(|i| {
            let one = |e: &egui::Event| match e {
                egui::Event::MouseWheel { unit, delta, modifiers, .. } if modifiers.command => match unit {
                    egui::MouseWheelUnit::Point => delta.y / 50.0,
                    // Un diente de la rueda es un paso; algunos ratones cuentan varias líneas.
                    _ => delta.y.clamp(-1.0, 1.0),
                },
                egui::Event::Zoom(z) => z.max(0.01).ln() * 5.0,
                _ => 0.0,
            };
            (i.events.iter().map(one).sum::<f32>(), i.modifiers.command)
        });
        self.wheel += turned;
        if self.wheel.abs() >= 0.99 {
            self.pending = Some(if self.wheel > 0.0 { Cmd::ZoomIn } else { Cmd::ZoomOut });
            self.wheel = 0.0;
        } else if turned == 0.0 && !held {
            self.wheel = 0.0;
        }
    }

    fn list_ui(&mut self, ui: &mut Ui, found: &Found) {
        let d = theme::density(ui.ctx());
        let searching = !found.search.text.trim().is_empty();
        let line = d.row_height();
        let talks = &found.talks;
        let row_h =
            if searching || !talks.is_empty() || !found.told.is_empty() || found.mail { line * 1.75 } else { line };
        let side = LIST_ICONS.get(self.prefs.list_zoom).copied().unwrap_or(18.0);
        let big = side > 20.0;
        let row_h = if big { row_h.max(side + 8.0) } else { row_h };
        let (font, strong) = (theme::small_font(ui.ctx()), theme::semibold_font(ui.ctx(), d.small_size()));
        let now = chrono::Local::now();
        let sources = self.core.engine.config().sources;
        let ctx = ui.ctx().clone();
        let looking = found.look.is_some();
        let columns = match (looking, talks.is_empty()) {
            _ if found.mail => &mut self.mail_columns,
            (true, _) => &mut self.look_columns,
            (_, true) => &mut self.columns,
            _ => &mut self.meet_columns,
        };
        if let Some(first) = columns.first_mut() {
            first.width = side + 12.0;
        }
        let shelf = self.core.shelf.as_ref().filter(|_| found.mail);
        let (finder, previews) = shelf.map_or((&self.core.finder, &self.core.previews), |s| (&s.finder, &s.previews));
        let (snippets, finder, apps, clip) = (&mut self.snippets, finder, &mut self.apps, &self.clip);
        let (thumbs, letters) = (&mut self.thumbs, &self.mail);
        let org = Arc::clone(&self.shelf.now);
        let pointer = ctx.pointer_hover_pos();
        let mut under = None;
        let rows = &found.rows;
        // El encabezado va aparte para que no crezca con los renglones.
        ui.spacing_mut().item_spacing.y = 0.0;
        let head_h = line.max(24.0);
        let (at, _) = ui.allocate_exact_size(vec2(ui.available_width(), head_h), egui::Sense::hover());
        let mut head = ui.new_child(egui::UiBuilder::new().max_rect(at));
        head.set_clip_rect(at.intersect(ui.clip_rect()));
        let mut titles = ListState::default();
        titles.sort = self.list.sort;
        let sorted = ListView::new("titulos", columns, 0)
            .row_height(head_h)
            .label(pick("Columns", "Columnas"))
            .show(&mut head, &mut titles, |_| 0, |_| {})
            .sort;
        self.list.sort = titles.sort;
        let out = ListView::new("resultados", columns, rows.len())
            .row_height(row_h)
            .header(false)
            .label(pick("Results", "Resultados"))
            .show(
                ui,
                &mut self.list,
                |i| rows.get(i).map_or(0, |r| r.rec.id),
                |row| {
                    let Some(r) = rows.get(row.index) else { return };
                    let c = *row.colors();
                    if found.groups.get(row.index).is_some_and(|g| g % 2 == 1) && !row.selected {
                        row.painter().rect_filled(row.rect, 0.0, theme::blend(c.surface, c.text.gamma_multiply(0.05)));
                    }
                    if pointer.is_some_and(|p| row.rect.contains(p)) {
                        under = Some((row.index, row.rect));
                    }
                    let at = kinds::centered(row.cell(0), side);
                    let thumb = if big { thumbs.get(&ctx, previews, r) } else { None };
                    let at = if thumb.is_none() && big { at.shrink(side * 0.12) } else { at };
                    if let Some(t) = thumb {
                        kinds::thumb(row.painter(), at, &t, &c);
                    } else if !kinds::app_icon(row.painter(), at, r, apps) {
                        kinds::paint_row(row.painter(), at, r, c.text_muted, c.accent);
                    }
                    let (talk, letter) = (talks.get(row.index), letters.letter(r.rec.id));
                    let name = talk.map_or(r.name(), |m| &m.title);
                    let cell = row.cell(COL_NAME);
                    let id = r.rec.id;
                    let told = talk.map(|m| match &m.hit {
                        Some((Some(at), s, marks)) => shift(&format!("{}  ", crate::talk::clock(*at)), s, marks),
                        Some((None, s, marks)) => (s.clone(), marks.clone()),
                        None => (meet::has(m), Marks::new()),
                    });
                    let subject = letter.map(|l| (l.subject.clone(), Marks::new()));
                    let hint = found.told.get(row.index);
                    let told = told.or_else(|| hint.map(|t| (t.text.clone(), t.marks.clone())));
                    let mark =
                        hint.map_or_else(|| kinds::mark(&c), |t| theme::blend(c.surface, t.ink.gamma_multiply(0.35)));
                    let snippet = if told.is_some() {
                        told.as_ref()
                    } else if searching {
                        let known = snippets.entry(id).or_insert_with(|| {
                            finder.ask(Ask::Snippet { text: found.search.text.clone(), id });
                            None
                        });
                        known.as_ref().or(subject.as_ref())
                    } else if subject.is_some() {
                        subject.as_ref()
                    } else {
                        None
                    };
                    match snippet {
                        Some((s, marks)) => {
                            let pad = ((row_h - line * 1.75) / 2.0).max(0.0);
                            let cell = cell.shrink2(egui::vec2(0.0, pad));
                            let top = cell.with_max_y(cell.top() + line * 0.95);
                            let used = paint_dots(row.painter(), top, &org, &r.path);
                            let top = top.with_max_x(top.right() - used);
                            row.text_in(top, Align::Min, name, theme::body_font(&ctx), c.text);
                            // El fragmento sigue por debajo de la carpeta.
                            let below = egui::Rect::from_min_max(
                                egui::pos2(cell.left(), top.bottom() - 2.0),
                                egui::pos2(row.cell(2).right(), cell.bottom()),
                            );
                            let mut job = text::highlighted(s, marks, &font, &strong, c.text_muted, mark);
                            job.wrap = egui::text::TextWrapping::truncate_at_width(below.width());
                            let g = row.painter().layout_job(job);
                            row.painter().with_clip_rect(below).galley(below.min, g, c.text_muted);
                            row.describe(s);
                        }
                        // Lo cortado se ve apagado hasta que se pega.
                        None => {
                            let used = paint_dots(row.painter(), cell, &org, &r.path);
                            let cell = cell.with_max_x(cell.right() - used);
                            let ink = if clip.is_cut(&r.path) { c.text_muted } else { c.text };
                            row.text_in(cell, Align::Min, name, theme::body_font(&ctx), ink);
                        }
                    }
                    let folder = match (looking, r.dir) {
                        _ if letter.is_some() => letter.map(mail::who).unwrap_or_default(),
                        _ if talk.is_some() => talk.map(|m| m.people.join(", ")).unwrap_or_default(),
                        (false, _) => short_folder(&r.path, &sources),
                        (true, true) => pick("Folder", "Carpeta").to_string(),
                        (true, false) => text::file_label(&r.rec),
                    };
                    let f = row.cell(2);
                    let f = if snippet.is_some() {
                        let pad = ((row_h - line * 1.75) / 2.0).max(0.0);
                        egui::Rect::from_min_size(f.min + egui::vec2(0.0, pad), egui::vec2(f.width(), line * 0.95))
                    } else {
                        f
                    };
                    row.text_in(f, Align::Min, &folder, font.clone(), c.text_muted);
                    let length = match talk {
                        Some(m) => m.secs.map(crate::media::clock).unwrap_or_default(),
                        None if r.dir => String::new(),
                        None => text::size(r.rec.size),
                    };
                    for (col, t) in [(COL_DATE, text::date(r.rec.mtime, now)), (COL_SIZE, length)] {
                        row.text_muted_tabular(col, &t);
                    }
                },
            );
        if let Some((i, rect)) = under.filter(|_| out.response.hovered())
            && let Some(r) = rows.get(i)
        {
            let id = out.response.id.with(("datos", r.rec.id));
            ui.interact(rect.intersect(out.response.rect), id, egui::Sense::hover()).on_hover_ui_at_pointer(|ui| {
                crate::details::tip(ui, r, &mut self.apps, &org, self.mail.letter(r.rec.id))
            });
        }
        if let Some((col, dir)) = sorted {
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
        if out.response.secondary_clicked() && out.context.is_none() {
            // En lo vacío, el menú es de la carpeta.
            self.list.selection.clear();
        }
        self.note_dir(rows);
        self.after(ui, out.activated.is_some(), Some(out.response));
    }

    /// El menú cambia si lo elegido es una carpeta.
    fn note_dir(&mut self, rows: &[Row]) {
        let s = &self.list.selection;
        let key = s.keys().next().filter(|_| s.len() == 1);
        self.menu_on_dir = key.is_some_and(|k| rows.iter().any(|r| r.rec.id == k && r.dir));
    }

    /// Abrir con doble clic y el menú contextual, iguales en las dos vistas. Va con los resultados
    /// fuera de `self`, así que el comando se ejecuta en el cuadro siguiente si los necesita.
    pub(crate) fn after(&mut self, ui: &Ui, open: bool, menu: Option<egui::Response>) {
        let mut cmd = open.then_some(Cmd::Open);
        self.list_id = menu.as_ref().map(|r| r.id);
        if let Some(r) = menu {
            if r.clicked() {
                // Lo que se elige a mano no lo cambia una operación que termina después.
                self.select.clear();
            }
            let looking = self.look(&self.core.engine.status()).is_some();
            let (dir, n, here) = (self.menu_on_dir && !self.on_map(), self.chosen_count(), self.under.is_some());
            let mail = self.mail.on;
            r.context_menu(|ui| {
                let of_mail: [&[Cmd]; 4] = [&[Cmd::Open, Cmd::SeeMail], &[Cmd::SaveTo], &[Cmd::SelectAll], &[]];
                let groups: [&[Cmd]; 4] = [
                    &[Cmd::Open, Cmd::Reveal, Cmd::GoToFolder, Cmd::OnlyThisFolder],
                    &[Cmd::Cut, Cmd::Copy, Cmd::Paste, Cmd::CopyPath],
                    &[Cmd::Assign, Cmd::Rename, Cmd::Trash],
                    &[Cmd::NewFolder, Cmd::SelectAll, Cmd::Undo, Cmd::IndexHere],
                ];
                let mut any = false;
                for g in if mail { of_mail } else { groups } {
                    let fits = |c: &Cmd| match c {
                        Cmd::GoToFolder | Cmd::OnlyThisFolder => n == 1 && !looking,
                        Cmd::Open | Cmd::Reveal | Cmd::Rename | Cmd::SeeMail => n == 1,
                        Cmd::Paste | Cmd::NewFolder => here,
                        Cmd::IndexHere => dir,
                        Cmd::SelectAll | Cmd::Undo => n == 0,
                        c => n > 0 || !c.needs_file(),
                    };
                    let mut first = true;
                    for c in g.iter().copied().filter(fits) {
                        if std::mem::take(&mut first) && any {
                            ui.separator();
                        }
                        any = true;
                        if kinds::menu_item(ui, c).clicked() {
                            cmd = Some(c);
                            ui.close();
                        }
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
        let n = self.chosen_count();
        if n > 1 {
            let rows = self.found.iter().flat_map(|f| &f.rows).filter(|r| self.list.selection.is_selected(r.rec.id));
            let (mut dirs, mut bytes) = (0u64, 0);
            for r in rows {
                dirs += u64::from(r.dir);
                bytes += r.rec.size;
            }
            // Lo que pesa una carpeta no se sabe sin recorrerla.
            let body = if dirs == 0 { text::size(bytes) } else { text::contents(dirs, n as u64 - dirs) };
            let title = format!("{} {}", text::count(n as u64), pick("selected", "elegidos"));
            EmptyState::new(Icon::Check, &title).body(&body).show(ui);
            return;
        }
        let Some(mut row) = self.current().cloned() else {
            EmptyState::new(Icon::Eye, pick("Choose a file to see it here", "Elige un archivo para verlo aquí"))
                .show(ui);
            return;
        };
        let text = self.shown_text().unwrap_or_default().to_string();
        let talks = self.found.iter().flat_map(|f| &f.talks);
        self.preview.meeting = talks.into_iter().find(|m| m.row.rec.id == row.rec.id).map(|m| m.title.clone());
        self.preview.note = self.mail_preview(&mut row);
        self.preview.hints = self.hints_of(&row.path);
        let (apps, volume) = (&mut self.apps, &mut self.prefs.volume);
        let cmd = self.preview.show(ui, &row, &text, &self.core, apps, volume);
        if let Some(c) = cmd {
            self.run(&ui.ctx().clone(), c);
        }
        if let Some((label, yes)) = self.preview.answer.take() {
            self.answer(vec![(PathBuf::from(&row.path), label)], yes);
        }
        if std::mem::take(&mut self.preview.again) {
            self.mail_again();
        }
        if let Some(who) = self.preview.only.take() {
            (self.mail.sender, self.mail.kind) = (Some(who), None);
            self.text.clear();
            self.select = self.chosen_paths();
        }
        if let Some(p) = self.preview.go.take() {
            self.text.clear();
            self.go(p.parent().map(Path::to_path_buf));
            self.select = vec![p.to_string_lossy().into_owned()];
        }
        if let Some(l) = self.preview.label.take()
            && self.label != Some(l)
        {
            self.text.clear();
            self.kind = None;
            self.go(None);
            self.label = Some(l);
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
                pick("Remove this folder?", "¿Quitar esta carpeta?"),
                format!(
                    "{}\n\n{}",
                    p.display(),
                    pick(
                        "Everything about it is deleted from the index. Your files are not touched.",
                        "Se borra del índice todo lo suyo. Tus archivos no se tocan."
                    )
                ),
                pick("Remove", "Quitar"),
            ),
            Confirm::RemoveLabel(id) => {
                let name = self.shelf.now.labels.get(id).map(|l| l.name.clone()).unwrap_or_default();
                let n = self.shelf.now.counts.get(id).copied().unwrap_or(0);
                (
                    pick("Delete it?", "¿Borrarla?"),
                    format!(
                        "«{name}» · {}\n\n{}",
                        text::files(n),
                        pick(
                            "It is removed from everything that has it. Your files are not touched.",
                            "Se quita de todo lo que la tiene. Tus archivos no se tocan."
                        )
                    ),
                    pick("Delete", "Borrar"),
                )
            }
            Confirm::Wipe => (
                pick("Delete the whole index?", "¿Borrar todo el índice?"),
                pick(
                    "The text, thumbnails, folder list, preferences, tags and links are deleted, along with their key. Tags and links cannot be rebuilt: export them first if you want to keep them. Your files are not touched.",
                    "Se borran el texto, las miniaturas, la lista de carpetas, las preferencias, las etiquetas y los vínculos, junto con su llave. Las etiquetas y los vínculos no se pueden rehacer: expórtalos antes si quieres conservarlos. Tus archivos no se tocan.",
                )
                .to_string(),
                pick("Delete everything", "Borrar todo"),
            ),
        };
        let (mut accept, mut cancel) = (false, false);
        let closed = modal(ctx, "confirmar", 380.0, |ui| {
            ui.heading(title);
            ui.add_space(6.0);
            ui.label(body);
            ui.add_space(12.0);
            buttons(ui, |ui| {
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
                Some(Confirm::RemoveLabel(id)) => self.core.org.send(Order::RemoveLabel(id)),
                Some(Confirm::Wipe) => self.wipe = true,
                None => {}
            }
        } else if cancel || closed {
            self.confirm = None;
        }
    }
}

/// Un fragmento con algo delante, y sus marcas en su nuevo lugar.
fn shift(lead: &str, s: &str, marks: &Marks) -> (String, Marks) {
    let n = lead.len();
    (format!("{lead}{s}"), marks.iter().map(|m| m.start + n..m.end + n).collect())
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

#[cfg(all(test, unix))]
mod tests {
    use super::short_folder;

    #[test]
    fn carpetas_cortas() {
        let s = ["/home/ana/Documentos".into()];
        assert_eq!(short_folder("/home/ana/Documentos/Acme/2026/a.pdf", &s), "Documentos › Acme › 2026");
        assert_eq!(short_folder("/home/ana/Documentos/a.pdf", &s), "Documentos");
        assert_eq!(short_folder("/x/y/a.pdf", &s), "/ › x › y");
    }
}

//! Los anexos del correo que IureDesk ya descargó, de los buzones que el usuario elija.
//!
//! Tienen su propio índice, cifrado igual, en una carpeta aparte: se buscan como cualquier archivo, pero
//! no se mezclan con los del disco, los asistentes no los ven y apagar un buzón borra lo suyo. Del
//! contenido solo se guarda el texto; cuando hace falta el archivo se le pide a IureDesk y queda en una
//! carpeta temporal que se borra al cerrar. Nunca se descarga correo para esto.
//!
//! Cada anexo tiene una ruta inventada: `/buzón/remitente/mensaje-número/nombre`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime};

use iurefiles_extract::pool::{self, Job};
use iurefiles_extract::{MAX_FILE, can_read};
use iurefiles_model::{FileRecord, Kind, Status};
use iurefiles_store::{Store, StoreKey};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub use crate::desk::{Fail, link};
use crate::passes::ReadOptions;
use crate::previews::Fetch;
use crate::{Finder, Previews, Wake, desk, outside, prints};

/// Los anexos llevan este bit en su identificador: así no se confunden con los archivos.
const MAIL: u64 = 1 << 62;
/// Dónde se guarda el permiso, en el índice principal.
const SAVING: &str = "guardar";
const ALLOWED: &str = "correo";
/// Dónde se guarda de quién es cada anexo, en el suyo.
const LETTERS: &str = "cartas";
const FOLDER: &str = "correo";

/// Con los anexos a la vista se mira si hay nuevos cada tanto; si no, casi nunca.
const SEEN_EVERY: Duration = Duration::from_secs(60);
const IDLE_EVERY: Duration = Duration::from_secs(600);
const MAX_ITEMS: usize = 200_000;
const MAX_PAGES: usize = 2_000;
/// Lo que se lee de una vez entre orden y orden.
const BATCH: usize = 16;
const BATCH_BYTES: u64 = 64 << 20;
/// Lo que ocupan las copias abiertas antes de tirar las más viejas.
const MAX_COPIES: u64 = 512 << 20;
const MAX_NAME: usize = 120;
const MAX_TEXT: usize = 300;

/// ¿Es un anexo del correo?
pub fn is_mail(rec: &FileRecord) -> bool {
    rec.id & MAIL != 0 && crate::is_indexed(rec)
}

/// La carpeta que contiene todo lo de un buzón, para buscar solo en él.
pub fn under(account: u64) -> String {
    format!("/{account}")
}

/// Lo que mandó alguien a un buzón.
pub fn under_sender(account: u64, address: &str) -> String {
    format!("/{account}/{}", clean(&address.to_lowercase()))
}

/// Dónde está todo.
pub struct Home {
    /// La carpeta del índice principal; el de los anexos va adentro.
    pub index: PathBuf,
    pub key: Option<StoreKey>,
    /// Donde IureDesk dice cómo hablarle.
    pub desk: PathBuf,
    /// Los datos de IureDesk: si existen, está instalado.
    pub data: PathBuf,
}

/// Borra el índice de los anexos, si lo hay. Se llama con todo cerrado.
pub fn destroy(index: &Path) -> Result<(), String> {
    let dir = index.join(FOLDER);
    let limit = Instant::now() + Duration::from_secs(5);
    while Store::exists(&dir) {
        match Store::destroy(&dir) {
            Ok(()) => break,
            // En Windows no se borra lo que otro hilo está terminando de cerrar.
            Err(_) if Instant::now() < limit => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

/// De qué mensaje es un anexo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Letter {
    pub account: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub subject: String,
    /// Lo mandó el usuario.
    #[serde(default)]
    pub sent: bool,
    /// Su `Message-ID`, para abrirlo.
    #[serde(default)]
    pub message: Option<String>,
}

impl Letter {
    /// Cómo se dice quién lo mandó.
    pub fn who(&self) -> &str {
        if self.name.is_empty() { &self.address } else { &self.name }
    }

    /// Quita del texto de un anexo lo que es del mensaje, y recorre lo marcado.
    pub fn strip(&self, body: &mut String, marks: &mut iurefiles_store::Marks) {
        let head = self.head();
        if !body.starts_with(&head) {
            return;
        }
        let n = head.len();
        body.drain(..n);
        marks.retain(|m| m.start >= n);
        marks.iter_mut().for_each(|m| *m = m.start - n..m.end - n);
    }

    /// Lo que se puede buscar del mensaje, antes del texto del anexo.
    fn head(&self) -> String {
        format!("{} <{}>\n{}\n\n", self.name, self.address, self.subject)
    }
}

/// Si es la copia de un anexo que se está guardando: su carpeta no le dice nada a nadie.
pub fn is_copy(path: &Path) -> bool {
    let up = |n: usize| path.ancestors().nth(n).and_then(Path::file_name).and_then(|n| n.to_str());
    up(2) == Some(SAVING) && up(3).is_some_and(|n| n.starts_with(outside::PREFIX))
}

/// Un buzón de IureDesk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mailbox {
    pub id: u64,
    pub name: String,
    pub email: String,
    /// El usuario lo encendió.
    #[serde(skip)]
    pub on: bool,
    #[serde(skip)]
    pub files: u64,
}

/// Cómo está todo ahora.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// Cambia con cada cosa nueva en la lista.
    pub rev: u64,
    pub installed: bool,
    /// Por qué no se puede preguntar a IureDesk.
    pub fail: Option<Fail>,
    /// Ya se preguntó al menos una vez.
    pub asked: bool,
    pub boxes: Vec<Mailbox>,
    pub letters: Arc<HashMap<u64, Letter>>,
    /// Quién ha mandado más, primero: su buzón, su dirección, su nombre y cuántos.
    pub senders: Arc<Vec<(u64, String, String, u64)>>,
    /// Los que faltan por leer.
    pub pending: u64,
}

impl State {
    pub fn on(&self) -> impl Iterator<Item = &Mailbox> {
        self.boxes.iter().filter(|b| b.on)
    }
}

/// Lo que busca y dibuja los anexos, mientras haya algún buzón encendido.
pub struct Shelf {
    pub finder: Finder,
    pub previews: Previews,
}

pub enum Said {
    /// `None`: ya no hay buzones encendidos.
    Shelf(Option<Box<Shelf>>),
    /// Una copia de solo lectura para verla aquí.
    Copy { id: u64, path: Result<PathBuf, Fail> },
    /// Una copia de solo lectura para abrirla.
    Open(Result<PathBuf, Fail>),
    /// Dónde más está lo mismo.
    Same { id: u64, paths: Vec<String> },
    /// Copias listas para llevarse a `into`, y cuántas faltaron y por qué.
    Save { files: Vec<PathBuf>, into: PathBuf, failed: Option<(usize, Fail)> },
    /// No se pudo mostrar el mensaje: su enlace.
    NotShown(String),
}

enum Order {
    Look,
    Allow(u64, bool),
}

enum Errand {
    Copy(u64, String, i64),
    Open(String, i64),
    Save(Vec<(String, i64)>, PathBuf),
    Show(String),
}

pub struct Mail {
    orders: Sender<Order>,
    errands: Sender<Errand>,
    /// Órdenes sin atender: lo que se está leyendo se deja para después.
    hurry: Arc<AtomicBool>,
    waiting: Arc<AtomicUsize>,
    quit: Arc<AtomicBool>,
    hold: Arc<AtomicBool>,
    seen: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
    desk: Option<Arc<Desk>>,
    pub said: Receiver<Said>,
}

impl Mail {
    /// Sin `home`, no hay de dónde: nunca dice nada.
    pub fn start(home: Option<Home>, main: Arc<Store>, read: ReadOptions, wake: Wake) -> std::io::Result<Self> {
        let ((orders, rx), (errands, erx), (tx, said)) = (channel(), channel(), channel());
        let mut me = Self {
            orders,
            errands,
            hurry: Arc::default(),
            waiting: Arc::default(),
            quit: Arc::default(),
            hold: Arc::default(),
            seen: Arc::default(),
            state: Arc::default(),
            desk: None,
            said,
        };
        let Some(home) = home else { return Ok(me) };
        let desk = Arc::new(Desk { at: home.desk.clone(), dir: Mutex::new(None) });
        me.desk = Some(Arc::clone(&desk));
        let (d, t, w, quit, weak) =
            (Arc::clone(&desk), tx.clone(), Arc::clone(&wake), Arc::clone(&me.quit), Arc::downgrade(&main));
        std::thread::Builder::new().name("anexos".into()).spawn(move || {
            outside::sweep();
            errands_for(&d, &erx, &t, &w, &weak, &quit);
        })?;
        let mut w = Worker {
            home,
            main,
            read,
            desk,
            tx,
            wake,
            hurry: Arc::clone(&me.hurry),
            waiting: Arc::clone(&me.waiting),
            quit: Arc::clone(&me.quit),
            hold: Arc::clone(&me.hold),
            seen: Arc::clone(&me.seen),
            state: Arc::clone(&me.state),
            allowed: Vec::new(),
            open: None,
            stuck: false,
        };
        std::thread::Builder::new().name("correo".into()).spawn(move || w.run(&rx))?;
        Ok(me)
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn order(&self, o: Order) {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        self.hurry.store(true, Ordering::SeqCst);
        let _ = self.orders.send(o);
    }

    /// Mira ahora si hay algo nuevo.
    pub fn look(&self) {
        self.order(Order::Look);
    }

    /// Enciende o apaga un buzón. Apagarlo borra lo suyo.
    pub fn allow(&self, account: u64, on: bool) {
        self.order(Order::Allow(account, on));
    }

    /// Con los anexos a la vista se mira más seguido.
    pub fn seen(&self, on: bool) {
        self.seen.store(on, Ordering::Relaxed);
    }

    /// La lectura está en pausa.
    pub fn hold(&self, on: bool) {
        self.hold.store(on, Ordering::Relaxed);
    }

    pub fn copy(&self, rec: &FileRecord, path: &str) {
        let _ = self.errands.send(Errand::Copy(rec.id, path.into(), rec.mtime));
    }

    pub fn open(&self, rec: &FileRecord, path: &str) {
        let _ = self.errands.send(Errand::Open(path.into(), rec.mtime));
    }

    /// Prepara copias para guardarlas en `into`; quien las pone ahí es otro.
    pub fn save(&self, files: Vec<(String, i64)>, into: PathBuf) {
        let _ = self.errands.send(Errand::Save(files, into));
    }

    /// Muestra un mensaje en la ventana de IureDesk.
    pub fn show(&self, message: &str) {
        let _ = self.errands.send(Errand::Show(link(message)));
    }
}

impl Drop for Mail {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::SeqCst);
        self.hurry.store(true, Ordering::SeqCst);
        // Aquí y no en su hilo: el programa puede terminar antes. Si está ocupada, la borra el próximo.
        if let Some(mut d) = self.desk.as_ref().and_then(|d| d.dir.try_lock().ok()) {
            d.take();
        }
    }
}

/// Un nombre ajeno, listo para ser el de un archivo en cualquier sistema.
fn clean(name: &str) -> String {
    // Los que cambian el sentido de la escritura sirven para disfrazar la extensión.
    let hides = |c: char| {
        c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let plain: String =
        name.chars().filter(|c| !hides(*c)).map(|c| if r#"/\<>:"|?*"#.contains(c) { '_' } else { c }).collect();
    let plain = plain.trim().trim_end_matches(['.', ' ']);
    let n = plain.chars().count();
    let short: String = match plain.rsplit_once('.') {
        // Se acorta el nombre, no la extensión.
        Some((stem, ext)) if n > MAX_NAME && ext.chars().count() < 12 => {
            format!("{}.{ext}", stem.chars().take(MAX_NAME - 12).collect::<String>())
        }
        _ => plain.chars().take(MAX_NAME).collect(),
    };
    if short.is_empty() { "_".into() } else { short }
}

fn text(s: Option<String>) -> String {
    s.unwrap_or_default().chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect::<String>().trim().to_string()
}

/// El mensaje y el número que dice una ruta.
fn place(path: &str) -> Option<(u64, u64, &str)> {
    let mut p = path.split('/').skip(3);
    let (msg, n) = p.next()?.split_once('-')?;
    Some((msg.parse().ok()?, n.parse().ok()?, p.next()?))
}

/// Las copias que se le piden a IureDesk, en una carpeta que se borra al cerrar.
struct Desk {
    at: PathBuf,
    dir: Mutex<Option<outside::Temp>>,
}

impl Desk {
    fn export(&self, message: u64, n: u64, to: &Path) -> Result<(), Fail> {
        let args = json!({"que": "anexo", "mensaje": message, "numero": n, "archivo": to});
        desk::call::<serde::de::IgnoredAny>(&self.at, "exportar", args).map(|_| ())
    }

    /// Una copia de `path`. Con `keep`, de solo lectura, y se reutiliza mientras siga ahí.
    fn copy(&self, path: &str, mtime: i64, keep: bool) -> Result<PathBuf, Fail> {
        let other = |e: std::io::Error| Fail::Other(e.to_string());
        let (msg, n, name) = place(path).ok_or_else(|| Fail::Other("ruta".into()))?;
        // De una en una: dos veces la misma se estorbarían.
        let mut root = self.dir.lock().unwrap_or_else(PoisonError::into_inner);
        let root = match &mut *root {
            Some(d) => d.path().to_path_buf(),
            none => none.insert(outside::temp().map_err(Fail::Other)?).path().to_path_buf(),
        };
        let root = root.join(if keep { "ver" } else { SAVING });
        let dir = root.join(format!("{msg}-{n}"));
        let to = dir.join(name);
        if keep && to.is_file() {
            return Ok(to);
        }
        make_room(&root, MAX_COPIES);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(other)?;
        self.export(msg, n, &to)?;
        // La fecha del mensaje dice más que la de hoy.
        if let Some(t) = u64::try_from(mtime).ok().map(|ms| SystemTime::UNIX_EPOCH + Duration::from_millis(ms)) {
            let _ = std::fs::File::options().write(true).open(&to).and_then(|f| f.set_modified(t));
        }
        from_outside(&to);
        if keep && let Ok(m) = std::fs::metadata(&to) {
            let mut p = m.permissions();
            p.set_readonly(true);
            let _ = std::fs::set_permissions(&to, p);
        }
        Ok(to)
    }

    fn fetch(self: &Arc<Self>) -> Fetch {
        let me = Arc::clone(self);
        Arc::new(move |path, mtime| me.copy(path, mtime, true).map_err(|e| e.to_string()))
    }
}

/// Windows avisa antes de abrir lo que llegó de internet, si lleva esta marca.
fn from_outside(p: &Path) {
    if cfg!(windows) {
        let mut at = p.as_os_str().to_os_string();
        at.push(":Zone.Identifier");
        let _ = std::fs::write(at, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

/// Tira las copias más viejas hasta que lo que queda quepa en la mitad de `max`.
fn make_room(root: &Path, max: u64) {
    let mut all: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let size = std::fs::read_dir(e.path()).ok()?.flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len());
            Some((e.metadata().ok()?.modified().ok()?, size.sum(), e.path()))
        })
        .collect();
    let mut total: u64 = all.iter().map(|(_, s, _)| s).sum();
    if total <= max {
        return;
    }
    all.sort();
    for (_, size, dir) in all {
        if total <= max / 2 {
            break;
        }
        let _ = std::fs::remove_dir_all(dir);
        total = total.saturating_sub(size);
    }
}

/// Lo que se hace con un anexo, en su propio hilo: no espera a que termine de leerse el resto.
fn errands_for(
    desk: &Desk,
    rx: &Receiver<Errand>,
    tx: &Sender<Said>,
    wake: &Wake,
    main: &Weak<Store>,
    quit: &AtomicBool,
) {
    let say = |s| {
        let _ = tx.send(s);
        wake();
    };
    while let Ok(first) = rx.recv() {
        // De varias para ver, solo importa la última.
        let mut all = vec![first];
        all.extend(rx.try_iter());
        let last = all.iter().rposition(|e| matches!(e, Errand::Copy(..)));
        for (i, e) in all.into_iter().enumerate() {
            if quit.load(Ordering::SeqCst) {
                return;
            }
            match e {
                Errand::Copy(..) if Some(i) != last => {}
                Errand::Copy(id, path, mtime) => {
                    let path = desk.copy(&path, mtime, true);
                    let file = path.as_ref().ok().cloned();
                    say(Said::Copy { id, path });
                    if let (Some(f), Some(s)) = (file, main.upgrade()) {
                        let paths = prints::same(&s, &f, quit);
                        if !paths.is_empty() {
                            say(Said::Same { id, paths });
                        }
                    }
                }
                Errand::Open(path, mtime) => say(Said::Open(desk.copy(&path, mtime, true))),
                Errand::Save(list, into) => {
                    let (mut files, mut failed) = (Vec::new(), None);
                    for (path, mtime) in list {
                        match desk.copy(&path, mtime, false) {
                            Ok(f) => files.push(f),
                            Err(e) => failed = Some((failed.map_or(1, |(n, _)| n + 1), e)),
                        }
                    }
                    say(Said::Save { files, into, failed });
                }
                Errand::Show(link) => {
                    if desk::open(&desk.at, &link).is_err() {
                        say(Said::NotShown(link));
                    }
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct Boxes {
    buzones: Vec<BoxItem>,
}

#[derive(Deserialize)]
struct BoxItem {
    id: u64,
    nombre: Option<String>,
    correo: Option<String>,
}

#[derive(Deserialize)]
struct Page {
    anexos: Vec<Item>,
    siguiente: Option<u64>,
}

#[derive(Deserialize)]
struct Item {
    mensaje: u64,
    numero: u64,
    cuenta: u64,
    nombre: String,
    bytes: u64,
    fecha: i64,
    de: Option<String>,
    correo: Option<String>,
    asunto: Option<String>,
    #[serde(default)]
    enviado: bool,
    id: Option<String>,
}

impl Item {
    fn split(self) -> (String, FileRecord, Letter) {
        let address = text(self.correo).to_lowercase();
        let name = clean(&self.nombre);
        let path = format!("{}/{}-{}/{name}", under_sender(self.cuenta, &address), self.mensaje, self.numero);
        let ext = iurefiles_scan::ext_of(Path::new(&name));
        let reads = can_read(&ext) && self.bytes > 0;
        let rec = FileRecord {
            id: 0,
            size: self.bytes,
            mtime: self.fecha.saturating_mul(1000),
            kind: Kind::of_ext(&ext),
            status: match reads {
                false => Status::SoloNombre,
                true if self.bytes > MAX_FILE => Status::MuyGrande,
                true => Status::Pendiente,
            },
            ext,
            chars: 0,
            truncated: false,
            ms: 0,
            error: None,
            scan: false,
            ocr: false,
            remote: false,
        };
        let letter = Letter {
            account: self.cuenta,
            name: text(self.de),
            address,
            subject: text(self.asunto),
            sent: self.enviado,
            message: self.id.filter(|i| !i.trim().is_empty() && i.len() < 998),
        };
        (path, rec, letter)
    }
}

/// El índice de los anexos, abierto.
struct Open {
    store: Arc<Store>,
    files: HashMap<String, FileRecord>,
    letters: HashMap<u64, Letter>,
    next: u64,
}

type Res<T> = Result<T, Fail>;

fn err(e: impl std::fmt::Display) -> Fail {
    Fail::Other(e.to_string())
}

struct Worker {
    home: Home,
    main: Arc<Store>,
    read: ReadOptions,
    desk: Arc<Desk>,
    tx: Sender<Said>,
    wake: Wake,
    hurry: Arc<AtomicBool>,
    waiting: Arc<AtomicUsize>,
    quit: Arc<AtomicBool>,
    hold: Arc<AtomicBool>,
    seen: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
    /// Los buzones con permiso.
    allowed: Vec<Mailbox>,
    open: Option<Open>,
    /// IureDesk no contestó mientras se leía: se espera al próximo repaso.
    stuck: bool,
}

impl Worker {
    fn run(&mut self, rx: &Receiver<Order>) {
        self.allowed =
            self.main.meta(ALLOWED).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let r = self.prepare();
        self.note(r);
        self.publish(true);
        let mut last = None;
        loop {
            if self.quit.load(Ordering::SeqCst) {
                return;
            }
            let every = if self.seen.load(Ordering::Relaxed) { SEEN_EVERY } else { IDLE_EVERY };
            let due = last.is_none_or(|t: Instant| t.elapsed() >= every);
            let reading = !self.stuck && !self.hold.load(Ordering::Relaxed) && self.pending() > 0;
            let wait = if due || reading { Duration::ZERO } else { Duration::from_secs(1) };
            match rx.recv_timeout(wait) {
                Ok(o) => {
                    // La última orden apaga la prisa.
                    if self.waiting.fetch_sub(1, Ordering::SeqCst) == 1 && !self.quit.load(Ordering::SeqCst) {
                        self.hurry.store(false, Ordering::SeqCst);
                    }
                    match o {
                        Order::Look => last = None,
                        Order::Allow(id, on) => {
                            let r = self.allow(id, on);
                            self.note(r);
                            last = None;
                            self.publish(true);
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) if due => {
                    self.refresh();
                    last = Some(Instant::now());
                }
                Err(RecvTimeoutError::Timeout) if reading => {
                    let r = self.read_some();
                    self.stuck = r.is_err();
                    self.publish(true);
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// El índice es rehacible: si algo suyo falla, se dice y se sigue.
    fn note(&self, r: Res<()>) {
        if let Err(e) = r {
            self.state.lock().unwrap_or_else(PoisonError::into_inner).fail = Some(e);
        }
    }

    fn pending(&self) -> u64 {
        let all = self.open.iter().flat_map(|o| o.files.values());
        all.filter(|r| r.status == Status::Pendiente).count() as u64
    }

    fn dir(&self) -> PathBuf {
        self.home.index.join(FOLDER)
    }

    /// Abre el índice si hay algún buzón encendido, y quita de él lo que ya no tiene permiso.
    fn prepare(&mut self) -> Res<()> {
        if self.allowed.is_empty() {
            return self.close();
        }
        if self.open.is_none() {
            let (dir, key) = (self.dir(), self.home.key.as_ref());
            let store = Store::create(&dir, key).or_else(|_| {
                // De otra versión o a medias: se rehace.
                Store::destroy(&dir)?;
                Store::create(&dir, key)
            });
            let store = Arc::new(store.map_err(err)?);
            let mut letters: HashMap<u64, Letter> =
                store.meta(LETTERS).map_err(err)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
            let files = store.files().map_err(err)?;
            let ids: HashSet<u64> = files.values().map(|r| r.id).collect();
            letters.retain(|id, _| ids.contains(id));
            let next = ids.into_iter().max().map_or(MAIL, |n| n + 1);
            let shelf = Shelf {
                finder: Finder::start(Arc::clone(&store), Arc::clone(&self.wake)).map_err(err)?,
                previews: Previews::with(
                    Arc::clone(&store),
                    self.read.worker.clone(),
                    Some(self.desk.fetch()),
                    Arc::clone(&self.wake),
                )
                .map_err(err)?,
            };
            self.open = Some(Open { store, files, letters, next });
            let _ = self.tx.send(Said::Shelf(Some(Box::new(shelf))));
            (self.wake)();
        }
        let ok: HashSet<u64> = self.allowed.iter().map(|b| b.id).collect();
        let Some(o) = &mut self.open else { return Ok(()) };
        let keep = |id: &u64| o.letters.get(id).is_some_and(|l| ok.contains(&l.account));
        let gone: Vec<String> = o.files.iter().filter(|(_, r)| !keep(&r.id)).map(|(p, _)| p.clone()).collect();
        if gone.is_empty() {
            return Ok(());
        }
        let mut w = o.store.writer().map_err(err)?;
        for p in gone {
            if let Some(r) = o.files.remove(&p) {
                w.remove(r.id);
            }
        }
        // Que tampoco quede su texto en el disco.
        w.purge().map_err(err)?;
        o.letters.retain(|_, l| ok.contains(&l.account));
        o.save_letters()
    }

    /// Cierra y borra el índice.
    fn close(&mut self) -> Res<()> {
        if let Some(o) = self.open.take() {
            let _ = self.tx.send(Said::Shelf(None));
            (self.wake)();
            let left = Arc::downgrade(&o.store);
            drop(o);
            let limit = Instant::now() + Duration::from_secs(10);
            while left.strong_count() > 0 && Instant::now() < limit && !self.quit.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        destroy(&self.home.index).map_err(Fail::Other)
    }

    fn allow(&mut self, id: u64, on: bool) -> Res<()> {
        self.allowed.retain(|b| b.id != id);
        if on
            && let Some(b) = self.state.lock().unwrap_or_else(PoisonError::into_inner).boxes.iter().find(|b| b.id == id)
        {
            self.allowed.push(b.clone());
        }
        self.save_allowed()?;
        self.prepare()
    }

    fn save_allowed(&self) -> Res<()> {
        self.main.set_meta(ALLOWED, &serde_json::to_string(&self.allowed).map_err(err)?).map_err(err)
    }

    /// Pregunta qué buzones y qué anexos hay.
    fn refresh(&mut self) {
        let boxes = desk::call::<Boxes>(&self.home.desk, "buzones", json!({}));
        let (fail, boxes) = match boxes {
            Ok(b) => (None, Some(b.buzones)),
            Err(e) => (Some(e), None),
        };
        self.stuck = fail.is_some();
        {
            let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            s.fail = fail;
            s.asked = true;
            s.installed = boxes.is_some() || s.fail == Some(Fail::Old) || self.home.data.exists();
            if let Some(all) = boxes {
                // Con lo que ya se sabía: entre esto y publicar no deben verse apagados.
                let was = std::mem::take(&mut s.boxes);
                s.boxes = all
                    .into_iter()
                    .take(200)
                    .map(|b| {
                        let (name, email) = (text(b.nombre), text(b.correo));
                        let (on, files) = was.iter().find(|w| w.id == b.id).map_or((false, 0), |w| (w.on, w.files));
                        Mailbox { id: b.id, name, email, on, files }
                    })
                    .collect();
            } else {
                // Cerrado IureDesk, al menos se sabe de los encendidos.
                s.boxes.clone_from(&self.allowed);
            }
        }
        let r = if self.stuck { Ok(false) } else { self.sync() };
        let changed = *r.as_ref().unwrap_or(&false);
        self.note(r.map(|_| ()));
        self.publish(changed);
    }

    /// Pone al día el índice. Devuelve si algo cambió.
    fn sync(&mut self) -> Res<bool> {
        self.same_boxes()?;
        if self.allowed.is_empty() {
            return Ok(false);
        }
        self.prepare()?;
        let accounts: Vec<u64> = self.allowed.iter().map(|b| b.id).collect();
        let (mut all, mut after) = (Vec::new(), None::<u64>);
        for _ in 0..MAX_PAGES {
            let mut args = json!({"cuentas": accounts});
            if let (Some(a), Some(o)) = (after, args.as_object_mut()) {
                o.insert("despues".into(), a.into());
            }
            let p: Page = desk::call(&self.home.desk, "anexos", args)?;
            all.extend(p.anexos.into_iter().filter(|i| accounts.contains(&i.cuenta)));
            match p.siguiente {
                Some(n) if after.is_none_or(|a| n > a) && all.len() < MAX_ITEMS => after = Some(n),
                _ => break,
            }
            // Si se pide otra cosa a la mitad, se vuelve a empezar después.
            if self.hurry.load(Ordering::SeqCst) {
                return Ok(false);
            }
        }
        let Some(o) = &mut self.open else { return Ok(false) };
        o.update(all.into_iter().take(MAX_ITEMS).map(Item::split).collect())
    }

    /// Si IureDesk se reinstaló, un buzón puede tener otro número: se reconoce por su correo.
    fn same_boxes(&mut self) -> Res<()> {
        let now = self.state().boxes;
        let same: Vec<Mailbox> = self
            .allowed
            .iter()
            .filter_map(|a| {
                let exact = now.iter().find(|b| b.id == a.id && b.email == a.email);
                exact.or_else(|| now.iter().find(|b| !a.email.is_empty() && b.email == a.email)).cloned()
            })
            .collect();
        if same.iter().map(|b| (b.id, &b.name)).eq(self.allowed.iter().map(|b| (b.id, &b.name))) {
            return Ok(());
        }
        self.allowed = same;
        self.save_allowed()?;
        self.prepare()
    }

    fn state(&self) -> State {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Lee el texto de unos cuantos. Falla si IureDesk ya no contesta.
    fn read_some(&mut self) -> Result<(), Fail> {
        let other = |e: std::io::Error| Fail::Other(e.to_string());
        let Some(o) = &mut self.open else { return Ok(()) };
        let mut next: Vec<(String, FileRecord)> = o
            .files
            .iter()
            .filter(|(_, r)| r.status == Status::Pendiente)
            .map(|(p, r)| (p.clone(), r.clone()))
            .collect();
        next.sort_by_key(|(_, r)| (std::cmp::Reverse(r.mtime), r.id));
        let dir = outside::temp().map_err(Fail::Other)?;
        let (mut jobs, mut bytes) = (Vec::new(), 0);
        let mut done: Vec<(u64, FileRecord, String)> = Vec::new();
        let (mut paths, mut stop) = (HashMap::new(), None);
        for (path, mut rec) in next.into_iter().take(BATCH) {
            if bytes > 0 && bytes + rec.size > BATCH_BYTES || self.hurry.load(Ordering::SeqCst) {
                break;
            }
            let Some((msg, n, _)) = place(&path) else { continue };
            let sub = dir.path().join(rec.id.to_string());
            std::fs::create_dir(&sub).map_err(other)?;
            // Algunos lectores miran la extensión; el nombre no les hace falta.
            let to = sub.join(if rec.ext.is_empty() { "anexo".into() } else { format!("anexo.{}", rec.ext) });
            match self.desk.export(msg, n, &to) {
                Ok(()) => {
                    bytes += rec.size;
                    jobs.push(Job { id: rec.id, ext: rec.ext.clone(), path: to });
                    paths.insert(rec.id, path);
                }
                Err(Fail::Other(e)) => {
                    (rec.status, rec.error) = (Status::Error, Some(e));
                    paths.insert(rec.id, path);
                    done.push((rec.id, rec, String::new()));
                }
                Err(e) => {
                    stop = Some(e);
                    break;
                }
            }
        }
        let _ = pool::run(&self.read.worker, self.read.readers, self.read.timeout, jobs, &self.hurry, |d| {
            if let Some(r) = paths.get(&d.id).and_then(|p| o.files.get(p)) {
                let rec = FileRecord {
                    status: d.result.status,
                    chars: d.result.text.chars().count() as u64,
                    truncated: d.result.truncated,
                    error: d.result.error,
                    scan: d.result.scan,
                    ms: u64::try_from(d.elapsed.as_millis()).unwrap_or(u64::MAX),
                    ..r.clone()
                };
                done.push((d.id, rec, d.result.text));
            }
            Ok::<_, ()>(())
        });
        if !done.is_empty() {
            let mut w = o.store.writer().map_err(err)?;
            for (id, rec, body) in done {
                let Some(path) = paths.remove(&id) else { continue };
                let head = o.letters.get(&id).map(Letter::head).unwrap_or_default();
                w.put(&path, &rec, &(head + &body)).map_err(err)?;
                o.files.insert(path, rec);
            }
            w.finish().map_err(err)?;
        }
        stop.map_or(Ok(()), Err)
    }

    /// Deja a la vista cómo está todo. `changed`: la lista ya no es la misma.
    fn publish(&self, changed: bool) {
        let pending = self.pending();
        let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if changed {
            s.rev += 1;
            s.letters = Arc::new(self.open.as_ref().map(|o| o.letters.clone()).unwrap_or_default());
            s.senders = Arc::new(senders(&s.letters));
        }
        s.pending = pending;
        if !s.asked {
            s.boxes.clone_from(&self.allowed);
            s.installed = self.home.data.exists();
        }
        let mut files: HashMap<u64, u64> = HashMap::new();
        for l in s.letters.values() {
            *files.entry(l.account).or_default() += 1;
        }
        for b in &mut s.boxes {
            b.on = self.allowed.iter().any(|a| a.id == b.id);
            b.files = files.get(&b.id).copied().unwrap_or(0);
        }
        drop(s);
        (self.wake)();
    }
}

/// Lo que mandó el usuario no cuenta: se filtra por quién se lo mandó a él.
fn senders(letters: &HashMap<u64, Letter>) -> Vec<(u64, String, String, u64)> {
    let mut all: HashMap<(u64, &str), (&str, u64)> = HashMap::new();
    for l in letters.values().filter(|l| !l.sent && !l.address.is_empty()) {
        let e = all.entry((l.account, &l.address)).or_default();
        e.1 += 1;
        // El mismo nombre siempre, aunque firme de varias maneras.
        if e.0.is_empty() || !l.name.is_empty() && l.name.as_str() < e.0 {
            e.0 = &l.name;
        }
    }
    let mut v: Vec<_> = all.into_iter().map(|((a, m), (n, c))| (a, m.to_string(), n.to_string(), c)).collect();
    v.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.1.cmp(&b.1)));
    v
}

impl Open {
    fn save_letters(&self) -> Res<()> {
        self.store.set_meta(LETTERS, &serde_json::to_string(&self.letters).map_err(err)?).map_err(err)
    }

    /// Lo nuevo entra, lo que ya no está en IureDesk sale.
    fn update(&mut self, all: Vec<(String, FileRecord, Letter)>) -> Res<bool> {
        let mut here = HashSet::with_capacity(all.len());
        let (mut puts, mut moved) = (Vec::new(), false);
        for (path, rec, letter) in all {
            if !here.insert(path.clone()) {
                continue;
            }
            let old = self.files.get(&path).filter(|o| o.size == rec.size && o.mtime == rec.mtime);
            // Una versión nueva puede leer lo que antes no.
            let learned = old.is_some_and(|o| o.status == Status::SoloNombre && rec.status == Status::Pendiente);
            match old {
                Some(o) if !learned => {
                    if self.letters.get(&o.id) != Some(&letter) {
                        moved = true;
                        self.letters.insert(o.id, letter);
                    }
                }
                _ => puts.push((path, rec, letter)),
            }
        }
        let gone: Vec<String> = self.files.keys().filter(|p| !here.contains(*p)).cloned().collect();
        if puts.is_empty() && gone.is_empty() && !moved {
            return Ok(false);
        }
        for (path, rec, letter) in &mut puts {
            rec.id = self.files.get(path).map_or(self.next, |o| o.id);
            self.next = self.next.max(rec.id + 1);
            self.letters.insert(rec.id, letter.clone());
        }
        let out: HashSet<u64> = gone.iter().filter_map(|p| self.files.get(p)).map(|r| r.id).collect();
        self.letters.retain(|id, _| !out.contains(id));
        // Primero de quién son: un anexo sin su mensaje se borra al abrir y se vuelve a pedir.
        self.save_letters()?;
        let mut w = self.store.writer().map_err(err)?;
        for (path, rec, letter) in puts {
            w.put(&path, &rec, &letter.head()).map_err(err)?;
            self.files.insert(path, rec);
        }
        for p in gone {
            if let Some(r) = self.files.remove(&p) {
                w.remove(r.id);
            }
        }
        w.finish().map_err(err)?;
        Ok(true)
    }
}

#[cfg(test)]
#[path = "mail_tests.rs"]
mod tests;

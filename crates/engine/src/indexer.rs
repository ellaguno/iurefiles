//! El hilo que mantiene el índice al día.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use iurefiles_model::{Kind, Status as FileStatus};
use iurefiles_scan::{Scan, scan};
use iurefiles_store::Store;

use crate::config::{Assistants, Config, SourceError, clean};
use crate::passes::{Known, ReadOptions};
use crate::watch::Watch;
use crate::{Wake, power, prints, rules, settle};

/// Los cambios suelen llegar en ráfaga: se espera a que pase, pero no para siempre.
const SETTLE: Duration = Duration::from_secs(2);
const SETTLE_MAX: Duration = Duration::from_secs(15);
/// Repasar no debe ocupar más de una parte en tantas del tiempo.
const REST: u32 = 20;
/// Repaso aunque nadie avise: los vigilantes pierden eventos.
const EVERY_WATCHED: Duration = Duration::from_secs(30 * 60);
const EVERY_UNWATCHED: Duration = Duration::from_secs(10 * 60);
/// En una unidad de red, recorrer los nombres ya cuesta.
const EVERY_REMOTE: Duration = Duration::from_secs(6 * 3600);
/// Una memoria USB que se vuelve a conectar.
const EVERY_ABSENT: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(500);
const POWER_EVERY: Duration = Duration::from_secs(10);
const SAY_EVERY: Duration = Duration::from_millis(200);

/// Cuándo fue el último repaso, en milisegundos desde 1970.
pub const CHECKED: &str = "repaso";

pub(crate) fn now_millis() -> i64 {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

#[derive(Clone, Debug)]
pub struct Options {
    pub read: ReadOptions,
    /// Carpeta del índice: nunca se indexa a sí misma.
    pub own: PathBuf,
    pub watch: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Add(PathBuf),
    /// Quita la carpeta y borra del índice todo lo suyo.
    Forget(PathBuf),
    Exclude(Vec<String>),
    Pause(bool),
    SpareBattery(bool),
    /// Esto cambió de lugar o de nombre: de dónde a dónde.
    Moved(Vec<(PathBuf, PathBuf)>),
    /// Esto se envió a la papelera: que ya no aparezca, sin esperar al repaso.
    Gone(Vec<PathBuf>),
    /// Repasar todo ahora.
    Rescan,
    /// Guardar los permisos, que ya cambiaron ([`Engine::allow`], [`Engine::allow_desk`]).
    SavePermissions,
}

enum Msg {
    Do(Command),
    Scanned { root: PathBuf, scan: Scan, took: Duration },
    Quit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// Recorriendo carpetas.
    Scanning,
    /// Leyendo contenido.
    Reading,
    /// Borrando del disco lo que se quitó.
    Purging,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    User,
    Battery,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceState {
    /// Falta el primer recorrido.
    #[default]
    New,
    Ok,
    /// No existe o no se puede abrir. Lo indexado se conserva.
    Missing,
    /// Tenía archivos y ahora está vacía: quizá se desconectó. Lo indexado se conserva.
    Emptied,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceStatus {
    pub path: PathBuf,
    pub files: u64,
    pub state: SourceState,
    /// El sistema avisa de sus cambios; si no, se repasa cada cierto tiempo.
    pub watched: bool,
    /// Carpetas que no se pudieron abrir.
    pub unreadable: u64,
    /// Llaves y contraseñas que se dejaron fuera.
    pub secrets: u64,
}

/// Cómo va todo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// Ya se sabe cuántos archivos hay. Antes, las cuentas están en cero; buscar sí se puede.
    pub ready: bool,
    pub phase: Phase,
    pub paused: Option<Pause>,
    pub files: u64,
    pub pending: u64,
    /// Leídos en esta tanda.
    pub done: u64,
    /// Con error, colgados o caídos.
    pub failed: u64,
    pub kinds: BTreeMap<Kind, u64>,
    pub sources: Vec<SourceStatus>,
    /// Cambia cuando los resultados de una búsqueda pueden ser otros.
    pub generation: u64,
    /// El índice no se pudo escribir (disco lleno…).
    pub error: Option<String>,
}

struct Shared {
    status: Mutex<Status>,
    config: Mutex<Config>,
    /// Interrumpe la lectura para atender algo.
    stop: AtomicBool,
    wake: Wake,
}

/// Dueño del hilo que indexa. Al soltarlo, se detiene y guarda.
pub struct Engine {
    tx: Sender<Msg>,
    shared: Arc<Shared>,
    own: PathBuf,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(store: Arc<Store>, op: Options, wake: Wake) -> std::io::Result<Self> {
        let own = clean(std::fs::canonicalize(&op.own)?);
        let config = Config::load(&store);
        // Las carpetas se conocen desde ya; contar lo que tienen toma más.
        let sources = config.sources.iter().map(|p| SourceStatus { path: p.clone(), ..SourceStatus::default() });
        let shared = Arc::new(Shared {
            status: Mutex::new(Status { sources: sources.collect(), ..Status::default() }),
            config: Mutex::new(config),
            stop: AtomicBool::new(false),
            wake,
        });
        let (tx, rx) = channel();
        let mut ix = Indexer {
            watch: Watch::new(op.watch, own.clone()),
            store,
            read: op.read,
            own: own.clone(),
            shared: Arc::clone(&shared),
            tx: tx.clone(),
            known: Known::default(),
            roots: HashMap::new(),
            generation: 0,
            battery: power::on_battery(),
            power_at: Instant::now(),
            purge: false,
            swept: false,
        };
        let thread = std::thread::Builder::new().name("indexador".into()).spawn(move || ix.run(&rx))?;
        Ok(Self { tx, shared, own, thread: Some(thread) })
    }

    pub fn status(&self) -> Status {
        self.shared.status.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn config(&self) -> Config {
        self.shared.config.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Comprueba una carpeta sin agregarla todavía.
    pub fn check(&self, dir: &Path) -> Result<PathBuf, SourceError> {
        self.config().add(dir, &self.own)
    }

    /// Cambia lo que puede ver un asistente. Vale desde este momento, aunque el índice esté ocupado.
    pub fn allow(&self, a: Assistants) {
        {
            let mut c = self.shared.config.lock().unwrap_or_else(PoisonError::into_inner);
            c.assistants = a;
            c.tidy();
        }
        self.send(Command::SavePermissions);
    }

    /// Deja, o no, que IureDesk muestre los archivos ligados. También vale desde este momento.
    pub fn allow_desk(&self, on: bool) {
        self.shared.config.lock().unwrap_or_else(PoisonError::into_inner).desk = on;
        self.send(Command::SavePermissions);
    }

    pub fn desk_allowed(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let shared = Arc::downgrade(&self.shared);
        Arc::new(move || shared.upgrade().is_some_and(|s| s.config.lock().unwrap_or_else(PoisonError::into_inner).desk))
    }

    /// Lo que puede ver un asistente ahora mismo, para quien le contesta.
    pub fn allowed(&self) -> Arc<dyn Fn() -> Vec<String> + Send + Sync> {
        let shared = Arc::downgrade(&self.shared);
        Arc::new(move || {
            // Con el motor detenido, nada.
            let Some(s) = shared.upgrade() else { return Vec::new() };
            s.config.lock().unwrap_or_else(PoisonError::into_inner).assistants.allowed()
        })
    }

    pub fn send(&self, c: Command) {
        let _ = self.tx.send(Msg::Do(c));
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Lo que se sabe de una carpeta entre un repaso y otro.
#[derive(Default)]
struct Root {
    scanning: bool,
    last: Option<Instant>,
    took: Duration,
    remote: bool,
    /// Repasarla en cuanto se pueda.
    now: bool,
    status: SourceStatus,
}

struct Indexer {
    store: Arc<Store>,
    read: ReadOptions,
    own: PathBuf,
    shared: Arc<Shared>,
    tx: Sender<Msg>,
    known: Known,
    roots: HashMap<PathBuf, Root>,
    watch: Watch,
    generation: u64,
    battery: bool,
    power_at: Instant,
    /// Lo que desaparezca en el próximo repaso se quita también del disco (cambió una exclusión).
    purge: bool,
    /// Ya se olvidó lo que desapareció y solo estaba ligado por una regla.
    swept: bool,
}

impl Indexer {
    fn run(&mut self, rx: &Receiver<Msg>) {
        for s in self.config().sources {
            self.track(s);
        }
        match Known::load(&self.store) {
            Ok(k) => self.known = k,
            // Sin saber qué hay, escribir duplicaría archivos.
            Err(e) => return self.fail(&e),
        }
        self.recount();
        self.publish(|s| s.ready = true);
        if let Err(e) = self.store.tidy() {
            self.fail(&e);
        }
        loop {
            // Primero se apaga: si llega algo después, lo vuelve a encender.
            self.shared.stop.store(false, Ordering::Relaxed);
            while let Ok(m) = rx.try_recv() {
                if !self.handle(m) {
                    return;
                }
            }
            self.schedule();
            self.check_power();
            if self.paused().is_none() && self.has_pending() {
                self.contents();
                continue;
            }
            match prints::linked(&self.store, &self.shared.stop, TICK) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(e) => self.fail(&e),
            }
            self.publish(|_| {});
            match rx.recv_timeout(TICK) {
                Ok(m) => {
                    if !self.handle(m) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn config(&self) -> Config {
        self.shared.config.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn set_config(&mut self, f: impl FnOnce(&mut Config)) {
        let c = {
            let mut c = self.shared.config.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut c);
            c.tidy();
            c.clone()
        };
        if let Err(e) = c.save(&self.store) {
            self.fail(&e);
        }
    }

    fn track(&mut self, path: PathBuf) {
        let status = SourceStatus { path: path.clone(), ..SourceStatus::default() };
        self.roots.insert(path, Root { now: true, status, ..Root::default() });
    }

    /// `false` para terminar.
    fn handle(&mut self, m: Msg) -> bool {
        match m {
            Msg::Quit => return false,
            Msg::Scanned { root, scan, took } => self.scanned(&root, scan, took),
            Msg::Do(Command::Add(p)) => {
                let own = self.own.clone();
                let mut added = None;
                self.set_config(|c| added = c.add(&p, &own).ok());
                if let Some(p) = added {
                    let inner: Vec<PathBuf> = self.roots.keys().filter(|r| r.starts_with(&p)).cloned().collect();
                    for r in inner {
                        self.watch.drop_root(&r);
                        self.roots.remove(&r);
                    }
                    self.track(p);
                    self.recount();
                }
            }
            Msg::Do(Command::Forget(p)) => {
                self.set_config(|c| c.sources.retain(|s| *s != p));
                self.watch.drop_root(&p);
                self.roots.remove(&p);
                self.publish(|s| s.phase = Phase::Purging);
                let r = self.known.forget(&self.store, |f| f.starts_with(&p));
                let r = r.and_then(|_| settle::outside(&self.store, &p));
                self.changed(r);
            }
            Msg::Do(Command::Exclude(v)) => {
                self.set_config(|c| c.exclude = v);
                self.purge = true;
                self.rescan();
            }
            Msg::Do(Command::Moved(v)) => {
                let c = self.config();
                let own = self.own.clone();
                let r = self
                    .known
                    .moved(&self.store, &v, |p| c.sources.iter().any(|s| p.starts_with(s)) && !p.starts_with(&own));
                let r = r.and_then(|_| settle::moved(&self.store, &self.known, &v));
                let r = r.and_then(|()| rules::apply(&self.store, self.known.files.iter()).map(|_| ()));
                self.changed(r);
            }
            Msg::Do(Command::Gone(v)) => {
                let r = self.known.gone(&self.store, &v).and_then(|()| settle::trashed(&self.store, &v));
                self.changed(r);
            }
            Msg::Do(Command::Rescan) => self.rescan(),
            Msg::Do(Command::SavePermissions) => self.set_config(|_| {}),
            Msg::Do(Command::Pause(v)) => self.set_config(|c| c.paused = v),
            Msg::Do(Command::SpareBattery(v)) => self.set_config(|c| c.spare_battery = v),
        }
        true
    }

    fn rescan(&mut self) {
        for r in self.roots.values_mut() {
            r.now = true;
        }
    }

    /// Lanza los recorridos que tocan, cada uno en su hilo: una unidad de red atorada no detiene a
    /// las demás.
    fn schedule(&mut self) {
        let exclude = self.config().exclude;
        for (path, r) in &mut self.roots {
            if r.scanning || !(r.now || due(r, self.watch.dirty(path))) {
                continue;
            }
            (r.scanning, r.now) = (true, false);
            self.watch.taken(path);
            let (tx, root, own, exclude) = (self.tx.clone(), path.clone(), self.own.clone(), exclude.clone());
            let shared = Arc::clone(&self.shared);
            let job = move || {
                let start = Instant::now();
                let scan = scan(&root, std::slice::from_ref(&own), &exclude);
                let _ = tx.send(Msg::Scanned { root, scan, took: start.elapsed() });
                shared.stop.store(true, Ordering::Relaxed);
            };
            if std::thread::Builder::new().name("recorrido".into()).spawn(job).is_err() {
                r.scanning = false;
            }
        }
    }

    fn scanned(&mut self, root: &Path, scan: Scan, took: Duration) {
        // Pudo quitarse mientras se recorría.
        let Some(r) = self.roots.get_mut(root) else { return };
        r.scanning = false;
        r.last = Some(Instant::now());
        r.took = took;
        r.status.unreadable = scan.unreadable.len() as u64;
        r.status.secrets = scan.secrets;
        r.status.state = if scan.unreadable.iter().any(|u| u == root) {
            SourceState::Missing
        } else if scan.empty && r.status.files > 0 {
            SourceState::Emptied
        } else {
            SourceState::Ok
        };
        if r.status.state != SourceState::Ok {
            return self.recount();
        }
        r.remote = scan.dirs.is_empty();
        r.status.watched = self.watch.set(root, &scan.dirs);
        let mark = self.known.next_id();
        let res = match self.known.names(&self.store, root, &scan) {
            Ok(c) if c.removed > 0 && self.purge => {
                self.publish(|s| s.phase = Phase::Purging);
                self.store.writer().and_then(|w| w.purge()).map(|()| c)
            }
            r => r,
        };
        let res = res.and_then(|c| settle::settle(&self.store, &self.known, root, &scan, mark).map(|()| c));
        let under = self.known.files.iter().filter(|(p, _)| Path::new(p).starts_with(root));
        let res = res.and_then(|c| rules::apply(&self.store, under).map(|_| c));
        // Para poder decir de cuándo es lo que se sabe.
        let _ = self.store.set_meta(CHECKED, &now_millis().to_string());
        if self.roots.values().all(|r| !r.scanning && !r.now) {
            // Una vez, con todo recorrido: antes, lo que falta en una carpeta puede estar en otra.
            if !std::mem::replace(&mut self.swept, true)
                && let Err(e) = self.store.org().change(|s| s.forget_ruled())
            {
                self.fail(&e);
            }
            self.purge = false;
        }
        match res {
            Ok(c) if c.updated + c.removed == 0 => self.recount(),
            r => self.changed(r.map(|_| ())),
        }
    }

    fn contents(&mut self) {
        let shared = Arc::clone(&self.shared);
        let (store, read) = (Arc::clone(&self.store), self.read.clone());
        let spare = self.config().spare_battery;
        let dirty = |ix: &Self| ix.roots.iter().any(|(p, r)| !r.scanning && due(r, ix.watch.dirty(p)));
        let (mut done, mut said, mut power_at) = (0u64, Instant::now(), Instant::now());
        self.publish(|s| (s.phase, s.done) = (Phase::Reading, 0));
        let mut generation = self.generation;
        let mut known = std::mem::take(&mut self.known);
        let r = known.contents(&store, &read, &shared.stop, |rec, committed| {
            done += 1;
            generation += u64::from(committed);
            let failed = matches!(rec.status, FileStatus::Error | FileStatus::Tiempo | FileStatus::Caido);
            {
                let mut s = shared.status.lock().unwrap_or_else(PoisonError::into_inner);
                s.done = done;
                s.pending = s.pending.saturating_sub(1);
                s.failed += u64::from(failed);
                s.generation = generation;
            }
            if said.elapsed() > SAY_EVERY {
                said = Instant::now();
                (shared.wake)();
                if dirty(self) {
                    shared.stop.store(true, Ordering::Relaxed);
                }
            }
            if spare && power_at.elapsed() > POWER_EVERY {
                power_at = Instant::now();
                if power::on_battery() {
                    shared.stop.store(true, Ordering::Relaxed);
                }
            }
        });
        self.known = known;
        self.generation = generation;
        self.power_at -= POWER_EVERY.min(self.power_at.elapsed());
        self.changed(r);
    }

    fn check_power(&mut self) {
        if self.power_at.elapsed() >= POWER_EVERY {
            self.power_at = Instant::now();
            self.battery = power::on_battery();
        }
    }

    fn paused(&self) -> Option<Pause> {
        let c = self.config();
        if c.paused {
            Some(Pause::User)
        } else if c.spare_battery && self.battery {
            Some(Pause::Battery)
        } else {
            None
        }
    }

    fn has_pending(&self) -> bool {
        self.shared.status.lock().unwrap_or_else(PoisonError::into_inner).pending > 0
    }

    /// El índice cambió: las búsquedas a la vista se repiten.
    fn changed(&mut self, r: iurefiles_store::Result<()>) {
        self.generation += 1;
        if r.is_err()
            && let Ok(k) = Known::load(&self.store)
        {
            // Lo que hay en memoria puede ir adelante de lo que sí se guardó.
            self.known = k;
        }
        self.recount();
        match r {
            Ok(()) => self.publish(|s| s.error = None),
            Err(e) => {
                self.fail(&e);
                // Con el disco lleno, reintentar de inmediato solo gastaría batería.
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }

    fn fail(&mut self, e: &iurefiles_store::StoreError) {
        let e = e.to_string();
        self.publish(|s| s.error = Some(e));
    }

    fn recount(&mut self) {
        let (mut pending, mut failed, mut kinds) = (0, 0, BTreeMap::new());
        for r in self.known.files.values() {
            *kinds.entry(r.kind).or_insert(0) += 1;
            pending += u64::from(r.status == FileStatus::Pendiente);
            failed += u64::from(matches!(r.status, FileStatus::Error | FileStatus::Tiempo | FileStatus::Caido));
        }
        for (p, r) in &mut self.roots {
            r.status.files = self.known.count_under(p);
        }
        let files = self.known.files.len() as u64;
        self.publish(|s| (s.files, s.pending, s.failed, s.kinds) = (files, pending, failed, kinds));
    }

    /// Actualiza el estado y avisa si algo cambió.
    fn publish(&mut self, f: impl FnOnce(&mut Status)) {
        let paused = self.paused();
        let order = self.config().sources;
        let scanning = self.roots.values().any(|r| r.scanning || r.now);
        let changed = {
            let mut s = self.shared.status.lock().unwrap_or_else(PoisonError::into_inner);
            let old = s.clone();
            s.phase = if scanning { Phase::Scanning } else { Phase::Idle };
            s.paused = paused;
            s.generation = self.generation;
            s.sources = order.iter().filter_map(|p| self.roots.get(p)).map(|r| r.status.clone()).collect();
            f(&mut s);
            old != *s
        };
        if changed {
            (self.shared.wake)();
        }
    }
}

/// ¿Toca repasar esta carpeta?
fn due(r: &Root, dirty: Option<(Instant, Instant)>) -> bool {
    let Some(last) = r.last else { return true };
    let every = match r.status.state {
        SourceState::Missing | SourceState::Emptied => EVERY_ABSENT,
        _ if r.remote => EVERY_REMOTE,
        _ if r.status.watched => EVERY_WATCHED,
        _ => EVERY_UNWATCHED,
    };
    if last.elapsed() > every.max(r.took * REST) {
        return true;
    }
    let settled = dirty.is_some_and(|(first, latest)| latest.elapsed() > SETTLE || first.elapsed() > SETTLE_MAX);
    settled && last.elapsed() > r.took * REST
}

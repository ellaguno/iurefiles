//! Lo único de IureFiles que cambia archivos del usuario, y solo cuando él lo pide.
//!
//! El motor, la búsqueda y la línea de comandos no dependen de este crate; una prueba lo comprueba.
//! Las reglas:
//!
//! - nada se borra: se envía a la papelera, también al deshacer una copia o al reemplazar;
//! - nada se sobrescribe sin preguntar;
//! - no se siguen enlaces: se copia o se mueve el enlace;
//! - al cancelar o fallar no quedan archivos a medias;
//! - todo se puede deshacer mientras la ventana siga abierta.
//!
//! El trabajo va en su propio hilo, una operación a la vez.

mod error;
mod files;
pub mod names;
mod trash;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use error::{BadName, Error, Result};
pub use trash::Trash;

use trash::Trashed;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Operaciones que se recuerdan para deshacer.
const HISTORY: usize = 100;
/// Lo que se espera al cerrar a que la operación a medias se detenga.
const PATIENCE: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    NewFolder { dir: PathBuf, name: String },
    Rename { path: PathBuf, name: String },
    Copy { paths: Vec<PathBuf>, into: PathBuf },
    Move { paths: Vec<PathBuf>, into: PathBuf },
    Trash { paths: Vec<PathBuf> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    NewFolder,
    Rename,
    Copy,
    Move,
    Trash,
}

impl Op {
    pub fn kind(&self) -> Kind {
        match self {
            Op::NewFolder { .. } => Kind::NewFolder,
            Op::Rename { .. } => Kind::Rename,
            Op::Copy { .. } => Kind::Copy,
            Op::Move { .. } => Kind::Move,
            Op::Trash { .. } => Kind::Trash,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub kind: Kind,
    pub undoing: bool,
    pub since: Instant,
    /// El archivo que se está copiando.
    pub name: String,
    pub bytes: u64,
    /// Cero si no se copia nada.
    pub total: u64,
}

/// Qué hacer cuando ya hay algo con ese nombre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Juntar el contenido de las dos carpetas.
    Merge,
    /// Lo que está se va a la papelera.
    Replace,
    /// La nueva toma otro nombre.
    KeepBoth,
    Skip,
    Cancel,
}

/// Uno de los dos que se llaman igual.
#[derive(Clone, Debug)]
pub struct Side {
    pub path: PathBuf,
    pub dir: bool,
    pub len: u64,
    /// Milisegundos desde 1970.
    pub mtime: i64,
}

/// La operación espera la respuesta; si se tira sin contestar, se cancela.
#[derive(Debug)]
pub struct Question {
    pub kind: Kind,
    pub from: Side,
    pub there: Side,
    /// ¿Puede haber otras como esta?
    pub more: bool,
    reply: Sender<(Decision, bool)>,
}

impl Question {
    /// ¿Se pueden juntar?
    pub fn can_merge(&self) -> bool {
        self.from.dir && self.there.dir
    }

    /// `all`: lo mismo para los demás que choquen en esta operación.
    pub fn answer(self, d: Decision, all: bool) {
        let _ = self.reply.send((d, all));
    }
}

#[derive(Debug)]
pub struct Report {
    pub id: u64,
    pub kind: Kind,
    pub undoing: bool,
    /// Cómo quedaron: lo creado, copiado, movido o restaurado.
    pub made: Vec<PathBuf>,
    /// De dónde a dónde: para que el índice los siga.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// Lo que se fue a la papelera.
    pub gone: Vec<PathBuf>,
    /// Cuántos se hicieron.
    pub done: usize,
    pub failed: Vec<(PathBuf, Error)>,
    pub cancelled: bool,
    pub undoable: bool,
}

#[derive(Debug)]
pub enum Event {
    Ask(Question),
    Done(Report),
}

/// Lo que comparte el trabajo con quien lo mira.
#[derive(Default)]
pub struct Ctl {
    cancel: AtomicBool,
    quit: AtomicBool,
    progress: Mutex<Option<Progress>>,
    wake: Option<Wake>,
}

impl Ctl {
    pub(crate) fn check(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) || self.quit.load(Ordering::Relaxed) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    fn update(&self, f: impl FnOnce(&mut Progress)) {
        if let Some(p) = self.progress.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            f(p);
        }
    }

    pub(crate) fn expect(&self, n: u64) {
        self.update(|p| p.total += n);
    }

    pub(crate) fn advance(&self, n: u64) {
        self.update(|p| p.bytes += n);
    }

    pub(crate) fn name(&self, from: &Path) {
        self.update(|p| p.name = file_name(from));
    }

    fn wake(&self) {
        if let Some(w) = &self.wake {
            w();
        }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}

/// Lo que no se toca, porque dejaría sin suelo al usuario o al programa.
#[derive(Clone, Debug, Default)]
pub struct Guard {
    /// La carpeta del índice.
    pub own: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

enum Job {
    Do(Op),
    Undo(Option<u64>),
}

pub struct Ops {
    jobs: Option<Sender<Job>>,
    pub events: Receiver<Event>,
    ctl: Arc<Ctl>,
    thread: Option<JoinHandle<()>>,
}

impl Ops {
    pub fn start(guard: Guard, trash: Trash, wake: Wake) -> std::io::Result<Self> {
        let (jobs, rx) = channel();
        let (tx, events) = channel();
        let ctl = Arc::new(Ctl { wake: Some(wake), ..Ctl::default() });
        let mut w = Worker { ctl: Arc::clone(&ctl), events: tx, trash, guard, history: VecDeque::new(), next: 1 };
        let thread = std::thread::Builder::new()
            .name("operaciones".into())
            // Las carpetas se recorren hacia adentro.
            .stack_size(16 << 20)
            .spawn(move || {
                while let Ok(j) = rx.recv() {
                    w.run(j);
                }
            })?;
        Ok(Self { jobs: Some(jobs), events, ctl, thread: Some(thread) })
    }

    pub fn run(&self, op: Op) {
        self.send(Job::Do(op));
    }

    /// Deshace esa operación, o la última.
    pub fn undo(&self, id: Option<u64>) {
        self.send(Job::Undo(id));
    }

    fn send(&self, j: Job) {
        if let Some(t) = &self.jobs {
            let _ = t.send(j);
        }
    }

    /// Detiene la que esté en curso. Lo ya hecho se queda, y se puede deshacer.
    pub fn cancel(&self) {
        self.ctl.cancel.store(true, Ordering::Relaxed);
    }

    /// Lo que se está haciendo ahora.
    pub fn progress(&self) -> Option<Progress> {
        self.ctl.progress.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Ops {
    /// Le da tiempo a quitar lo que esté a medias; un disco colgado no detiene el cierre.
    fn drop(&mut self) {
        self.ctl.quit.store(true, Ordering::Relaxed);
        self.jobs = None;
        while self.events.try_recv().is_ok() {}
        let limit = Instant::now() + PATIENCE;
        while self.thread.as_ref().is_some_and(|t| !t.is_finished()) && Instant::now() < limit {
            // Una pregunta que llegue ahora se queda sin respuesta, y eso cancela.
            while self.events.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Lo que se hizo, para hacerlo al revés.
#[derive(Debug)]
enum Step {
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    Created(PathBuf),
    /// Creada vacía.
    Folder(PathBuf),
    /// Quedó vacía al juntarla con otra.
    Emptied(PathBuf),
    Trashed(Trashed, PathBuf),
}

struct Done {
    id: u64,
    kind: Kind,
    steps: Vec<Step>,
}

struct Worker {
    ctl: Arc<Ctl>,
    events: Sender<Event>,
    trash: Trash,
    guard: Guard,
    history: VecDeque<Done>,
    next: u64,
}

/// Lo que se contestó «para todos», aparte para carpetas.
#[derive(Default)]
struct Answers {
    folders: Option<Decision>,
    files: Option<Decision>,
}

enum Item {
    /// Lo que se copia o mueve, y a qué carpeta.
    Put(PathBuf, PathBuf),
    /// Una carpeta que se juntó con otra: se quita si quedó vacía.
    Tidy(PathBuf),
}

impl Worker {
    fn run(&mut self, j: Job) {
        let (kind, undoing) = match &j {
            Job::Do(op) => (op.kind(), false),
            Job::Undo(id) => match self.history.iter().rev().find(|d| id.is_none_or(|i| d.id == i)) {
                Some(d) => (d.kind, true),
                None => return,
            },
        };
        self.ctl.cancel.store(false, Ordering::Relaxed);
        let p = Progress { kind, undoing, since: Instant::now(), name: String::new(), bytes: 0, total: 0 };
        self.set_progress(Some(p));
        self.ctl.wake();
        let r = match j {
            Job::Do(op) => self.act(op),
            Job::Undo(id) => self.undo(id),
        };
        self.set_progress(None);
        if let Some(r) = r {
            let _ = self.events.send(Event::Done(r));
        }
        self.ctl.wake();
    }

    fn set_progress(&self, p: Option<Progress>) {
        *self.ctl.progress.lock().unwrap_or_else(PoisonError::into_inner) = p;
    }

    fn act(&mut self, op: Op) -> Option<Report> {
        let id = self.next;
        self.next += 1;
        let mut r = Report {
            id,
            kind: op.kind(),
            undoing: false,
            made: Vec::new(),
            moved: Vec::new(),
            gone: Vec::new(),
            done: 0,
            failed: Vec::new(),
            cancelled: false,
            undoable: false,
        };
        let mut steps = Vec::new();
        match op {
            Op::NewFolder { dir, name } => {
                let path = dir.join(&name);
                match self.new_folder(&dir, &name) {
                    Ok(p) => {
                        steps.push(Step::Folder(p.clone()));
                        r.made.push(p);
                        r.done = 1;
                    }
                    Err(e) => r.failed.push((path, e)),
                }
            }
            Op::Rename { path, name } => match self.rename(&path, &name) {
                Ok(None) => return None,
                Ok(Some(to)) => {
                    steps.push(Step::Moved { from: path.clone(), to: to.clone() });
                    r.made.push(to.clone());
                    r.moved.push((path, to));
                    r.done = 1;
                }
                Err(e) => r.failed.push((path, e)),
            },
            Op::Trash { paths } => {
                for p in paths {
                    if self.ctl.check().is_err() {
                        r.cancelled = true;
                        break;
                    }
                    match self.guard(&p).and_then(|()| self.trash.put(&p, &self.ctl)) {
                        Ok(t) => {
                            r.gone.push(p.clone());
                            steps.push(Step::Trashed(t, p));
                            r.done += 1;
                        }
                        Err(Error::Cancelled) => r.cancelled = true,
                        Err(e) => r.failed.push((p, e)),
                    }
                }
            }
            Op::Copy { paths, into } => self.put_all(paths, into, false, &mut r, &mut steps),
            Op::Move { paths, into } => self.put_all(paths, into, true, &mut r, &mut steps),
        }
        r.undoable = !steps.is_empty();
        if r.undoable {
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(Done { id, kind: r.kind, steps });
        }
        Some(r)
    }

    /// ¿Se puede quitar esto de donde está?
    fn guard(&self, p: &Path) -> Result<()> {
        if !p.is_absolute() || p.file_name().is_none() {
            return Err(Error::Protected);
        }
        let real = files::real(p)?;
        let same = |g: &PathBuf| fs::canonicalize(g).unwrap_or_else(|_| g.clone());
        let holds = |g: &PathBuf| same(g).starts_with(&real);
        let own = self.guard.own.as_ref().is_some_and(|o| holds(o) || real.starts_with(same(o)));
        let mounted = || iurefiles_scan::mount_points().iter().any(|m| m.starts_with(&real));
        if own || self.guard.home.as_ref().is_some_and(holds) || mounted() {
            return Err(Error::Protected);
        }
        Ok(())
    }

    /// ¿Se puede poner algo en esta carpeta?
    fn guard_into(&self, dir: &Path) -> Result<PathBuf> {
        if !dir.is_absolute() {
            return Err(Error::Protected);
        }
        let real = fs::canonicalize(dir)?;
        let own = self.guard.own.as_ref().and_then(|o| fs::canonicalize(o).ok());
        if own.is_some_and(|o| real.starts_with(o)) { Err(Error::Protected) } else { Ok(real) }
    }

    fn new_folder(&self, dir: &Path, name: &str) -> Result<PathBuf> {
        names::check(name).map_err(Error::BadName)?;
        self.guard_into(dir)?;
        let p = dir.join(name);
        fs::create_dir(&p)?;
        Ok(p)
    }

    /// `None` si ya se llama así.
    fn rename(&self, path: &Path, name: &str) -> Result<Option<PathBuf>> {
        names::check(name).map_err(Error::BadName)?;
        self.guard(path)?;
        let to = path.with_file_name(name);
        if to == path {
            return Ok(None);
        }
        files::rename(path, &to)?;
        Ok(Some(to))
    }

    fn put_all(&self, paths: Vec<PathBuf>, into: PathBuf, mv: bool, r: &mut Report, steps: &mut Vec<Step>) {
        if let Err(e) = self.guard_into(&into) {
            r.failed.push((into, e));
            return;
        }
        if !mv {
            for p in &paths {
                // Lo que no se pueda medir fallará al copiarlo, con su motivo.
                let _ = files::measure(p, &self.ctl);
            }
        }
        let top: std::collections::HashSet<PathBuf> = paths.iter().cloned().collect();
        let mut queue: VecDeque<Item> = paths.into_iter().map(|p| Item::Put(p, into.clone())).collect();
        let mut answers = Answers::default();
        while let Some(item) = queue.pop_front() {
            if self.ctl.check().is_err() {
                r.cancelled = true;
                return;
            }
            let (from, dir) = match item {
                Item::Put(f, d) => (f, d),
                Item::Tidy(d) => {
                    if fs::remove_dir(&d).is_ok() {
                        steps.push(Step::Emptied(d));
                    }
                    continue;
                }
            };
            match self.put(&from, &dir, mv, &mut answers, &mut queue, steps) {
                Ok(Some(to)) => {
                    r.done += 1;
                    if mv {
                        r.moved.push((from.clone(), to.clone()));
                    }
                    if top.contains(&from) {
                        r.made.push(to);
                    }
                }
                Ok(None) => {}
                Err(Error::Cancelled) => {
                    r.cancelled = true;
                    return;
                }
                Err(e) => r.failed.push((from, e)),
            }
        }
    }

    /// Copia o mueve uno. `None` si se omitió o se dejó en la cola lo que lleva dentro.
    fn put(
        &self,
        from: &Path,
        dir: &Path,
        mv: bool,
        answers: &mut Answers,
        queue: &mut VecDeque<Item>,
        steps: &mut Vec<Step>,
    ) -> Result<Option<PathBuf>> {
        let meta = fs::symlink_metadata(from)?;
        if mv {
            self.guard(from)?;
        }
        let name = from.file_name().ok_or(Error::Protected)?;
        let (real, real_dir) = (files::real(from)?, fs::canonicalize(dir)?);
        if meta.is_dir() && real_dir.starts_with(&real) {
            return Err(Error::IntoItself);
        }
        let mut to = dir.join(name);
        if real.parent() == Some(real_dir.as_path()) {
            // A su misma carpeta: mover no hace nada y copiar saca otra.
            if mv {
                return Ok(None);
            }
            to = names::free(dir, &name.to_string_lossy(), meta.is_dir())?;
        }
        let mut replaced = None;
        loop {
            if let Ok(there) = fs::symlink_metadata(&to) {
                if real.starts_with(files::real(&to)?) {
                    return Err(Error::IntoItself);
                }
                let more = !queue.is_empty();
                match self.decide(from, &meta, &to, &there, mv, more, answers)? {
                    Decision::Skip => return Ok(None),
                    Decision::Cancel => return Err(Error::Cancelled),
                    Decision::KeepBoth => to = names::free(dir, &name.to_string_lossy(), meta.is_dir())?,
                    Decision::Merge => {
                        if mv {
                            queue.push_front(Item::Tidy(from.to_path_buf()));
                        }
                        let mut inside = fs::read_dir(from)?.collect::<std::io::Result<Vec<_>>>()?;
                        inside.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
                        for e in inside {
                            queue.push_front(Item::Put(e.path(), to.clone()));
                        }
                        return Ok(None);
                    }
                    Decision::Replace => {
                        self.guard(&to)?;
                        replaced = Some(self.trash.put(&to, &self.ctl)?);
                    }
                }
            }
            let r = if mv {
                files::relocate(from, &to, &self.ctl)
            } else {
                files::copy(from, &to, false, &self.ctl).map(|_| ())
            };
            match r {
                // Apareció justo ahora: se vuelve a preguntar.
                Err(Error::Exists) if replaced.is_none() => continue,
                Err(e) => {
                    let left = matches!(e, Error::Left);
                    if let Some(t) = replaced {
                        // Lo que había vuelve a su lugar, o al menos se puede traer al deshacer.
                        if left || self.trash.restore(&t, &self.ctl).is_err() {
                            steps.push(Step::Trashed(t, to.clone()));
                        }
                    }
                    return Err(e);
                }
                Ok(()) => {}
            }
            if let Some(t) = replaced {
                steps.push(Step::Trashed(t, to.clone()));
            }
            steps.push(if mv {
                Step::Moved { from: from.to_path_buf(), to: to.clone() }
            } else {
                Step::Created(to.clone())
            });
            return Ok(Some(to));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn decide(
        &self,
        from: &Path,
        a: &fs::Metadata,
        to: &Path,
        b: &fs::Metadata,
        mv: bool,
        more: bool,
        answers: &mut Answers,
    ) -> Result<Decision> {
        let both = a.is_dir() && b.is_dir();
        let known = if both { &mut answers.folders } else { &mut answers.files };
        if let Some(d) = known {
            return Ok(*d);
        }
        let side = |p: &Path, m: &fs::Metadata| Side {
            path: p.to_path_buf(),
            dir: m.is_dir(),
            len: m.len(),
            mtime: iurefiles_scan::mtime(m),
        };
        let (reply, answer) = channel();
        let kind = if mv { Kind::Move } else { Kind::Copy };
        let more = more || both;
        let q = Question { kind, from: side(from, a), there: side(to, b), more, reply };
        self.events.send(Event::Ask(q)).map_err(|_| Error::Cancelled)?;
        self.ctl.wake();
        let (d, all) = answer.recv().map_err(|_| Error::Cancelled)?;
        // Juntar un archivo no quiere decir nada.
        let d = if d == Decision::Merge && !both { Decision::Skip } else { d };
        if all {
            *known = Some(d);
        }
        Ok(d)
    }

    fn undo(&mut self, id: Option<u64>) -> Option<Report> {
        let at = match id {
            Some(id) => self.history.iter().position(|d| d.id == id)?,
            None => self.history.len().checked_sub(1)?,
        };
        let mut d = self.history.remove(at)?;
        let mut r = Report {
            id: d.id,
            kind: d.kind,
            undoing: true,
            made: Vec::new(),
            moved: Vec::new(),
            gone: Vec::new(),
            done: 0,
            failed: Vec::new(),
            cancelled: false,
            undoable: false,
        };
        let mut left = Vec::new();
        while let Some(s) = d.steps.pop() {
            if r.cancelled || self.ctl.check().is_err() {
                r.cancelled = true;
                left.push(s);
                continue;
            }
            match self.undo_step(&s) {
                Ok(()) => {
                    r.done += 1;
                    match s {
                        Step::Moved { from, to } => {
                            r.made.push(from.clone());
                            r.moved.push((to, from));
                        }
                        Step::Trashed(_, p) => r.made.push(p),
                        Step::Created(p) => r.gone.push(p),
                        Step::Folder(_) | Step::Emptied(_) => {}
                    }
                }
                Err(e) => {
                    let path = match &s {
                        Step::Moved { to: p, .. }
                        | Step::Created(p)
                        | Step::Folder(p)
                        | Step::Emptied(p)
                        | Step::Trashed(_, p) => p.clone(),
                    };
                    match e {
                        Error::Cancelled => r.cancelled = true,
                        e => r.failed.push((path, e)),
                    }
                    left.push(s);
                }
            }
        }
        // Lo que no se pudo queda por deshacer, por si se arregla el motivo.
        if !left.is_empty() {
            left.reverse();
            r.undoable = true;
            self.history.insert(at.min(self.history.len()), Done { id: d.id, kind: d.kind, steps: left });
        }
        Some(r)
    }

    fn undo_step(&self, s: &Step) -> Result<()> {
        match s {
            Step::Moved { from, to } => {
                if from.parent() == to.parent() {
                    return files::rename(to, from);
                }
                if let Some(d) = from.parent() {
                    fs::create_dir_all(d)?;
                }
                files::relocate(to, from, &self.ctl)
            }
            Step::Created(p) => self.trash.put(p, &self.ctl).map(|_| ()),
            Step::Folder(p) => fs::remove_dir(p).map_err(|e| match e.kind() {
                std::io::ErrorKind::DirectoryNotEmpty => Error::NotEmpty,
                _ => e.into(),
            }),
            Step::Emptied(p) => match fs::create_dir(p) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e.into()),
                _ => Ok(()),
            },
            Step::Trashed(t, _) => self.trash.restore(t, &self.ctl),
        }
    }
}

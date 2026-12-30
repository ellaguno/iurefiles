//! El lado que indexa: reparte archivos entre procesos lectores y sobrevive a los que mueren.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use iurefiles_model::Status;

use serde::de::DeserializeOwned;

use crate::picture::{Picture, PictureRequest};
use crate::view::View;
use crate::worker::Request;
use crate::{Extracted, MAX_TEXT};

/// Cada cuánto se mira si hay que parar.
const HALT_EVERY: Duration = Duration::from_millis(50);

/// Una respuesta lleva como mucho [`MAX_TEXT`], que en JSON puede crecer al escapar.
pub(crate) const MAX_LINE: u64 = MAX_TEXT as u64 * 7 + 4096;

#[derive(Clone, Debug)]
pub struct Job {
    pub id: u64,
    pub path: PathBuf,
    pub ext: String,
}

#[derive(Clone, Debug)]
pub struct Done {
    pub id: u64,
    pub result: Extracted,
    pub elapsed: Duration,
}

/// Cómo arrancar un lector.
#[derive(Clone, Debug)]
pub struct WorkerCommand {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

/// Lee `jobs` en orden con `workers` procesos y entrega cada resultado a `on_done`, en este hilo.
///
/// Se detiene si `on_done` devuelve error o si alguien enciende `stop`; entonces los archivos a medias
/// se abandonan sin entregar nada de ellos.
pub fn run<E>(
    cmd: &WorkerCommand,
    workers: usize,
    timeout: Duration,
    jobs: Vec<Job>,
    stop: &AtomicBool,
    mut on_done: impl FnMut(Done) -> Result<(), E>,
) -> Result<(), E> {
    let queue = Mutex::new(VecDeque::from(jobs));
    let failed = AtomicBool::new(false);
    let halt = || stop.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed);
    let (tx, rx) = sync_channel::<Done>(workers.max(1) * 2);
    thread::scope(|s| {
        for _ in 0..workers.max(1) {
            let (tx, queue, halt) = (tx.clone(), &queue, &halt);
            s.spawn(move || {
                let mut proc: Option<Proc> = None;
                while !halt() {
                    let job = queue.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
                    let Some(job) = job else { break };
                    let start = Instant::now();
                    let Some(result) = read_one(cmd, &mut proc, &job, timeout, halt) else { break };
                    if tx.send(Done { id: job.id, result, elapsed: start.elapsed() }).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        // Al salir con error, soltar el receptor detiene a los hilos.
        let rx = rx;
        for d in rx.iter() {
            on_done(d).inspect_err(|_| failed.store(true, Ordering::Relaxed))?;
        }
        Ok(())
    })
}

/// `None` si se pidió parar.
fn read_one(
    cmd: &WorkerCommand,
    slot: &mut Option<Proc>,
    job: &Job,
    timeout: Duration,
    halt: &dyn Fn() -> bool,
) -> Option<Extracted> {
    let req = Request { path: job.path.clone(), ext: job.ext.clone(), picture: None, view: false };
    let fail = |s, e: String| Some(Extracted::failed(s, e));
    match ask(cmd, slot, &req, timeout, halt) {
        Ok(r) => Some(r),
        Err(Fail::Stopped) => None,
        Err(Fail::Start(e)) => fail(Status::Error, format!("no arrancó el lector: {e}")),
        Err(Fail::Timeout) => fail(Status::Tiempo, format!("más de {} s", timeout.as_secs())),
        Err(Fail::Died) => fail(Status::Caido, "el lector se cerró con este archivo".into()),
        Err(Fail::BadPath) => fail(Status::Error, "el nombre no es Unicode".into()),
    }
}

/// Pide imágenes a un lector propio, de una en una.
pub struct Pictures {
    cmd: WorkerCommand,
    timeout: Duration,
    proc: Option<Proc>,
}

impl Pictures {
    pub fn new(cmd: WorkerCommand, timeout: Duration) -> Self {
        Self { cmd, timeout, proc: None }
    }

    /// El texto de un archivo; `Ok(None)` si `halt` pidió parar.
    pub fn text(&mut self, path: &Path, ext: &str, halt: &dyn Fn() -> bool) -> Result<Option<String>, String> {
        let job = Job { id: 0, path: path.to_path_buf(), ext: ext.to_string() };
        match read_one(&self.cmd, &mut self.proc, &job, self.timeout, halt) {
            Some(r) if r.status == Status::Leido => Ok(Some(r.text)),
            Some(r) => Err(r.error.unwrap_or_default()),
            None => Ok(None),
        }
    }

    /// `Ok(None)` si `halt` pidió parar antes de tenerla.
    pub fn get(
        &mut self,
        path: &Path,
        ext: &str,
        r: PictureRequest,
        halt: &dyn Fn() -> bool,
    ) -> Result<Option<Picture>, String> {
        let req = Request { path: path.to_path_buf(), ext: ext.to_string(), picture: Some(r), view: false };
        self.request(&req, halt)
    }

    /// El archivo listo para mirarse; `Ok(None)` si `halt` pidió parar.
    pub fn view(&mut self, path: &Path, ext: &str, halt: &dyn Fn() -> bool) -> Result<Option<View>, String> {
        let req = Request { path: path.to_path_buf(), ext: ext.to_string(), picture: None, view: true };
        self.request(&req, halt)
    }

    fn request<T: DeserializeOwned>(&mut self, req: &Request, halt: &dyn Fn() -> bool) -> Result<Option<T>, String> {
        match ask::<Result<T, String>>(&self.cmd, &mut self.proc, req, self.timeout, halt) {
            Ok(r) => r.map(Some),
            Err(Fail::Stopped) => Ok(None),
            Err(Fail::Start(e)) => Err(format!("no arrancó el lector: {e}")),
            Err(Fail::Timeout) => Err(format!("más de {} s", self.timeout.as_secs())),
            Err(Fail::Died) => Err("el lector se cerró con este archivo".into()),
            Err(Fail::BadPath) => Err("el nombre no es Unicode".into()),
        }
    }
}

enum Fail {
    Start(std::io::Error),
    Timeout,
    Died,
    BadPath,
    Stopped,
}

/// Pregunta al lector de `slot`, que se arranca si hace falta. Solo se conserva si contestó.
fn ask<T: DeserializeOwned>(
    cmd: &WorkerCommand,
    slot: &mut Option<Proc>,
    req: &Request,
    timeout: Duration,
    halt: &dyn Fn() -> bool,
) -> Result<T, Fail> {
    let req = serde_json::to_string(req).map_err(|_| Fail::BadPath)?;
    let mut proc = match slot.take() {
        Some(p) => p,
        None => Proc::start(cmd).map_err(Fail::Start)?,
    };
    writeln!(proc.stdin, "{req}").and_then(|()| proc.stdin.flush()).map_err(|_| Fail::Died)?;
    let start = Instant::now();
    loop {
        let left = timeout.saturating_sub(start.elapsed());
        match proc.lines.recv_timeout(left.min(HALT_EVERY)) {
            Ok(l) => {
                let r = serde_json::from_str(&l).map_err(|_| Fail::Died)?;
                *slot = Some(proc);
                return Ok(r);
            }
            Err(RecvTimeoutError::Disconnected) => return Err(Fail::Died),
            Err(RecvTimeoutError::Timeout) if halt() => return Err(Fail::Stopped),
            Err(RecvTimeoutError::Timeout) if start.elapsed() >= timeout => return Err(Fail::Timeout),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// Un lector. Al soltarlo se detiene.
struct Proc {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
}

impl Proc {
    fn start(cmd: &WorkerCommand) -> std::io::Result<Self> {
        let mut command = Command::new(&cmd.program);
        command.args(&cmd.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Sin ventana de consola y con prioridad baja.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        let mut child = command.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(std::io::Error::other("sin tubería"));
        };
        let (tx, lines) = sync_channel(1);
        thread::spawn(move || forward(BufReader::new(stdout), &tx));
        Ok(Self { child, stdin, lines })
    }
}

pub(crate) fn forward(mut out: impl BufRead, tx: &SyncSender<String>) {
    loop {
        let mut line = String::new();
        match out.by_ref().take(MAX_LINE).read_line(&mut line) {
            Ok(n) if n > 0 => {
                if tx.send(line).is_err() {
                    return;
                }
            }
            _ => return,
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

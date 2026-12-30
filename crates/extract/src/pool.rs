//! El lado que indexa: reparte archivos entre procesos lectores y sobrevive a los que mueren.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use iurefiles_model::Status;

use crate::worker::Request;
use crate::{Extracted, MAX_TEXT};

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
/// Si `on_done` devuelve error, se detiene.
pub fn run<E>(
    cmd: &WorkerCommand,
    workers: usize,
    timeout: Duration,
    jobs: Vec<Job>,
    mut on_done: impl FnMut(Done) -> Result<(), E>,
) -> Result<(), E> {
    let queue = Mutex::new(VecDeque::from(jobs));
    let (tx, rx) = sync_channel::<Done>(workers.max(1) * 2);
    thread::scope(|s| {
        for _ in 0..workers.max(1) {
            let (tx, queue) = (tx.clone(), &queue);
            s.spawn(move || {
                let mut proc: Option<Proc> = None;
                loop {
                    let job = queue.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
                    let Some(job) = job else { break };
                    let start = Instant::now();
                    let result = read_one(cmd, &mut proc, &job, timeout);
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
            on_done(d)?;
        }
        Ok(())
    })
}

fn read_one(cmd: &WorkerCommand, slot: &mut Option<Proc>, job: &Job, timeout: Duration) -> Extracted {
    let mut proc = match slot.take().map_or_else(|| Proc::start(cmd), Ok) {
        Ok(p) => p,
        Err(e) => return Extracted::failed(Status::Error, format!("no arrancó el lector: {e}")),
    };
    match proc.ask(job, timeout) {
        Answer::Ok(r) => {
            *slot = Some(proc);
            r
        }
        Answer::Timeout => Extracted::failed(Status::Tiempo, format!("más de {} s", timeout.as_secs())),
        Answer::Died => Extracted::failed(Status::Caido, "el lector se cerró con este archivo"),
        Answer::BadPath => {
            *slot = Some(proc);
            Extracted::failed(Status::Error, "el nombre no es Unicode")
        }
    }
}

enum Answer {
    Ok(Extracted),
    Timeout,
    Died,
    BadPath,
}

/// Un lector. Al soltarlo se detiene.
struct Proc {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
}

impl Proc {
    fn start(cmd: &WorkerCommand) -> std::io::Result<Self> {
        let mut child = Command::new(&cmd.program)
            .args(&cmd.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(std::io::Error::other("sin tubería"));
        };
        let (tx, lines) = sync_channel(1);
        thread::spawn(move || forward(BufReader::new(stdout), &tx));
        Ok(Self { child, stdin, lines })
    }

    fn ask(&mut self, job: &Job, timeout: Duration) -> Answer {
        let Ok(req) = serde_json::to_string(&Request { path: job.path.clone(), ext: job.ext.clone() }) else {
            return Answer::BadPath;
        };
        if writeln!(self.stdin, "{req}").and_then(|()| self.stdin.flush()).is_err() {
            return Answer::Died;
        }
        match self.lines.recv_timeout(timeout) {
            Ok(l) => serde_json::from_str(&l).map_or(Answer::Died, Answer::Ok),
            Err(RecvTimeoutError::Timeout) => Answer::Timeout,
            Err(RecvTimeoutError::Disconnected) => Answer::Died,
        }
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

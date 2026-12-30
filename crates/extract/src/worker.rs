//! El lado que lee archivos: recibe rutas por la entrada estándar y contesta por la salida.

use std::io::{self, BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use iurefiles_model::Status;
use serde::{Deserialize, Serialize};

use crate::{Extracted, Extractor, PdfEngine};

/// Memoria máxima del proceso. Un archivo que pida más lo tumba a él, no al índice.
#[cfg(target_os = "linux")]
const MAX_MEMORY: u64 = 3 * 1024 * 1024 * 1024;
/// Hay PDF con estructuras muy anidadas.
const STACK: usize = 64 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Request {
    pub path: PathBuf,
    pub ext: String,
}

/// Atiende peticiones hasta que se cierre la entrada.
pub fn serve(engine: PdfEngine) -> io::Result<()> {
    limit_memory();
    let t = std::thread::Builder::new().stack_size(STACK).spawn(move || run(engine))?;
    t.join().unwrap_or_else(|_| Err(io::Error::other("el lector se detuvo")))
}

fn run(engine: PdfEngine) -> io::Result<()> {
    let mut extractor = Extractor::new(engine);
    let stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    for line in stdin.lines() {
        let Ok(req) = serde_json::from_str::<Request>(&line?) else { continue };
        let r = catch_unwind(AssertUnwindSafe(|| extractor.extract(&req.path, &req.ext)))
            .unwrap_or_else(|_| Extracted::failed(Status::Error, "el lector falló con este archivo"));
        serde_json::to_writer(&mut stdout, &r)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn limit_memory() {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let _ = setrlimit(Resource::As, Rlimit { current: Some(MAX_MEMORY), maximum: Some(MAX_MEMORY) });
}

#[cfg(not(target_os = "linux"))]
fn limit_memory() {}

//! El lado que lee archivos: recibe rutas por la entrada estándar y contesta por la salida.

use std::io::{self, BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use iurefiles_model::Status;
use serde::{Deserialize, Serialize};

use crate::picture::{Picture, PictureRequest, picture};
use crate::view::{View, view};
use crate::{ExtractError, Extracted, Extractor, PdfEngine};

/// Memoria máxima del proceso. Un archivo que pida más lo tumba a él, no al índice.
#[cfg(target_os = "linux")]
const MAX_MEMORY: u64 = 3 * 1024 * 1024 * 1024;
/// Hay PDF con estructuras muy anidadas.
const STACK: usize = 64 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Request {
    pub path: PathBuf,
    pub ext: String,
    /// Si viene, se pide una imagen en lugar del texto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<PictureRequest>,
    /// Se pide el archivo listo para mirarse, no su texto para el índice.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub view: bool,
}

/// Atiende peticiones hasta que se cierre la entrada.
pub fn serve(engine: PdfEngine) -> io::Result<()> {
    // Antes de crear hilos: los límites se heredan.
    limit(true, engine == PdfEngine::Interno);
    let t = std::thread::Builder::new().stack_size(STACK).spawn(move || run(engine))?;
    t.join().unwrap_or_else(|_| Err(io::Error::other("el lector se detuvo")))
}

fn run(engine: PdfEngine) -> io::Result<()> {
    let mut extractor = Extractor::new(engine);
    let stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    for line in stdin.lines() {
        let Ok(req) = serde_json::from_str::<Request>(&line?) else { continue };
        match req.picture {
            Some(p) => {
                let r: Result<Picture, String> =
                    catch_unwind(AssertUnwindSafe(|| picture(&req.path, &req.ext, p).map_err(|e| e.to_string())))
                        .unwrap_or_else(|_| Err("el lector falló con este archivo".into()));
                serde_json::to_writer(&mut stdout, &r)?;
            }
            None if req.view => {
                let r: Result<View, String> = catch_unwind(AssertUnwindSafe(|| {
                    view(&req.path, &req.ext).map_err(|e| match e {
                        ExtractError::Protected => String::new(),
                        ExtractError::Other(e) => e,
                    })
                }))
                .unwrap_or_else(|_| Err("el lector falló con este archivo".into()));
                serde_json::to_writer(&mut stdout, &r)?;
            }
            None => {
                let r = catch_unwind(AssertUnwindSafe(|| extractor.extract(&req.path, &req.ext)))
                    .unwrap_or_else(|_| Extracted::failed(Status::Error, "el lector falló con este archivo"));
                serde_json::to_writer(&mut stdout, &r)?;
            }
        }
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }
    Ok(())
}

/// Atiende al reproductor, con los mismos límites salvo la prioridad: ahí el tiempo sí importa.
pub fn serve_media() -> io::Result<()> {
    limit(false, true);
    let t = std::thread::Builder::new().stack_size(STACK).spawn(iurefiles_media::worker::serve)?;
    t.join().unwrap_or_else(|_| Err(io::Error::other("el reproductor se detuvo")))
}

/// Memoria acotada, prioridad baja (`calm`) y, en modo `sealed`, sin poder escribir archivos ni conectarse.
/// Lo que el sistema no admita se omite: son defensas adicionales.
#[cfg(target_os = "linux")]
fn limit(calm: bool, sealed: bool) {
    use rustix::process::{Resource, Rlimit, Signal, nice, set_parent_process_death_signal, setrlimit};
    let _ = setrlimit(Resource::As, Rlimit { current: Some(MAX_MEMORY), maximum: Some(MAX_MEMORY) });
    // Un volcado de memoria dejaría en disco el texto del archivo.
    let _ = setrlimit(Resource::Core, Rlimit { current: Some(0), maximum: Some(0) });
    if calm {
        let _ = nice(15);
    }
    // Si quien indexa muere mientras este proceso está atorado, no queda huérfano.
    let _ = set_parent_process_death_signal(Some(Signal::KILL));
    if sealed {
        let _ = seal();
    }
}

#[cfg(target_os = "linux")]
fn seal() -> Result<(), landlock::RulesetError> {
    use landlock::{ABI, Access, AccessFs, AccessNet, Ruleset, RulesetAttr};
    // Se declara lo que se vigila y no se permite nada de ello; leer no se vigila.
    Ruleset::default()
        .handle_access(AccessFs::from_write(ABI::V5))?
        .handle_access(AccessNet::from_all(ABI::V5))?
        .create()?
        .restrict_self()?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn limit(_: bool, _: bool) {}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    /// Landlock vale para el hilo que lo pide y los que cree: aquí se prueba en uno aparte.
    #[test]
    fn sellado_no_escribe_ni_se_conecta() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("original.txt");
        std::fs::write(&f, "hola").unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let dir = d.path().to_path_buf();
        std::thread::spawn(move || {
            super::seal().unwrap();
            let probe = std::fs::write(dir.join("nuevo.txt"), "x");
            if probe.is_ok() {
                eprintln!("este núcleo no tiene Landlock; no hay nada que probar");
                return;
            }
            assert_eq!(std::fs::read_to_string(&f).unwrap(), "hola");
            assert!(std::fs::OpenOptions::new().write(true).open(&f).is_err());
            assert!(std::fs::remove_file(&f).is_err());
            assert!(std::fs::rename(&f, dir.join("otro.txt")).is_err());
            // La red llegó después (núcleo 6.7).
            if let Err(e) = std::net::TcpStream::connect(at) {
                assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
            }
        })
        .join()
        .unwrap();
    }
}

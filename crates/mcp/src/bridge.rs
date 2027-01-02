//! El paso a la ventana abierta, que es quien tiene el índice: para `iurefiles --mcp` y para IureDesk,
//! cada uno con su permiso.
//!
//! En Linux y macOS es un socket dentro de la carpeta del índice, donde solo entra su dueño. En
//! Windows, un puerto que solo se ve desde el propio equipo. En los dos casos hay que presentar una
//! clave al azar que se guarda en esa misma carpeta y cambia cada vez que se abre.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use iurefiles_store::Store;
use serde_json::{Value, json};

use crate::desk::{Desk, answer as for_desk};
use crate::tools::{Failure, call};

const FILE: &str = "puente.json";
const MAX_ASK: u64 = 1 << 20;
const MAX_ANSWER: u64 = 8 << 20;
const MAX_CLIENTS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(20);

#[cfg(unix)]
mod wire {
    use std::io;
    pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};
    use std::path::Path;

    pub fn listen(dir: &Path) -> io::Result<(Listener, String)> {
        let p = dir.join("puente.sock");
        // De una vez anterior que no se cerró bien; el índice abierto garantiza que nadie más lo usa.
        let _ = std::fs::remove_file(&p);
        Ok((Listener::bind(&p)?, p.to_string_lossy().into_owned()))
    }

    pub fn connect(dir: &Path, _: &str) -> io::Result<Stream> {
        Stream::connect(dir.join("puente.sock"))
    }

    pub fn clean(dir: &Path) {
        let _ = std::fs::remove_file(dir.join("puente.sock"));
    }
}

#[cfg(not(unix))]
mod wire {
    use std::io;
    use std::net::{Ipv4Addr, SocketAddr};
    pub use std::net::{TcpListener as Listener, TcpStream as Stream};
    use std::path::Path;
    use std::time::Duration;

    pub fn listen(_: &Path) -> io::Result<(Listener, String)> {
        let l = Listener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let at = l.local_addr()?.to_string();
        Ok((l, at))
    }

    pub fn connect(_: &Path, at: &str) -> io::Result<Stream> {
        let at: SocketAddr = at.parse().map_err(io::Error::other)?;
        // Un archivo alterado no puede mandarnos a otra máquina.
        if !at.ip().is_loopback() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Stream::connect_timeout(&at, Duration::from_secs(3))
    }

    pub fn clean(_: &Path) {}
}

fn ready(s: &wire::Stream) -> std::io::Result<()> {
    s.set_read_timeout(Some(TIMEOUT))?;
    s.set_write_timeout(Some(TIMEOUT))
}

/// Un archivo que solo puede leer su dueño, puesto en su lugar de una vez.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, path)
}

/// Compara sin que el tiempo delate cuánto se acertó.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn line(r: impl Read, max: u64) -> std::io::Result<Value> {
    let mut out = Vec::new();
    BufReader::new(r.take(max)).read_until(b'\n', &mut out)?;
    if out.last() != Some(&b'\n') {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(serde_json::from_slice(&out)?)
}

/// La ventana contestando. Al soltarlo, deja de hacerlo.
pub struct Bridge {
    dir: PathBuf,
    at: String,
    stop: Arc<AtomicBool>,
}

/// Qué carpetas se pueden ver en este momento.
pub type Allowed = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

impl Bridge {
    /// `dir`: la carpeta del índice, que ya es privada.
    pub fn start(store: &Arc<Store>, dir: &Path, allowed: Allowed, desk: Desk) -> std::io::Result<Self> {
        let mut key = [0u8; 32];
        getrandom::getrandom(&mut key).map_err(|e| std::io::Error::other(e.to_string()))?;
        let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let (l, at) = wire::listen(dir)?;
        write_private(&dir.join(FILE), &json!({"en": at, "clave": key}).to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let me = Self { dir: dir.into(), at, stop: Arc::clone(&stop) };
        // Débil: quien quiera cerrar el índice no espera a este hilo.
        let store = Arc::downgrade(store);
        let busy = Arc::new(AtomicUsize::new(0));
        std::thread::Builder::new().name("puente".into()).spawn(move || {
            for s in l.incoming() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(s) = s else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                if busy.load(Ordering::Relaxed) >= MAX_CLIENTS {
                    continue;
                }
                busy.fetch_add(1, Ordering::Relaxed);
                let (store, key, stop) = (store.clone(), key.clone(), Arc::clone(&stop));
                let (allowed, desk, busy) = (Arc::clone(&allowed), desk.clone(), Arc::clone(&busy));
                std::thread::spawn(move || {
                    let _ = answer(s, &key, |app, tool, args| {
                        let gone = || Failure::Tool(crate::tools::OFF.into());
                        if stop.load(Ordering::Relaxed) {
                            return Err(gone());
                        }
                        let store = store.upgrade().ok_or_else(gone)?;
                        match app {
                            None => call(&store, &allowed(), tool, args),
                            Some("iuredesk") => for_desk(&store, &desk, tool, args),
                            Some(other) => Err(Failure::Params(format!("unknown app: {other}"))),
                        }
                    });
                    busy.fetch_sub(1, Ordering::Relaxed);
                });
            }
        })?;
        Ok(me)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_file(self.dir.join(FILE));
        // Lo despierta para que termine.
        let _ = wire::connect(&self.dir, &self.at);
        wire::clean(&self.dir);
    }
}

fn answer(
    s: wire::Stream,
    key: &str,
    call: impl Fn(Option<&str>, &str, &Value) -> Result<Value, Failure>,
) -> std::io::Result<()> {
    ready(&s)?;
    let ask = line(&s, MAX_ASK)?;
    if !same(ask.get("clave").and_then(Value::as_str).unwrap_or_default(), key) {
        return Ok(());
    }
    let tool = ask.get("herramienta").and_then(Value::as_str).unwrap_or_default();
    let app = ask.get("app").map(|a| a.as_str().unwrap_or_default());
    let v = match call(app, tool, ask.get("args").unwrap_or(&Value::Null)) {
        Ok(v) => json!({"bien": v}),
        Err(Failure::Params(e)) => json!({"mal": e}),
        Err(Failure::Tool(e)) => json!({"falla": e}),
    };
    let mut s = &s;
    writeln!(s, "{v}")
}

/// Pide algo a la ventana abierta. `None` si no hay ninguna que conteste.
pub fn ask(dir: &Path, tool: &str, args: &Value) -> Option<Result<Value, Failure>> {
    ask_as(dir, None, tool, args)
}

/// Lo mismo, en nombre de otra de nuestras aplicaciones.
pub fn ask_as(dir: &Path, app: Option<&str>, tool: &str, args: &Value) -> Option<Result<Value, Failure>> {
    let at: Value = serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok()?;
    let mut s = wire::connect(dir, at.get("en")?.as_str()?).ok()?;
    ready(&s).ok()?;
    let mut ask = json!({"clave": at.get("clave")?, "herramienta": tool, "args": args});
    if let (Some(app), Some(o)) = (app, ask.as_object_mut()) {
        o.insert("app".into(), app.into());
    }
    writeln!(s, "{ask}").ok()?;
    let v = line(&s, MAX_ANSWER).ok()?;
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    if let Some(v) = v.get("bien") {
        return Some(Ok(v.clone()));
    }
    Some(Err(match text("mal") {
        Some(e) => Failure::Params(e),
        None => Failure::Tool(text("falla")?),
    }))
}

/// Borra lo que haya quedado de una ventana que no se cerró bien.
pub fn clean(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(FILE));
    wire::clean(dir);
}

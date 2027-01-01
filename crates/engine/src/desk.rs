//! El puente de IureDesk, desde este lado: una pregunta por conexión, sin salir del equipo.
//!
//! Lo que contesta se trata como ajeno: con tope de tamaño y de tiempo.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const VERSION: u64 = 1;
const MAX_FILE: u64 = 64 * 1024;
const MAX_ANSWER: u64 = 16 << 20;
const CONNECT: Duration = Duration::from_secs(2);
const TIMEOUT: Duration = Duration::from_secs(40);

/// Por qué no se pudo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// IureDesk no está abierto.
    Closed,
    /// Es una versión que todavía no sabe de anexos.
    Old,
    Other(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Fail::Closed => "IureDesk no está abierto",
            Fail::Old => "IureDesk es de una versión anterior",
            Fail::Other(e) => e,
        })
    }
}

#[derive(Deserialize)]
struct File {
    v: u64,
    token: String,
    #[serde(default)]
    store: String,
    transport: String,
    #[cfg(unix)]
    #[serde(default)]
    path: Option<PathBuf>,
    #[serde(default)]
    addr: Option<SocketAddr>,
}

/// Las ventanas que dicen estar abiertas. La de los datos de muestra, al final.
fn windows(dir: &Path) -> Vec<File> {
    let Ok(list) = std::fs::read_dir(dir) else { return Vec::new() };
    let read = |p: PathBuf| {
        let name = p.file_name()?.to_str()?;
        if !name.starts_with("bridge-") || !name.ends_with(".json") {
            return None;
        }
        let mut t = String::new();
        std::fs::File::open(&p).ok()?.take(MAX_FILE).read_to_string(&mut t).ok()?;
        serde_json::from_str::<File>(&t).ok().filter(|f| f.v == VERSION)
    };
    let mut all: Vec<File> = list.take(200).flatten().filter_map(|e| read(e.path())).collect();
    all.sort_by_key(|f| (Path::new(&f.store).ends_with("sample"), f.store.clone()));
    all
}

trait Conn: Read + Write {}
impl<T: Read + Write> Conn for T {}

fn connect(f: &File) -> Option<Box<dyn Conn>> {
    match f.transport.as_str() {
        #[cfg(unix)]
        "unix" => {
            let s = std::os::unix::net::UnixStream::connect(f.path.as_ref()?).ok()?;
            s.set_read_timeout(Some(TIMEOUT)).and(s.set_write_timeout(Some(TIMEOUT))).ok()?;
            Some(Box::new(s))
        }
        "tcp" => {
            // Nunca fuera de este equipo, diga lo que diga el archivo.
            let addr = f.addr.filter(|a| a.ip().is_loopback())?;
            let s = TcpStream::connect_timeout(&addr, CONNECT).ok()?;
            s.set_read_timeout(Some(TIMEOUT)).and(s.set_write_timeout(Some(TIMEOUT))).ok()?;
            Some(Box::new(s))
        }
        _ => None,
    }
}

#[derive(Deserialize)]
struct Answer {
    ok: bool,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    value: Value,
    #[serde(default)]
    error: String,
}

fn ask(dir: &Path, mut req: Value) -> Result<Value, Fail> {
    let (mut conn, token) = windows(dir).into_iter().find_map(|f| Some((connect(&f)?, f.token))).ok_or(Fail::Closed)?;
    if let Some(o) = req.as_object_mut() {
        o.insert("v".into(), VERSION.into());
        o.insert("token".into(), token.into());
    }
    // Se cerró a la mitad, o no contesta: para quien pregunta es lo mismo.
    let broken = |_| Fail::Closed;
    writeln!(conn, "{req}").and_then(|()| conn.flush()).map_err(broken)?;
    let mut line = String::new();
    BufReader::new(conn.take(MAX_ANSWER)).read_line(&mut line).map_err(broken)?;
    if line.is_empty() {
        return Err(Fail::Closed);
    }
    let a: Answer = serde_json::from_str(&line).map_err(|e| Fail::Other(e.to_string()))?;
    match (a.ok, a.kind.as_str()) {
        (true, _) => Ok(a.value),
        // Todo lo que se pregunta aquí está bien preguntado: si no lo entiende, es que no lo conoce.
        (false, "params") => Err(Fail::Old),
        _ => Err(Fail::Other(a.error.chars().take(300).collect())),
    }
}

pub(crate) fn call<T: DeserializeOwned>(dir: &Path, op: &str, args: Value) -> Result<T, Fail> {
    let v = ask(dir, json!({"op": op, "args": args}))?;
    serde_json::from_value(v).map_err(|e| Fail::Other(e.to_string()))
}

/// Le pide a la ventana abierta que muestre algo.
pub(crate) fn open(dir: &Path, link: &str) -> Result<(), Fail> {
    ask(dir, json!({"open": [link]})).map(|_| ())
}

/// El enlace de un mensaje por su `Message-ID`.
pub fn link(message: &str) -> String {
    let mut s = String::from("iuredesk://message/");
    for b in message.trim().trim_start_matches('<').trim_end_matches('>').bytes() {
        if b.is_ascii_alphanumeric() || b"-._~@".contains(&b) {
            s.push(b.into());
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

//! IureOCR (`IureOCR --mcp`): OCR de escaneados y, como alternativa, texto de PDF con pdfium.
//!
//! Solo `ocr_text` y `extract_text`, que no escriben nada. `ocr_file` queda fuera a propósito: deja
//! un PDF y un `.txt` junto al original, e IureFiles no crea archivos en las carpetas del usuario.

use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use iurefiles_model::Status;

use serde_json::{Value, json};

use crate::pool::forward;
use crate::{ExtractError, Extracted, TextBuf, hyphens};

/// Lo más que entrega IureOCR por llamada.
const MAX_CHARS: u64 = 200_000;
/// Vueltas máximas por documento.
const MAX_CALLS: usize = 1000;
/// Una página normal toma segundos; más que esto es que algo se atoró.
const PAGE_TIMEOUT: Duration = Duration::from_secs(120);
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// Leyendo PDF, el límite por archivo lo pone quien lanzó al lector.
const NO_TIMEOUT: Duration = Duration::from_secs(24 * 3600);

pub(crate) struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    seq: u64,
    broken: bool,
}

impl Client {
    pub fn start(bin: &Path) -> Result<Self, ExtractError> {
        let mut cmd = Command::new(bin);
        // En su propio grupo, Ctrl+C no le llega: al cerrarse nuestra tubería se detiene solo y
        // alcanza a borrar las imágenes temporales de las páginas.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x200); // CREATE_NEW_PROCESS_GROUP
        let mut child = cmd.arg("--mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(ExtractError::Other("no se pudo hablar con IureOCR".into()));
        };
        let (tx, lines) = sync_channel(16);
        thread::spawn(move || forward(BufReader::new(stdout), &tx));
        let mut c = Self { child, stdin, lines, seq: 0, broken: false };
        c.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "iurefiles", "version": env!("CARGO_PKG_VERSION")}}),
            START_TIMEOUT,
        )?;
        c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        Ok(c)
    }

    pub fn alive(&self) -> bool {
        !self.broken
    }

    pub fn text(&mut self, path: &Path) -> Result<TextBuf, ExtractError> {
        let mut out = TextBuf::default();
        let mut from = 1u64;
        for _ in 0..MAX_CALLS {
            let args = json!({"path": path, "start_page": from, "max_chars": MAX_CHARS});
            let v = self.tool("extract_text", args, NO_TIMEOUT)?;
            push_pages(&mut out, &v);
            let more = v.get("truncated").and_then(Value::as_bool) == Some(true) && !out.full;
            match v.get("toPage").and_then(Value::as_u64) {
                Some(last) if more && last >= from => from = last + 1,
                _ => break,
            }
        }
        out.s = hyphens::resolve(&out.s);
        Ok(out)
    }

    /// Llama a una herramienta y devuelve sus datos.
    fn tool(&mut self, name: &str, args: Value, timeout: Duration) -> Result<Value, ExtractError> {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}), timeout)?;
        let body = r.pointer("/content/0/text").and_then(Value::as_str).unwrap_or_default();
        if r.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(if body.to_lowercase().contains("password") {
                ExtractError::Protected
            } else {
                ExtractError::Other(body.to_string())
            });
        }
        match r.get("structuredContent") {
            Some(v) => Ok(v.clone()),
            None => Ok(serde_json::from_str(body)?),
        }
    }

    fn send(&mut self, v: &Value) -> Result<(), ExtractError> {
        let r = writeln!(self.stdin, "{v}").and_then(|()| self.stdin.flush());
        self.broken |= r.is_err();
        Ok(r?)
    }

    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, ExtractError> {
        self.seq += 1;
        let id = self.seq;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let deadline = Instant::now() + timeout;
        loop {
            let line = match self.lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(l) => l,
                Err(RecvTimeoutError::Disconnected) => {
                    self.broken = true;
                    return Err(ExtractError::Other("IureOCR se cerró".into()));
                }
                Err(RecvTimeoutError::Timeout) => {
                    // Cancelar antes de matarlo le deja borrar su carpeta temporal, que tiene
                    // imágenes de las páginas, y detener a Tesseract.
                    let cancel =
                        json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id}});
                    let _ = self.send(&cancel);
                    thread::sleep(Duration::from_secs(1));
                    self.broken = true;
                    return Err(ExtractError::Other(format!("IureOCR tardó más de {} s", timeout.as_secs())));
                }
            };
            let Ok(mut v) = serde_json::from_str::<Value>(&line) else { continue };
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(e) = v.pointer("/error/message").and_then(Value::as_str) {
                return Err(ExtractError::Other(e.to_string()));
            }
            return Ok(v.get_mut("result").map(Value::take).unwrap_or_default());
        }
    }
}

/// Agrega el texto de una respuesta, sin las marcas de página.
fn push_pages(out: &mut TextBuf, v: &Value) {
    for l in v.get("text").and_then(Value::as_str).unwrap_or_default().lines() {
        if !is_page_mark(l) {
            // Hasta la 0.6.2, el guion que corta una palabra al final del renglón llega así.
            out.push(&l.replace(['\u{2}', '\u{fffe}'], "-\n"));
            out.push("\n");
        }
    }
}

/// OCR de escaneados. IureOCR ya es otro proceso: si un archivo lo tumba, se vuelve a arrancar.
pub struct Ocr {
    bin: PathBuf,
    client: Option<Client>,
}

/// Lo que se reconoció de un archivo.
#[derive(Clone, Debug)]
pub struct OcrRead {
    pub result: Extracted,
    /// Páginas que pasaron por el OCR; las que ya traían texto no cuentan.
    pub ocr_pages: u64,
}

impl Ocr {
    /// Arranca IureOCR y comprueba que sirva: que tenga `ocr_text` y encuentre a Tesseract.
    pub fn start(bin: &Path) -> Result<Self, String> {
        let check = || -> Result<Client, ExtractError> {
            let mut c = Client::start(bin)?;
            let list = c.request("tools/list", json!({}), START_TIMEOUT)?;
            let has = list
                .get("tools")
                .and_then(Value::as_array)
                .is_some_and(|t| t.iter().any(|t| t.get("name").and_then(Value::as_str) == Some("ocr_text")));
            if !has {
                return Err(ExtractError::Other(
                    "esta versión no tiene `ocr_text`; hace falta una posterior a la 0.6.2".into(),
                ));
            }
            c.tool("ocr_languages", json!({}), START_TIMEOUT)?;
            Ok(c)
        };
        match check() {
            Ok(c) => Ok(Self { bin: bin.to_path_buf(), client: Some(c) }),
            Err(e) => Err(format!("no se puede usar IureOCR ({}): {}", bin.display(), message(e))),
        }
    }

    /// Lee hasta `max_pages` páginas, de una en una para poder avisar del avance y detectar cuál se
    /// atora. `on_page` recibe la página leída y el total.
    pub fn read(&mut self, path: &str, max_pages: u64, mut on_page: impl FnMut(u64, u64)) -> OcrRead {
        let mut out = TextBuf::default();
        let (mut page, mut ocr_pages, mut error) = (1u64, 0u64, None);
        loop {
            match self.page(path, page) {
                Ok(v) => {
                    push_pages(&mut out, &v);
                    let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
                    let total = n("totalPages");
                    ocr_pages += n("ocrPages");
                    on_page(page, total);
                    if page >= total || out.full {
                        break;
                    }
                    if page >= max_pages {
                        out.full = true;
                        break;
                    }
                    page += 1;
                }
                Err(e) => {
                    error = Some(format!("OCR, página {page}: {}", message(e)).chars().take(300).collect());
                    break;
                }
            }
        }
        out.s = hyphens::resolve(&out.s);
        let status = match (&error, out.s.trim().is_empty()) {
            (_, false) => Status::Leido,
            (None, true) => Status::SinTexto,
            (Some(_), true) => Status::Error,
        };
        let truncated = out.full || (error.is_some() && status == Status::Leido);
        OcrRead { result: Extracted { status, text: out.s, truncated, error, scan: true }, ocr_pages }
    }

    fn page(&mut self, path: &str, page: u64) -> Result<Value, ExtractError> {
        let mut c = match self.client.take() {
            Some(c) => c,
            None => Client::start(&self.bin)?,
        };
        let args = json!({"path": path, "start_page": page, "end_page": page, "max_chars": MAX_CHARS});
        let r = c.tool("ocr_text", args, PAGE_TIMEOUT);
        if c.alive() {
            self.client = Some(c);
        }
        r
    }
}

fn message(e: ExtractError) -> String {
    match e {
        ExtractError::Protected => "pide contraseña".into(),
        ExtractError::Other(e) => e,
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `--- página 3 ---`, que IureOCR pone entre páginas.
fn is_page_mark(l: &str) -> bool {
    l.strip_prefix("--- ")
        .and_then(|l| l.strip_suffix(" ---"))
        .and_then(|l| l.split_once(' '))
        .is_some_and(|(_, n)| n.chars().all(|c| c.is_ascii_digit()))
}

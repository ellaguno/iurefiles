//! Texto de PDF con IureOCR (`IureOCR --mcp`), que usa pdfium.
//!
//! Solo `extract_text`, que no escribe nada. `ocr_file` queda fuera a propósito: deja un PDF y un
//! `.txt` junto al original, e IureFiles no crea archivos en las carpetas del usuario.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

use crate::{ExtractError, TextBuf};

/// Lo más que entrega IureOCR por llamada.
const MAX_CHARS: u64 = 200_000;
const MAX_LINE: u64 = 64 * 1024 * 1024;
/// Vueltas máximas por documento.
const MAX_CALLS: usize = 1000;

pub(crate) struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    seq: u64,
    broken: bool,
}

impl Client {
    pub fn start(bin: &Path) -> Result<Self, ExtractError> {
        let mut child = Command::new(bin)
            .arg("--mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(ExtractError::Other("no se pudo hablar con IureOCR".into()));
        };
        let mut c = Self { child, stdin, stdout: BufReader::new(stdout), seq: 0, broken: false };
        c.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "iurefiles", "version": env!("CARGO_PKG_VERSION")}}),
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
            let r = self.request(
                "tools/call",
                json!({"name": "extract_text",
                       "arguments": {"path": path, "start_page": from, "max_chars": MAX_CHARS}}),
            )?;
            let body = r.pointer("/content/0/text").and_then(Value::as_str).unwrap_or_default();
            if r.get("isError").and_then(Value::as_bool) == Some(true) {
                return Err(if body.to_lowercase().contains("password") {
                    ExtractError::Protected
                } else {
                    ExtractError::Other(body.to_string())
                });
            }
            let v = match r.get("structuredContent") {
                Some(v) => v.clone(),
                None => serde_json::from_str(body)?,
            };
            for l in v.get("text").and_then(Value::as_str).unwrap_or_default().lines() {
                if !is_page_mark(l) {
                    // PDFium marca así el guion que corta una palabra al final del renglón.
                    l.split(['\u{2}', '\u{fffe}']).for_each(|p| out.push(p));
                    out.push("\n");
                }
            }
            let more = v.get("truncated").and_then(Value::as_bool) == Some(true) && !out.full;
            match v.get("toPage").and_then(Value::as_u64) {
                Some(last) if more && last >= from => from = last + 1,
                _ => break,
            }
        }
        Ok(out)
    }

    fn send(&mut self, v: &Value) -> Result<(), ExtractError> {
        let r = writeln!(self.stdin, "{v}").and_then(|()| self.stdin.flush());
        self.broken |= r.is_err();
        Ok(r?)
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, ExtractError> {
        self.seq += 1;
        let id = self.seq;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let mut line = String::new();
            let n = self.stdout.by_ref().take(MAX_LINE).read_line(&mut line)?;
            if n == 0 {
                self.broken = true;
                return Err(ExtractError::Other("IureOCR se cerró".into()));
            }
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

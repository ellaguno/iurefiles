//! `iurefiles --mcp` de verdad, con la ventana cerrada y con la ventana abierta.
#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use iurefiles_mcp::Desk;
use iurefiles_mcp::bridge::Bridge;
use iurefiles_model::{FileRecord, Kind, Status};
use iurefiles_store::{Store, StoreKey};
use serde_json::{Value, json};

struct Client {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    id: u64,
}

impl Client {
    fn start(dir: &Path, key: &StoreKey) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_iurefiles"))
            .arg("--mcp")
            .env("IUREFILES_DATOS", dir)
            .env("IUREFILES_LLAVE", key.to_hex().as_str())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (to, from) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        Self { child, to, from, id: 0 }
    }

    fn ask(&mut self, method: &str, params: &Value) -> Value {
        self.id += 1;
        writeln!(self.to, "{}", json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params})).unwrap();
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], self.id);
        v["result"].clone()
    }

    fn call(&mut self, tool: &str, args: &Value) -> Value {
        self.ask("tools/call", &json!({"name": tool, "arguments": args}))
    }
}

/// Lo que ve un asistente con una carpeta permitida y otra no.
fn check(c: &mut Client) {
    let found = c.call("buscar_archivos", &json!({"consulta": "renta"}));
    assert_eq!(found["structuredContent"]["total"], 1, "{found}");
    let id = &found["structuredContent"]["resultados"][0]["id"];
    let read = c.call("leer_archivo", &json!({"id": id}));
    assert_eq!(read["structuredContent"]["texto"], "la renta de marzo");
    let hidden = c.call("leer_archivo", &json!({"id": 2}));
    assert_eq!(
        (&hidden["isError"], &hidden["content"]),
        (&json!(true), &c.call("leer_archivo", &json!({"id": 9}))["content"])
    );
    let state = c.call("estado_indice", &json!({}));
    assert_eq!(state["structuredContent"]["archivos"], 1);
    for v in [&found, &read, &hidden, &state] {
        assert!(!v.to_string().contains("ecreto"), "{v}");
    }
}

fn is_off(c: &mut Client) {
    let r = c.call("buscar_archivos", &json!({"consulta": "renta"}));
    assert_eq!(r["isError"], true, "{r}");
    assert!(!r.to_string().contains("marzo"));
}

#[test]
fn con_la_ventana_cerrada_y_abierta() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("indice");
    let key = StoreKey::generate().unwrap();
    // Sin índice no lo crea.
    let mut c = Client::start(&dir, &key);
    is_off(&mut c);
    assert!(!dir.exists());

    let sep = std::path::MAIN_SEPARATOR;
    let at = |p: &str| p.replace('/', &sep.to_string());
    let (open, shut) = (at("/casa/Trabajo"), at("/casa/Secreto"));
    let store = Store::create(&dir, Some(&key)).unwrap();
    let mut w = store.writer().unwrap();
    for (id, path, body) in
        [(1, at("/casa/Trabajo/a.txt"), "la renta de marzo"), (2, at("/casa/Secreto/b.txt"), "la renta Secreto")]
    {
        let rec = FileRecord {
            id,
            size: 9,
            mtime: 1,
            ext: "txt".into(),
            kind: Kind::Texto,
            status: Status::Leido,
            chars: 0,
            truncated: false,
            ms: 0,
            error: None,
            scan: false,
            ocr: false,
            remote: false,
        };
        w.put(&path, &rec, body).unwrap();
    }
    w.finish().unwrap();
    let config = |on: bool| json!({"sources": [open, shut], "assistants": {"on": on, "folders": [open]}}).to_string();

    // Cerrada: apagada por omisión; luego, con permiso.
    drop(store);
    is_off(&mut c);
    let allow = |on| Store::open(&dir, Some(&key)).unwrap().set_meta("config", &config(on)).unwrap();
    allow(true);
    let tools = c.ask("tools/list", &json!({}));
    assert_eq!(tools["tools"].as_array().unwrap().len(), 3);
    check(&mut c);
    allow(false);
    is_off(&mut c);

    // Abierta: el índice es de la ventana, y el mismo asistente sigue funcionando.
    let store = Arc::new(Store::open(&dir, Some(&key)).unwrap());
    let allowed = Arc::new(Mutex::new(vec![open.clone()]));
    let now = Arc::clone(&allowed);
    let b = Bridge::start(&store, &dir, Arc::new(move || now.lock().unwrap().clone()), Desk::off()).unwrap();
    check(&mut c);
    allowed.lock().unwrap().clear();
    is_off(&mut c);
    // Abierta y sin permiso: tampoco hay por dónde preguntar.
    drop(b);
    is_off(&mut c);
    drop(store);

    drop(c.to);
    assert!(c.child.wait().unwrap().success());
}

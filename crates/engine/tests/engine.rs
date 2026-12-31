//! El motor completo con un lector de mentira que contesta el contenido del archivo.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iurefiles_engine::passes::ReadOptions;
use iurefiles_engine::{Answer, Ask, Command, Engine, Finder, Options, Pause, Phase, SourceState, Wake};
use iurefiles_extract::pool::WorkerCommand;
use iurefiles_model::Kind;
use iurefiles_store::{Search, Store, StoreKey};

const WORKER: &str = r#"while read -r l; do
    p=$(echo "$l" | sed 's/.*"path":"\([^"]*\)".*/\1/')
    [ -n "$LENTO" ] && sleep 0.3
    echo "{\"status\":\"leido\",\"text\":\"$(cat "$p")\",\"truncated\":false,\"error\":null}"
done"#;

struct T {
    docs: PathBuf,
    index: PathBuf,
    key: StoreKey,
    _d: tempfile::TempDir,
}

struct Running {
    store: Arc<Store>,
    engine: Engine,
}

impl T {
    fn new() -> Self {
        let d = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(d.path()).unwrap();
        fs::create_dir(root.join("docs")).unwrap();
        Self { docs: root.join("docs"), index: root.join("indice"), key: StoreKey::generate().unwrap(), _d: d }
    }

    fn write(&self, name: &str, text: &str) {
        let p = self.docs.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn start(&self) -> Running {
        self.start_with(WORKER)
    }

    fn start_with(&self, script: &str) -> Running {
        let store = Arc::new(Store::create(&self.index, Some(&self.key)).unwrap());
        let worker = WorkerCommand { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()] };
        let mut read = ReadOptions::new(worker);
        read.readers = 1;
        let op = Options { read, own: self.index.clone(), watch: true };
        let engine = Engine::start(Arc::clone(&store), op, wake()).unwrap();
        Running { store, engine }
    }
}

fn wake() -> Wake {
    Arc::new(|| {})
}

impl Running {
    fn find(&self, q: &str) -> Vec<String> {
        let r = self.store.find(&Search { text: q.into(), limit: 100, ..Search::default() }).unwrap();
        let mut v: Vec<_> = self.store.records(&r.ids).unwrap().into_iter().map(|(p, _)| name(&p)).collect();
        v.sort();
        v
    }

    fn until(&self, what: &str, f: impl Fn(&Self) -> bool) {
        let t = Instant::now();
        while !f(self) {
            assert!(t.elapsed() < Duration::from_secs(20), "no pasó: {what}; {:?}", self.engine.status());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn ready(&self) {
        self.until("terminar", |r| {
            let s = r.engine.status();
            s.phase == Phase::Idle && s.pending == 0 && s.sources.iter().all(|s| s.state != SourceState::New)
        });
    }
}

fn name(p: &str) -> String {
    Path::new(p).file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn sigue_los_cambios_de_una_carpeta() {
    let t = T::new();
    t.write("a.txt", "manzana");
    t.write("sub/b.txt", "pera");
    let r = t.start();
    r.engine.send(Command::Add(t.docs.clone()));
    r.until("leer", |r| r.find("manzana") == ["a.txt"] && r.find("pera") == ["b.txt"]);
    r.ready();
    let s = r.engine.status();
    assert_eq!((s.files, s.sources.len(), s.sources[0].files), (2, 1, 2));
    assert!(s.sources[0].watched);
    // Uno nuevo en una carpeta nueva, uno que cambia y uno que se va.
    t.write("nueva/c.txt", "uva");
    t.write("a.txt", "ciruela roja");
    fs::remove_file(t.docs.join("sub/b.txt")).unwrap();
    r.until("ver los cambios", |r| r.find("uva") == ["c.txt"] && r.find("ciruela") == ["a.txt"]);
    assert!(r.find("pera").is_empty() && r.find("manzana").is_empty());
    // La carpeta nueva también quedó vigilada.
    r.ready();
    t.write("nueva/d.txt", "melon");
    r.until("ver la carpeta nueva", |r| r.find("melon") == ["d.txt"]);
}

#[test]
fn recuerda_todo_al_reabrir() {
    let t = T::new();
    t.write("a.txt", "manzana");
    let r = t.start();
    r.engine.send(Command::Add(t.docs.clone()));
    r.until("leer", |r| r.find("manzana") == ["a.txt"]);
    drop(r);
    t.write("b.txt", "pera");
    let r = t.start();
    assert_eq!(r.engine.config().sources, std::slice::from_ref(&t.docs));
    r.until("alcanzar lo que cambió cerrado", |r| r.find("pera") == ["b.txt"]);
    assert_eq!(r.find("manzana"), ["a.txt"]);
}

/// Una versión nueva reconoce más tipos: lo ya leído cambia de tipo sin leerse otra vez.
#[test]
fn cambia_de_tipo_sin_volver_a_leer() {
    let t = T::new();
    t.write("a.txt", "manzana");
    let r = t.start();
    r.engine.send(Command::Add(t.docs.clone()));
    r.until("leer", |r| r.find("manzana") == ["a.txt"]);
    let path = t.docs.join("a.txt").to_string_lossy().into_owned();
    let mut rec = r.store.files().unwrap().remove(&path).unwrap();
    drop(r.engine);
    rec.kind = Kind::Otro;
    let mut w = r.store.writer().unwrap();
    w.put(&path, &rec, "manzana vieja").unwrap();
    w.finish().unwrap();
    drop(r.store);
    let r = t.start();
    r.until("cambiar de tipo", |r| r.find("tipo:texto") == ["a.txt"]);
    assert_eq!(r.find("vieja"), ["a.txt"]);
}

#[test]
fn excluir_y_olvidar() {
    let t = T::new();
    t.write("a.txt", "manzana");
    t.write("privado/b.txt", "secreto");
    let r = t.start();
    r.engine.send(Command::Add(t.docs.clone()));
    r.until("leer", |r| r.find("secreto") == ["b.txt"]);
    r.engine.send(Command::Exclude(vec!["privado/".into()]));
    r.until("excluir", |r| r.find("secreto").is_empty());
    assert_eq!(r.find("manzana"), ["a.txt"]);
    r.engine.send(Command::Forget(t.docs.clone()));
    r.until("olvidar", |r| r.engine.status().files == 0);
    assert!(r.find("manzana").is_empty());
    r.ready();
    assert!(r.engine.status().sources.is_empty() && r.engine.config().sources.is_empty());
    assert!(t.docs.join("a.txt").exists());
}

/// Una unidad que se desconecta no borra lo indexado.
#[test]
fn carpeta_que_se_vacia_o_desaparece() {
    let t = T::new();
    t.write("a.txt", "manzana");
    let r = t.start();
    r.engine.send(Command::Add(t.docs.clone()));
    r.until("leer", |r| r.find("manzana") == ["a.txt"]);
    r.ready();
    let aside = t.docs.with_file_name("aparte");
    fs::rename(&t.docs, &aside).unwrap();
    r.engine.send(Command::Rescan);
    r.until("notar que falta", |r| r.engine.status().sources[0].state == SourceState::Missing);
    assert_eq!(r.find("manzana"), ["a.txt"]);
    fs::create_dir(&t.docs).unwrap();
    r.engine.send(Command::Rescan);
    r.until("notar que está vacía", |r| r.engine.status().sources[0].state == SourceState::Emptied);
    assert_eq!(r.find("manzana"), ["a.txt"]);
    // Si solo se borró el archivo y queda algo más, sí es un borrado.
    t.write("b.txt", "pera");
    r.engine.send(Command::Rescan);
    r.until("volver", |r| r.find("pera") == ["b.txt"]);
    assert!(r.find("manzana").is_empty());
}

#[test]
fn pausa_a_media_lectura() {
    let t = T::new();
    for i in 0..30 {
        t.write(&format!("{i}.txt"), "manzana");
    }
    let r = t.start_with(&format!("LENTO=1; {WORKER}"));
    r.engine.send(Command::Add(t.docs.clone()));
    r.until("empezar", |r| r.engine.status().done >= 2);
    r.engine.send(Command::Pause(true));
    r.until("pausar", |r| r.engine.status().paused == Some(Pause::User));
    // Que se detuvo enseguida se ve en cuántos faltan, no en el reloj: al pausar se guarda lo leído,
    // y eso tarda lo que tarde el disco.
    let left = r.engine.status().pending;
    assert!(left > 20, "{left}");
    // Lo leído antes de la pausa se guardó, y los nombres están todos.
    assert_eq!(r.find("manzana").len() as u64, 30 - left);
    assert_eq!(r.find("tipo:txt").len(), 30);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(r.engine.status().pending, left);
    r.engine.send(Command::Pause(false));
    r.until("seguir", |r| r.find("manzana").len() == 30);
}

#[test]
fn buscador_en_segundo_plano() {
    let t = T::new();
    t.write("a.txt", "una manzana verde");
    let r = t.start();
    r.engine.send(Command::Add(t.docs.clone()));
    r.until("leer", |r| r.find("manzana") == ["a.txt"]);
    let f = Finder::start(Arc::clone(&r.store), wake()).unwrap();
    let get = || f.answers.recv_timeout(Duration::from_secs(5)).unwrap();
    f.ask(Ask::Find(Search { text: "manz".into(), limit: 10, ..Search::default() }));
    let Answer::Found { total: 1, rows, .. } = get() else { panic!() };
    let id = rows[0].rec.id;
    f.ask(Ask::Snippet { text: "manz".into(), id });
    let Answer::Snippet { found: Some((s, m)), .. } = get() else { panic!() };
    assert_eq!(&s[m[0].clone()], "manzana");
    f.ask(Ask::Body { text: "verde".into(), id });
    let Answer::Body { body, marks, cut: false, .. } = get() else { panic!() };
    assert_eq!(&body[marks[0].clone()], "verde");
    f.ask(Ask::Find(Search { text: "antes:nunca".into(), ..Search::default() }));
    assert!(matches!(get(), Answer::Failed { .. }));
}

#[test]
fn sigue_lo_que_se_mueve_sin_volver_a_leerlo() {
    let t = T::new();
    t.write("Acme/contrato.txt", "la renta mensual");
    t.write("Acme/sub/anexo.txt", "la renta del anexo");
    t.write("nota.txt", "una renta");
    // Anota cada archivo que lee.
    let log = t.index.with_extension("log");
    let r = t.start_with(&WORKER.replace("echo \"{", &format!("echo \"$p\" >> '{}'; echo \"{{", log.display())));
    r.engine.send(Command::Add(t.docs.clone()));
    r.until("leer", |r| r.find("renta").len() == 3);
    let id = |n: &str| r.store.files().unwrap().get(t.docs.join(n).to_str().unwrap()).map(|f| f.id);
    let before = (id("Acme/contrato.txt"), id("Acme/sub/anexo.txt"));
    let read = || fs::read_to_string(&log).unwrap().lines().count();
    assert_eq!(read(), 3);

    fs::rename(t.docs.join("Acme"), t.docs.join("Clientes")).unwrap();
    r.engine.send(Command::Moved(vec![(t.docs.join("Acme"), t.docs.join("Clientes"))]));
    r.until("seguir", |r| r.find("renta carpeta:clientes").len() == 2);
    assert_eq!((id("Clientes/contrato.txt"), id("Clientes/sub/anexo.txt")), before);
    assert_eq!(id("Acme/contrato.txt"), None);
    r.engine.send(Command::Rescan);
    // El repaso no encuentra nada nuevo que leer.
    std::thread::sleep(Duration::from_millis(1500));
    r.until("repasar", |r| r.engine.status().phase == Phase::Idle && r.engine.status().pending == 0);
    assert_eq!((read(), r.find("renta").len()), (3, 3));

    // Lo que se va a la papelera deja de aparecer enseguida.
    fs::remove_dir_all(t.docs.join("Clientes/sub")).unwrap();
    r.engine.send(Command::Gone(vec![t.docs.join("Clientes/sub")]));
    r.until("quitar", |r| r.find("renta") == ["contrato.txt", "nota.txt"]);
}

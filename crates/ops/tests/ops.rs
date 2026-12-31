//! Las operaciones de principio a fin, sobre carpetas de prueba.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use iurefiles_ops::{BadName, Decision, Error, Event, Guard, Kind, Op, Ops, Report, Trash};

struct T {
    root: PathBuf,
    ops: Ops,
    _d: tempfile::TempDir,
}

impl T {
    fn new() -> Self {
        let d = tempfile::tempdir().unwrap();
        // En Windows, sin `\\?\`: así las escribe la interfaz.
        let root = if cfg!(windows) { d.path().to_path_buf() } else { fs::canonicalize(d.path()).unwrap() };
        for p in ["docs", "indice", "casa/dentro"] {
            fs::create_dir_all(root.join(p)).unwrap();
        }
        let guard = Guard { own: Some(root.join("indice")), home: Some(root.join("casa")) };
        #[cfg(target_os = "linux")]
        let trash = Trash::at(root.join("papelera"));
        #[cfg(not(target_os = "linux"))]
        let trash = Trash::system();
        Self { ops: Ops::start(guard, trash, Arc::new(|| {})).unwrap(), root, _d: d }
    }

    fn p(&self, p: &str) -> PathBuf {
        p.split('/').fold(self.root.join("docs"), |a, b| a.join(b))
    }

    fn write(&self, p: &str, text: &str) -> PathBuf {
        let f = self.p(p);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(&f, text).unwrap();
        f
    }

    fn event(&self) -> Event {
        self.ops.events.recv_timeout(Duration::from_secs(20)).unwrap()
    }

    fn report(&self) -> Report {
        match self.event() {
            Event::Done(r) => r,
            Event::Ask(q) => panic!("{q:?}"),
        }
    }

    fn run(&self, op: Op) -> Report {
        self.ops.run(op);
        self.report()
    }

    /// Contesta así a lo que choque.
    fn run_with(&self, op: Op, d: Decision) -> Report {
        self.ops.run(op);
        loop {
            match self.event() {
                Event::Done(r) => return r,
                Event::Ask(q) => q.answer(d, false),
            }
        }
    }

    fn undo(&self) -> Report {
        self.ops.undo(None);
        self.report()
    }

    fn fails(&self, op: Op) -> Error {
        let before = self.tree();
        let mut r = self.run(op);
        assert!(r.done == 0 && !r.undoable && r.failed.len() == 1, "{r:?}");
        assert_eq!(self.tree(), before);
        r.failed.pop().unwrap().1
    }

    /// Todo lo que hay en `docs`, con su contenido.
    fn tree(&self) -> BTreeMap<String, String> {
        fn walk(base: &Path, d: &Path, out: &mut BTreeMap<String, String>) {
            for e in fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                let name = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                if p.is_dir() && !p.is_symlink() {
                    out.insert(format!("{name}/"), String::new());
                    walk(base, &p, out);
                } else {
                    out.insert(name, fs::read_to_string(&p).unwrap_or_default());
                }
            }
        }
        let mut out = BTreeMap::new();
        let docs = self.root.join("docs");
        walk(&docs, &docs, &mut out);
        out
    }

    fn names(&self) -> Vec<String> {
        self.tree().into_keys().collect()
    }
}

#[test]
fn carpeta_nueva_y_renombrar() {
    let t = T::new();
    let r = t.run(Op::NewFolder { dir: t.p(""), name: "Acme".into() });
    assert_eq!((r.made, r.undoable), (vec![t.p("").join("Acme")], true));
    assert!(matches!(t.fails(Op::NewFolder { dir: t.p(""), name: "Acme".into() }), Error::Exists));
    let bad = t.fails(Op::NewFolder { dir: t.p(""), name: "a/b".into() });
    assert!(matches!(bad, Error::BadName(BadName::Sign('/'))));

    t.write("Acme/acta.txt", "1");
    t.write("Acme/otra.txt", "2");
    let r = t.run(Op::Rename { path: t.p("Acme/acta.txt"), name: "Acta.txt".into() });
    assert_eq!(r.moved, [(t.p("Acme/acta.txt"), t.p("Acme/Acta.txt"))]);
    assert_eq!(t.names(), ["Acme/", "Acme/Acta.txt", "Acme/otra.txt"]);
    // Nunca encima de otro.
    assert!(matches!(t.fails(Op::Rename { path: t.p("Acme/Acta.txt"), name: "otra.txt".into() }), Error::Exists));
    assert!(matches!(t.fails(Op::Rename { path: t.p("Acme/no.txt"), name: "x".into() }), Error::Gone));

    let r = t.undo();
    assert!(r.undoing && r.kind == Kind::Rename && r.failed.is_empty());
    assert_eq!(t.names(), ["Acme/", "Acme/acta.txt", "Acme/otra.txt"]);
    // Deshacer la carpeta no se lleva lo que se puso después.
    let r = t.undo();
    assert!(matches!(r.failed.as_slice(), [(_, Error::NotEmpty)]) && r.undoable);
    fs::remove_dir_all(t.p("Acme")).unwrap();
    fs::create_dir(t.p("Acme")).unwrap();
    assert!(t.undo().failed.is_empty());
    assert!(t.names().is_empty());
}

#[test]
fn copiar_y_deshacer() {
    let t = T::new();
    let f = t.write("a/uno.txt", "uno");
    t.write("a/sub/dos.txt", "dos");
    fs::create_dir(t.p("b")).unwrap();
    let old = SystemTime::now() - Duration::from_secs(86_400 * 30);
    fs::File::options().write(true).open(&f).unwrap().set_modified(old).unwrap();
    let r = t.run(Op::Copy { paths: vec![t.p("a")], into: t.p("b") });
    assert_eq!((r.made, r.done), (vec![t.p("b/a")], 1));
    let all =
        ["a/", "a/sub/", "a/sub/dos.txt", "a/uno.txt", "b/", "b/a/", "b/a/sub/", "b/a/sub/dos.txt", "b/a/uno.txt"];
    assert_eq!(t.names(), all);
    let date = |p: &str| fs::metadata(t.p(p)).unwrap().modified().unwrap();
    let apart = date("b/a/uno.txt").duration_since(date("a/uno.txt")).unwrap_or_default();
    assert!(apart < Duration::from_secs(2), "conserva la fecha");
    // En su misma carpeta sale otra, sin preguntar.
    let r = t.run(Op::Copy { paths: vec![f.clone(), f], into: t.p("a") });
    assert_eq!(r.made, [t.p("a/uno (2).txt"), t.p("a/uno (3).txt")]);
    t.undo();
    t.undo();
    assert_eq!(t.names(), ["a/", "a/sub/", "a/sub/dos.txt", "a/uno.txt", "b/"]);
    // Ya no queda nada: no contesta.
    t.ops.undo(None);
    assert!(t.ops.events.recv_timeout(Duration::from_millis(100)).is_err());
}

#[test]
fn mover_sin_pisar() {
    let t = T::new();
    t.write("a/x.txt", "nuevo");
    t.write("a/y.txt", "y");
    t.write("b/x.txt", "viejo");
    let start = t.tree();
    let mv = || Op::Move { paths: vec![t.p("a/x.txt"), t.p("a/y.txt")], into: t.p("b") };

    assert_eq!(t.run_with(mv(), Decision::Skip).done, 1);
    assert_eq!(t.tree()["b/x.txt"], "viejo");
    assert_eq!(t.tree()["a/x.txt"], "nuevo");
    t.undo();
    assert_eq!(t.tree(), start);

    t.run_with(mv(), Decision::KeepBoth);
    assert_eq!(t.names(), ["a/", "b/", "b/x (2).txt", "b/x.txt", "b/y.txt"]);
    assert_eq!(t.tree()["b/x (2).txt"], "nuevo");
    t.undo();
    assert_eq!(t.tree(), start);

    // Reemplazar manda lo que había a la papelera: deshacer lo trae.
    t.run_with(mv(), Decision::Replace);
    assert_eq!(t.tree()["b/x.txt"], "nuevo");
    let r = t.undo();
    assert!(r.failed.is_empty(), "{r:?}");
    assert_eq!(t.tree(), start);

    let r = t.run_with(mv(), Decision::Cancel);
    assert!(r.cancelled && !r.undoable);
    assert_eq!(t.tree(), start);

    // Si al deshacer el lugar está ocupado, no se pisa.
    t.run(Op::Move { paths: vec![t.p("a/y.txt")], into: t.p("b") });
    t.write("a/y.txt", "otro");
    let r = t.undo();
    assert!(matches!(r.failed.as_slice(), [(_, Error::Exists)]) && r.undoable);
    assert_eq!((t.tree()["a/y.txt"].as_str(), t.tree()["b/y.txt"].as_str()), ("otro", "y"));
}

#[test]
fn juntar_carpetas() {
    let t = T::new();
    for (p, s) in
        [("a/C/1.txt", "a1"), ("a/C/2.txt", "a2"), ("a/C/s/3.txt", "a3"), ("b/C/1.txt", "b1"), ("b/C/s/4", "b4")]
    {
        t.write(p, s);
    }
    let start = t.tree();
    t.ops.run(Op::Move { paths: vec![t.p("a/C")], into: t.p("b") });
    let mut asked = Vec::new();
    let r = loop {
        match t.event() {
            Event::Done(r) => break r,
            Event::Ask(q) => {
                asked.push((q.from.path.clone(), q.can_merge()));
                let d = if q.can_merge() { Decision::Merge } else { Decision::Replace };
                q.answer(d, true);
            }
        }
    };
    // Una vez por carpetas y otra por archivos.
    assert_eq!(asked, [(t.p("a/C"), true), (t.p("a/C/1.txt"), false)]);
    assert!(r.failed.is_empty(), "{r:?}");
    let end = t.tree();
    assert_eq!(
        end.keys().collect::<Vec<_>>(),
        ["a/", "b/", "b/C/", "b/C/1.txt", "b/C/2.txt", "b/C/s/", "b/C/s/3.txt", "b/C/s/4"]
    );
    assert_eq!(end["b/C/1.txt"], "a1");
    assert!(t.undo().failed.is_empty());
    assert_eq!(t.tree(), start);
}

#[test]
fn papelera() {
    let t = T::new();
    t.write("a/x.txt", "x");
    t.write("y.txt", "y");
    let start = t.tree();
    let r = t.run(Op::Trash { paths: vec![t.p("a"), t.p("no"), t.p("y.txt")] });
    assert_eq!(r.done, 2);
    assert!(matches!(r.failed.as_slice(), [(p, Error::Gone)] if *p == t.p("no")), "{r:?}");
    assert!(t.names().is_empty());
    let r = t.undo();
    assert!(r.failed.is_empty(), "{r:?}");
    assert_eq!(t.tree(), start);

    // Dos veces el mismo nombre: cada quien vuelve con lo suyo.
    t.run(Op::Trash { paths: vec![t.p("y.txt")] });
    t.write("y.txt", "segundo");
    t.run(Op::Trash { paths: vec![t.p("y.txt")] });
    t.undo();
    assert_eq!(t.tree()["y.txt"], "segundo");
    fs::remove_file(t.p("y.txt")).unwrap();
    let r = t.undo();
    assert!(r.failed.is_empty(), "{r:?}");
    assert_eq!(t.tree(), start);
}

#[test]
fn lo_que_no_se_toca() {
    let t = T::new();
    t.write("a/b/b/x.txt", "x");
    let root = |p: &str| t.root.join(p);
    let into_itself = [
        Op::Move { paths: vec![t.p("a")], into: t.p("a/b") },
        Op::Copy { paths: vec![t.p("a")], into: t.p("a") },
        // Reemplazar `a/b` se llevaría lo que se mueve.
        Op::Move { paths: vec![t.p("a/b/b")], into: t.p("a") },
    ];
    for op in into_itself {
        assert!(matches!(t.fails(op.clone()), Error::IntoItself), "{op:?}");
    }
    for p in [root("indice"), root("casa"), t.root.clone(), PathBuf::from("suelto")] {
        assert!(matches!(t.fails(Op::Trash { paths: vec![p.clone()] }), Error::Protected), "{p:?}");
        assert!(matches!(t.fails(Op::Rename { path: p.clone(), name: "z".into() }), Error::Protected), "{p:?}");
    }
    assert!(matches!(t.fails(Op::Copy { paths: vec![t.p("a")], into: root("indice") }), Error::Protected));
    assert!(root("indice").exists() && root("casa/dentro").exists());
}

#[cfg(unix)]
#[test]
fn enlaces_y_permisos() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let t = T::new();
    t.write("fuera.txt", "fuera");
    t.write("a/x.sh", "x");
    fs::set_permissions(t.p("a/x.sh"), fs::Permissions::from_mode(0o750)).unwrap();
    symlink(t.p("fuera.txt"), t.p("a/enlace")).unwrap();
    symlink("no-existe", t.p("a/roto")).unwrap();
    fs::set_permissions(t.p("a"), fs::Permissions::from_mode(0o555)).unwrap();
    fs::create_dir(t.p("b")).unwrap();
    let r = t.run(Op::Copy { paths: vec![t.p("a")], into: t.p("b") });
    assert!(r.failed.is_empty(), "{r:?}");
    assert_eq!(fs::read_link(t.p("b/a/enlace")).unwrap(), t.p("fuera.txt"));
    assert_eq!(fs::read_link(t.p("b/a/roto")).unwrap(), Path::new("no-existe"));
    let mode = |p: &str| fs::metadata(t.p(p)).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode("b/a"), mode("b/a/x.sh")), (0o555, 0o750));
    for p in ["a", "b/a"] {
        fs::set_permissions(t.p(p), fs::Permissions::from_mode(0o755)).unwrap();
    }
    // A la papelera va el enlace, no lo que señala.
    t.run(Op::Trash { paths: vec![t.p("a/enlace")] });
    assert!(!t.p("a/enlace").is_symlink() && t.p("fuera.txt").exists());

    // Lo que no es archivo no se copia, y no deja la copia a medias.
    let _socket = std::os::unix::net::UnixListener::bind(t.p("a/zocalo")).unwrap();
    assert!(matches!(t.fails(Op::Copy { paths: vec![t.p("a")], into: t.p("b/a") }), Error::Special));
}

/// En otro disco: `/dev/shm` lo es en Linux.
#[cfg(target_os = "linux")]
#[test]
fn entre_discos() {
    use std::os::unix::fs::MetadataExt;
    let t = T::new();
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else { return };
    if fs::metadata(other.path()).unwrap().dev() == fs::metadata(&t.root).unwrap().dev() {
        return;
    }
    t.write("a/x.txt", "x");
    t.write("a/s/y.txt", &"y".repeat(20 << 20));
    let start = t.tree();
    let r = t.run(Op::Move { paths: vec![t.p("a")], into: other.path().to_path_buf() });
    assert!(r.failed.is_empty(), "{r:?}");
    assert!(t.names().is_empty());
    assert_eq!(fs::read_to_string(other.path().join("a/x.txt")).unwrap(), "x");
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 1, "sin sobrantes");
    assert!(t.undo().failed.is_empty());
    assert_eq!(t.tree(), start);
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
}

#[test]
fn cancelar_y_cerrar() {
    let t = T::new();
    for i in 0..400 {
        t.write(&format!("a/{i}.txt"), "x");
    }
    fs::create_dir(t.p("b")).unwrap();
    let start = t.tree();
    t.ops.run(Op::Copy { paths: vec![t.p("a")], into: t.p("b") });
    while t.ops.progress().is_none_or(|p| p.bytes == 0) {
        if let Ok(Event::Done(_)) = t.ops.events.try_recv() {
            return; // Demasiado rápido para cancelarla.
        }
    }
    t.ops.cancel();
    let r = t.report();
    if r.cancelled {
        assert_eq!(t.tree(), start, "sin copia a medias");
    }
    // Al cerrar con una pregunta abierta, no se queda esperando.
    t.write("b/0.txt", "otro");
    t.ops.run(Op::Copy { paths: vec![t.p("a/0.txt")], into: t.p("b") });
    std::thread::sleep(Duration::from_millis(100));
    let T { root, ops, _d } = t;
    let at = std::time::Instant::now();
    drop(ops);
    assert!(at.elapsed() < Duration::from_secs(2));
    assert_eq!(fs::read_to_string(root.join("docs/b/0.txt")).unwrap(), "otro");
}

/// Quien indexa, busca o contesta por la línea de comandos no puede cambiar archivos: no tiene con qué.
#[test]
fn solo_la_ventana_depende_de_esto() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut users = Vec::new();
    for group in ["crates", "apps"] {
        for e in fs::read_dir(root.join(group)).unwrap() {
            let p = e.unwrap().path();
            let Ok(s) = fs::read_to_string(p.join("Cargo.toml")) else { continue };
            if s.contains("iurefiles-ops = {") {
                users.push(p.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    assert!(users.iter().all(|u| u == "ui"), "{users:?}");
}

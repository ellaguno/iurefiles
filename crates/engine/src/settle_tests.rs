#![cfg(unix)]

use std::collections::BTreeSet;
use std::fs::{self, FileTimes};
use std::time::{Duration, SystemTime};

use iurefiles_model::{Label, LabelKind};
use iurefiles_store::Search;

use super::*;
use crate::organize::{Order, run};
use crate::prints::Repeated;

struct T {
    root: PathBuf,
    store: std::sync::Arc<Store>,
    known: Known,
    _d: tempfile::TempDir,
}

impl T {
    fn new() -> Self {
        Self::at(tempfile::tempdir().unwrap())
    }

    /// El directorio de compilación suele estar en un disco que sí guarda la fecha de creación; el
    /// temporal, a veces no. Los dos casos tienen que funcionar.
    fn both() -> [Self; 2] {
        let near = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        [Self::new(), Self::at(near)]
    }

    fn at(d: tempfile::TempDir) -> Self {
        let root = fs::canonicalize(d.path()).unwrap();
        for s in ["a", "b"] {
            fs::create_dir(root.join(s)).unwrap();
        }
        let store = Store::create(&root.join("indice"), None).unwrap();
        Self { root, store: store.into(), known: Known::default(), _d: d }
    }

    fn write(&self, name: &str, text: &str) {
        let p = self.root.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    /// Con una fecha de hace tantos segundos.
    fn aged(&self, name: &str, text: &str, ago: u64) {
        self.write(name, text);
        let t = SystemTime::now() - Duration::from_secs(ago);
        let f = fs::File::options().write(true).open(self.root.join(name)).unwrap();
        f.set_times(FileTimes::new().set_modified(t)).unwrap();
    }

    fn mv(&self, from: &str, to: &str) {
        fs::create_dir_all(self.root.join(to).parent().unwrap()).unwrap();
        fs::rename(self.root.join(from), self.root.join(to)).unwrap();
    }

    /// Un repaso de una carpeta.
    fn scan(&mut self, dir: &str) {
        let root = self.root.join(dir);
        let scan = iurefiles_scan::scan(&root, &[], &[]);
        let mark = self.known.next_id();
        self.known.names(&self.store, &root, &scan).unwrap();
        settle(&self.store, &self.known, &root, &scan, mark).unwrap();
    }

    fn all(&mut self) {
        self.scan("a");
        self.scan("b");
    }

    fn link(&self, file: &str, label: &str) {
        let label = Label { kind: LabelKind::Cliente, name: label.into(), ..Label::default() };
        let o = Order::Link { paths: vec![self.root.join(file)], label, on: true };
        assert_eq!(run(&self.store, &o).unwrap(), (1, 0), "{file}");
        self.prints();
    }

    fn prints(&self) {
        while prints::linked(&self.store, &AtomicBool::new(false), Duration::from_secs(60)).unwrap() {}
    }

    /// Dónde está lo de un cliente, y si falta.
    fn at_label(&self, label: &str) -> String {
        let now = self.store.org().now();
        let id = now.labels.values().find(|l| l.name == label).unwrap().id;
        let f = now.files.values().find(|f| f.labels.contains(&id)).unwrap();
        let p = Path::new(&f.path).strip_prefix(&self.root).unwrap().to_string_lossy().into_owned();
        match &f.place {
            Place::Here(at) => {
                // Y la búsqueda lo encuentra ahí.
                let s = Search { label: Some(id), limit: 5, ..Search::default() };
                assert_eq!(self.store.find(&s).unwrap().ids, [*at]);
                assert_eq!(self.store.records(&[*at]).unwrap()[0].0, f.path);
                p
            }
            Place::Outside => format!("fuera: {p}"),
            Place::Trashed => format!("papelera: {p}"),
            Place::Lost { maybe, .. } => {
                let m: Vec<_> = maybe.iter().map(|m| m.rsplit('/').next().unwrap()).collect();
                format!("perdido: {p} {m:?}")
            }
        }
    }
}

/// Lo que pide el plan: mil archivos ligados que se mueven y renombran de todas las formas.
#[test]
fn mil_archivos_ligados() {
    for mut t in T::both() {
        const N: usize = 1000;
        let (old, new) =
            (|i: usize| format!("a/c{}/archivo {i}.txt", i % 10), |i: usize| format!("archivo número {i:04}"));
        for i in 0..N {
            t.aged(&old(i), &new(i), 1000);
        }
        t.all();
        let paths: Vec<PathBuf> = (0..N).map(|i| t.root.join(old(i))).collect();
        for (i, p) in paths.iter().enumerate() {
            let label = Label { name: format!("n{i}"), ..Label::default() };
            // De cien en cien sería más rápido, pero cada uno lleva la suya.
            run(&t.store, &Order::Link { paths: vec![p.clone()], label, on: true }).unwrap();
        }
        t.prints();
        for i in 0..N {
            match i % 8 {
                0 => t.mv(&old(i), &format!("a/c{}/renombrado {i}.txt", i % 10)),
                1 => t.mv(&old(i), &format!("a/nueva/sub/archivo {i}.txt")),
                2 => t.mv(&old(i), &format!("b/otra raíz/{i}.md")),
                // Como al pasar a otro disco: se copia y se borra el original.
                3 => {
                    t.write(&format!("b/copiado {i}.txt"), &new(i));
                    fs::remove_file(t.root.join(old(i))).unwrap();
                }
                // Intercambia nombres con el siguiente de su clase.
                4 if i + 8 < N && i % 16 == 4 => {
                    t.mv(&old(i), "a/tmp");
                    t.mv(&old(i + 8), &old(i));
                    t.mv("a/tmp", &old(i + 8));
                }
                // Se renombra y otro ocupa su lugar.
                5 => {
                    t.mv(&old(i), &format!("a/anterior {i}.txt"));
                    t.write(&old(i), &format!("archivo intruso {i:04}"));
                }
                // Guardado como lo hacen Word o LibreOffice: uno nuevo con el mismo nombre.
                6 => {
                    t.write("a/tmp", &format!("{} corregido", new(i)));
                    t.mv("a/tmp", &old(i));
                }
                // Se movió y además cambió: solo se sabe por su fecha de creación.
                7 if i % 200 == 7 => {
                    t.mv(&old(i), &format!("a/movido {i}.txt"));
                    fs::write(t.root.join(format!("a/movido {i}.txt")), format!("{} y cambiado", new(i))).unwrap();
                }
                _ => {}
            }
        }
        // `b` después de `a`: lo que se fue de una carpeta se ve perdido antes de aparecer en la otra.
        t.all();
        let now = t.store.org().now();
        assert_eq!(now.files.len(), N);
        let mut kept = 0;
        let mut used = BTreeSet::new();
        for f in now.files.values().filter(|f| f.here().is_some()) {
            let label = &now.labels[f.labels.first().unwrap()].name;
            let i: usize = label[1..].parse().unwrap();
            let text = fs::read_to_string(&f.path).unwrap();
            assert!(text.starts_with(&new(i)), "{label} quedó en {} ({text})", f.path);
            assert!(used.insert(f.path.clone()));
            kept += 1;
        }
        assert!(kept * 100 >= N * 99, "solo {kept} de {N}");
    }
}

#[test]
fn con_dudas_pregunta() {
    for mut t in T::both() {
        t.aged("a/contrato.txt", "contenido de siempre", 100);
        t.aged("a/respaldo/contrato.txt", "contenido de siempre", 200);
        t.aged("a/factura.txt", "factura buena", 100);
        t.aged("a/plano.txt", "plano uno", 100);
        t.all();
        t.link("a/contrato.txt", "Acme");
        t.link("a/factura.txt", "Beta");
        t.link("a/plano.txt", "Gama");

        // Queda una copia que ya estaba: puede ser o no la buena.
        fs::remove_file(t.root.join("a/contrato.txt")).unwrap();
        // Otro archivo, más viejo, ocupa su nombre.
        t.aged("a/x", "algo muy distinto", 900);
        t.mv("a/x", "a/factura.txt");
        fs::remove_file(t.root.join("a/plano.txt")).unwrap();
        t.all();
        assert_eq!(t.at_label("Acme"), "perdido: a/contrato.txt [\"contrato.txt\"]");
        assert_eq!(t.at_label("Beta"), "perdido: a/factura.txt [\"factura.txt\"]");
        assert_eq!(t.at_label("Gama"), "perdido: a/plano.txt []");
        // Repasar otra vez no cambia la respuesta.
        t.all();
        assert_eq!(t.at_label("Acme"), "perdido: a/contrato.txt [\"contrato.txt\"]");

        // Uno distinto con el nombre del perdido no lo sustituye.
        t.write("a/plano.txt", "plano dos");
        t.all();
        assert_eq!(t.at_label("Gama"), "perdido: a/plano.txt [\"plano.txt\"]");
        // El usuario dice cuál es.
        let lost = |t: &T, l: &str| {
            let now = t.store.org().now();
            let id = now.labels.values().find(|x| x.name == l).unwrap().id;
            now.files.values().find(|f| f.labels.contains(&id)).unwrap().id
        };
        let path = t.root.join("a/plano.txt").to_string_lossy().into_owned();
        run(&t.store, &Order::Found { file: lost(&t, "Gama"), path }).unwrap();
        assert_eq!(t.at_label("Gama"), "a/plano.txt");
        // Y si el de verdad vuelve, se reconoce solo.
        t.write("b/recuperado.txt", "factura buena");
        t.all();
        assert_eq!(t.at_label("Beta"), "b/recuperado.txt");
        run(&t.store, &Order::Drop(vec![lost(&t, "Acme")])).unwrap();
        assert_eq!(t.store.org().now().files.len(), 2);
    }
}

#[test]
fn copia_de_seguridad_del_editor() {
    let mut t = T::new();
    t.aged("a/nota.txt", "uno", 50);
    t.all();
    t.link("a/nota.txt", "Acme");
    t.mv("a/nota.txt", "a/nota.txt~");
    t.write("a/nota.txt", "uno y dos");
    t.all();
    assert_eq!(t.at_label("Acme"), "a/nota.txt");
}

#[test]
fn desde_iurefiles() {
    let mut t = T::new();
    for n in ["a/uno.txt", "a/dos.txt", "a/tres.txt"] {
        t.write(n, n);
    }
    t.all();
    for n in ["uno", "dos", "tres"] {
        t.link(&format!("a/{n}.txt"), n);
    }
    let do_moves = |t: &mut T, v: &[(&str, &str)]| {
        let v: Vec<_> = v.iter().map(|(a, b)| (t.root.join(a), t.root.join(b))).collect();
        t.known.moved(&t.store, &v, |p| !p.starts_with("/fuera")).unwrap();
        moved(&t.store, &t.known, &v).unwrap();
    };
    // Reemplazar: el de antes se fue a la papelera con sus vínculos.
    t.mv("a/dos.txt", "tmp");
    t.mv("a/uno.txt", "a/dos.txt");
    do_moves(&mut t, &[("a/uno.txt", "a/dos.txt")]);
    // El índice todavía tenía al otro en esa ruta: el repaso lo aclara.
    t.all();
    assert_eq!((t.at_label("uno"), t.at_label("dos")), ("a/dos.txt".into(), "papelera: a/dos.txt".into()));
    // Una carpeta entera, y a otra extensión.
    t.mv("a", "b/dentro");
    do_moves(&mut t, &[("a", "b/dentro")]);
    assert_eq!(t.at_label("tres"), "b/dentro/tres.txt");
    t.mv("b/dentro/tres.txt", "b/tres.md");
    do_moves(&mut t, &[("b/dentro/tres.txt", "b/tres.md")]);
    fs::create_dir(t.root.join("a")).unwrap();
    t.all();
    assert_eq!(t.at_label("tres"), "b/tres.md");
    // A la papelera, y de vuelta con deshacer.
    t.mv("b/tres.md", "basura");
    trashed(&t.store, &[t.root.join("b/tres.md")]).unwrap();
    assert_eq!(t.at_label("tres"), "papelera: b/tres.md");
    t.mv("basura", "b/tres.md");
    t.all();
    assert_eq!(t.at_label("tres"), "b/tres.md");
    // Quitar la carpeta del índice no pierde nada.
    let b = t.root.join("b");
    t.known.forget(&t.store, |p| p.starts_with(&b)).unwrap();
    outside(&t.store, &b).unwrap();
    assert_eq!(t.at_label("tres"), "fuera: b/tres.md");
    t.scan("a");
    assert_eq!(t.at_label("tres"), "fuera: b/tres.md");
    t.scan("b");
    assert_eq!(t.at_label("tres"), "b/tres.md");
}

#[test]
fn respaldo_y_hoja_de_calculo() {
    let mut t = T::new();
    t.write("a/=raro, \"x\".txt", "uno");
    t.write("a/dos.txt", "dos");
    t.all();
    t.link("a/=raro, \"x\".txt", "=Acme");
    t.link("a/dos.txt", "Beta");
    let (json, csv) = (t.root.join("r.json"), t.root.join("r.csv"));
    run(&t.store, &Order::Export(json.clone())).unwrap();
    run(&t.store, &Order::Export(csv.clone())).unwrap();
    let csv = fs::read_to_string(csv).unwrap();
    assert!(csv.contains("=raro, \"\"x\"\".txt\",\"cliente\",\"'=Acme\",\"\",\"sí\"\r\n"), "{csv}");

    // En un índice nuevo, con un archivo en su sitio y otro que cambió de lugar.
    let mut u = T::new();
    fs::remove_dir_all(u.root.join("a")).unwrap();
    std::os::unix::fs::symlink(&t.root, u.root.join("enlace")).unwrap();
    t.mv("a/dos.txt", "b/movido.txt");
    (u.root, t.root) = (t.root.clone(), u.root.clone());
    u.all();
    assert_eq!(run(&u.store, &Order::Import(json.clone())).unwrap(), (1, 1));
    assert_eq!(u.at_label("=Acme"), "a/=raro, \"x\".txt");
    u.all();
    assert_eq!(u.at_label("Beta"), "b/movido.txt");
    u.prints();
    // Repetirlo no duplica nada.
    run(&u.store, &Order::Import(json)).unwrap();
    assert_eq!((u.store.org().now().labels.len(), u.store.org().now().files.len()), (2, 2));
    assert!(run(&u.store, &Order::Import(u.root.join("a/=raro, \"x\".txt"))).is_err());
}

#[test]
fn repetidos() {
    let mut t = T::new();
    let big = "x".repeat(200_000);
    t.aged("a/original.txt", &big, 500);
    t.aged("b/copia.txt", &big, 100);
    t.write("a/casi.txt", &format!("{}y", &big[1..]));
    t.write("a/corto 1.txt", "igual");
    t.write("a/corto 2.txt", "igual");
    t.write("a/corto 3.txt", "otros");
    t.write("a/vacio 1.txt", "");
    t.write("a/vacio 2.txt", "");
    fs::hard_link(t.root.join("a/corto 3.txt"), t.root.join("a/enlace.txt")).unwrap();
    t.all();
    for _ in 0..2 {
        let r = Repeated::start(std::sync::Arc::clone(&t.store), std::sync::Arc::new(|| {}));
        let g = r.found.recv().unwrap().unwrap();
        let names: Vec<Vec<&str>> = g.iter().map(|g| g.iter().map(crate::Row::name).collect()).collect();
        assert_eq!(names, [vec!["original.txt", "copia.txt"], vec!["corto 1.txt", "corto 2.txt"]]);
    }
}

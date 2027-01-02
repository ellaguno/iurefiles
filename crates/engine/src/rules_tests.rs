use std::collections::BTreeSet;
use std::fs;

use iurefiles_model::{Label, LabelKind};

use super::*;
use crate::config::Config;
use crate::organize::{Order, run};
use crate::passes::Known;
use crate::settle;

struct T {
    root: PathBuf,
    store: Store,
    known: Known,
    _d: tempfile::TempDir,
}

fn client(name: &str) -> Label {
    Label { kind: LabelKind::Cliente, name: name.into(), ..Label::default() }
}

impl T {
    fn new(files: &[&str]) -> Self {
        let d = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let root = fs::canonicalize(d.path()).unwrap();
        fs::create_dir(root.join("c")).unwrap();
        let store = Store::create(&root.join("indice"), None).unwrap();
        Config { sources: vec![root.join("c")], ..Config::default() }.save(&store).unwrap();
        let mut t = Self { root, store, known: Known::default(), _d: d };
        files.iter().for_each(|f| t.write(f));
        t.scan();
        t
    }

    fn at(&self, p: &str) -> PathBuf {
        self.root.join("c").join(p)
    }

    fn write(&self, p: &str) {
        fs::create_dir_all(self.at(p).parent().unwrap()).unwrap();
        fs::write(self.at(p), p).unwrap();
    }

    fn mv(&self, a: &str, b: &str) {
        fs::create_dir_all(self.at(b).parent().unwrap()).unwrap();
        fs::rename(self.at(a), self.at(b)).unwrap();
    }

    /// Un repaso, como lo hace el índice.
    fn scan(&mut self) {
        let root = self.root.join("c");
        let scan = iurefiles_scan::scan(&root, &[], &[]);
        let mark = self.known.next_id();
        self.known.names(&self.store, &root, &scan).unwrap();
        settle::settle(&self.store, &self.known, &root, &scan, mark).unwrap();
        apply(&self.store, self.known.files.iter()).unwrap();
    }

    fn rule(&self, folder: &str, label: Label) -> u64 {
        let old = self.store.org().now().labels.values().find(|l| l.name == label.name).cloned();
        run(&self.store, &Order::Rule { folder: self.at(folder), label: old.unwrap_or(label) }).unwrap().0
    }

    fn id(&self, label: &str) -> u64 {
        self.store.org().now().labels.values().find(|l| l.name == label).unwrap().id
    }

    fn link(&self, file: &str, label: &str, on: bool) {
        let label = self.store.org().now().labels.get(&self.id(label)).unwrap().clone();
        run(&self.store, &Order::Link { paths: vec![self.at(file)], label, on }).unwrap();
    }

    fn remove(&self, folder: &str, links: bool) {
        let id = self.store.org().now().rules_at(&self.at(folder).to_string_lossy()).next().unwrap().id;
        run(&self.store, &Order::RemoveRule { id, links }).unwrap();
    }

    /// «archivo: etiquetas»; con `*`, puesta por una regla.
    fn all(&self) -> Vec<String> {
        let now = self.store.org().now();
        let of = |f: &Linked| {
            let star = |l: &u64| if f.ruled.contains(l) { "*" } else { "" };
            let names: BTreeSet<String> =
                f.labels.iter().map(|l| format!("{}{}", now.labels[l].name, star(l))).collect();
            let path = Path::new(&f.path).strip_prefix(self.root.join("c")).unwrap().to_string_lossy().into_owned();
            format!("{path}: {}", names.into_iter().collect::<Vec<_>>().join(" "))
        };
        let mut v: Vec<String> =
            now.files.values().filter(|f| f.here().is_some() && !f.labels.is_empty()).map(of).collect();
        v.sort();
        v
    }
}

#[test]
fn lo_que_llega_a_la_carpeta_se_liga_solo() {
    let mut t = T::new(&["Acme/uno.txt", "Acme/2024/dos.txt", "otro.txt"]);
    assert_eq!(t.rule("Acme", client("Acme")), 2);
    assert_eq!(t.all(), ["Acme/2024/dos.txt: Acme*", "Acme/uno.txt: Acme*"]);
    t.write("Acme/2024/tres.txt");
    t.write("Acme S/no.txt");
    t.mv("otro.txt", "Acme/otro.txt");
    t.scan();
    assert_eq!(t.all().len(), 4, "{:?}", t.all());
    // Al salir, el vínculo sigue a su archivo.
    t.mv("Acme/uno.txt", "fuera/uno.txt");
    t.scan();
    assert!(t.all().contains(&"fuera/uno.txt: Acme*".to_string()), "{:?}", t.all());
    // Fuera del índice no hay reglas.
    let o = Order::Rule { folder: t.root.clone(), label: client("Nadie") };
    assert_eq!(run(&t.store, &o).unwrap(), (0, 1));
}

#[test]
fn lo_que_dice_el_usuario_manda() {
    let mut t = T::new(&["Acme/de beta.txt", "Acme/de nadie.txt", "Acme/normal.txt"]);
    t.store.org().change(|s| s.put_label(client("Beta"))).unwrap();
    t.link("Acme/de beta.txt", "Beta", true);
    t.rule("Acme", client("Acme"));
    t.link("Acme/de nadie.txt", "Acme", false);
    t.scan();
    let want = ["Acme/de beta.txt: Beta", "Acme/normal.txt: Acme*"];
    assert_eq!(t.all(), want);
    // Quitarle la etiqueta a la carpeta quita la regla.
    t.link("Acme", "Acme", false);
    t.write("Acme/nuevo.txt");
    t.scan();
    assert_eq!(t.all(), want[..1]);
    // Volver a ponerla vale también para lo que se había quitado.
    t.rule("Acme", client("Acme"));
    assert_eq!(t.all().len(), 4);
}

#[test]
fn gana_la_carpeta_mas_cercana() {
    let mut t = T::new(&["Acme/a.txt", "Acme/Beta/b.txt", "Acme/Juicio/c.txt"]);
    t.rule("Acme", client("Acme"));
    t.rule("Acme/Beta", client("Beta"));
    let case =
        Label { kind: LabelKind::Proyecto, name: "Juicio".into(), client: Some(t.id("Acme")), ..Label::default() };
    t.rule("Acme/Juicio", case);
    t.rule("Acme", Label { name: "urgente".into(), ..Label::default() });
    t.scan();
    let want = ["Acme/Beta/b.txt: Beta* urgente*", "Acme/Juicio/c.txt: Juicio* urgente*", "Acme/a.txt: Acme* urgente*"];
    assert_eq!(t.all(), want);
    // De la carpeta de uno a la de otro, cambia de dueño; lo que puso el usuario, no.
    t.link("Acme/a.txt", "Acme", true);
    t.write("Acme/d.txt");
    t.scan();
    t.mv("Acme/a.txt", "Acme/Beta/a.txt");
    t.mv("Acme/d.txt", "Acme/Beta/d.txt");
    t.scan();
    let all = t.all();
    assert!(all.contains(&"Acme/Beta/a.txt: Acme urgente*".to_string()), "{all:?}");
    assert!(all.contains(&"Acme/Beta/d.txt: Beta* urgente*".to_string()), "{all:?}");
    // Una carpeta es de un solo cliente.
    t.rule("Acme/Beta", client("Gama"));
    assert!(!t.all().iter().any(|f| f.contains("Beta*")), "{:?}", t.all());
}

#[test]
fn quitar_una_regla() {
    for links in [false, true] {
        let t = T::new(&["Acme/a.txt", "Acme/b.txt"]);
        t.rule("Acme", client("Acme"));
        t.link("Acme/b.txt", "Acme", true);
        t.remove("Acme", links);
        let want: &[&str] = if links { &["Acme/b.txt: Acme"] } else { &["Acme/a.txt: Acme", "Acme/b.txt: Acme"] };
        assert_eq!(t.all(), want);
    }
    // Sin su etiqueta no hay regla.
    let t = T::new(&["Acme/a.txt"]);
    t.rule("Acme", client("Acme"));
    run(&t.store, &Order::RemoveLabel(t.id("Acme"))).unwrap();
    assert!(t.store.org().now().rules.is_empty() && t.all().is_empty());
}

#[test]
fn la_regla_sigue_a_su_carpeta() {
    let mut t = T::new(&["Acme/a.txt", "Acme/x/b.txt"]);
    t.rule("Acme", client("Acme"));
    // Por fuera.
    t.mv("Acme", "Acme SA");
    t.write("Acme SA/nuevo.txt");
    t.scan();
    t.scan();
    let folder = |t: &T| t.store.org().now().rules.values().next().unwrap().folder.clone();
    assert_eq!(folder(&t), t.at("Acme SA").to_string_lossy());
    assert_eq!(t.all().len(), 3);
    // Y desde aquí.
    t.mv("Acme SA", "Viejos/Acme");
    let moves = [(t.at("Acme SA"), t.at("Viejos/Acme"))];
    t.known.moved(&t.store, &moves, |_| true).unwrap();
    settle::moved(&t.store, &t.known, &moves).unwrap();
    assert_eq!(folder(&t), t.at("Viejos/Acme").to_string_lossy());
    // Sacar todo de una carpeta que sigue ahí no se la lleva.
    t.mv("Viejos/Acme/a.txt", "otra/a.txt");
    t.scan();
    assert_eq!(folder(&t), t.at("Viejos/Acme").to_string_lossy());
}

#[test]
fn lo_borrado_no_se_reclama_y_el_respaldo_lleva_las_reglas() {
    let mut t = T::new(&["Acme/a.txt", "Acme/b.txt", "Acme/c.txt"]);
    t.rule("Acme", client("Acme"));
    t.link("Acme/c.txt", "Acme", false);
    let to = t.root.join("vinculos.json");
    run(&t.store, &Order::Export(to.clone())).unwrap();
    fs::remove_file(t.at("Acme/a.txt")).unwrap();
    t.scan();
    assert_eq!(t.store.org().now().lost, 0);
    assert_eq!(t.store.org().now().files.len(), 3);
    t.store.org().change(|s| s.forget_ruled()).unwrap();
    assert_eq!(t.store.org().now().files.len(), 2);

    let other = T { store: Store::create(&t.root.join("otro"), None).unwrap(), known: Known::default(), ..t };
    let mut other = other;
    other.scan();
    run(&other.store, &Order::Import(to)).unwrap();
    other.write("Acme/d.txt");
    other.scan();
    assert_eq!(other.all(), ["Acme/b.txt: Acme*", "Acme/d.txt: Acme*"]);
    assert_eq!(other.store.org().now().lost, 0);
}

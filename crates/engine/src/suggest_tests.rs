use std::collections::BTreeSet;

use iurefiles_model::Status;

use super::*;
use crate::organize::{Order, run};

struct T {
    store: Store,
    n: u64,
    _d: tempfile::TempDir,
}

fn label(kind: LabelKind, name: &str, keys: &[&str]) -> Label {
    Label { kind, name: name.into(), keys: keys.iter().map(|k| (*k).into()).collect(), ..Label::default() }
}

impl T {
    fn new(files: &[(&str, &str)]) -> Self {
        let d = tempfile::tempdir().unwrap();
        let store = Store::create(&d.path().join("indice"), None).unwrap();
        Config { sources: vec!["/casa/Despacho".into()], ..Config::default() }.save(&store).unwrap();
        let mut t = Self { store, n: 0, _d: d };
        t.put(files);
        t
    }

    fn put(&mut self, files: &[(&str, &str)]) {
        let mut w = self.store.writer().unwrap();
        for (p, body) in files {
            self.n += 1;
            let rec = FileRecord {
                id: self.n,
                size: 9,
                mtime: 0,
                ext: "pdf".into(),
                kind: iurefiles_model::Kind::Pdf,
                status: Status::Leido,
                chars: 0,
                truncated: false,
                ms: 0,
                error: None,
                scan: false,
                ocr: false,
                remote: false,
            };
            w.put(&format!("/casa/Despacho/{p}"), &rec, body).unwrap();
        }
        w.finish().unwrap();
    }

    fn label(&self, l: Label) -> u64 {
        self.store.org().change(|s| s.put_label(l)).unwrap()
    }

    fn link(&self, file: &str, label: u64, yes: bool) {
        let pairs = vec![(PathBuf::from(format!("/casa/Despacho/{file}")), label)];
        assert_eq!(run(&self.store, &Order::Answer { pairs, yes: Some(yes) }).unwrap(), (1, 0), "{file}");
    }

    /// «archivo: etiqueta, confianza».
    fn all(&self) -> BTreeSet<String> {
        let now = self.store.org().now();
        let of = |s: Suggested| {
            let file = s.row.path.replace("/casa/Despacho/", "");
            let one = |h: &Hint| format!("{file}: {} {:?}", now.labels[&h.label].name, h.trust);
            s.hints.iter().map(one).collect::<Vec<_>>()
        };
        suggest(&self.store).unwrap().into_iter().flat_map(of).collect()
    }
}

fn set(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn los_datos_de_alguien_son_seguros_solo_si_estan_enteros() {
    let t = T::new(&[
        ("factura.pdf", "Receptor: ACM010101AB1. Total $10"),
        ("guiones.pdf", "RFC ACM-010101-AB1"),
        ("otro rfc.pdf", "RFC XACM010101AB1 y ACM010101AB12"),
        ("carta.pdf", "Escribe a Ana@Acme.mx, por favor"),
        ("otra ana.pdf", "mariana@acme.mx, j.ana@acme.mx, ana@acme.mx.co y ana@acme.mx-dev.com"),
        ("fecha.pdf", "el 5/12/2024 y el 12/2024/3"),
        ("expediente.pdf", "Exp. 12/2024, juzgado tercero"),
        ("12-2024 demanda.pdf", ""),
        ("EXP 12-2024/prueba.pdf", ""),
        ("nada.pdf", "contrato de arrendamiento"),
    ]);
    t.label(label(LabelKind::Cliente, "Grupo Zeta", &["ACM010101AB1", "ana@acme.mx"]));
    t.label(label(LabelKind::Proyecto, "Juicio Zeta", &["12/2024"]));
    assert_eq!(
        t.all(),
        set(&[
            "factura.pdf: Grupo Zeta High",
            "guiones.pdf: Grupo Zeta High",
            "carta.pdf: Grupo Zeta High",
            "expediente.pdf: Juicio Zeta High",
            "12-2024 demanda.pdf: Juicio Zeta High",
            "EXP 12-2024/prueba.pdf: Juicio Zeta High",
        ])
    );
}

#[test]
fn un_numero_corto_no_es_seguro() {
    assert!(Key::new("2024").is_some_and(|k| k.trust == Trust::Medium));
    assert!(Key::new("204518").is_some_and(|k| k.trust == Trust::High));
    for no in ["", "12", "a1", "Acme", "---", "é"] {
        assert!(Key::new(no).is_none(), "{no}");
    }
    assert!(Key::new("Ñ&C010101AB1").is_some_and(|k| k.is_in("rfc: ñ&c-010101-ab1;")));
}

#[test]
fn los_nombres_dan_menos_confianza_que_la_carpeta() {
    let t = T::new(&[
        ("Clientes/ACME/plano.pdf", ""),
        ("Caso Acme vs Pérez/plano.pdf", ""),
        ("contrato acme.pdf", ""),
        ("texto.pdf", "se menciona a Acme"),
        ("razon.pdf", "la empresa Constructora del Valle SA"),
        ("persona.pdf", "compareció Juan López"),
        ("Juan López.pdf", ""),
    ]);
    t.label(label(LabelKind::Cliente, "Acme", &[]));
    t.label(Label { aliases: vec!["Constructora del Valle".into()], ..label(LabelKind::Cliente, "CDV", &[]) });
    t.label(label(LabelKind::Contacto, "Juan López", &[]));
    t.label(label(LabelKind::Etiqueta, "contrato", &[]));
    assert_eq!(
        t.all(),
        set(&[
            "Clientes/ACME/plano.pdf: Acme High",
            "Caso Acme vs Pérez/plano.pdf: Acme Medium",
            "contrato acme.pdf: Acme Medium",
            "razon.pdf: CDV Medium",
            "Juan López.pdf: Juan López Medium",
        ])
    );
}

#[test]
fn la_mayoria_de_una_carpeta_y_lo_contestado() {
    let t = T::new(&[
        ("x/1.pdf", ""),
        ("x/2.pdf", ""),
        ("x/3.pdf", ""),
        ("x/4.pdf", ""),
        ("x/y/5.pdf", ""),
        ("z/6.pdf", ""),
    ]);
    let c = t.label(label(LabelKind::Cliente, "Acme", &[]));
    t.link("x/1.pdf", c, true);
    t.link("x/2.pdf", c, true);
    assert_eq!(t.all(), set(&[]));
    t.link("x/3.pdf", c, true);
    assert_eq!(t.all(), set(&["x/4.pdf: Acme High"]));
    let why = suggest(&t.store).unwrap()[0].hints[0].why.clone();
    assert_eq!(why, [Why::Siblings { n: 3, all: 4 }]);

    // Un rechazo se recuerda, y quitarlo a mano también lo es.
    t.link("x/4.pdf", c, false);
    assert_eq!(t.all(), set(&[]));
    let now = t.store.org().now();
    assert_eq!((now.counts.get(&c), now.lost), (Some(&3), 0));
    assert!(now.labels_of("/casa/Despacho/x/4.pdf").is_empty());
    t.link("x/4.pdf", c, true);
    let paths = vec![PathBuf::from("/casa/Despacho/x/4.pdf")];
    let l = t.store.org().now().labels[&c].clone();
    run(&t.store, &Order::Link { paths, label: l, on: false }).unwrap();
    assert_eq!(t.all(), set(&[]));
    // Sin la etiqueta no queda nada que recordar.
    run(&t.store, &Order::RemoveLabel(c)).unwrap();
    assert!(t.store.org().now().files.is_empty());
}

#[test]
fn un_proyecto_ya_dice_su_cliente() {
    let t = T::new(&[("a.pdf", "ACM010101AB1 expediente 45/2024, obra"), ("b.pdf", "ACM010101AB1 y ZET990101XY2")]);
    let acme = t.label(label(LabelKind::Cliente, "Acme", &["ACM010101AB1"]));
    let obra = t.label(Label { client: Some(acme), ..label(LabelKind::Proyecto, "Obra", &["45/2024"]) });
    t.label(label(LabelKind::Cliente, "Zeta", &["ZET990101XY2"]));
    assert_eq!(t.all(), set(&["a.pdf: Obra High", "b.pdf: Acme High", "b.pdf: Zeta High"]));
    // El nombre no se repite si ya se dijo por qué en el mismo lugar.
    let a = suggest(&t.store).unwrap().into_iter().find(|s| s.row.path.ends_with("a.pdf")).unwrap();
    assert_eq!(a.hints[0].why, [Why::Key { key: "45/2024".into(), at: Part::Body }]);
    // Si no es del cliente, tampoco de sus proyectos.
    t.link("a.pdf", acme, false);
    assert_eq!(t.all(), set(&["b.pdf: Acme High", "b.pdf: Zeta High"]));
    t.link("a.pdf", obra, true);
    assert_eq!(t.all(), set(&["b.pdf: Acme High", "b.pdf: Zeta High"]));
}

#[test]
fn lo_que_esta_en_casi_todo_no_dice_nada() {
    let files: Vec<(String, &str)> = (0..24).map(|i| (format!("f{i}.pdf"), "emisor DES010101AB1")).collect();
    let mut t = T::new(&files.iter().map(|(a, b)| (a.as_str(), *b)).collect::<Vec<_>>());
    t.label(label(LabelKind::Cliente, "Mi despacho", &["DES010101AB1"]));
    assert_eq!(t.all(), set(&[]));
    let more: Vec<String> = (0..30).map(|i| format!("g{i}.pdf")).collect();
    t.put(&more.iter().map(|a| (a.as_str(), "")).collect::<Vec<_>>());
    assert_eq!(t.all().len(), 24);
}

#[test]
fn el_respaldo_lleva_lo_rechazado() {
    let t = T::new(&[("Acme/1.pdf", ""), ("Acme/2.pdf", "")]);
    let c = t.label(label(LabelKind::Cliente, "Acme", &["ACM010101AB1"]));
    t.link("Acme/1.pdf", c, false);
    let to = t._d.path().join("r.json");
    run(&t.store, &Order::Export(to.clone())).unwrap();
    let u = T::new(&[("Acme/1.pdf", ""), ("Acme/2.pdf", "")]);
    run(&u.store, &Order::Import(to)).unwrap();
    assert_eq!(u.all(), set(&["Acme/2.pdf: Acme High"]));
    assert_eq!(u.store.org().now().labels.values().next().unwrap().keys, ["ACM010101AB1"]);
}

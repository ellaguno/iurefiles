use super::*;
use iurefiles_model::{Kind, Label, LabelKind};

fn rec(id: u64, ext: &str, mtime: i64) -> FileRecord {
    FileRecord {
        id,
        size: 10,
        mtime,
        ext: ext.into(),
        kind: Kind::of_ext(ext),
        status: Status::Leido,
        chars: 0,
        truncated: false,
        ms: 0,
        error: None,
        scan: false,
        ocr: false,
        remote: false,
    }
}

fn names(s: &Store, q: &str) -> Vec<String> {
    let (n, hits) = s.search(q, 10).unwrap();
    assert_eq!(n, hits.len());
    let mut v: Vec<_> = hits.iter().map(|h| h.path.rsplit('/').next().unwrap().to_string()).collect();
    v.sort();
    v
}

fn sample(dir: &Path) -> Store {
    let s = Store::create(dir, None).unwrap();
    let mut w = s.writer().unwrap();
    let y = |a: i32| {
        chrono::NaiveDate::from_ymd_opt(a, 6, 1).unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis()
    };
    w.put(
        "/d/Acme/contrato_2024.pdf",
        &rec(1, "pdf", y(2024)),
        "Arrendamiento con José Núñez, según lo pactado por escrito",
    )
    .unwrap();
    w.put("/d/Acme/notas.docx", &rec(2, "docx", y(2026)), "Las facturas del contrato se pagan en marzo").unwrap();
    w.put("/d/otros/foto.jpg", &rec(3, "jpg", y(2026)), "").unwrap();
    w.finish().unwrap();
    s
}

#[test]
fn busca_por_todo() {
    let d = tempfile::tempdir().unwrap();
    let s = sample(d.path());
    assert_eq!(names(&s, "contrato"), ["contrato_2024.pdf", "notas.docx"]);
    assert_eq!(names(&s, "JOSE nunez"), ["contrato_2024.pdf"]);
    assert_eq!(names(&s, "factura"), ["notas.docx"]);
    assert!(names(&s, "\"factura\"").is_empty());
    assert_eq!(names(&s, "\"por escrito\""), ["contrato_2024.pdf"]);
    assert!(names(&s, "\"escrito por\"").is_empty());
    assert_eq!(names(&s, "contrato tipo:pdf"), ["contrato_2024.pdf"]);
    assert_eq!(names(&s, "tipo:comprimidos,docx"), ["notas.docx"]);
    assert_eq!(names(&s, "tipo:Imágenes,docx"), ["foto.jpg", "notas.docx"]);
    assert_eq!(names(&s, "carpeta:acme"), ["contrato_2024.pdf", "notas.docx"]);
    assert_eq!(names(&s, "nombre:contrato"), ["contrato_2024.pdf"]);
    assert_eq!(names(&s, "despues:2025"), ["foto.jpg", "notas.docx"]);
    assert_eq!(names(&s, "antes:2025-03"), ["contrato_2024.pdf"]);
    assert_eq!(names(&s, "contrato -factura"), ["contrato_2024.pdf"]);
    assert_eq!(names(&s, "-tipo:pdf"), ["foto.jpg", "notas.docx"]);
    // El nombre pesa más que el contenido.
    assert!(s.search("contrato", 1).unwrap().1[0].path.ends_with("contrato_2024.pdf"));
}

#[test]
fn fragmento_con_acentos() {
    let d = tempfile::tempdir().unwrap();
    let h = sample(d.path()).search("nunez", 5).unwrap().1;
    assert!(h[0].snippet.as_deref().unwrap().contains("José «Núñez»"), "{h:?}");
}

#[test]
fn reemplaza_y_borra() {
    let d = tempfile::tempdir().unwrap();
    let s = sample(d.path());
    let mut w = s.writer().unwrap();
    w.put("/d/Acme/notas.docx", &rec(2, "docx", 0), "nada").unwrap();
    w.remove(3);
    w.finish().unwrap();
    assert!(names(&s, "factura").is_empty());
    assert!(names(&s, "foto").is_empty());
    assert_eq!(s.files().unwrap().len(), 2);
}

#[test]
fn consultas_raras_no_fallan() {
    let d = tempfile::tempdir().unwrap();
    let s = sample(d.path());
    for q in [
        "",
        "   ",
        "\"\"",
        "-",
        "***",
        "tipo:",
        "tipo:,",
        "antes:ayer",
        ".*",
        "a:b:c",
        "((",
        "ñ\u{301}",
        "-\"",
        &"x ".repeat(100),
    ] {
        let _ = s.search(q, 5);
    }
}

#[test]
fn no_pisa_carpetas_ajenas() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("tesis.docx"), "x").unwrap();
    assert!(matches!(Store::create(d.path(), None), Err(StoreError::NotAnIndex(_))));
    assert!(matches!(Store::destroy(d.path()), Err(StoreError::Missing(_))));
    let i = d.path().join("i");
    drop(sample(&i));
    fs::write(i.join("mio.txt"), "x").unwrap();
    Store::destroy(&i).unwrap();
    assert!(i.join("mio.txt").exists() && !i.join("texto").exists());
}

fn found(s: &Store, q: Search) -> Vec<String> {
    let r = s.find(&Search { limit: 10, ..q }).unwrap();
    s.records(&r.ids).unwrap().iter().map(|(p, _)| p.rsplit('/').next().unwrap().to_string()).collect()
}

#[test]
fn filtros_y_orden() {
    let d = tempfile::tempdir().unwrap();
    let s = sample(d.path());
    let q = Search::default;
    assert_eq!(found(&s, Search { sort: Sort::Name, ..q() }), ["contrato_2024.pdf", "foto.jpg", "notas.docx"]);
    assert_eq!(found(&s, Search { sort: Sort::NameDesc, ..q() }), ["notas.docx", "foto.jpg", "contrato_2024.pdf"]);
    assert_eq!(found(&s, Search { sort: Sort::Oldest, ..q() })[0], "contrato_2024.pdf");
    assert_eq!(found(&s, q())[2], "contrato_2024.pdf");
    assert_eq!(found(&s, Search { kinds: vec![Kind::Pdf, Kind::Imagen], sort: Sort::Name, ..q() }).len(), 2);
    let under = |u: &str| found(&s, Search { under: Some(u.into()), sort: Sort::Name, ..q() });
    assert_eq!(under("/d/Acme"), ["contrato_2024.pdf", "notas.docx"]);
    assert_eq!(under("/d").len(), 3);
    assert!(under("/d/Ac").is_empty());
    let r = s.find(&Search { limit: 1, ..q() }).unwrap();
    assert_eq!((r.total, r.ids.len()), (3, 1));
}

#[test]
fn texto_y_marcas() {
    let d = tempfile::tempdir().unwrap();
    let s = sample(d.path());
    let b = s.body(1).unwrap().unwrap();
    let m = s.marks("NUNEZ arrenda carpeta:x -pactado", &b);
    assert_eq!(m.iter().map(|r| &b[r.clone()]).collect::<Vec<_>>(), ["Arrendamiento", "Núñez"]);
    let m = s.marks("\"por escrito\" pactado", &b);
    assert_eq!(m.iter().map(|r| &b[r.clone()]).collect::<Vec<_>>(), ["pactado", "por escrito"]);
    // Una palabra suelta de la frase no cuenta.
    assert!(s.marks("\"por escrito\"", "por la ley").is_empty());
    assert!(s.body(99).unwrap().is_none());
    assert!(s.body(3).unwrap().is_none());
}

#[test]
fn miniaturas() {
    let d = tempfile::tempdir().unwrap();
    let s = sample(d.path());
    s.set_thumb(1, 5, b"jpg").unwrap();
    assert_eq!(s.thumb(1, 5).unwrap().as_deref(), Some(&b"jpg"[..]));
    // De otra versión del archivo no sirve, y se va con él.
    assert!(s.thumb(1, 6).unwrap().is_none());
    let mut w = s.writer().unwrap();
    w.remove(1);
    w.finish().unwrap();
    assert!(s.thumb(1, 5).unwrap().is_none());
}

/// Todo lo que hay en la carpeta, en crudo.
fn raw(dir: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() { out.extend(raw(&e.path())) } else { out.extend(fs::read(e.path()).unwrap()) }
    }
    out
}

fn has(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn cifrado_no_deja_nada_a_la_vista() {
    let d = tempfile::tempdir().unwrap();
    let key = StoreKey::generate().unwrap();
    let fill = |s: &Store| {
        let mut w = s.writer().unwrap();
        w.put("/d/Zanahoria/quetzal.txt", &rec(1, "txt", 1), "murcielago xilofono").unwrap();
        w.finish().unwrap();
        s.set_meta("fuentes", "/d/Zanahoria").unwrap();
        s.set_thumb(1, 1, b"murcielago").unwrap();
    };
    let words = ["Zanahoria", "zanahoria", "quetzal", "murcielago", "xilofono"];
    let plain = d.path().join("plano");
    fill(&Store::create(&plain, None).unwrap());
    // Sin llave sí se ven: la comprobación de abajo sirve de algo.
    assert!(["Zanahoria", "quetzal", "murcielago"].iter().all(|w| has(&raw(&plain), w)));
    let enc = d.path().join("cifrado");
    fill(&Store::create(&enc, Some(&key)).unwrap());
    for w in words {
        assert!(!has(&raw(&enc), w), "«{w}» quedó a la vista");
    }
    // Se vuelve a abrir solo con su llave.
    let s = Store::open(&enc, Some(&key)).unwrap();
    assert_eq!(names(&s, "murcielago"), ["quetzal.txt"]);
    drop(s);
    assert!(matches!(Store::open(&enc, None), Err(StoreError::NeedsKey)));
    assert!(matches!(Store::open(&enc, Some(&StoreKey::generate().unwrap())), Err(StoreError::Crypt(_))));
    assert!(matches!(Store::open(&plain, Some(&key)), Err(StoreError::Plain)));
}

#[test]
fn purgar_quita_el_texto_del_disco() {
    let d = tempfile::tempdir().unwrap();
    let s = sample(d.path());
    let text = d.path().join("texto");
    assert!(has(&raw(&text), "marzo"));
    let mut w = s.writer().unwrap();
    w.remove(2);
    w.purge().unwrap();
    assert!(!has(&raw(&text), "marzo"));
    assert_eq!(names(&s, "contrato"), ["contrato_2024.pdf"]);
}

#[test]
fn fragmento_de_lo_mas_relevante() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(d.path(), None).unwrap();
    let body = format!("renta sola {} la\n renta  ñandú del\tlocal {}", "x é ".repeat(200), "y ".repeat(200));
    let mut w = s.writer().unwrap();
    w.put("/d/a.txt", &rec(1, "txt", 1), &body).unwrap();
    w.finish().unwrap();
    let (t, m) = s.snippet("rent local", 1, 80).unwrap().unwrap();
    assert!(t.contains("la renta ñandú del local") && t.starts_with('…') && t.ends_with('…'), "{t}");
    assert_eq!(m.iter().map(|r| &t[r.clone()]).collect::<Vec<_>>(), ["renta", "local"]);
    assert!(s.snippet("zzz", 1, 80).unwrap().is_none());
    assert!(s.snippet("tipo:txt", 1, 80).unwrap().is_none());
}

fn label(kind: LabelKind, name: &str, client: Option<u64>) -> Label {
    Label { kind, name: name.into(), client, ..Label::default() }
}

fn target(at: u64, path: &str) -> org::Target {
    org::Target { at, path: path.into(), size: 10, mtime: 5, node: None }
}

#[test]
fn etiquetas_y_clientes() {
    let d = tempfile::tempdir().unwrap();
    let key = StoreKey::generate().unwrap();
    let dir = d.path().join("i");
    let s = Store::create(&dir, Some(&key)).unwrap();
    let mut w = s.writer().unwrap();
    let all = [(1, "/d/uno.pdf"), (2, "/d/dos.pdf"), (3, "/d/tres.pdf"), (4, "/d/x/cuatro.pdf")];
    for (id, p) in all {
        w.put(p, &rec(id, "pdf", 5), "la renta").unwrap();
    }
    w.finish().unwrap();
    let (acme, obra, urgente) = s
        .org()
        .change(|o| {
            let mut acme = label(LabelKind::Cliente, "  Ácme   del Norte ", None);
            acme.aliases = vec!["Constructora Pérez".into()];
            let acme = o.put_label(acme);
            // El mismo nombre no se repite, aunque cambien acentos y mayúsculas.
            assert_eq!(o.put_label(label(LabelKind::Cliente, "ACME del norte", None)), acme);
            assert_eq!(o.put_label(label(LabelKind::Etiqueta, " ", None)), 0);
            let obra = o.put_label(label(LabelKind::Proyecto, "Obra 12", Some(acme)));
            let urgente = o.put_label(label(LabelKind::Etiqueta, "Urgente", Some(acme)));
            o.link(&target(1, "/d/uno.pdf"), acme, true);
            o.link(&target(2, "/d/dos.pdf"), obra, true);
            o.link(&target(2, "/d/dos.pdf"), urgente, true);
            o.link(&target(3, "/d/tres.pdf"), urgente, true);
            (acme, obra, urgente)
        })
        .unwrap();
    // Lo de un proyecto es también de su cliente; una etiqueta no tiene cliente.
    assert_eq!(names(&s, "cliente:acme"), ["dos.pdf", "uno.pdf"]);
    assert_eq!(names(&s, "client:\"del norte\""), ["dos.pdf", "uno.pdf"]);
    assert_eq!(names(&s, "cliente:perez"), ["dos.pdf", "uno.pdf"]);
    assert_eq!(names(&s, "renta cliente:acme etiqueta:urg"), ["dos.pdf"]);
    assert_eq!(names(&s, "constructora"), ["dos.pdf", "uno.pdf"]);
    assert_eq!(names(&s, "etiqueta:urgente -cliente:acme"), ["tres.pdf"]);
    // Un cliente que se llama como un tipo de archivo o un año también se encuentra.
    let odd = s.org().change(|o| {
        let id = o.put_label(label(LabelKind::Cliente, "Video", None));
        o.link(&target(4, "/d/x/cuatro.pdf"), id, true);
        id
    });
    assert_eq!(names(&s, "video"), ["cuatro.pdf"]);
    s.org().change(|o| o.remove_label(odd.unwrap())).unwrap();
    assert_eq!(names(&s, "sin:vinculo"), ["cuatro.pdf"]);
    assert_eq!(names(&s, "sin:cliente").len(), 3);
    assert_eq!(names(&s, "sin:proyecto renta").len(), 3);
    assert!(names(&s, "cliente:otro").is_empty());
    assert!(s.search("sin:nada", 5).is_err());
    let find = |q: Search| s.find(&Search { limit: 9, ..q }).unwrap().total;
    assert_eq!(find(Search { label: Some(acme), ..Search::default() }), 2);
    assert_eq!(find(Search { within: Some(vec!["/d/x".into()]), ..Search::default() }), 1);
    assert_eq!(find(Search { within: Some(Vec::new()), ..Search::default() }), 0);
    assert_eq!(s.org().now().counts, [(acme, 2), (obra, 1), (urgente, 2)].into());
    assert_eq!(
        s.org().now().labels_of("/d/dos.pdf").iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        ["Obra 12", "Urgente"]
    );
    drop(s);

    // Todo sigue ahí al reabrir, y cifrado.
    for e in fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().is_file()) {
        let raw = fs::read(e.path()).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"Urgente"), "{:?}", e.path());
    }
    let s = Store::open(&dir, Some(&key)).unwrap();
    assert_eq!(names(&s, "cliente:acme"), ["dos.pdf", "uno.pdf"]);
    s.org().change(|o| o.remove_label(acme)).unwrap();
    let o = s.org().now();
    assert_eq!((o.labels[&obra].client, o.files.len()), (None, 2));
    assert_eq!(names(&s, "proyecto:obra"), ["dos.pdf"]);
}

#[test]
fn registro_de_asistentes() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(&d.path().join("i"), None).unwrap();
    for i in 0..3 {
        s.org().log(&org::LogEntry { at: i, tool: "x".into(), what: "y".into(), n: 0 }).unwrap();
    }
    assert_eq!(s.org().log_entries().unwrap().iter().map(|e| e.at).collect::<Vec<_>>(), [2, 1, 0]);
    s.org().clear_log().unwrap();
    assert!(s.org().log_entries().unwrap().is_empty());
}

/// Lo que se diría en voz alta.
#[test]
fn filtro_por_nombre_fuera_del_indice() {
    let fits = |text: &str, name: &str| {
        NameFilter::new(text).fits(name, name.rsplit_once('.').map_or("", |n| n.1), 1_000_000_000_000)
    };
    for text in ["", "enya", "flow", "midi", "todos los archivos midi", "audio enya", "*.mid", "midi de 2001", "-pdf"] {
        assert!(fits(text, "Enya.OrinocoFlow.mid"), "{text}");
    }
    for text in ["video", "enya pdf", "hoy enya midi", "-enya"] {
        assert!(!fits(text, "Enya.OrinocoFlow.mid"), "{text}");
    }
    assert!(fits("acta", "ACTA final.txt") && fits("camion", "Camión.jpg") && fits("a.b", "x a.b.c"));
}

#[test]
fn busca_por_tipo_con_palabras() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(d.path(), None).unwrap();
    let mut w = s.writer().unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let mut put = |id, path: &str, size, mtime, body: &str| {
        let ext = path.rsplit('.').next().unwrap();
        w.put(path, &FileRecord { size, ..rec(id, ext, mtime) }, body).unwrap();
    };
    put(1, "/d/Descargas/Enya.OrinocoFlow.mid", 30_000, 5, "");
    put(2, "/d/Descargas/teclado.txt", 900, 5, "Conecta el teclado midi al puerto");
    put(3, "/d/Musica/Enya - Caribbean Blue.mp3", 5_000_000, 5, "");
    put(4, "/d/Fotos/playa.jpg", 3_000_000, now, "");
    put(5, "/d/Fotos/roma.png", 9_000_000, 5, "");
    put(6, "/d/Papeles/contrato de renta.pdf", 80_000, 5, "todos los firmantes");
    w.finish().unwrap();
    for q in ["todos los archivos midi", "archivos midi", "all midi files", "*.mid", "tipo:midi", "archivos .mid"] {
        assert_eq!(names(&s, q), ["Enya.OrinocoFlow.mid"], "{q}");
    }
    for q in ["orinoco", "orinoco flow", "enya flow", "orinocoflow", "archivos midi de enya", "enya mid"] {
        assert_eq!(names(&s, q), ["Enya.OrinocoFlow.mid"], "{q}");
    }
    // Sin decir «archivos», la palabra también se busca.
    assert_eq!(names(&s, "midi"), ["Enya.OrinocoFlow.mid", "teclado.txt"]);
    assert_eq!(names(&s, "\"midi\""), ["teclado.txt"]);
    assert_eq!(names(&s, "musica de enya"), ["Enya - Caribbean Blue.mp3", "Enya.OrinocoFlow.mid"]);
    assert_eq!(names(&s, "fotos de hoy"), ["playa.jpg"]);
    assert_eq!(names(&s, "todas las fotos png"), ["roma.png"]);
    assert_eq!(names(&s, "todos los contratos"), ["contrato de renta.pdf"]);
    assert_eq!(names(&s, "contrato de renta"), ["contrato de renta.pdf"]);
    assert_eq!(names(&s, "todos los archivos").len(), 6);
    assert_eq!(names(&s, "tamaño:>4mb"), ["Enya - Caribbean Blue.mp3", "roma.png"]);
    assert_eq!(names(&s, "tamaño:<1kb"), ["teclado.txt"]);
    assert!(s.search("tamaño:mucho", 5).is_err());
    assert_eq!(understood("todos los archivos midi").exts, ["mid", "midi", "kar"]);
    assert_eq!(understood("todos los videos").kinds, [Kind::Video]);
    assert_eq!(understood("contrato pdf"), Understood::default());
}

// ------------------------------------------------------------------ catálogo de Iurefficient

fn remote(kind: LabelKind, id: &str, name: &str, keys: &[&str], client: Option<&str>) -> iurefiles_model::Remote {
    iurefiles_model::Remote {
        kind,
        id: id.into(),
        name: name.into(),
        keys: keys.iter().map(|k| (*k).into()).collect(),
        client: client.map(Into::into),
        ..Default::default()
    }
}

const HOST: &str = "uno.iurefficient.com";

fn called(o: &Org) -> Vec<String> {
    let now = o.now();
    let of = |l: &Label| {
        let client = l.client.map(|c| format!(" de {}", now.labels[&c].name)).unwrap_or_default();
        format!("{}{client} {:?}", l.name, l.keys)
    };
    LabelKind::ALL.iter().flat_map(|k| now.of_kind(*k)).map(of).collect()
}

fn two() -> Vec<iurefiles_model::Remote> {
    vec![
        remote(LabelKind::Proyecto, "7", "Amparo", &["EXP-7"], Some("1")),
        remote(LabelKind::Cliente, "1", "  Acme\n SA ", &["ACM010101AB1"], None),
    ]
}

#[test]
fn el_catalogo_llega_se_actualiza_y_se_va() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(&d.path().join("i"), None).unwrap();
    let o = s.org();
    let sync = |v| o.change(|s| s.sync(HOST, v, &LabelKind::ALL)).unwrap();
    assert_eq!(sync(two()), org::Synced { added: 2, removed: 0 });
    assert_eq!(called(o), [r#"Acme SA ["ACM010101AB1"]"#, r#"Amparo de Acme SA ["EXP-7"]"#]);
    // Lo mismo otra vez no escribe nada.
    let rev = o.rev();
    assert_eq!(sync(two()), org::Synced::default());
    assert_eq!(o.rev(), rev);
    // Cambia allá.
    let mut v = two();
    v[1] = remote(LabelKind::Cliente, "1", "Acme Internacional", &["ACM010101AB1", "a@acme.mx"], None);
    sync(v);
    assert_eq!(called(o)[0], r#"Acme Internacional ["ACM010101AB1", "a@acme.mx"]"#);
    // Si solo llegó una parte, lo demás no se toca.
    let none = |kinds: &[LabelKind]| o.change(|s| s.sync(HOST, Vec::new(), kinds)).unwrap();
    assert_eq!(none(&[LabelKind::Contacto]).removed, 0);
    assert_eq!(none(&[LabelKind::Cliente]).removed, 0, "es el cliente de un proyecto que se queda");
    assert_eq!(none(&LabelKind::ALL).removed, 2);
    assert!(called(o).is_empty());
}

#[test]
fn lo_que_cambia_el_usuario_manda_sobre_el_catalogo() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(&d.path().join("i"), None).unwrap();
    let o = s.org();
    let sync = |v| o.change(|s| s.sync(HOST, v, &LabelKind::ALL)).unwrap();
    // Creado aquí antes: es el mismo y se queda con lo suyo.
    let mine =
        Label { kind: LabelKind::Cliente, name: "acme sa".into(), keys: vec!["mío-1".into()], ..Label::default() };
    let id = o.change(|s| s.put_label(mine)).unwrap();
    assert_eq!(sync(two()).added, 1);
    assert_eq!(called(o)[0], r#"acme sa ["mío-1", "ACM010101AB1"]"#);
    // Quita un dato y le cambia el nombre al proyecto.
    o.change(|s| {
        let mut l = s.labels[&id].clone();
        l.keys.retain(|k| k != "ACM010101AB1");
        s.put_label(l);
        let mut p = s.labels.values().find(|l| l.name == "Amparo").unwrap().clone();
        p.name = "Amparo directo".into();
        s.put_label(p);
    })
    .unwrap();
    let mut v = two();
    v[0].name = "Amparo 2".into();
    sync(v);
    assert_eq!(called(o), [r#"acme sa ["mío-1"]"#, r#"Amparo directo de acme sa ["EXP-7"]"#]);
    // Al desconectar se queda lo que tocó.
    assert_eq!(o.change(|s| s.forget(HOST)).unwrap(), 0);
}

#[test]
fn lo_borrado_no_vuelve_y_lo_ligado_no_se_quita() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(&d.path().join("i"), None).unwrap();
    let o = s.org();
    let sync = |v| o.change(|s| s.sync(HOST, v, &LabelKind::ALL)).unwrap();
    let id = |name: &str| o.now().labels.values().find(|l| l.name == name).map(|l| l.id);
    sync(two());
    o.change(|s| s.remove_label(id("Amparo").unwrap())).unwrap();
    assert_eq!(sync(two()), org::Synced::default());
    assert_eq!(id("Amparo"), None);
    o.change(|s| s.link(&target(1, "/a/x.pdf"), id("Acme SA").unwrap(), true)).unwrap();
    assert_eq!(sync(Vec::new()).removed, 0);
    assert_eq!(o.change(|s| s.forget(HOST)).unwrap(), 0);
    assert!(id("Acme SA").is_some());
    // Al volver a conectar es el mismo, y lo borrado regresa.
    assert_eq!(sync(two()).added, 1);
    assert!(id("Amparo").is_some());
}

#[test]
fn los_nombres_repetidos_se_distinguen() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(&d.path().join("i"), None).unwrap();
    let o = s.org();
    let v = || {
        vec![
            remote(LabelKind::Proyecto, "7", "Amparo", &["EXP-7"], None),
            remote(LabelKind::Proyecto, "8", "AMPARO", &["EXP-8"], None),
            remote(LabelKind::Proyecto, "9", "\u{202e}Único\u{200b}", &[], None),
            remote(LabelKind::Proyecto, "", "sin número", &[], None),
        ]
    };
    for host in [HOST, "dos.iurefficient.com", HOST, "dos.iurefficient.com"] {
        o.change(|s| s.sync(host, v(), &LabelKind::ALL)).unwrap();
    }
    let all: Vec<String> = o.now().of_kind(LabelKind::Proyecto).iter().map(|l| l.name.clone()).collect();
    assert_eq!(all.len(), 6, "{all:?}");
    assert!(all.contains(&"Amparo (EXP-7)".into()) && all.contains(&"Único (dos.iurefficient.com)".into()), "{all:?}");
    assert_eq!(o.change(|s| s.forget(HOST)).unwrap(), 3);
}

#[test]
fn el_mismo_rfc_es_el_mismo_cliente() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::create(&d.path().join("i"), None).unwrap();
    let o = s.org();
    let acme = |name: &str, key: &str| Label {
        kind: LabelKind::Cliente,
        name: name.into(),
        keys: vec![key.into()],
        ..Label::default()
    };
    let id = o.change(|s| s.put_label(acme("Los de Acme", "ACM010101AB1"))).unwrap();
    for _ in 0..2 {
        o.change(|s| s.sync(HOST, two(), &LabelKind::ALL)).unwrap();
        let now = o.now();
        assert_eq!(now.of_kind(LabelKind::Cliente).len(), 1);
        assert_eq!(
            (now.labels[&id].name.as_str(), &now.labels[&id].aliases[..]),
            ("Los de Acme", &["Acme SA".into()][..])
        );
    }
    // Desconectar no se lleva lo que ya era suyo; si dos lo dicen, no se adivina.
    o.change(|s| s.forget(HOST)).unwrap();
    assert!(o.now().labels.contains_key(&id));
    o.change(|s| {
        s.remove_label(id);
        s.forget(HOST);
        s.put_label(acme("Uno", "ACM010101AB1"));
        s.put_label(acme("Dos", "ACM010101AB1"));
        s.sync(HOST, two(), &LabelKind::ALL);
    })
    .unwrap();
    assert_eq!(o.now().of_kind(LabelKind::Cliente).len(), 3);
}

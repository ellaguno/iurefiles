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

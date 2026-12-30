use super::*;
use iurefiles_model::Kind;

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
    let s = Store::create(dir).unwrap();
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
    assert_eq!(names(&s, "tipo:imagenes,docx"), ["notas.docx"]);
    assert_eq!(names(&s, "tipo:imagen,docx"), ["foto.jpg", "notas.docx"]);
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
    w.remove("/d/otros/foto.jpg", 3);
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
    assert!(matches!(Store::create(d.path()), Err(StoreError::NotAnIndex(_))));
    assert!(matches!(Store::destroy(d.path()), Err(StoreError::Missing(_))));
    let i = d.path().join("i");
    drop(sample(&i));
    fs::write(i.join("mio.txt"), "x").unwrap();
    Store::destroy(&i).unwrap();
    assert!(i.join("mio.txt").exists() && !i.join("texto").exists());
}

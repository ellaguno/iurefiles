//! El programa completo sobre una carpeta de mentiras.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

fn cli(index: &Path, args: &[&str]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_iurefiles-cli")).arg("--indice").arg(index).args(args).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
}

fn found(index: &Path, q: &str) -> Vec<String> {
    let (ok, out) = cli(index, &["buscar", "--json", q]);
    assert!(ok, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let mut r: Vec<_> = v["resultados"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| Path::new(h["path"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    r.sort();
    r
}

fn docx(p: &Path, text: &str) {
    let mut z = zip::ZipWriter::new(fs::File::create(p).unwrap());
    z.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
    write!(z, "<w:document><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:document>").unwrap();
    z.finish().unwrap();
}

/// Todo lo que cambiaría si alguien tocara la carpeta.
fn state(dir: &Path) -> BTreeMap<PathBuf, (SystemTime, Vec<u8>)> {
    let mut m = BTreeMap::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        let (p, t) = (e.path(), e.metadata().unwrap().modified().unwrap());
        if p.is_dir() {
            m.extend(state(&p));
            m.insert(p, (t, vec![]));
        } else {
            m.insert(p.clone(), (t, fs::read(&p).unwrap()));
        }
    }
    m
}

#[test]
fn de_principio_a_fin() {
    let tmp = tempfile::tempdir().unwrap();
    let (docs, ix) = (tmp.path().join("docs"), tmp.path().join("ix"));
    fs::create_dir_all(docs.join("Acme")).unwrap();
    docx(&docs.join("Acme/oferta.docx"), "Propuesta económica para la señora Ibáñez");
    fs::write(docs.join("viejo.txt"), b"direcci\xf3n fiscal").unwrap();
    fs::write(docs.join("roto.pdf"), b"%PDF-1.4 basura").unwrap();
    fs::write(docs.join("roto.docx"), b"no es un zip").unwrap();
    fs::write(docs.join("foto.jpg"), b"x").unwrap();
    fs::write(docs.join("vacio.txt"), b"").unwrap();
    let before = state(&docs);
    let d = docs.to_str().unwrap();

    let (ok, out) = cli(&ix, &["indexar", d]);
    assert!(ok, "{out}");
    assert!(before == state(&docs), "indexar tocó los archivos");
    assert_eq!(found(&ix, "ibanez"), ["oferta.docx"]);
    assert_eq!(found(&ix, "dirección"), ["viejo.txt"]);
    assert_eq!(found(&ix, "acme"), ["oferta.docx"]);
    assert_eq!(found(&ix, "estado:error"), ["roto.docx", "roto.pdf"]);
    assert_eq!(found(&ix, "tipo:imagen"), ["foto.jpg"]);

    // Sin cambios no se vuelve a leer nada.
    let (_, out) = cli(&ix, &["indexar", d]);
    assert!(out.contains("(0 nuevos o cambiados, 0 quitados)"), "{out}");

    // Cambiado, borrado y agregado.
    fs::write(docs.join("viejo.txt"), "domicilio nuevo").unwrap();
    let f = fs::File::options().append(true).open(docs.join("viejo.txt")).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
    fs::remove_file(docs.join("Acme/oferta.docx")).unwrap();
    fs::write(docs.join("extra.md"), "minuta").unwrap();
    let (_, out) = cli(&ix, &["indexar", d]);
    assert!(out.contains("(2 nuevos o cambiados, 1 quitados)"), "{out}");
    assert!(found(&ix, "fiscal").is_empty() && found(&ix, "ibanez").is_empty());
    assert_eq!(found(&ix, "domicilio"), ["viejo.txt"]);
    assert_eq!(found(&ix, "minuta"), ["extra.md"]);

    // Indexar otra carpeta no quita la primera, y una carpeta que ya no está no borra nada.
    fs::create_dir(tmp.path().join("otra")).unwrap();
    assert!(cli(&ix, &["indexar", tmp.path().join("otra").to_str().unwrap()]).0);
    assert!(!cli(&ix, &["indexar", tmp.path().join("no-existe").to_str().unwrap()]).0);
    assert_eq!(found(&ix, "minuta"), ["extra.md"]);

    // El informe normal no revela nombres.
    let (ok, out) = cli(&ix, &["informe"]);
    assert!(ok && !out.contains("viejo") && !out.contains("roto"), "{out}");
    assert!(cli(&ix, &["informe", "--fallos"]).1.contains("roto.pdf"));

    assert!(!cli(&ix, &["borrar"]).0 && ix.exists());
    assert!(cli(&ix, &["borrar", "--si"]).0 && !ix.exists());
    assert!(docs.join("extra.md").exists());
    assert!(!cli(&ix, &["buscar", "x"]).0);
}

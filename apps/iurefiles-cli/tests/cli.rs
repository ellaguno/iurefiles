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
///
/// La fecha se pide a cada ruta: en Windows, `DirEntry::metadata` da la copia que guarda la carpeta
/// madre, y NTFS la pone al día con retraso.
fn state(dir: &Path) -> BTreeMap<PathBuf, (SystemTime, Vec<u8>)> {
    let mut m = BTreeMap::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let t = fs::metadata(&p).unwrap().modified().unwrap();
        if p.is_dir() {
            m.extend(state(&p));
            m.insert(p, (t, vec![]));
        } else {
            m.insert(p.clone(), (t, fs::read(&p).unwrap()));
        }
    }
    m
}

/// Falla diciendo qué rutas cambiaron.
fn untouched(before: &BTreeMap<PathBuf, (SystemTime, Vec<u8>)>, dir: &Path, who: &str) {
    let after = state(dir);
    let paths: std::collections::BTreeSet<_> = before.keys().chain(after.keys()).collect();
    let changed: Vec<_> = paths.into_iter().filter(|p| before.get(*p) != after.get(*p)).collect();
    assert!(changed.is_empty(), "{who} tocó {changed:?}");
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
    untouched(&before, &docs, "indexar");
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

/// Un PDF válido de una página en blanco, como lo ve el lector cuando es un escaneo.
#[cfg(unix)]
fn pdf_sin_texto(p: &Path) {
    let objs = [
        "<</Type/Catalog/Pages 2 0 R>>",
        "<</Type/Pages/Kids[3 0 R]/Count 1>>",
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>",
    ];
    let mut s = String::from("%PDF-1.4\n");
    let mut at = vec![];
    for (i, o) in objs.iter().enumerate() {
        at.push(s.len());
        s += &format!("{} 0 obj{o}endobj\n", i + 1);
    }
    let xref = s.len();
    s += "xref\n0 4\n0000000000 65535 f \n";
    at.iter().for_each(|a| s += &format!("{a:010} 00000 n \n"));
    s += &format!("trailer<</Size 4/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF");
    fs::write(p, s).unwrap();
}

/// Un IureOCR de mentiras que habla lo justo de MCP y anota lo que le piden.
#[cfg(unix)]
fn iureocr(dir: &Path, name: &str, tool: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    let script = r#"#!/bin/sh
while read -r l; do
  id=$(printf %s "$l" | sed -n 's/.*"id":\([0-9]*\).*/\1/p'); [ -n "$id" ] || continue
  data() { printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[],"structuredContent":%s}}\n' "$id" "$1"; }
  case "$l" in
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"TOOL"}]}}\n' "$id" ;;
    *'"ocr_text"'*)
      printf '%s\n' "$l" >> "$0.log"
      case "$l" in
        *muere*) exit 1 ;;
        *falla*) printf '{"jsonrpc":"2.0","id":%s,"result":{"isError":true,"content":[{"type":"text","text":"ilegible"}]}}\n' "$id" ;;
        *vacio*) data '{"text":"--- page 1 ---\n\n","totalPages":1,"ocrPages":1}' ;;
        *'"start_page":1,'*|*'"start_page":1}'*) data '{"text":"--- page 1 ---\nPagaré y arrenda-\nmiento\n","totalPages":3,"ocrPages":1}' ;;
        *'"start_page":2'*) data '{"text":"--- page 2 ---\nsegunda hoja\n","totalPages":3,"ocrPages":1}' ;;
        *) data '{"text":"--- page 3 ---\ntercera\n","totalPages":3,"ocrPages":1}' ;;
      esac ;;
    *) data '{}' ;;
  esac
done
"#
    .replace("TOOL", tool);
    fs::write(&p, script).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[cfg(unix)]
#[test]
fn ocr_de_escaneados() {
    let tmp = tempfile::tempdir().unwrap();
    let (docs, ix) = (tmp.path().join("docs"), tmp.path().join("ix"));
    fs::create_dir_all(&docs).unwrap();
    for n in ["escaneo.pdf", "muere.pdf", "falla.pdf", "vacio.pdf"] {
        pdf_sin_texto(&docs.join(n));
    }
    fs::write(docs.join("foto.jpg"), "x").unwrap();
    fs::write(docs.join("nota.txt"), "minuta").unwrap();
    let before = state(&docs);
    let d = docs.to_str().unwrap();

    // Una versión sin `ocr_text` se rechaza antes de empezar.
    let old = iureocr(tmp.path(), "viejo", "ocr_file");
    let (ok, out) = cli(&ix, &["indexar", d, "--iureocr", old.to_str().unwrap()]);
    assert!(!ok && out.contains("ocr_text") && !ix.exists(), "{out}");

    // Sin OCR, los escaneados quedan pendientes de él.
    assert!(cli(&ix, &["indexar", d]).0);
    assert!(found(&ix, "pagare").is_empty());

    let bin = iureocr(tmp.path(), "iureocr", "ocr_text");
    let log = tmp.path().join("iureocr.log");
    let calls = || fs::read_to_string(&log).unwrap().lines().count();
    let run = |more: &[&str]| {
        let (ok, out) = cli(&ix, &[&["indexar", d, "--iureocr", bin.to_str().unwrap()], more].concat());
        assert!(ok, "{out}");
        out
    };
    let out = run(&["--paginas", "2"]);
    assert!(out.contains("OCR: 1 de 4 con texto"), "{out}");
    untouched(&before, &docs, "el OCR");
    assert_eq!(found(&ix, "arrendamiento"), ["escaneo.pdf"]);
    assert_eq!(found(&ix, "\"segunda hoja\""), ["escaneo.pdf"]);
    assert!(found(&ix, "tercera").is_empty(), "se pasó del máximo de páginas");
    assert_eq!(found(&ix, "estado:sin_texto"), ["falla.pdf", "muere.pdf", "vacio.pdf"]);
    assert_eq!(calls(), 5);
    let fallos = cli(&ix, &["informe", "--fallos"]).1;
    assert!(fallos.contains("falla.pdf") && fallos.contains("muere.pdf") && !fallos.contains("vacio.pdf"), "{fallos}");

    // No se repite lo ya intentado; las imágenes, solo si se piden.
    run(&[]);
    assert_eq!(calls(), 5);
    assert!(found(&ix, "pagare tipo:imagen").is_empty());
    run(&["--imagenes"]);
    assert_eq!(found(&ix, "pagare tipo:imagen"), ["foto.jpg"]);

    // Si cambia, se vuelve a leer.
    let f = fs::File::options().append(true).open(docs.join("vacio.pdf")).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
    let n = calls();
    run(&[]);
    assert_eq!(calls(), n + 1);
}

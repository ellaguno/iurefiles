//! Archivos que por fuera son un ZIP y dentro traen su propia portada o vista previa: libros, cómics,
//! dibujos y documentos de Apple.

use std::path::Path;

use super::{Found, Res, mesh};
use crate::ooxml::{Node, Package};
use crate::picture;

/// Dónde guarda cada uno su imagen, la mejor primero.
fn places(ext: &str) -> &'static [&'static str] {
    match ext {
        "epub" | "cbz" => &[],
        "odg" | "otg" => &["Thumbnails/thumbnail.png"],
        "kra" => &["mergedimage.png", "preview.png"],
        "ora" => &["mergedimage.png", "Thumbnails/thumbnail.png"],
        "sketch" => &["previews/preview.png"],
        "procreate" => &["QuickLook/Thumbnail.png"],
        "pages" | "numbers" | "key" => &["preview.jpg", "QuickLook/Thumbnail.jpg", "preview-web.jpg"],
        "vsdx" => &["docProps/thumbnail.jpeg", "docProps/thumbnail.png"],
        "fcstd" => &["thumbnails/Thumbnail.png"],
        "3mf" => &["Metadata/thumbnail.png", "Metadata/plate_1.png"],
        _ => &[],
    }
}

pub fn has(ext: &str) -> bool {
    matches!(ext, "epub" | "cbz") || !places(ext).is_empty()
}

pub fn card(path: &Path, ext: &str, out: &mut Found) -> Res<()> {
    let mut pack = Package::open(path)?;
    let mut data = match ext {
        "epub" => book(&mut pack, out),
        "cbz" => comic(&mut pack, out),
        _ => places(ext).iter().find_map(|p| pack.bytes(p)),
    };
    if ext == "3mf" && data.is_none() {
        out.image = mesh::three_mf(&mut pack, super::IMAGE_PX, &mut out.card).ok();
    }
    if let Some(d) = data.take() {
        out.image = picture::bitmap(d).ok();
    }
    Ok(())
}

fn comic(pack: &mut Package, out: &mut Found) -> Option<Vec<u8>> {
    let is_page = |n: &str| [".jpg", ".jpeg", ".png", ".webp", ".gif"].iter().any(|e| n.to_lowercase().ends_with(e));
    let mut pages: Vec<String> = pack.zip.file_names().filter(|n| is_page(n)).map(str::to_string).collect();
    pages.sort();
    out.card.fact("paginas", pages.len().to_string());
    pack.bytes(pages.first()?)
}

fn book(pack: &mut Package, out: &mut Found) -> Option<Vec<u8>> {
    let opf = pack.maybe("META-INF/container.xml").find("rootfile")?.attr("full-path")?.to_string();
    let n = pack.maybe(&opf);
    let package = n.kid("package").unwrap_or(&n);
    let meta = package.kid("metadata")?;
    let text = |name: &str| meta.all(name).map(|n| n.text.trim().to_string()).collect::<Vec<_>>().join(", ");
    for (from, to) in [
        ("title", "nombre"),
        ("creator", "autor"),
        ("publisher", "editorial"),
        ("language", "idioma"),
        ("description", "descripcion"),
    ] {
        out.card.fact(to, text(from));
    }
    let id = meta.all("meta").find(|m| m.attr("name") == Some("cover")).and_then(|m| m.attr("content"));
    let manifest = package.kid("manifest")?;
    let is_cover = |i: &&Node| {
        i.attr("properties").is_some_and(|p| p.split(' ').any(|p| p == "cover-image"))
            || id.is_some() && i.attr("id") == id
    };
    let href = manifest.all("item").find(is_cover)?.attr("href")?.replace("%20", " ");
    let dir = opf.rsplit_once('/').map_or(String::new(), |(d, _)| format!("{d}/"));
    pack.bytes(&format!("{dir}{href}"))
}

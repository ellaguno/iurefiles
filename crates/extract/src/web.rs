//! Una página HTML, dibujada. Corre en el proceso lector.
//!
//! El dibujo es de Blitz, que no ejecuta JavaScript. Aquí se decide qué puede abrir la página: lo que
//! trae dentro y lo que está junto a ella en el disco. Nunca la red.

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use anyrender::recording::{RenderCommand, Scene};
use anyrender::{ImageRenderer, Paint, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, FontContext};
use blitz_html::HtmlDocument;
use blitz_traits::net::{NetHandler, NetProvider, Request, Url};
use blitz_traits::shell::{ColorScheme, Viewport};
use fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};
use image::{DynamicImage, RgbaImage};
use kurbo::{Affine, Vec2};

use crate::{ExtractError, plain};

/// Lo que se dibuja, en páginas cuadradas.
pub const MAX_PAGES: usize = 40;
/// Ancho de la ventana imaginaria: el de un documento. Lo que no quepa la ensancha hasta el doble.
const WIDTH: u32 = 800;
const HEIGHT: u32 = 1000;
/// Una página guardada en un solo archivo lleva sus imágenes dentro.
const MAX_HTML: u64 = 32 * 1024 * 1024;
/// Los navegadores tampoco anidan más de 512, y acomodarlo tarda cada vez más.
const MAX_DEPTH: usize = 400;
/// Lo mismo, a ojo y antes de leerla: leer lo muy anidado también tarda cada vez más.
const MAX_OPEN: usize = 5_000;
/// Con más, se dibuja solo el principio.
const MAX_NODES: usize = 120_000;
/// Lo que puede abrir de su carpeta, en total.
const MAX_BESIDE: u64 = 64 * 1024 * 1024;

type Res<T> = Result<T, ExtractError>;

fn bad(what: &str) -> ExtractError {
    ExtractError::Other(what.into())
}

/// ¿Es una página web?
pub fn is_web(ext: &str) -> bool {
    matches!(ext, "html" | "htm" | "xhtml")
}

/// Una página ya acomodada.
struct Sheet {
    scene: Scene,
    width: f64,
    height: f64,
}

/// El archivo y su fecha.
type Key = (PathBuf, Option<SystemTime>);

thread_local! {
    /// La última, para no acomodarla de nuevo con cada pedazo al desplazarse.
    static LAST: RefCell<Option<(Key, Sheet)>> = const { RefCell::new(None) };
}

/// El pedazo cuadrado número `page`, de `px` de ancho, y cuántos hay.
pub fn draw(path: &Path, page: usize, px: u32) -> Res<(DynamicImage, usize)> {
    let key = (path.to_path_buf(), std::fs::metadata(path)?.modified().ok());
    let known = LAST.take().filter(|l| l.0 == key);
    let (key, sheet) = match known {
        Some(l) => l,
        None => (key, lay_out(path)?),
    };
    let r = tile(&sheet, page, px);
    LAST.set(Some((key, sheet)));
    r
}

fn lay_out(path: &Path) -> Res<Sheet> {
    let bytes = crate::read_head(path, MAX_HTML)?;
    let html = plain::decode(&bytes);
    drop(bytes);
    if too_deep(&html) {
        return Err(bad("demasiado anidada para dibujarla"));
    }
    let net = path.parent().and_then(|d| Beside::new(d, MAX_BESIDE));
    let base = net.as_ref().map(|n| n.base.to_string());
    let net = net.map(|n| Arc::new(n) as Arc<dyn NetProvider>);
    let size = |w| Viewport::new(w, HEIGHT, 1.0, ColorScheme::Light);
    let parse = |html: &str| {
        let config = DocumentConfig {
            viewport: Some(size(WIDTH)),
            base_url: base.clone(),
            net_provider: net.clone(),
            font_ctx: Some(fonts()),
            ..DocumentConfig::default()
        };
        HtmlDocument::from_html(html, config)
    };
    let mut doc = parse(&html);
    let nodes = check(&doc)?;
    if nodes > MAX_NODES {
        // Cortada donde sea: lo que quede abierto se cierra solo.
        let some = html.len() / nodes * MAX_NODES;
        let end = (0..=some.min(html.len())).rev().find(|i| html.is_char_boundary(*i)).unwrap_or(0);
        drop(doc);
        doc = parse(html.get(..end).unwrap_or_default());
        if check(&doc)? > MAX_NODES * 2 {
            return Err(bad("demasiado grande para dibujarla"));
        }
    }
    drop(html);
    doc.resolve_frame(Default::default());
    let wide = doc.root_element().scroll_width().ceil();
    if wide > WIDTH as f32 {
        doc.set_viewport(size((wide as u32).min(WIDTH * 2)));
        doc.resolve_frame(Default::default());
    }
    let (width, _) = doc.viewport().window_size;
    let root = doc.root_element();
    let side = f64::from(width);
    let height =
        f64::from(root.final_layout().size.height.max(root.scroll_height())).clamp(1.0, side * MAX_PAGES as f64);
    let mut scene = Scene::new();
    blitz_paint::paint_scene(&mut scene, &mut doc, 1.0, width, height.ceil() as u32, 0, 0);
    if !scene.commands.iter().any(shows) {
        return Err(bad("sin contenido"));
    }
    Ok(Sheet { scene, width: side, height })
}

/// Letras, imágenes o trazos. Lo demás son fondos: así quedan las páginas que se arman con JavaScript.
fn shows(c: &RenderCommand) -> bool {
    match c {
        RenderCommand::GlyphRun(g) => !g.glyphs.is_empty(),
        RenderCommand::Stroke(_) => true,
        RenderCommand::Fill(f) => matches!(f.brush, Paint::Image(_)) || f.shape.elements().len() > 6,
        _ => false,
    }
}

/// Etiquetas abiertas sin cerrar, sin contar las que nadie cierra.
fn too_deep(html: &str) -> bool {
    let mut open = 0usize;
    for t in html.split('<').skip(1) {
        let (closing, t) = t.strip_prefix('/').map_or((false, t), |t| (true, t));
        let name = t.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
        const LOOSE: [&str; 25] = [
            "", "p", "li", "td", "tr", "th", "dt", "dd", "option", "tbody", "thead", "tfoot", "br", "hr", "img",
            "input", "meta", "link", "col", "area", "source", "wbr", "path", "param", "base",
        ];
        if LOOSE.iter().any(|l| l.eq_ignore_ascii_case(name)) {
            continue;
        }
        open = if closing { open.saturating_sub(1) } else { open + 1 };
        if open > MAX_OPEN {
            return true;
        }
    }
    false
}

/// Cuántas piezas tiene. Antes de acomodarla: lo muy anidado tardaría demasiado.
fn check(doc: &BaseDocument) -> Res<usize> {
    let mut next = vec![(doc.root_node().id, 0)];
    let mut n = 0;
    while let Some((id, depth)) = next.pop() {
        n += 1;
        if depth > MAX_DEPTH {
            return Err(bad("demasiado anidada para dibujarla"));
        }
        if let Some(node) = doc.get_node(id) {
            next.extend(node.children.iter().map(|c| (*c, depth + 1)));
        }
    }
    if doc.try_root_element().is_none() { Err(bad("sin contenido")) } else { Ok(n) }
}

fn tile(s: &Sheet, page: usize, px: u32) -> Res<(DynamicImage, usize)> {
    let pages = ((s.height / s.width).ceil() as usize).clamp(1, MAX_PAGES);
    let page = page.min(pages - 1);
    let k = f64::from(px) / s.width;
    let top = page as f64 * f64::from(px);
    let h = ((s.height * k - top).ceil() as u32).clamp(1, px);
    let mut rgba = Vec::new();
    VelloCpuImageRenderer::new(px, h).render_to_vec(
        |out| out.append_scene(s.scene.clone(), Affine::scale(k).then_translate(Vec2::new(0.0, -top))),
        &mut rgba,
    );
    // Sobre papel blanco; viene premultiplicado.
    for p in rgba.chunks_exact_mut(4) {
        if let [r, g, b, a] = p {
            for c in [r, g, b] {
                *c = c.saturating_add(255 - *a);
            }
            *a = 255;
        }
    }
    let img = RgbaImage::from_raw(px, h, rgba).ok_or_else(|| bad("sin memoria"))?;
    Ok((DynamicImage::ImageRgba8(img), pages))
}

/// Las letras: las del equipo y, si no hay otras, las incluidas. Buscarlas tarda; se hace una vez.
fn fonts() -> FontContext {
    static ALL: OnceLock<FontContext> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = Collection::new(CollectionOptions { shared: false, system_fonts: true });
        all.register_fonts(Blob::new(Arc::new(blitz_dom::BULLET_FONT)), None);
        let mut add = |f: &'static [u8]| all.register_fonts(Blob::new(Arc::new(f)), None).first().map(|f| f.0);
        let inter = add(include_bytes!("../fonts/Inter-Regular.ttf"));
        add(include_bytes!("../fonts/Inter-Bold.ttf"));
        let mono = add(epaint_default_fonts::HACK_REGULAR);
        // Las agregadas van antes que las del equipo: solo donde él no tenga.
        for (g, own) in [
            (GenericFamily::SansSerif, inter),
            (GenericFamily::Serif, inter),
            (GenericFamily::SystemUi, inter),
            (GenericFamily::Monospace, mono),
        ] {
            if all.generic_families(g).next().is_none() {
                all.set_generic_families(g, own.into_iter());
            }
        }
        FontContext { collection: all, source_cache: SourceCache::new_shared() }
    })
    .clone()
}

/// Da a la página lo que lleva dentro (`data:`) y los archivos de su carpeta, como la que deja «Guardar
/// página completa». A todo lo demás contesta que no.
struct Beside {
    base: Url,
    /// La carpeta, escrita como salen las rutas de una dirección, y a dónde lleva en realidad. En Windows no
    /// se escriben igual: `C:\Papeles` y `\\?\C:\Papeles`.
    dir: PathBuf,
    real: PathBuf,
    /// Bytes que aún puede leer.
    left: AtomicU64,
}

impl NetProvider for Beside {
    fn fetch(&self, _: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url;
        let body = match url.scheme() {
            "data" => data_url::DataUrl::process(url.as_str()).ok().and_then(|d| d.decode_to_vec().ok()).map(|d| d.0),
            "file" => self.read(&url),
            _ => None,
        };
        match body {
            Some(b) => handler.bytes(url.into(), b.into()),
            None => handler.error(url.into(), "no se abre".into()),
        }
    }
}

impl Beside {
    fn new(dir: &Path, left: u64) -> Option<Self> {
        let real = dir.canonicalize().ok()?;
        let base = Url::from_directory_path(&real).ok()?;
        let dir = base.to_file_path().ok()?;
        Some(Self { base, dir, real, left: AtomicU64::new(left) })
    }

    fn read(&self, url: &Url) -> Option<Vec<u8>> {
        // En Windows, `file://equipo/…` sale a la red con solo preguntar si existe: primero se mira el texto.
        if url.host_str().is_some_and(|h| !h.is_empty()) {
            return None;
        }
        let path = url.to_file_path().ok()?;
        let inside = path.strip_prefix(&self.dir).ok()?;
        if !inside.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        // Y luego a dónde llevan sus enlaces.
        let real = path.canonicalize().ok().filter(|p| p.starts_with(&self.real))?;
        let meta = std::fs::metadata(&real).ok().filter(std::fs::Metadata::is_file)?;
        if iurefiles_model::only_online(&meta) {
            return None;
        }
        self.left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |l| l.checked_sub(meta.len())).ok()?;
        crate::read_head(&real, meta.len()).ok()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Read;

    use super::*;

    /// Lo que alcanza a oscurecerse una letra chica.
    const INK: [u8; 3] = [60; 3];
    const RED: [u8; 3] = [220, 20, 20];

    fn page(files: &[(&str, &[u8])], html: &str) -> Res<(RgbaImage, usize)> {
        let d = tempfile::tempdir().unwrap();
        for (name, data) in files {
            let p = d.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        }
        at(d.path(), html, 0)
    }

    fn at(dir: &Path, html: &str, n: usize) -> Res<(RgbaImage, usize)> {
        let p = dir.join("a.html");
        std::fs::write(&p, html).unwrap();
        draw(&p, n, 400).map(|(i, n)| (i.into_rgba8(), n))
    }

    fn has(img: &RgbaImage, c: [u8; 3]) -> bool {
        img.pixels().any(|p| p.0.iter().zip(c).all(|(a, b)| a.abs_diff(b) < 61))
    }

    fn png() -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        RgbaImage::from_pixel(40, 40, image::Rgba([220, 20, 20, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn estilos_y_ancho() {
        let (img, n) =
            page(&[], "<style>p{background:rgb(220,20,20);height:100px}</style><p>Hola, <b>señor</b>").unwrap();
        assert_eq!((img.width(), n), (400, 1));
        assert!(has(&img, RED) && has(&img, INK));
        assert!(img.height() < 200, "mide lo que su contenido: {}", img.height());
        assert_eq!(img.get_pixel(0, 0).0, [255; 4], "sobre blanco");
    }

    #[test]
    fn en_pedazos_que_embonan() {
        let html = "<body style='margin:0'><p>arriba</p><div style='height:1500px'></div>\
                    <div style='height:100px;background:rgb(220,20,20)'>abajo</div>";
        let d = tempfile::tempdir().unwrap();
        let parts: Vec<_> = (0..3).map(|n| at(d.path(), html, n).unwrap()).collect();
        assert!(parts.iter().all(|p| p.1 == 3));
        assert_eq!(parts.iter().map(|p| p.0.height()).collect::<Vec<_>>()[..2], [400, 400]);
        // El cuadro cruza la orilla del segundo.
        assert!(!has(&parts[0].0, RED) && has(&parts[1].0, RED) && has(&parts[2].0, RED));
        // Lo que no termina nunca se corta.
        let long = at(d.path(), "<p>uno<div style='height:9000000px'>", 99).unwrap();
        assert_eq!(long.1, MAX_PAGES);
    }

    #[test]
    fn lo_que_no_cabe_ensancha_la_ventana() {
        let html = "<body style='margin:0'>a<div style='width:1200px;height:10px'>\
                    <div style='margin-left:1150px;width:50px;height:10px;background:rgb(220,20,20)'>";
        assert!(has(&page(&[], html).unwrap().0, RED));
    }

    #[test]
    fn lo_de_su_carpeta() {
        let img = png();
        assert!(has(&page(&[("p_archivos/a b.png", &img)], "<img src='p_archivos/a%20b.png'>").unwrap().0, RED));
        let css = b"body{background:rgb(220,20,20)}";
        assert!(has(&page(&[("e.css", css)], "<link rel=stylesheet href=e.css><p>hola").unwrap().0, RED));
        let css2 = b"@import 'e.css';";
        let both: &[(&str, &[u8])] = &[("e.css", css), ("f.css", css2)];
        assert!(has(&page(both, "<link rel=stylesheet href=f.css><p>hola").unwrap().0, RED));
        // Lo que falta no detiene el dibujo.
        assert!(has(&page(&[], "<link rel=stylesheet href=no.css><p>hola<img src=no.png>").unwrap().0, INK));
    }

    #[test]
    fn nada_de_fuera() {
        let d = tempfile::tempdir().unwrap();
        let (dir, img) = (d.path().join("dentro"), png());
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(d.path().join("fuera.png"), &img).unwrap();
        let out = Url::from_file_path(d.path().join("fuera.png")).unwrap();
        for src in ["../fuera.png", "%2e%2e/fuera.png", "..%2ffuera.png", "..%5cfuera.png", out.as_str()] {
            let html = format!("<base href='file:///'><base href=''><p>hola<img src='{src}'>");
            assert!(!has(&at(&dir, &html, 0).unwrap().0, RED), "{src}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.path().join("fuera.png"), dir.join("enlace.png")).unwrap();
            assert!(!has(&at(&dir, "<p>hola<img src=enlace.png>", 0).unwrap().0, RED));
            // Uno que lleva a un aparato no se queda leyendo.
            std::os::unix::fs::symlink("/dev/zero", dir.join("cero.png")).unwrap();
            assert!(at(&dir, "<p>hola<img src=cero.png>", 0).is_ok());
        }
        let b = Beside::new(&dir, MAX_BESIDE).unwrap();
        assert_eq!(b.read(&Url::parse("file://equipo/dentro/a.png").unwrap()), None);
        // El tope es de todos juntos.
        std::fs::write(dir.join("b.bin"), [0; 60]).unwrap();
        let b = Beside::new(&dir, 100).unwrap();
        let u = Url::from_file_path(dir.canonicalize().unwrap().join("b.bin")).unwrap();
        assert_eq!(b.read(&u).map(|v| v.len()), Some(60));
        assert_eq!(b.read(&u), None);
    }

    #[test]
    fn no_llama_a_la_red_ni_ejecuta() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let at = server.local_addr().unwrap();
        let html = format!(
            "<link rel=stylesheet href='http://{at}/a.css'><style>@import 'http://{at}/b.css';\
             @font-face{{font-family:x;src:url(http://{at}/x.woff)}} p{{font-family:x;background:url(http://{at}/c.png)}}</style>\
             <meta http-equiv=refresh content='0;url=http://{at}/'><iframe src='http://{at}/i'></iframe>\
             <img src='http://{at}/d.png'><svg><image href='http://{at}/e.png' width=9 height=9 /></svg><p>hola\
             <script>document.body.style.background='rgb(220,20,20)'</script>"
        );
        let img = page(&[], &html).unwrap().0;
        assert!(has(&img, INK) && !has(&img, RED));
        assert!(server.accept().map(|(mut s, _)| s.read(&mut [0; 9])).is_err(), "llamó a la red");
    }

    /// Las páginas que se arman con JavaScript quedan en blanco: mejor su código.
    #[test]
    fn sin_contenido_es_error() {
        for html in ["", " ", "<!-- nada -->", "<body style='background:red'><div id=app></div><script>x()</script>"] {
            assert!(page(&[], html).is_err(), "{html}");
        }
    }

    /// De una tabla enorme se ve el principio.
    #[test]
    fn enorme() {
        let html = "<table>".to_string() + &"<tr><td>ñandú<td>2<td>3".repeat(30_000);
        assert_eq!(page(&[], &html).unwrap().1, MAX_PAGES);
    }

    #[test]
    fn letra_fija() {
        let mut all = fonts().collection;
        for g in [GenericFamily::SansSerif, GenericFamily::Serif, GenericFamily::Monospace] {
            assert!(all.generic_families(g).next().is_some(), "{g:?}");
        }
        let of = |t: &str| {
            page(&[], &format!("<pre style='display:inline-block;border:9px solid rgb(220,20,20)'>{t}")).unwrap().0
        };
        let right = |i: RgbaImage| i.enumerate_pixels().filter(|p| p.2.0[0] > 200 && p.2.0[1] < 60).map(|p| p.0).max();
        assert_eq!(right(of("iiiiiiii")), right(of("mmmmmmmm")));
    }

    #[test]
    fn hostiles() {
        let t = std::time::Instant::now();
        let deep = "<div>".repeat(60_000) + "hola";
        assert!(page(&[], &deep).is_err());
        assert!(page(&[], &"<b>x".repeat(3_000)).is_err());
        for html in [
            "<p style='width:1e30px;height:-9e30px;transform:scale(1e30);font-size:1e30px'>hola",
            "<p>hola<img width=99999999 height=99999999 src='data:image/png;base64,AAAA'>",
            "<p>hola<iframe src=a.html></iframe>",
            "<table><tr><td colspan=99999999 rowspan=99999999>hola</table>",
            "<p>hola<svg viewBox='0 0 0 0' width=1e9><g transform='scale(0)'><text>x",
            "<div style='display:grid;grid-template-columns:repeat(10000,1px)'>hola",
        ] {
            let _ = page(&[], html);
        }
        assert!(t.elapsed().as_secs() < 60, "{:?}", t.elapsed());
    }
}

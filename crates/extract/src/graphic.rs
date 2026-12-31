//! Imágenes que no abre la biblioteca de siempre: SVG, Photoshop, fotos RAW, iconos de macOS y
//! muestras de un tipo de letra.

use std::sync::{Arc, OnceLock};

use image::{DynamicImage, RgbaImage};
use resvg::usvg::{self, fontdb};
use tiny_skia::{PathBuilder, Transform};
use ttf_parser::{Face, OutlineBuilder};

use crate::ExtractError;
use crate::paper::{Canvas, Ink};
use crate::picture::bitmap;

type Res<T> = Result<T, ExtractError>;

fn bad(what: &str) -> ExtractError {
    ExtractError::Other(what.into())
}

/// Un SVG a `px` de lado. No sigue enlaces: ni archivos del equipo ni de la red.
pub fn svg(data: &[u8], px: u32) -> Res<DynamicImage> {
    let mut op = usvg::Options::default();
    op.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let packed = data.starts_with(b"\x1f\x8b");
    if packed || data.windows(5).any(|w| w == b"<text") {
        op.fontdb = fonts();
    }
    let tree = usvg::Tree::from_data(data, &op)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let k = px as f32 / w.max(h).max(1.0);
    let side = |v: f32| ((v * k).round() as u32).clamp(1, px);
    let mut map = tiny_skia::Pixmap::new(side(w), side(h)).ok_or_else(|| bad("sin memoria"))?;
    resvg::render(&tree, Transform::from_scale(k, k), &mut map.as_mut());
    let (w, h) = (map.width(), map.height());
    let mut rgba = Vec::with_capacity(map.data().len());
    for p in map.pixels() {
        let c = p.demultiply();
        rgba.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    RgbaImage::from_raw(w, h, rgba).map(DynamicImage::ImageRgba8).ok_or_else(|| bad("sin memoria"))
}

/// Las letras del equipo. Buscarlas tarda, así que se hace una vez y solo si hacen falta.
fn fonts() -> Arc<fontdb::Database> {
    static ALL: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    Arc::clone(ALL.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_font_data(include_bytes!("../fonts/Inter-Regular.ttf").to_vec());
        db.load_font_data(include_bytes!("../fonts/Inter-Bold.ttf").to_vec());
        db.load_system_fonts();
        // Si no hay la que se pide, la incluida.
        db.set_sans_serif_family("Inter");
        db.set_serif_family("Inter");
        Arc::new(db)
    }))
}

/// Photoshop guarda una miniatura en JPEG; basta para reconocer el archivo.
pub fn psd(d: &[u8]) -> Res<DynamicImage> {
    if !d.starts_with(b"8BPS") {
        return Err(bad("no es de Photoshop"));
    }
    let be32 = |at: usize| -> Option<usize> { Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize) };
    // Los colores de la paleta van antes que los recursos.
    let from = 30 + be32(26).unwrap_or(0);
    let end = from.saturating_add(be32(from).unwrap_or(0));
    let mut at = from + 4;
    while at < end && d.get(at..at + 4) == Some(b"8BIM") {
        let id = d.get(at + 4..at + 6);
        let name = usize::from(d.get(at + 6).copied().unwrap_or(0));
        let body = at + 6 + (name + 1).next_multiple_of(2);
        let size = be32(body).ok_or_else(|| bad("dañado"))?;
        if id == Some(&[0x04, 0x0c]) {
            let jpeg = d.get(body + 4 + 28..body + 4 + size).ok_or_else(|| bad("dañado"))?;
            return bitmap(jpeg.to_vec()).map_err(|e| bad(&e.to_string()));
        }
        at = body + 4 + size.next_multiple_of(2);
    }
    Err(bad("sin miniatura"))
}

/// Las fotos RAW traen dentro un JPEG ya revelado por la cámara: se toma el más grande.
pub fn raw(d: &[u8]) -> Res<DynamicImage> {
    let mut best: Option<(u64, usize)> = None;
    for at in find_all(d, b"\xff\xd8\xff").take(200) {
        let r = image::ImageReader::with_format(
            std::io::Cursor::new(d.get(at..).unwrap_or_default()),
            image::ImageFormat::Jpeg,
        );
        if let Ok((w, h)) = r.into_dimensions() {
            let area = u64::from(w) * u64::from(h);
            if best.is_none_or(|b| area > b.0) {
                best = Some((area, at));
            }
        }
    }
    let at = best.ok_or_else(|| bad("sin vista previa"))?.1;
    let mut img = bitmap(d.get(at..).unwrap_or_default().to_vec()).map_err(|e| bad(&e.to_string()))?;
    if let Some(turn) = tiff_turn(d).and_then(image::metadata::Orientation::from_exif) {
        img.apply_orientation(turn);
    }
    Ok(img)
}

/// Cómo se giró la cámara, según el encabezado de la foto.
fn tiff_turn(d: &[u8]) -> Option<u8> {
    let little = d.starts_with(b"II");
    if !little && !d.starts_with(b"MM") {
        return None;
    }
    let num = |at: usize, n: usize| {
        let b = d.get(at..at + n)?;
        let add = |v: usize, b: &u8| v << 8 | usize::from(*b);
        Some(if little { b.iter().rev().fold(0, add) } else { b.iter().fold(0, add) })
    };
    let first = num(4, 4)?;
    (0..num(first, 2)?).find_map(|i| {
        let at = first + 2 + i * 12;
        (num(at, 2)? == 0x112).then(|| u8::try_from(num(at + 8, 2)?).ok())?
    })
}

fn find_all<'a>(d: &'a [u8], what: &'static [u8]) -> impl Iterator<Item = usize> + 'a {
    d.windows(what.len()).enumerate().filter(move |(_, w)| *w == what).map(|(i, _)| i)
}

/// La imagen PNG más grande de las que haya dentro: así vienen los iconos de Windows y de macOS.
pub fn biggest_png(d: &[u8]) -> Option<DynamicImage> {
    let side = |at: usize| d.get(at + 16..at + 20).and_then(|b| b.try_into().ok()).map_or(0, u32::from_be_bytes);
    let at = find_all(d, b"\x89PNG\r\n\x1a\n")
        .take(500)
        .filter(|at| (16..=1024).contains(&side(*at)))
        .max_by_key(|at| side(*at))?;
    bitmap(d.get(at..)?.to_vec()).ok()
}

/// El abecedario, dibujado con el propio tipo de letra.
pub fn font(d: &[u8], px: u32) -> Res<DynamicImage> {
    let face = Face::parse(d, 0).map_err(|e| bad(&e.to_string()))?;
    let name = |id| face.names().into_iter().filter(|n| n.name_id == id).find_map(|n| n.to_string());
    let name = name(ttf_parser::name_id::FULL_NAME).unwrap_or_default();
    let (w, h) = (600.0, 400.0);
    let k = px as f32 / w;
    let mut c = Canvas::new(px, (h * k) as u32).ok_or_else(|| bad("sin memoria"))?;
    let t = Transform::from_scale(k, k);
    let units = f32::from(face.units_per_em().max(1));
    let mut line = |text: &str, y: f32, size: f32| {
        let mut p = Outline { path: PathBuilder::new(), x: 24.0, y, k: size / units };
        for ch in text.chars() {
            let Some(g) = face.glyph_index(ch) else { continue };
            face.outline_glyph(g, &mut p);
            p.x += f32::from(face.glyph_hor_advance(g).unwrap_or(0)) * p.k;
        }
        match p.path.finish() {
            Some(p) => c.fill(&p, [0x20, 0x24, 0x2c], 1.0, t),
            None => return false,
        }
        true
    };
    let mut any = line("AaBbCc", 130.0, 110.0);
    any |= line("ABCDEFGHIJKLMNÑOPQRSTUVWXYZ", 200.0, 25.0);
    any |= line("abcdefghijklmnñopqrstuvwxyz áéíóúü", 245.0, 25.0);
    any |= line("0123456789 ¿? ¡! @ & % $ € ( ) « »", 290.0, 25.0);
    // Las de símbolos no tienen letras: se muestran los primeros que haya.
    if !any {
        let some: String = (0xe000..0xf900)
            .chain(0x2190..0x2c00)
            .filter_map(char::from_u32)
            .filter(|c| face.glyph_index(*c).is_some())
            .take(60)
            .collect();
        let all: Vec<char> = some.chars().collect();
        for (i, row) in all.chunks(12).enumerate() {
            line(&row.iter().collect::<String>(), 70.0 + i as f32 * 55.0, 40.0);
        }
    }
    c.text(&name, 24.0, 370.0, Ink::new(18.0, [0x6b, 0x72, 0x80]), t);
    c.image().map(DynamicImage::ImageRgba8).ok_or_else(|| bad("sin memoria"))
}

struct Outline {
    path: PathBuilder,
    x: f32,
    y: f32,
    k: f32,
}

impl Outline {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.k, self.y - y * self.k)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        let ((a, b), (x, y)) = (self.at(a, b), self.at(x, y));
        self.path.quad_to(a, b, x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        let ((a, b), (c, d), (x, y)) = (self.at(a, b), self.at(c, d), self.at(x, y));
        self.path.cubic_to(a, b, c, d, x, y);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

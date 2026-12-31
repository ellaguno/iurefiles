//! Dibuja en una imagen: letras, figuras y fotos. Con esto se hacen las miniaturas de documentos y las
//! láminas de una presentación. Las letras son las incluidas; las del equipo no se buscan.

use std::sync::OnceLock;

use image::RgbaImage;
use tiny_skia::{
    Color, FillRule, FilterQuality, IntSize, LineCap, LineJoin, Paint, Path, PathBuilder, Pattern, Pixmap, Rect,
    Shader, SpreadMode, Stroke, Transform,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

use crate::ooxml::Rgb;

struct Font {
    face: Face<'static>,
    /// Lo que se estrecha, para parecerse al ancho de las letras de oficina más usadas.
    narrow: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub size: f32,
    pub color: Rgb,
    pub alpha: f32,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub under: bool,
    pub strike: bool,
}

impl Ink {
    pub fn new(size: f32, color: Rgb) -> Self {
        Self { size, color, alpha: 1.0, bold: false, italic: false, mono: false, under: false, strike: false }
    }

    fn font(self) -> &'static [Font] {
        let all = fonts();
        let i = if self.mono { 2 } else { usize::from(self.bold) };
        all.get(i..).unwrap_or_default()
    }
}

/// Regular, negrita, de ancho fijo y la de símbolos.
fn fonts() -> &'static [Font] {
    static ALL: OnceLock<Vec<Font>> = OnceLock::new();
    ALL.get_or_init(|| {
        let of = |data: &'static [u8], narrow| Face::parse(data, 0).ok().map(|face| Font { face, narrow });
        [
            of(include_bytes!("../fonts/Inter-Regular.ttf"), 0.92),
            of(include_bytes!("../fonts/Inter-Bold.ttf"), 0.92),
            of(epaint_default_fonts::HACK_REGULAR, 0.92),
            of(epaint_default_fonts::NOTO_EMOJI_REGULAR, 1.0),
        ]
        .into_iter()
        .flatten()
        .collect()
    })
}

/// La letra en la primera fuente que la tenga.
fn glyph(ink: Ink, c: char) -> Option<(&'static Font, GlyphId)> {
    ink.font().iter().find_map(|f| Some((f, f.face.glyph_index(c)?)))
}

fn advance(ink: Ink, c: char) -> f32 {
    match glyph(ink, c) {
        Some((f, g)) => {
            let units = f32::from(f.face.units_per_em().max(1));
            f32::from(f.face.glyph_hor_advance(g).unwrap_or(0)) / units * ink.size * f.narrow
        }
        None if c.is_control() => 0.0,
        None => ink.size * 0.5,
    }
}

pub fn width(ink: Ink, s: &str) -> f32 {
    s.chars().map(|c| advance(ink, c)).sum()
}

#[derive(Debug, Default)]
pub struct Line {
    pub width: f32,
    /// La letra más grande.
    pub size: f32,
    pub parts: Vec<(f32, String, Ink)>,
}

/// Acomoda el texto en renglones de `max`. Se detiene en `lines`.
pub fn wrap(pieces: &[(String, Ink)], max: f32, lines: usize) -> Vec<Line> {
    let mut out = Vec::new();
    let mut now = Line::default();
    let base = pieces.first().map_or(0.0, |p| p.1.size);
    let mut end = |now: &mut Line| {
        let mut l = std::mem::take(now);
        // Un espacio al final no cuenta para centrar.
        while let Some((x, s, _)) = l.parts.last()
            && s.trim().is_empty()
        {
            l.width = *x;
            l.parts.pop();
        }
        if l.size == 0.0 {
            l.size = base;
        }
        out.push(l);
        out.len() >= lines
    };
    for (text, ink) in pieces {
        for (n, para) in text.split('\n').enumerate() {
            if n > 0 && end(&mut now) {
                return out;
            }
            for word in para.split_inclusive([' ', '\t', '\u{a0}']) {
                let word = word.replace('\t', "    ");
                let w = width(*ink, &word);
                let bare = width(*ink, word.trim_end());
                if now.width + bare > max && now.width > 0.0 && end(&mut now) {
                    return out;
                }
                if bare > max {
                    // Más larga que el renglón: se parte donde caiga.
                    let mut rest = String::new();
                    let mut rw = 0.0;
                    for c in word.chars() {
                        let a = advance(*ink, c);
                        if rw + a > max && !rest.is_empty() {
                            put(&mut now, std::mem::take(&mut rest), rw, *ink);
                            rw = 0.0;
                            if end(&mut now) {
                                return out;
                            }
                        }
                        rest.push(c);
                        rw += a;
                    }
                    put(&mut now, rest, rw, *ink);
                } else {
                    put(&mut now, word, w, *ink);
                }
            }
        }
    }
    end(&mut now);
    out
}

fn put(l: &mut Line, s: String, w: f32, ink: Ink) {
    l.size = l.size.max(ink.size);
    match l.parts.last_mut() {
        Some((_, t, i)) if *i == ink => t.push_str(&s),
        _ => l.parts.push((l.width, s, ink)),
    }
    l.width += w;
}

pub struct Canvas {
    map: Pixmap,
}

fn solid(c: Rgb, alpha: f32) -> Paint<'static> {
    let [r, g, b] = c;
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut p = Paint { anti_alias: true, ..Paint::default() };
    p.set_color(Color::from_rgba8(r, g, b, a));
    p
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Option<Self> {
        let mut map = Pixmap::new(w.clamp(1, 8192), h.clamp(1, 8192))?;
        map.fill(Color::WHITE);
        Some(Self { map })
    }

    pub fn image(self) -> Option<RgbaImage> {
        // Todo se dibuja sobre blanco opaco: no hay nada premultiplicado que deshacer.
        RgbaImage::from_raw(self.map.width(), self.map.height(), self.map.take())
    }

    pub fn fill(&mut self, path: &Path, c: Rgb, alpha: f32, t: Transform) {
        self.map.fill_path(path, &solid(c, alpha), FillRule::Winding, t, None);
    }

    /// Con un degradado u otra pintura.
    pub fn shade(&mut self, path: &Path, shader: Shader<'_>, t: Transform) {
        let paint = Paint { shader, anti_alias: true, ..Paint::default() };
        self.map.fill_path(path, &paint, FillRule::Winding, t, None);
    }

    pub fn stroke(&mut self, path: &Path, c: Rgb, alpha: f32, width: f32, t: Transform) {
        let s =
            Stroke { width: width.max(0.1), line_cap: LineCap::Butt, line_join: LineJoin::Round, ..Stroke::default() };
        self.map.stroke_path(path, &solid(c, alpha), &s, t, None);
    }

    /// `img` dentro de `path`, de modo que ocupe el rectángulo dado.
    pub fn photo(&mut self, img: RgbaImage, path: &Path, (x, y, w, h): (f32, f32, f32, f32), t: Transform) {
        let (iw, ih) = img.dimensions();
        let mut data = img.into_raw();
        for p in data.chunks_exact_mut(4) {
            let [r, g, b, a] = p else { continue };
            for v in [r, g, b] {
                *v = ((u16::from(*v) * u16::from(*a) + 127) / 255) as u8;
            }
        }
        let Some(pic) = IntSize::from_wh(iw, ih).and_then(|s| Pixmap::from_vec(data, s)) else { return };
        let place = Transform::from_row(w / iw as f32, 0.0, 0.0, h / ih as f32, x, y);
        self.shade(path, Pattern::new(pic.as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, 1.0, place), t);
    }

    /// Un renglón, con la base de las letras en `y`.
    pub fn line(&mut self, l: &Line, x: f32, y: f32, t: Transform) {
        for (dx, s, ink) in &l.parts {
            self.text(s, x + dx, y, *ink, t);
        }
    }

    pub fn text(&mut self, s: &str, x: f32, y: f32, ink: Ink, t: Transform) {
        let mut pen = Pen { path: PathBuilder::new(), x, y, sx: 1.0, sy: 1.0, slant: 0.0 };
        for c in s.chars() {
            if let Some((f, g)) = glyph(ink, c) {
                pen.sy = ink.size / f32::from(f.face.units_per_em().max(1));
                pen.sx = pen.sy * f.narrow;
                pen.slant = if ink.italic { 0.2 * pen.sy } else { 0.0 };
                f.face.outline_glyph(g, &mut pen);
            }
            pen.x += advance(ink, c);
        }
        let end = pen.x;
        if let Some(p) = pen.path.finish() {
            self.fill(&p, ink.color, ink.alpha, t);
        }
        for (on, up) in [(ink.under, -0.12), (ink.strike, 0.28)] {
            let r = Rect::from_xywh(x, y - up * ink.size, end - x, (ink.size * 0.06).max(0.4));
            if let Some(r) = r.filter(|_| on) {
                self.fill(&PathBuilder::from_rect(r), ink.color, ink.alpha, t);
            }
        }
    }
}

/// Pasa los contornos de una letra al lugar que le toca.
struct Pen {
    path: PathBuilder,
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
    slant: f32,
}

impl Pen {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.sx + y * self.slant, self.y - y * self.sy)
    }
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.path.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renglones() {
        let ink = Ink::new(10.0, [0; 3]);
        assert_eq!(fonts().len(), 4);
        assert!(width(Ink { bold: true, ..ink }, "hola") > width(ink, "hola"));
        let max = width(ink, "uno dos tres") + 1.0;
        let l = wrap(&[("uno dos tres cuatro\ncinco".into(), ink)], max, 99);
        let text: Vec<String> = l.iter().map(|l| l.parts.iter().map(|p| p.1.as_str()).collect()).collect();
        assert_eq!(text, ["uno dos tres ", "cuatro", "cinco"]);
        assert!(l.iter().all(|l| l.width <= max + 3.0));
        // Una palabra que no cabe se parte, y nunca se queda dando vueltas.
        assert!(wrap(&[("a".repeat(100), ink)], 30.0, 99).len() > 5);
        assert_eq!(wrap(&[("a".repeat(100), ink)], 0.0, 7).len(), 7);
        assert_eq!(wrap(&[], 10.0, 9).len(), 1);
    }
}

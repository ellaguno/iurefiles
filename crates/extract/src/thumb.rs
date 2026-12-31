//! La miniatura de lo que no tiene imagen propia: el principio de un documento, una hoja de cálculo o un
//! texto, dibujado como la primera página.

use std::io::Read;
use std::path::Path;

use image::DynamicImage;
use tiny_skia::{PathBuilder, Rect, Transform};

use crate::ooxml::{Package, Rgb, is_dark, mix};
use crate::paper::{Canvas, Ink, Line, width, wrap};
use crate::view::{Block, BlockKind, Cell, Sheet, Span, View, ViewKind, cell, class, letters, style};
use crate::{ExtractError, picture, sheets, view, word};

/// La página, en puntos. Más chica que una carta para que en miniatura se alcance a leer.
const PAGE: (f32, f32) = (400.0, 518.0);
const MARGIN: f32 = 34.0;
const INK: Rgb = [0x20, 0x24, 0x2c];
const MUTED: Rgb = [0x6b, 0x72, 0x80];
const RULE: Rgb = [0xd4, 0xd8, 0xde];
const LINK: Rgb = [0x1d, 0x4e, 0xd8];
const IMAGE_PX: u32 = 600;

pub fn draw(path: &Path, ext: &str, px: u32) -> Result<DynamicImage, ExtractError> {
    if view::is_word(ext) {
        let mut pack = Package::open(path)?;
        let w = word::read(&mut pack)?;
        return blocks(&w.blocks, Some((&mut pack, &w.images)), px);
    }
    if view::is_excel(ext) {
        let s = sheets::xlsx(&mut Package::open(path)?, true)?;
        return s.first().ok_or(ExtractError::Other("sin hojas".into())).and_then(|s| grid(s, px));
    }
    if matches!(ext, "odt" | "ott" | "ods" | "odp") {
        return odf(path, px);
    }
    let v = view::text(path, ext)?;
    match (v.kind, v.sheets.first()) {
        (ViewKind::Binario, _) => Err(ExtractError::Other("no es texto".into())),
        (ViewKind::Hoja, Some(s)) => grid(s, px),
        (ViewKind::Markdown, _) => blocks(&v.blocks, None, px),
        _ => plain(&v, px),
    }
}

/// OpenDocument guarda dentro la imagen de su primera página.
fn odf(path: &Path, px: u32) -> Result<DynamicImage, ExtractError> {
    let mut pack = Package::open(path)?;
    let part = pack.part("Thumbnails/thumbnail.png").ok_or_else(|| ExtractError::Other("sin miniatura".into()))?;
    let mut v = Vec::new();
    crate::office::entry(&mut pack.zip, &part)?.take(16 * 1024 * 1024).read_to_end(&mut v)?;
    let img = picture::bitmap(v).map_err(|e| ExtractError::Other(e.to_string()))?;
    Ok(if img.width().max(img.height()) > px { img.thumbnail(px, px) } else { img })
}

fn done(c: Canvas) -> Result<DynamicImage, ExtractError> {
    c.image().map(DynamicImage::ImageRgba8).ok_or_else(|| ExtractError::Other("sin memoria".into()))
}

/// Una hoja en blanco; `k`: pixeles por punto.
struct Page {
    c: Canvas,
    k: f32,
    y: f32,
}

impl Page {
    fn new(px: u32) -> Result<Self, ExtractError> {
        let k = px as f32 / PAGE.1;
        let c = Canvas::new((PAGE.0 * k).round() as u32, px).ok_or(ExtractError::Other("sin memoria".into()))?;
        Ok(Self { c, k, y: MARGIN })
    }

    fn full(&self) -> bool {
        self.y > PAGE.1
    }

    fn t(&self) -> Transform {
        Transform::from_scale(self.k, self.k)
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgb) {
        if let Some(r) = Rect::from_xywh(x, y, w, h) {
            let t = self.t();
            self.c.fill(&PathBuilder::from_rect(r), c, 1.0, t);
        }
    }

    fn lines(&mut self, lines: &[Line], x: f32, w: f32, align: u8, spacing: f32) {
        for l in lines {
            let h = l.size * spacing;
            let dx = match align {
                1 => (w - l.width) / 2.0,
                2 => w - l.width,
                _ => 0.0,
            };
            let t = self.t();
            self.c.line(l, x + dx.max(0.0), self.y + h * 0.78, t);
            self.y += h;
            if self.full() {
                return;
            }
        }
    }
}

/// Un texto con estilos, en piezas de una sola tinta.
fn pieces(text: &str, spans: &[Span], base: Ink) -> Vec<(String, Ink)> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut add = |from: usize, to: usize, ink: Ink| {
        if let Some(t) = text.get(from..to).filter(|t| !t.is_empty()) {
            out.push((t.to_string(), ink));
        }
    };
    for (a, b, s) in spans {
        let (a, b) = ((*a as usize).max(at), *b as usize);
        if a >= b || !text.is_char_boundary(a) || !text.is_char_boundary(b) {
            continue;
        }
        add(at, a, base);
        let on = |bit| s & bit != 0;
        let ink = Ink {
            bold: base.bold || on(style::BOLD),
            italic: on(style::ITALIC),
            mono: on(style::CODE),
            under: on(style::UNDER),
            strike: on(style::STRIKE),
            color: if on(style::LINK) { LINK } else { base.color },
            ..base
        };
        add(a, b, ink);
        at = b;
    }
    add(at, text.len(), base);
    out
}

fn blocks(all: &[Block], mut from: Option<(&mut Package, &[String])>, px: u32) -> Result<DynamicImage, ExtractError> {
    let mut p = Page::new(px)?;
    let full = PAGE.0 - MARGIN * 2.0;
    for b in all {
        if p.full() {
            break;
        }
        let x = MARGIN + 16.0 * f32::from(b.depth) + if b.quote { 10.0 } else { 0.0 };
        let w = (MARGIN + full - x).max(40.0);
        let top = p.y;
        match b.kind {
            BlockKind::Titulo(n) => {
                let size = match n {
                    1 => 20.0,
                    2 => 16.0,
                    3 => 13.5,
                    _ => 12.0,
                };
                p.y += if top > MARGIN { 5.0 } else { 0.0 };
                let ink = Ink { bold: true, ..Ink::new(size, INK) };
                p.lines(&wrap(&pieces(&b.text, &b.spans, ink), w, 60), x, w, b.align, 1.25);
                p.y += 5.0;
            }
            BlockKind::Parrafo => {
                let ink = Ink::new(10.5, INK);
                if !b.mark.is_empty() {
                    let t = p.t();
                    let at = x - 5.0 - width(ink, &b.mark);
                    p.c.text(&b.mark, at, top + ink.size * 1.4 * 0.78, ink, t);
                }
                p.lines(&wrap(&pieces(&b.text, &b.spans, ink), w, 60), x, w, b.align, 1.4);
                p.y += if b.depth > 0 { 2.0 } else { 6.0 };
            }
            BlockKind::Codigo => {
                let n = b.text.lines().take(40).count() as f32;
                p.rect(x, top, w, n * 11.0 + 10.0, [0xf3, 0xf4, 0xf6]);
                p.y += 5.0;
                code(&mut p, &b.text, &b.spans, x + 6.0, w - 8.0, 40);
                p.y += 11.0;
            }
            BlockKind::Regla => {
                p.rect(x, top + 4.0, w, 0.8, RULE);
                p.y += 10.0;
            }
            BlockKind::Tabla(cols) => table(&mut p, b, usize::from(cols.max(1)), x, w),
            BlockKind::Imagen(i, wide) => {
                let part = from.as_mut().and_then(|(pack, names)| pack.bytes(names.get(usize::from(i))?));
                let img = part.and_then(|b| picture::bitmap(b).ok());
                let Some(img) = img.filter(|i| i.width() > 0 && i.height() > 0) else { continue };
                let img = img.thumbnail(IMAGE_PX, IMAGE_PX).into_rgba8();
                // La página de verdad mide 612 puntos de ancho.
                let iw = if wide == 0 { w } else { (f32::from(wide) * PAGE.0 / 612.0).min(w) };
                let ih = iw * img.height() as f32 / img.width().max(1) as f32;
                let ix = match b.align {
                    1 => x + (w - iw) / 2.0,
                    2 => x + w - iw,
                    _ => x,
                };
                if let Some(r) = Rect::from_xywh(ix, top, iw, ih) {
                    let t = p.t();
                    p.c.photo(img, &PathBuilder::from_rect(r), (ix, top, iw, ih), t);
                }
                p.y += ih + 6.0;
            }
        }
        if b.quote {
            let h = p.y - top - 4.0;
            p.rect(x - 9.0, top, 2.0, h.max(2.0), [0x93, 0xb4, 0xf0]);
        }
    }
    done(p.c)
}

fn table(p: &mut Page, b: &Block, cols: usize, x: f32, w: f32) {
    // Cada columna, según lo que trae; ninguna se queda con todo.
    let mut wide = vec![4.0f32; cols];
    for r in b.cells.chunks(cols).take(20) {
        for (w, c) in wide.iter_mut().zip(r) {
            *w = w.max(c.0.chars().count().min(40) as f32);
        }
    }
    let sum: f32 = wide.iter().sum();
    wide.iter_mut().for_each(|v| *v *= w / sum);
    for (i, r) in b.cells.chunks(cols).take(60).enumerate() {
        if p.full() {
            return;
        }
        let top = p.y + 3.0;
        let (mut at, mut bottom) = (x, top + 12.0);
        for ((text, spans), w) in r.iter().zip(&wide) {
            p.y = top;
            let ink = Ink { bold: i == 0, ..Ink::new(9.0, INK) };
            p.lines(&wrap(&pieces(text, spans, ink), (w - 6.0).max(8.0), 8), at + 3.0, w - 6.0, 0, 1.3);
            bottom = bottom.max(p.y);
            at += w;
        }
        p.y = bottom + 3.0;
        let y = p.y;
        p.rect(x, y, w, 0.7, if i == 0 { MUTED } else { RULE });
    }
    p.y += 8.0;
}

fn class_color(k: u8) -> Rgb {
    match k {
        class::COMMENT => MUTED,
        class::STRING => [0x1a, 0x7f, 0x37],
        class::NUMBER => [0xa8, 0x4b, 0x00],
        class::KEYWORD => [0x8a, 0x2f, 0xb8],
        class::FUNCTION => [0x0b, 0x5c, 0xb8],
        class::TYPE => [0x0a, 0x72, 0x80],
        _ => INK,
    }
}

/// Renglones de código con sus colores, sin partirlos.
fn code(p: &mut Page, text: &str, spans: &[Span], x: f32, w: f32, max: usize) {
    let ink = Ink { mono: true, ..Ink::new(8.5, INK) };
    let fits = (w / width(ink, "0")).max(1.0) as usize;
    let mut from = 0;
    for line in text.split_inclusive('\n').take(max) {
        if p.full() {
            return;
        }
        let to = from + line.trim_end().len();
        let (mut at, mut col, t) = (from, 0usize, p.t());
        let first = spans.partition_point(|s| s.1 as usize <= from);
        let here = spans.get(first..).unwrap_or_default().iter().take_while(|s| (s.0 as usize) < to);
        let mut put = |a: usize, b: usize, k: u8| {
            let Some(s) = text.get(a..b).filter(|s| !s.is_empty() && col < fits) else { return };
            let s: String = s.replace('\t', "    ").chars().take(fits - col).collect();
            let color = class_color(k);
            p.c.text(&s, x + width(ink, "0") * col as f32, p.y + 8.0, Ink { color, ..ink }, t);
            col += s.chars().count();
        };
        for (a, b, k) in here {
            let (a, b) = ((*a as usize).clamp(at, to), (*b as usize).clamp(at, to));
            put(at, a, 0);
            put(a, b, *k);
            at = b.max(at);
        }
        put(at, to, 0);
        p.y += 11.0;
        from += line.len();
    }
}

fn plain(v: &View, px: u32) -> Result<DynamicImage, ExtractError> {
    let mut p = Page::new(px)?;
    let w = PAGE.0 - MARGIN * 2.0;
    if v.kind == ViewKind::Codigo {
        p.y = 20.0;
        code(&mut p, &v.text, &v.spans, 20.0, PAGE.0 - 28.0, 60);
        return done(p.c);
    }
    let ink = Ink::new(10.5, INK);
    for l in v.text.lines().take(60) {
        if p.full() {
            break;
        }
        // Basta el principio de un renglón enorme.
        let l: String = l.chars().take(4_000).collect();
        p.lines(&wrap(&[(l, ink)], w, 50), MARGIN, w, 0, 1.4);
    }
    done(p.c)
}

/// La esquina de una hoja de cálculo, con sus letras y números.
fn grid(s: &Sheet, px: u32) -> Result<DynamicImage, ExtractError> {
    const W: f32 = 520.0;
    const H: f32 = 400.0;
    const ROW: f32 = 19.0;
    const SIDE: f32 = 26.0;
    const HEAD: Rgb = [0xf1, 0xf3, 0xf5];
    let k = px as f32 / W;
    let c = Canvas::new(px, (H * k).round() as u32).ok_or(ExtractError::Other("sin memoria".into()))?;
    let mut p = Page { c, k, y: 0.0 };
    p.rect(0.0, 0.0, W, ROW, HEAD);
    p.rect(0.0, 0.0, SIDE, H, HEAD);
    let mut xs = vec![SIDE];
    let widths = s.widths.iter().copied().chain(std::iter::repeat(10.0));
    for w in widths.take(60) {
        let x = xs.last().copied().unwrap_or(W);
        if x >= W {
            break;
        }
        xs.push(x + w.min(40.0) * 5.6 + if w > 0.0 { 4.0 } else { 0.0 });
    }
    let t = p.t();
    let muted = Ink::new(8.5, MUTED);
    let empty = Vec::new();
    let rows = (H / ROW) as usize + 1;
    for i in 0..rows {
        let y = ROW * (i + 1) as f32;
        let row = s.rows.get(i).unwrap_or(&empty);
        for (w, c) in xs.windows(2).zip(row) {
            if let (Some(f), [a, b]) = (c.fill, w) {
                p.rect(*a, y, b - a, ROW, f);
            }
        }
    }
    for i in 0..=rows {
        p.rect(0.0, ROW * (i + 1) as f32, W, 0.6, RULE);
        let n = (i + 1).to_string();
        p.c.text(&n, (SIDE - width(muted, &n)) / 2.0, ROW * (i + 1) as f32 + 13.0, muted, t);
    }
    for (i, w) in xs.windows(2).enumerate() {
        let [a, b] = w else { continue };
        p.rect(*b, 0.0, 0.6, H, RULE);
        let n = letters(i);
        p.c.text(&n, (a + b - width(muted, &n)) / 2.0, 13.0, muted, t);
    }
    for i in 0..rows {
        let row = s.rows.get(i).unwrap_or(&empty);
        for (j, c) in row.iter().enumerate().filter(|(_, c)| !c.text.is_empty()) {
            let (Some(a), Some(b)) = (xs.get(j).copied(), xs.get(j + 1).copied()) else { break };
            grid_cell(&mut p, c, row, j, (a, b, &xs), ROW * (i + 1) as f32);
        }
    }
    done(p.c)
}

fn grid_cell(p: &mut Page, c: &Cell, row: &[Cell], j: usize, (a, b, xs): (f32, f32, &[f32]), y: f32) {
    let color = if c.fill.is_some_and(is_dark) { [255; 3] } else { INK };
    let ink = Ink { bold: c.style & cell::BOLD != 0, ..Ink::new(9.5, color) };
    let mut text = c.text.lines().next().unwrap_or_default().to_string();
    // Lo que no cabe sigue sobre las celdas vacías de la derecha, como en Excel.
    let mut end = b;
    if c.style & (cell::RIGHT | cell::CENTER) == 0 {
        let free = (j + 1..xs.len().saturating_sub(1)).take_while(|n| row.get(*n).is_none_or(|c| c.text.is_empty()));
        end = free.last().and_then(|n| xs.get(n + 1)).copied().unwrap_or(b);
    }
    while width(ink, &text) > end - a - 5.0 && text.pop().is_some() {}
    if end > b {
        let w = width(ink, &text).min(end - a);
        for x in xs.iter().filter(|x| **x >= b && **x < a + w) {
            p.rect(*x, y + 0.6, 0.7, 18.4, c.fill.unwrap_or(mix([255; 3], RULE, 0.0)));
        }
    }
    let w = width(ink, &text);
    let x = if c.style & cell::RIGHT != 0 {
        b - 3.0 - w
    } else if c.style & cell::CENTER != 0 {
        (a + b - w) / 2.0
    } else {
        a + 3.0
    };
    let t = p.t();
    p.c.text(&text, x, y + 13.5, ink, t);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn letras_de_columna() {
        assert_eq!([0, 25, 26, 27, 701, 702].map(letters), ["A", "Z", "AA", "AB", "ZZ", "AAA"]);
    }

    #[test]
    fn se_dibuja_lo_que_dice() {
        let d = tempfile::tempdir().unwrap();
        let dark = |name: &str, data: &str| {
            let p = d.path().join(name);
            std::fs::write(&p, data).unwrap();
            let img = draw(&p, name.rsplit('.').next().unwrap(), 320).unwrap().to_rgb8();
            assert_eq!(img.width().max(img.height()), 320, "{name}");
            img.pixels().filter(|p| p.0[0] < 160).count()
        };
        let blank = dark("vacio.txt", "\n");
        assert_eq!(blank, 0);
        for (name, data) in [
            ("a.txt", "Hola, ¿qué tal?\nBien."),
            (
                "a.md",
                "# Título\n\n- uno\n- dos\n\n> cita\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn f() {}\n```",
            ),
            ("a.rs", "fn main() { // nota\n    let suma = otra(\"cosa\", 12);\n}\n"),
            ("a.csv", "Concepto,Monto\nRenta,1200\n"),
        ] {
            assert!(dark(name, data) > 60, "{name}");
        }
        // Lo enorme no tarda ni falla.
        let t = std::time::Instant::now();
        dark("b.txt", &"palabra ".repeat(60_000));
        dark("b.md", &"# a\n\nb **c** d\n\n".repeat(5_000));
        assert!(t.elapsed().as_secs() < 10);
    }
}

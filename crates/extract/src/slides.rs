//! Una lámina de PowerPoint dibujada: fondo, figuras, texto, fotos y tablas, con lo que heredan del diseño
//! y del patrón. No hay animaciones, sombras ni las letras originales; las gráficas solo se señalan.

use std::path::Path as File;

use image::DynamicImage;
use tiny_skia::{GradientStop, LinearGradient, Path, PathBuilder, Point, Rect, SpreadMode, Transform};

use crate::ExtractError;
use crate::ooxml::{MAX_NODES, Node, Package, Rels, Rgb, Theme, hex, is_dark, luminance, mix};
use crate::paper::{Canvas, Ink, Line, width, wrap};
use crate::picture;

/// Un punto, en las unidades del archivo.
const PT: f32 = 12_700.0;
const MAX_GROUPS: usize = 12;
const MAX_SHAPES: usize = 3_000;
const MAX_PARAGRAPHS: usize = 400;
/// Fotos que se abren por lámina.
const MAX_PHOTOS: usize = 40;

pub fn is_slides(ext: &str) -> bool {
    matches!(ext, "pptx" | "pptm" | "ppsx" | "potx")
}

pub fn draw(path: &File, page: usize, px: u32) -> Result<(DynamicImage, usize), ExtractError> {
    let mut pack = Package::open(path)?;
    let none = || ExtractError::Other("no contiene una presentación".into());
    let main = pack.part("ppt/presentation.xml").ok_or_else(none)?;
    let (show, _) = pack.tree(&main, MAX_NODES)?;
    let rels = pack.rels(&main);
    let ids = show.kid("sldIdLst").map(|l| l.all("sldId").filter_map(|s| rels.get(s.attr("r:id")?)).collect());
    let slides: Vec<&String> = ids.unwrap_or_default();
    let Some(part) = slides.get(page.min(slides.len().saturating_sub(1))) else {
        return Err(ExtractError::Other("la presentación está vacía".into()));
    };
    let size = |a: &str, d: f32| show.kid("sldSz").and_then(|s| s.num(a)).unwrap_or(d).clamp(1e5, 1e8);
    let (w, h) = (size("cx", 9_144_000.0), size("cy", 6_858_000.0));
    let k = px as f32 / w.max(h);
    let c = Canvas::new((w * k).round() as u32, (h * k).round() as u32);
    let c = c.ok_or_else(|| ExtractError::Other("sin memoria".into()))?;

    // La lámina hereda de su diseño, y este del patrón, que trae el tema.
    let (slide, slide_rels) = (pack.tree(part, MAX_NODES)?.0, pack.rels(part));
    let next = |r: &Rels, what: &str| r.values().find(|t| t.contains(what)).cloned().unwrap_or_default();
    let layout_part = next(&slide_rels, "slideLayouts/");
    let (layout, layout_rels) = (pack.maybe(&layout_part), pack.rels(&layout_part));
    let master_part = next(&layout_rels, "slideMasters/");
    let (master, master_rels) = (pack.maybe(&master_part), pack.rels(&master_part));
    let theme = Theme::new(&pack.maybe(&next(&master_rels, "theme/")));

    let mut s = Scene {
        c,
        pack: &mut pack,
        theme,
        show: &show,
        layout: &layout,
        master: &master,
        slide: &slide,
        photos: MAX_PHOTOS,
        shapes: MAX_SHAPES,
        accent: "accent1",
    };
    let all = Transform::from_scale(k, k);
    s.background(&[(&slide, &slide_rels), (&layout, &layout_rels), (&master, &master_rels)], (w, h), all);
    let own = |n: &Node| n.attr("showMasterSp") != Some("0");
    if own(&slide) {
        if own(&layout) {
            s.tree(tree_of(&master), &master_rels, false, all, 1.0, 0);
        }
        s.tree(tree_of(&layout), &layout_rels, false, all, 1.0, 0);
    }
    s.tree(tree_of(&slide), &slide_rels, true, all, 1.0, 0);
    let img = s.c.image().ok_or_else(|| ExtractError::Other("sin memoria".into()))?;
    Ok((DynamicImage::ImageRgba8(img), slides.len()))
}

fn tree_of(n: &Node) -> Option<&Node> {
    n.path(&["cSld", "spTree"])
}

enum Fill {
    None,
    Solid(Rgb, f32),
    Gradient(Vec<(f32, Rgb)>, f32),
    /// La parte de la imagen y lo que se recorta de cada lado: izquierda, arriba, derecha, abajo.
    Photo(String, [f32; 4]),
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rot: f32,
    flip: (bool, bool),
}

impl Frame {
    fn of(xfrm: &Node) -> Option<Self> {
        let (off, ext) = (xfrm.kid("off")?, xfrm.kid("ext")?);
        let flip = |a| matches!(xfrm.attr(a), Some("1" | "true"));
        let size = |a| ext.num(a).map(|v| v.clamp(0.0, 1e9));
        Some(Self {
            x: off.num("x")?,
            y: off.num("y")?,
            w: size("cx")?,
            h: size("cy")?,
            rot: xfrm.num("rot").unwrap_or(0.0) / 60_000.0,
            flip: (flip("flipH"), flip("flipV")),
        })
    }

    fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    fn turned(&self, t: Transform) -> Transform {
        let (cx, cy) = self.center();
        if self.rot == 0.0 { t } else { t.pre_concat(Transform::from_rotate_at(self.rot, cx, cy)) }
    }

    /// Las figuras se voltean; su texto no.
    fn flipped(&self, t: Transform) -> Transform {
        let (cx, cy) = self.center();
        let s = |on: bool| if on { -1.0 } else { 1.0 };
        let (sx, sy) = (s(self.flip.0), s(self.flip.1));
        if (sx, sy) == (1.0, 1.0) {
            return t;
        }
        t.pre_concat(Transform::from_row(sx, 0.0, 0.0, sy, cx - sx * cx, cy - sy * cy))
    }
}

struct Scene<'a> {
    c: Canvas,
    pack: &'a mut Package,
    theme: Theme,
    show: &'a Node,
    layout: &'a Node,
    master: &'a Node,
    slide: &'a Node,
    photos: usize,
    shapes: usize,
    accent: &'static str,
}

/// Un texto con lo que hereda: los marcadores, su tipo y el color que manda la figura.
#[derive(Clone, Copy)]
struct Words<'n> {
    body: &'n Node,
    parents: &'n [&'n Node],
    kind: Option<&'n str>,
    font: Option<Rgb>,
}

/// El tipo y número de un marcador de posición.
fn placeholder(sp: &Node) -> Option<(&str, &str)> {
    let nv = sp.kids.iter().find(|k| k.name.starts_with("nv"))?;
    let ph = nv.path(&["nvPr", "ph"])?;
    Some((ph.attr("type").unwrap_or("obj"), ph.attr("idx").unwrap_or("0")))
}

/// En el patrón solo hay unos cuantos.
fn general(kind: &str) -> &str {
    match kind {
        "ctrTitle" => "title",
        "subTitle" | "obj" | "tbl" | "chart" | "dgm" | "media" | "clipArt" | "pic" => "body",
        k => k,
    }
}

impl<'a> Scene<'a> {
    fn scheme(&self, name: &str) -> Rgb {
        let over = |n: &'a Node| n.path(&["clrMapOvr", "overrideClrMapping"]);
        let map = over(self.slide).or_else(|| over(self.layout)).or_else(|| self.master.kid("clrMap"));
        self.theme.get(map.and_then(|m| m.attr(name)).unwrap_or(name))
    }

    /// El color que trae `n` dentro. `ph`: el que se hereda como `phClr`.
    fn color(&self, n: &Node, ph: Option<Rgb>) -> Option<(Rgb, f32)> {
        n.kids.iter().find_map(|k| {
            let base = match k.name.as_str() {
                "srgbClr" => hex(k.attr("val")?)?,
                "sysClr" => hex(k.attr("lastClr").unwrap_or("000000"))?,
                "schemeClr" => match k.attr("val")? {
                    "phClr" => ph?,
                    v => self.scheme(v),
                },
                "prstClr" => match k.attr("val")? {
                    "white" => [255; 3],
                    "red" => [255, 0, 0],
                    "blue" => [0, 0, 255],
                    "green" => [0, 128, 0],
                    "yellow" => [255, 255, 0],
                    "orange" => [255, 165, 0],
                    "gray" | "grey" => [128; 3],
                    _ => [0; 3],
                },
                _ => return None,
            };
            let part = |name: &str| k.kid(name).and_then(|m| m.num("val")).map(|v| (v / 100_000.0).clamp(0.0, 10.0));
            let mut c = base;
            if k.kid("lumMod").is_some() || k.kid("lumOff").is_some() {
                let off = k.kid("lumOff").and_then(|m| m.num("val")).unwrap_or(0.0) / 100_000.0;
                c = luminance(c, part("lumMod").unwrap_or(1.0), off);
            }
            if let Some(v) = part("shade") {
                c = blend([0; 3], c, v.min(1.0));
            }
            if let Some(v) = part("tint") {
                c = blend([255; 3], c, v.min(1.0));
            }
            Some((c, part("alpha").unwrap_or(1.0).min(1.0)))
        })
    }

    /// El relleno que declara `n`; `None` si no dice nada.
    fn fill_of(&self, n: &Node, rels: &Rels, ph: Option<Rgb>) -> Option<Fill> {
        n.kids.iter().find_map(|k| {
            Some(match k.name.as_str() {
                "noFill" => Fill::None,
                "solidFill" => self.color(k, ph).map_or(Fill::None, |(c, a)| Fill::Solid(c, a)),
                "pattFill" => self.color(k.kid("fgClr")?, ph).map_or(Fill::None, |(c, a)| Fill::Solid(c, a * 0.5)),
                "gradFill" => {
                    let stop = |g: &Node| Some((g.num("pos")? / 100_000.0, self.color(g, ph)?.0));
                    let mut stops: Vec<_> = k.kid("gsLst")?.all("gs").take(20).filter_map(stop).collect();
                    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                    match stops.as_slice() {
                        [] => Fill::None,
                        [(_, c)] => Fill::Solid(*c, 1.0),
                        _ => Fill::Gradient(stops, k.kid("lin").and_then(|l| l.num("ang")).unwrap_or(5_400_000.0)),
                    }
                }
                "blipFill" => {
                    let part = rels.get(k.kid("blip")?.attr("embed")?)?.clone();
                    let cut = |a: &str| k.kid("srcRect").and_then(|r| r.num(a)).unwrap_or(0.0) / 100_000.0;
                    Fill::Photo(part, ["l", "t", "r", "b"].map(|a| cut(a).clamp(0.0, 0.95)))
                }
                _ => return None,
            })
        })
    }

    fn background(&mut self, from: &[(&Node, &Rels)], (w, h): (f32, f32), t: Transform) {
        for (n, rels) in from {
            let Some(bg) = n.path(&["cSld", "bg"]) else { continue };
            let fill = match (bg.kid("bgPr"), bg.kid("bgRef")) {
                (Some(p), _) => self.fill_of(p, rels, None),
                (_, Some(r)) => self.color(r, None).map(|(c, a)| Fill::Solid(c, a)),
                _ => None,
            };
            let f = Frame { x: 0.0, y: 0.0, w, h, rot: 0.0, flip: (false, false) };
            if let (Some(fill), Some(r)) = (fill, Rect::from_xywh(0.0, 0.0, w, h)) {
                self.paint(&PathBuilder::from_rect(r), fill, &f, t);
                return;
            }
        }
    }

    fn paint(&mut self, path: &Path, fill: Fill, f: &Frame, t: Transform) {
        match fill {
            Fill::None => {}
            Fill::Solid(c, a) => self.c.fill(path, c, a, t),
            Fill::Gradient(stops, angle) => {
                let (sin, cos) = (angle / 60_000.0).to_radians().sin_cos();
                let (cx, cy) = f.center();
                let r = (f.w * cos.abs() + f.h * sin.abs()) / 2.0;
                let at = |s: f32| Point::from_xy(cx + s * r * cos, cy + s * r * sin);
                let of = |(p, [r, g, b]): &(f32, Rgb)| {
                    GradientStop::new(p.clamp(0.0, 1.0), tiny_skia::Color::from_rgba8(*r, *g, *b, 255))
                };
                let first = stops.first().map(|s| s.1);
                let all = stops.iter().map(of).collect();
                match LinearGradient::new(at(-1.0), at(1.0), all, SpreadMode::Pad, Transform::identity()) {
                    Some(g) => self.c.shade(path, g, t),
                    None => self.c.fill(path, first.unwrap_or([255; 3]), 1.0, t),
                }
            }
            Fill::Photo(part, [l, top, r, b]) => {
                if self.photos == 0 {
                    return;
                }
                self.photos -= 1;
                let img = self.pack.bytes(&part).and_then(|b| picture::bitmap(b).ok());
                let Some(img) = img.filter(|i| i.width() > 0 && i.height() > 0) else {
                    // Los dibujos de Windows (EMF, WMF) no se abren: se deja su lugar.
                    self.c.fill(path, [0xe5, 0xe7, 0xeb], 0.6, t);
                    return;
                };
                // Reducida desde ahora, para que no salga dentada.
                let side = ((f.w.max(f.h) * t.sx.hypot(t.ky)) / (1.0 - l - r).min(1.0 - top - b).max(0.05)).ceil();
                let side = side.clamp(8.0, 4096.0) as u32;
                let img = if img.width().max(img.height()) > side { img.thumbnail(side, side) } else { img };
                let (w, h) = (f.w / (1.0 - l - r).max(0.05), f.h / (1.0 - top - b).max(0.05));
                self.c.photo(img.into_rgba8(), path, (f.x - w * l, f.y - h * top, w, h), t);
            }
        }
    }

    /// `own`: es la lámina, y no el diseño o el patrón, cuyos marcadores no se dibujan.
    /// `scale`: lo que ya encogieron los grupos, que el texto no sigue.
    fn tree(&mut self, tree: Option<&Node>, rels: &Rels, own: bool, t: Transform, scale: f32, deep: usize) {
        for n in tree.iter().flat_map(|t| &t.kids) {
            if self.shapes == 0 {
                return;
            }
            self.shapes -= 1;
            let hidden = n.kids.iter().filter_map(|k| k.kid("cNvPr")).any(|c| c.attr("hidden") == Some("1"));
            if hidden || !own && placeholder(n).is_some() {
                continue;
            }
            match n.name.as_str() {
                "sp" | "cxnSp" | "pic" => self.shape(n, rels, t, scale),
                "graphicFrame" => self.graphic(n, rels, own, t, scale, deep),
                "grpSp" if deep < MAX_GROUPS => {
                    let x = n.path(&["grpSpPr", "xfrm"]);
                    let (mut inner, mut s) = (t, scale);
                    if let Some((f, x)) = x.and_then(|x| Some((Frame::of(x)?, x)))
                        && let (Some(o), Some(e)) = (x.kid("chOff"), x.kid("chExt"))
                    {
                        let ratio = |a: f32, b: Option<f32>| b.filter(|b| *b > 0.0).map_or(1.0, |b| a / b);
                        let (sx, sy) = (ratio(f.w, e.num("cx")), ratio(f.h, e.num("cy")));
                        let (ox, oy) = (o.num("x").unwrap_or(0.0), o.num("y").unwrap_or(0.0));
                        inner = f.flipped(f.turned(t)).pre_concat(Transform::from_row(
                            sx,
                            0.0,
                            0.0,
                            sy,
                            f.x - ox * sx,
                            f.y - oy * sy,
                        ));
                        s *= sy.max(1e-3);
                    }
                    self.tree(Some(n), rels, own, inner, s, deep + 1);
                }
                "AlternateContent" | "Choice" if deep < MAX_GROUPS => {
                    self.tree(Some(n), rels, own, t, scale, deep + 1);
                }
                _ => {}
            }
        }
    }

    /// Los marcadores de los que hereda: el del diseño y el del patrón.
    fn parents(&self, sp: &Node) -> Vec<&'a Node> {
        let Some((kind, idx)) = placeholder(sp) else { return Vec::new() };
        let shapes = |n: &'a Node| tree_of(n).map(|t| t.kids.as_slice()).unwrap_or_default().iter();
        let ph = |n: &'a Node| placeholder(n);
        let same = |n: &&'a Node| ph(n).is_some_and(|(k, i)| i == idx && general(k) == general(kind));
        let alike = |n: &&'a Node| ph(n).is_some_and(|(k, _)| general(k) == general(kind));
        let layout = shapes(self.layout).find(same).or_else(|| shapes(self.layout).find(|n| idx == "0" && alike(n)));
        layout.into_iter().chain(shapes(self.master).find(alike)).collect()
    }

    fn shape(&mut self, sp: &Node, rels: &Rels, t: Transform, scale: f32) {
        let none = Node::default();
        let parents = self.parents(sp);
        let pr = sp.kid("spPr").unwrap_or(&none);
        let xfrm = std::iter::once(pr).chain(parents.iter().filter_map(|p| p.kid("spPr"))).find_map(|p| p.kid("xfrm"));
        let Some(f) = xfrm.and_then(Frame::of) else { return };
        let turned = f.turned(t);
        let style = sp.kid("style");
        let refer = |name: &str| {
            let r = style?.kid(name).filter(|r| r.attr("idx") != Some("0"))?;
            self.color(r, None)
        };
        let (fill_ref, line_ref) = (refer("fillRef"), refer("lnRef"));
        let line = sp.name == "cxnSp" || pr.path(&["prstGeom"]).and_then(|g| g.attr("prst")) == Some("line");
        if let Some(path) = geometry(pr, &f, line) {
            let own = if sp.name == "pic" { self.fill_of(sp, rels, None) } else { None };
            let fill = own.or_else(|| self.fill_of(pr, rels, fill_ref.map(|c| c.0)));
            let fill = fill.or_else(|| {
                parents.iter().filter_map(|p| p.kid("spPr")).find_map(|p| match self.fill_of(p, rels, None) {
                    // Las fotos del diseño tienen sus propios identificadores.
                    Some(Fill::Photo(..)) | None => None,
                    f => f,
                })
            });
            let fill = fill.or(fill_ref.map(|(c, a)| Fill::Solid(c, a))).unwrap_or(Fill::None);
            let shaped = f.flipped(turned);
            if !line {
                self.paint(&path, fill, &f, shaped);
            }
            let ln = pr.kid("ln");
            let ink = match ln.and_then(|l| self.fill_of(l, rels, line_ref.map(|c| c.0))) {
                Some(Fill::Solid(c, a)) => Some((c, a)),
                Some(Fill::Gradient(s, _)) => s.first().map(|s| (s.1, 1.0)),
                Some(_) => None,
                None => line_ref,
            };
            if let Some((c, a)) = ink {
                let w = ln.and_then(|l| l.num("w")).unwrap_or(9_525.0).clamp(1_000.0, 1e6);
                // Más fina que un pixel casi no se vería.
                let w = (w / scale).max(0.7 / t.sx.hypot(t.ky).max(1e-9));
                self.c.stroke(&path, c, a, w, shaped);
            }
        }
        if let Some(body) = sp.kid("txBody") {
            let font = style.and_then(|s| s.kid("fontRef")).and_then(|r| self.color(r, None)).map(|c| c.0);
            let kind = placeholder(sp).map(|p| general(p.0));
            let inside = text_box(pr, &f);
            self.text(Words { body, parents: &parents, kind, font }, &inside, turned, scale);
        }
    }

    fn graphic(&mut self, n: &Node, rels: &Rels, own: bool, t: Transform, scale: f32, deep: usize) {
        let parents = self.parents(n);
        let x = n.kid("xfrm").or_else(|| parents.iter().find_map(|p| p.path(&["spPr", "xfrm"])));
        let Some(f) = x.and_then(Frame::of) else { return };
        let Some(data) = n.path(&["graphic", "graphicData"]) else { return };
        if let Some(tbl) = data.kid("tbl") {
            self.table(tbl, rels, &f, t, scale);
            return;
        }
        if let Some(ids) = data.kid("relIds").filter(|_| deep < MAX_GROUPS) {
            // SmartArt: PowerPoint guarda aparte cómo quedó dibujado.
            let part = ids.attr("r:dm").and_then(|id| rels.get(id)).map(|p| p.replace("/data", "/drawing"));
            if let Some(part) = part.filter(|p| self.pack.part(p).is_some()) {
                let (d, r) = (self.pack.maybe(&part), self.pack.rels(&part));
                let inner = t.pre_concat(Transform::from_translate(f.x, f.y));
                self.tree(d.kid("spTree"), &r, own, inner, scale, deep + 1);
                return;
            }
        }
        if let Some(pic) = data.find("pic") {
            self.shape(pic, rels, t, scale);
            return;
        }
        let part = data.kid("chart").and_then(|c| c.attr("r:id")).and_then(|id| rels.get(id)).cloned();
        let chart = part.map(|p| self.pack.maybe(&p)).unwrap_or_default();
        self.chart(&chart, &f, t, scale);
    }

    /// Una gráfica con los datos que guarda el archivo: barras, líneas o pastel, sin sus adornos.
    fn chart(&mut self, n: &Node, f: &Frame, t: Transform, scale: f32) {
        const MAX_POINTS: usize = 200;
        let Some(plot) = n.path(&["chart", "plotArea"]) else {
            // No se sabe qué era: solo se marca su lugar.
            if let Some(p) = rect(f) {
                self.c.stroke(&p, [0x9c, 0xa3, 0xaf], 1.0, 12_700.0 / scale, t);
            }
            return;
        };
        let ink = Ink::new(10.0 * PT / scale, self.scheme("tx1"));
        let mut top = f.y + f.h * 0.04;
        let title: String = n.path(&["chart", "title"]).map(all_text).unwrap_or_default();
        if !title.trim().is_empty() {
            let bold = Ink { bold: true, size: ink.size * 1.3, ..ink };
            for l in wrap(&[(title, bold)], f.w * 0.9, 2) {
                self.c.line(&l, f.x + (f.w - l.width) / 2.0, top + bold.size, t);
                top += bold.size * 1.25;
            }
        }
        let area = Frame { x: f.x + f.w * 0.06, y: top, w: f.w * 0.88, h: (f.y + f.h * 0.96 - top).max(1.0), ..*f };
        let color = |s: &Self, i: usize, own: Option<&Node>| {
            const A: [&str; 6] = ["accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];
            match own.and_then(|p| s.fill_of(p, &Rels::new(), None)) {
                Some(Fill::Solid(c, _)) => c,
                _ => s.scheme(A.get(i % 6).copied().unwrap_or("accent1")),
            }
        };
        let points = |s: &Node, of: &str| -> Vec<String> {
            let mut out = Vec::new();
            let Some(v) = s.kid(of).or_else(|| s.kid(if of == "val" { "yVal" } else { "xVal" })) else { return out };
            for p in
                v.kids.iter().flat_map(|r| r.find("numCache").or_else(|| r.find("strCache"))).flat_map(|c| c.all("pt"))
            {
                let i = p.num("idx").unwrap_or(0.0).max(0.0) as usize;
                if i < MAX_POINTS {
                    out.resize(out.len().max(i + 1), String::new());
                    if let (Some(slot), Some(v)) = (out.get_mut(i), p.kid("v")) {
                        slot.clone_from(&v.text);
                    }
                }
            }
            out
        };
        struct Series<'n> {
            n: &'n Node,
            color: Rgb,
            values: Vec<f32>,
            line: bool,
        }
        let round = plot.kids.iter().find(|k| matches!(k.name.as_str(), "pieChart" | "pie3DChart" | "doughnutChart"));
        let mut all: Vec<Series<'_>> = Vec::new();
        for kind in plot.kids.iter().filter(|k| k.name.ends_with("Chart")) {
            for s in kind.all("ser").take(12) {
                let line = matches!(kind.name.as_str(), "lineChart" | "scatterChart" | "radarChart" | "stockChart");
                let sp = s.kid("spPr");
                let own = if line { sp.and_then(|p| p.kid("ln")) } else { sp };
                let values = points(s, "val").into_iter().map(|v| v.trim().parse().unwrap_or(0.0));
                let values = values.map(|v: f32| if v.is_finite() { v.clamp(-1e15, 1e15) } else { 0.0 }).collect();
                all.push(Series { n: s, color: color(self, all.len(), own), values, line });
            }
        }
        let count = all.iter().map(|s| s.values.len()).max().unwrap_or(0);
        if count == 0 {
            return;
        }
        if let (Some(_), Some(s)) = (round, all.first()) {
            let sum: f32 = s.values.iter().map(|v| v.max(0.0)).sum();
            let (cx, cy) = area.center();
            let r = area.w.min(area.h) / 2.0;
            let mut from = 0.0f32;
            for (i, v) in s.values.iter().enumerate().filter(|_| sum > 0.0) {
                let sweep = v.max(0.0) / sum * std::f32::consts::TAU;
                let mut p = PathBuilder::new();
                p.move_to(cx, cy);
                let steps = (sweep / 0.05).ceil().max(1.0) as usize;
                for k in 0..=steps {
                    let (sin, cos) = (from + sweep * k as f32 / steps as f32).sin_cos();
                    p.line_to(cx + r * sin, cy - r * cos);
                }
                p.close();
                from += sweep;
                let own = s.n.all("dPt").find(|d| d.kid("idx").and_then(|x| x.num("val")) == Some(i as f32));
                let c = color(self, i, own.and_then(|d| d.kid("spPr")));
                if let Some(p) = p.finish() {
                    self.c.fill(&p, c, 1.0, t);
                    self.c.stroke(&p, [255; 3], 1.0, 9_525.0 / scale, t);
                }
            }
            return;
        }
        let kind = plot.kids.iter().find(|k| k.name.starts_with("bar"));
        let set = |a: &str| kind.and_then(|k| k.kid(a)).and_then(|g| g.attr("val"));
        let lying = set("barDir") == Some("bar");
        let percent = set("grouping") == Some("percentStacked");
        let stacked = percent || set("grouping") == Some("stacked");
        let bars = all.iter().filter(|s| !s.line).count();
        let total = |i: usize| -> f32 {
            all.iter().filter(|s| !s.line).filter_map(|s| s.values.get(i)).map(|v| v.max(0.0)).sum()
        };
        if percent {
            let sums: Vec<f32> = (0..count).map(total).collect();
            for s in all.iter_mut().filter(|s| !s.line) {
                s.values.iter_mut().zip(&sums).for_each(|(v, t)| *v = v.max(0.0) / t.max(f32::MIN_POSITIVE));
            }
        }
        let each = all.iter().flat_map(|s| s.values.iter().copied());
        let (mut low, mut high) = each.fold((0.0f32, 0.0f32), |(a, b), v| (a.min(v), b.max(v)));
        if stacked {
            let sum = |i: usize| all.iter().filter_map(|s| s.values.get(i)).map(|v| v.max(0.0)).sum::<f32>();
            high = (0..count).map(sum).fold(high, f32::max);
        }
        if high <= low {
            (low, high) = (0.0, 1.0);
        }
        // `u` a lo largo de las categorías y `v` de los valores, de 0 a 1.
        let foot = if lying { 0.0 } else { ink.size * 1.5 };
        let side = if lying { area.w * 0.2 } else { 0.0 };
        let (px, py, pw, ph) = (area.x + side, area.y, area.w - side, (area.h - foot).max(1.0));
        let at = |u: f32, v: f32| {
            if lying { (px + pw * v, py + ph * (1.0 - u)) } else { (px + pw * u, py + ph * (1.0 - v)) }
        };
        let level = |v: f32| (v - low) / (high - low);
        let gray = mix(self.scheme("bg1"), ink.color, 0.35);
        for i in 0..=4 {
            let (a, b) = (at(0.0, i as f32 / 4.0), at(1.0, i as f32 / 4.0));
            let mut p = PathBuilder::new();
            p.move_to(a.0, a.1);
            p.line_to(b.0, b.1);
            if let Some(p) = p.finish() {
                self.c.stroke(&p, gray, if i == 0 { 1.0 } else { 0.4 }, 6_350.0 / scale, t);
            }
        }
        let slot = 1.0 / count as f32;
        let wide = slot * 0.7 / if stacked { 1.0 } else { bars.max(1) as f32 };
        let mut base = vec![0.0f32; count];
        let mut nth = 0;
        for s in &all {
            let mut path = PathBuilder::new();
            for (i, v) in s.values.iter().enumerate() {
                let u = slot * i as f32;
                if s.line {
                    let (x, y) = at(u + slot / 2.0, level(*v));
                    if i == 0 {
                        path.move_to(x, y)
                    } else {
                        path.line_to(x, y)
                    }
                    continue;
                }
                let from = if stacked { base.get(i).copied().unwrap_or(0.0) } else { 0.0 };
                let to = from + if stacked { v.max(0.0) } else { *v };
                if let Some(b) = base.get_mut(i) {
                    *b = to;
                }
                let u = u + slot * 0.15 + if stacked { 0.0 } else { wide * nth as f32 };
                let (a, b) = (at(u, level(from)), at(u + wide, level(to)));
                if let Some(r) = Rect::from_ltrb(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)) {
                    path.push_rect(r);
                }
            }
            nth += usize::from(!s.line);
            let Some(path) = path.finish() else { continue };
            if s.line {
                self.c.stroke(&path, s.color, 1.0, 28_575.0 / scale, t);
            } else {
                self.c.fill(&path, s.color, 1.0, t);
            }
        }
        // Los nombres, mientras quepan.
        let names = all.first().map(|s| points(s.n, "cat")).unwrap_or_default();
        let room = if lying { side * 0.95 } else { pw * slot * 0.96 };
        let gap = ph * slot;
        if room < ink.size * 1.5 || lying && gap < ink.size {
            return;
        }
        for (i, name) in names.iter().enumerate() {
            let Some(l) = wrap(&[(name.clone(), ink)], room, 1).into_iter().next() else { continue };
            let (x, y) = at(slot * (i as f32 + 0.5), 0.0);
            let at = if lying {
                (px - side * 0.05 - l.width, y + ink.size * 0.35)
            } else {
                (x - l.width / 2.0, y + ink.size * 1.2)
            };
            self.c.line(&l, at.0, at.1, t);
        }
    }

    fn table(&mut self, tbl: &Node, rels: &Rels, f: &Frame, t: Transform, scale: f32) {
        let cols: Vec<f32> = tbl
            .kid("tblGrid")
            .map(|g| g.all("gridCol").take(100).map(|c| c.num("w").unwrap_or(0.0).max(0.0)).collect())
            .unwrap_or_default();
        let on = |a: &str| tbl.kid("tblPr").and_then(|p| p.attr(a)) == Some("1");
        let (header, bands) = (on("firstRow"), on("bandRow"));
        let accent = self.scheme(self.accent);
        let mut y = f.y;
        for (i, r) in tbl.all("tr").take(200).enumerate() {
            let cells: Vec<&Node> = r.all("tc").collect();
            let mut h = r.num("h").unwrap_or(0.0).clamp(0.0, 1e8);
            let mut x = f.x;
            let mut place = Vec::new();
            for (j, c) in cells.iter().enumerate() {
                let span = c.num("gridSpan").unwrap_or(1.0).clamp(1.0, 100.0) as usize;
                let w: f32 = cols.iter().skip(j).take(span).sum();
                let merged = c.attr("hMerge") == Some("1") || c.attr("vMerge") == Some("1");
                if !merged && w > 0.0 {
                    let cell = Frame { x, y, w, h, rot: 0.0, flip: (false, false) };
                    if let Some(b) = c.kid("txBody") {
                        h = h.max(
                            self.lay(Words { body: b, parents: &[], kind: None, font: None }, &cell, scale).1
                                + 91_440.0,
                        );
                    }
                    place.push((*c, cell));
                }
                x += cols.get(j).copied().unwrap_or(0.0);
            }
            for (c, cell) in place {
                let cell = Frame { h, ..cell };
                let own = c.kid("tcPr").and_then(|p| self.fill_of(p, rels, None));
                let styled = if i == 0 && header {
                    Fill::Solid(accent, 1.0)
                } else if bands {
                    let odd = (i + usize::from(!header)) % 2 == 1;
                    Fill::Solid(mix([255; 3], accent, if odd { 0.28 } else { 0.12 }), 1.0)
                } else {
                    Fill::None
                };
                let fill = own.unwrap_or(styled);
                let light = matches!(&fill, Fill::Solid(c, a) if *a > 0.5 && is_dark(*c));
                let Some(rect) = Rect::from_xywh(cell.x, cell.y, cell.w, cell.h) else { continue };
                let path = PathBuilder::from_rect(rect);
                self.paint(&path, fill, &cell, t);
                self.c.stroke(&path, [0xbf, 0xc4, 0xcc], 1.0, 6_350.0 / scale, t);
                if let Some(b) = c.kid("txBody") {
                    let font = light.then_some([255; 3]);
                    self.text(Words { body: b, parents: &[], kind: None, font }, &cell, t, scale);
                }
            }
            y += h;
        }
    }

    fn text(&mut self, words: Words<'_>, f: &Frame, t: Transform, scale: f32) {
        let Words { body, parents, .. } = words;
        let props = body_props(body, parents);
        let vert = props.iter().find_map(|b| b.attr("vert")).unwrap_or("horz");
        let (mut f, mut t) = (*f, t);
        if matches!(vert, "vert" | "vert270" | "eaVert") {
            let (cx, cy) = f.center();
            t = t.pre_concat(Transform::from_rotate_at(if vert == "vert270" { -90.0 } else { 90.0 }, cx, cy));
            f = Frame { x: cx - f.h / 2.0, y: cy - f.w / 2.0, w: f.h, h: f.w, ..f };
        }
        let (lines, total) = self.lay(words, &f, scale);
        let inset = |a: &str, d: f32| props.iter().find_map(|b| b.num(a)).unwrap_or(d) / scale;
        let (top, bottom) = (f.y + inset("tIns", 45_720.0), f.y + f.h - inset("bIns", 45_720.0));
        let mut y = match props.iter().find_map(|b| b.attr("anchor")).unwrap_or("t") {
            "ctr" => (top + bottom - total) / 2.0,
            "b" => bottom - total,
            _ => top,
        };
        for (l, x, before, height) in lines {
            y += before;
            self.c.line(&l, x, y + height * 0.79, t);
            y += height;
        }
    }

    /// Acomoda el texto en su cuadro: cada renglón con su lugar, lo que lo separa del anterior y su alto; y el
    /// alto total. Si no cabe y el cuadro lo permite, se achica.
    fn lay(&self, words: Words<'_>, f: &Frame, scale: f32) -> (Vec<(Line, f32, f32, f32)>, f32) {
        let Words { body, parents, kind, .. } = words;
        let props = body_props(body, parents);
        let fit = props.iter().find_map(|b| b.kid("normAutofit"));
        let mut shrink = fit.and_then(|n| n.num("fontScale")).map_or(1.0, |v| (v / 100_000.0).clamp(0.2, 1.0));
        let inset = |a: &str, d: f32| props.iter().find_map(|b| b.num(a)).unwrap_or(d) / scale;
        let room = f.h - inset("tIns", 45_720.0) - inset("bIns", 45_720.0);
        let (left, right) = (f.x + inset("lIns", 91_440.0), f.x + f.w - inset("rIns", 91_440.0));
        let wraps = props.iter().find_map(|b| b.attr("wrap")) != Some("none");
        loop {
            let (lines, total) = self.lay_at(words, (left, right, wraps), PT * shrink / scale);
            let small = total <= room * 1.03 || shrink < 0.5 || fit.is_none() && kind.is_none();
            if small || room <= 0.0 {
                return (lines, total);
            }
            shrink *= 0.93;
        }
    }

    fn lay_at(
        &self,
        words: Words<'_>,
        (left, right, wraps): (f32, f32, bool),
        pt: f32,
    ) -> (Vec<(Line, f32, f32, f32)>, f32) {
        const LEVELS: [&str; 9] =
            ["lvl1pPr", "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr", "lvl7pPr", "lvl8pPr", "lvl9pPr"];
        let Words { body, parents, kind, font } = words;
        let none = Node::default();
        let ink = font.unwrap_or_else(|| self.scheme("tx1"));
        let styles = self.master.kid("txStyles").and_then(|s| {
            s.kid(match kind {
                Some("title") => "titleStyle",
                Some("body") => "bodyStyle",
                _ => "otherStyle",
            })
        });
        let (mut out, mut total) = (Vec::new(), 0.0f32);
        let mut counts = [0u32; 9];
        for p in body.all("p").take(MAX_PARAGRAPHS) {
            let own = p.kid("pPr").unwrap_or(&none);
            let lvl = own.num("lvl").unwrap_or(0.0).clamp(0.0, 8.0) as usize;
            let name = LEVELS.get(lvl).copied().unwrap_or("lvl1pPr");
            let mut chain = vec![own];
            chain.extend(body.path(&["lstStyle", name]));
            let mine = chain.len();
            chain.extend(parents.iter().filter_map(|p| p.path(&["txBody", "lstStyle", name])));
            chain.extend(styles.and_then(|s| s.kid(name)));
            chain.extend(self.show.path(&["defaultTextStyle", name]));
            let num = |a: &str| chain.iter().find_map(|n| n.num(a));

            let run = |r: Option<&Node>| {
                let mut props: Vec<&Node> = r.into_iter().collect();
                let first = props.len() + mine - 1;
                props.extend(chain.iter().skip(1).filter_map(|n| n.kid("defRPr")));
                let get = |a: &str| props.iter().find_map(|n| n.attr(a));
                let size = get("sz").and_then(|v| v.parse::<f32>().ok()).unwrap_or(1_800.0).clamp(100.0, 40_000.0);
                let paint = |n: &&Node| match self.fill_of(n, &Rels::new(), None)? {
                    Fill::Solid(c, a) => Some((c, a)),
                    Fill::Gradient(s, _) => s.first().map(|s| (s.1, 1.0)),
                    _ => None,
                };
                let near = props.iter().take(first).find_map(paint);
                let far = || props.iter().skip(first).find_map(paint).filter(|_| font.is_none());
                let (color, alpha) = near.or_else(far).unwrap_or((ink, 1.0));
                let yes = |a| matches!(get(a), Some("1" | "true"));
                Ink {
                    alpha,
                    bold: yes("b"),
                    italic: yes("i"),
                    under: get("u").is_some_and(|u| u != "none"),
                    strike: get("strike").is_some_and(|u| u != "noStrike"),
                    ..Ink::new(size / 100.0 * pt, color)
                }
            };
            let caps = |r: Option<&Node>| {
                let all = r.into_iter().chain(chain.iter().skip(1).filter_map(|n| n.kid("defRPr")));
                all.filter_map(|n| n.attr("cap")).next() == Some("all")
            };
            let mut pieces: Vec<(String, Ink)> = Vec::new();
            for r in &p.kids {
                let props = r.kid("rPr");
                match r.name.as_str() {
                    "r" | "fld" => {
                        let t = r.kid("t").map(|t| t.text.clone()).unwrap_or_default();
                        pieces.push((if caps(props) { t.to_uppercase() } else { t }, run(props)));
                    }
                    "br" => pieces.push(("\n".into(), run(props))),
                    _ => {}
                }
            }
            let blank = pieces.iter().all(|p| p.0.trim().is_empty());
            if pieces.is_empty() {
                pieces.push((String::new(), run(p.kid("endParaRPr"))));
            }
            let first = pieces.first().map_or(Ink::new(pt * 18.0, ink), |p| p.1);

            // La viñeta: la primera de la cadena que diga algo.
            let bullet = chain.iter().find_map(|n| n.kids.iter().find(|k| k.name.starts_with("bu") && is_bullet(k)));
            let mark = match bullet.filter(|_| !blank) {
                Some(b) if b.name == "buChar" => {
                    let c = b.attr("char").unwrap_or("•");
                    // Las de Wingdings no son letras: cambian por un punto.
                    let plain =
                        c.chars().all(|c| matches!(c, '•' | '–' | '-' | '—' | '○' | '▪' | '■' | '►' | '✓' | '*' | '→'));
                    Some(if plain { c.to_string() } else { "•".into() })
                }
                Some(b) if b.name == "buAutoNum" => {
                    let n = counts.get_mut(lvl).map_or(1, |c| {
                        *c = if *c == 0 { b.num("startAt").unwrap_or(1.0).clamp(1.0, 1e6) as u32 } else { *c + 1 };
                        *c
                    });
                    Some(if b.attr("type").is_some_and(|t| t.starts_with("alpha")) {
                        format!("{})", char::from(b'a' + ((n - 1) % 26) as u8))
                    } else {
                        format!("{n}.")
                    })
                }
                _ => None,
            };
            if mark.is_none() {
                counts.iter_mut().skip(lvl).for_each(|c| *c = 0);
            }
            counts.iter_mut().skip(lvl + 1).for_each(|c| *c = 0);

            let unit = pt / PT;
            let margin = num("marL").unwrap_or(0.0) * unit;
            let indent = num("indent").unwrap_or(0.0) * unit;
            let x0 = left + margin.max(0.0);
            let max = if wraps { (right - x0).max(pt * 4.0) } else { f32::INFINITY };
            // Sin viñeta, la sangría es del primer renglón.
            if mark.is_none() && indent > 0.0 {
                let n = (indent / width(first, " ").max(1.0)) as usize;
                pieces.insert(0, (" ".repeat(n.min(40)), first));
            }
            let space = |name: &str| {
                let s = chain.iter().find_map(|n| n.kid(name))?;
                let pct = s.kid("spcPct").and_then(|p| p.num("val")).map(|v| (v / 100_000.0, true));
                pct.or_else(|| s.kid("spcPts").and_then(|p| p.num("val")).map(|v| (v / 100.0 * pt, false)))
            };
            let before = space("spcBef").map_or(0.0, |(v, pct)| if pct { v * first.size } else { v });
            let align = chain.iter().find_map(|n| n.attr("algn")).unwrap_or("l");
            for (i, mut l) in wrap(&pieces, max, 200).into_iter().enumerate() {
                let height = match space("lnSpc") {
                    Some((v, true)) => l.size * 1.2 * v,
                    Some((v, false)) => v,
                    None => l.size * 1.2,
                };
                let x = match (align, wraps) {
                    ("ctr", true) => x0 + (max - l.width) / 2.0,
                    ("r", true) => x0 + max - l.width,
                    ("ctr", false) => (left + right - l.width) / 2.0,
                    ("r", false) => right - l.width,
                    _ => x0,
                };
                if let Some(m) = mark.as_ref().filter(|_| i == 0) {
                    let ink = Ink { under: false, strike: false, ..first };
                    let back = if indent < 0.0 { -indent } else { width(ink, m) + pt * 4.0 };
                    l.parts.insert(0, (-back, m.clone(), ink));
                }
                let gap = if i == 0 && !out.is_empty() { before } else { 0.0 };
                total += gap + height;
                out.push((l, x, gap, height));
            }
        }
        (out, total)
    }
}

fn is_bullet(k: &Node) -> bool {
    matches!(k.name.as_str(), "buNone" | "buChar" | "buAutoNum" | "buBlip")
}

fn body_props<'n>(body: &'n Node, parents: &[&'n Node]) -> Vec<&'n Node> {
    body.kid("bodyPr").into_iter().chain(parents.iter().filter_map(|p| p.path(&["txBody", "bodyPr"]))).collect()
}

/// Mezcla como la luz, que es como lo hace PowerPoint.
fn blend(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let one = |x: u8, y: u8| {
        let lin = |v: u8| (f32::from(v) / 255.0).powf(2.2);
        ((lin(x) + (lin(y) - lin(x)) * t).powf(1.0 / 2.2) * 255.0).round() as u8
    };
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    [one(a0, b0), one(a1, b1), one(a2, b2)]
}

fn all_text(n: &Node) -> String {
    n.kids.iter().map(|k| if matches!(k.name.as_str(), "t" | "v") { k.text.clone() } else { all_text(k) }).collect()
}

/// Dónde va el texto de una figura: en algunas no es todo su rectángulo.
fn text_box(pr: &Node, f: &Frame) -> Frame {
    let (l, t, r, b) = match pr.kid("prstGeom").and_then(|g| g.attr("prst")).unwrap_or_default() {
        "ellipse" | "flowChartConnector" | "donut" => (0.146, 0.146, 0.146, 0.146),
        "diamond" | "flowChartDecision" => (0.25, 0.25, 0.25, 0.25),
        "triangle" => (0.25, 0.5, 0.25, 0.0),
        "chevron" => {
            let a = (0.5 * f.h / f.w.max(1.0)).min(0.4);
            (a, 0.0, a, 0.0)
        }
        "rightArrow" => (0.0, 0.25, 0.1, 0.25),
        "leftArrow" => (0.1, 0.25, 0.0, 0.25),
        _ => return *f,
    };
    Frame { x: f.x + f.w * l, y: f.y + f.h * t, w: f.w * (1.0 - l - r), h: f.h * (1.0 - t - b), ..*f }
}

/// El contorno de una figura. Las que no se conocen se dibujan como su rectángulo.
fn geometry(pr: &Node, f: &Frame, line: bool) -> Option<Path> {
    let at = |x: f32, y: f32| (f.x + x * f.w, f.y + y * f.h);
    let poly = |points: &[(f32, f32)], close: bool| {
        let mut p = PathBuilder::new();
        for (i, (x, y)) in points.iter().enumerate() {
            let (x, y) = at(*x, *y);
            if i == 0 { p.move_to(x, y) } else { p.line_to(x, y) }
        }
        if close {
            p.close();
        }
        p.finish()
    };
    if let Some(c) = pr.kid("custGeom") {
        return custom(c, f).or_else(|| rect(f));
    }
    let geom = pr.kid("prstGeom");
    let name = geom.and_then(|g| g.attr("prst")).unwrap_or(if line { "line" } else { "rect" });
    let guide = |n: &str| {
        let all = geom.and_then(|g| g.kid("avLst"))?;
        let g = all.all("gd").find(|g| g.attr("name") == Some(n))?;
        g.attr("fmla")?.strip_prefix("val ")?.trim().parse::<f32>().ok().map(|v| v / 100_000.0)
    };
    let adj = |n: &str, d: f32| guide(n).unwrap_or(d).clamp(0.0, 1.0);
    let short = f.w.min(f.h);
    // Una fracción del lado corto, medida a lo ancho o a lo alto.
    let (kx, ky) = (short / f.w.max(1.0), short / f.h.max(1.0));
    match name {
        "line" | "straightConnector1" => poly(&[(0.0, 0.0), (1.0, 1.0)], false),
        n if n.starts_with("bentConnector") => {
            let m = guide("adj1").unwrap_or(0.5);
            poly(&[(0.0, 0.0), (m, 0.0), (m, 1.0), (1.0, 1.0)], false)
        }
        n if n.starts_with("curvedConnector") => {
            let ((x0, y0), (x1, y1)) = (at(0.0, 0.0), at(1.0, 1.0));
            let mut p = PathBuilder::new();
            p.move_to(x0, y0);
            p.cubic_to((x0 + x1) / 2.0, y0, (x0 + x1) / 2.0, y1, x1, y1);
            p.finish()
        }
        "ellipse" | "flowChartConnector" | "donut" => PathBuilder::from_oval(Rect::from_xywh(f.x, f.y, f.w, f.h)?),
        "roundRect" | "flowChartAlternateProcess" | "wedgeRoundRectCallout" => {
            rounded(f, adj("adj", 0.16667).min(0.5) * short)
        }
        "flowChartTerminator" => rounded(f, 0.5 * short),
        "round2SameRect" | "round1Rect" | "round2DiagRect" | "snip1Rect" => {
            rounded(f, adj("adj1", 0.16667).min(0.5) * short)
        }
        "triangle" | "flowChartExtract" => poly(&[(adj("adj", 0.5), 0.0), (1.0, 1.0), (0.0, 1.0)], true),
        "rtTriangle" => poly(&[(0.0, 0.0), (1.0, 1.0), (0.0, 1.0)], true),
        "diamond" | "flowChartDecision" => poly(&[(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)], true),
        "parallelogram" | "flowChartInputOutput" => {
            let a = (adj("adj", 0.25) * kx).min(1.0);
            poly(&[(a, 0.0), (1.0, 0.0), (1.0 - a, 1.0), (0.0, 1.0)], true)
        }
        "trapezoid" => {
            let a = (adj("adj", 0.25) * kx).min(0.5);
            poly(&[(a, 0.0), (1.0 - a, 0.0), (1.0, 1.0), (0.0, 1.0)], true)
        }
        "hexagon" => {
            let a = (adj("adj", 0.25) * kx).min(0.5);
            poly(&[(a, 0.0), (1.0 - a, 0.0), (1.0, 0.5), (1.0 - a, 1.0), (a, 1.0), (0.0, 0.5)], true)
        }
        "homePlate" => {
            let a = 1.0 - (adj("adj", 0.5) * kx).min(1.0);
            poly(&[(0.0, 0.0), (a, 0.0), (1.0, 0.5), (a, 1.0), (0.0, 1.0)], true)
        }
        "chevron" => {
            let a = (adj("adj", 0.5) * kx).min(1.0);
            poly(&[(0.0, 0.0), (1.0 - a, 0.0), (1.0, 0.5), (1.0 - a, 1.0), (0.0, 1.0), (a, 0.5)], true)
        }
        "rightArrow" | "leftArrow" => {
            let (body, head) = ((1.0 - adj("adj1", 0.5)) / 2.0, (adj("adj2", 0.5) * kx).min(1.0));
            let side = |x: f32| if name == "leftArrow" { 1.0 - x } else { x };
            let h = 1.0 - head;
            let p = [(0.0, body), (h, body), (h, 0.0), (1.0, 0.5), (h, 1.0), (h, 1.0 - body), (0.0, 1.0 - body)];
            poly(&p.map(|(x, y)| (side(x), y)), true)
        }
        "downArrow" | "upArrow" => {
            let (body, head) = ((1.0 - adj("adj1", 0.5)) / 2.0, (adj("adj2", 0.5) * ky).min(1.0));
            let side = |y: f32| if name == "upArrow" { 1.0 - y } else { y };
            let h = 1.0 - head;
            let p = [(body, 0.0), (body, h), (0.0, h), (0.5, 1.0), (1.0, h), (1.0 - body, h), (1.0 - body, 0.0)];
            poly(&p.map(|(x, y)| (x, side(y))), true)
        }
        "mathPlus" | "plus" => {
            let a = if name == "plus" { (adj("adj", 0.25) * kx, adj("adj", 0.25) * ky) } else { (0.38, 0.38) };
            let (x, y) = (a.0.min(0.5), a.1.min(0.5));
            let (u, v) = (1.0 - x, 1.0 - y);
            let p = [
                (x, 0.0),
                (u, 0.0),
                (u, y),
                (1.0, y),
                (1.0, v),
                (u, v),
                (u, 1.0),
                (x, 1.0),
                (x, v),
                (0.0, v),
                (0.0, y),
                (x, y),
            ];
            poly(&p, true)
        }
        "star5" => {
            let point = |i: usize| {
                let r = if i.is_multiple_of(2) { 0.5 } else { 0.2 };
                let (sin, cos) = (i as f32 * std::f32::consts::PI / 5.0).sin_cos();
                (0.5 + r * sin, 0.5 - r * cos)
            };
            poly(&std::array::from_fn::<_, 10, _>(point), true)
        }
        _ => rect(f),
    }
}

fn rect(f: &Frame) -> Option<Path> {
    // Un rectángulo sin alto o sin ancho es una raya.
    Rect::from_xywh(f.x, f.y, f.w.max(1.0), f.h.max(1.0)).map(PathBuilder::from_rect)
}

fn rounded(f: &Frame, r: f32) -> Option<Path> {
    let (l, t, right, b) = (f.x, f.y, f.x + f.w, f.y + f.h);
    // Lo que se aleja el control para que una curva cúbica parezca un arco.
    let k = r * 0.4477;
    let mut p = PathBuilder::new();
    p.move_to(l + r, t);
    p.line_to(right - r, t);
    p.cubic_to(right - k, t, right, t + k, right, t + r);
    p.line_to(right, b - r);
    p.cubic_to(right, b - k, right - k, b, right - r, b);
    p.line_to(l + r, b);
    p.cubic_to(l + k, b, l, b - k, l, b - r);
    p.line_to(l, t + r);
    p.cubic_to(l, t + k, l + k, t, l + r, t);
    p.close();
    p.finish()
}

/// Una figura libre. Sus puntos son números; si usa fórmulas no se intenta.
fn custom(c: &Node, f: &Frame) -> Option<Path> {
    let mut out = PathBuilder::new();
    for path in c.kid("pathLst")?.all("path") {
        let side = |a: &str, d: f32| path.num(a).filter(|v| *v > 0.0).unwrap_or(d);
        let (sx, sy) = (f.w / side("w", f.w.max(1.0)), f.h / side("h", f.h.max(1.0)));
        let mut last = (0.0, 0.0);
        for s in path.kids.iter().take(50_000) {
            let mut pts = Vec::new();
            for p in s.all("pt") {
                pts.push((f.x + p.num("x")? * sx, f.y + p.num("y")? * sy));
            }
            match (s.name.as_str(), pts.as_slice()) {
                ("moveTo", [(x, y)]) => out.move_to(*x, *y),
                ("lnTo", [(x, y)]) => out.line_to(*x, *y),
                ("quadBezTo", [a, b]) => out.quad_to(a.0, a.1, b.0, b.1),
                ("cubicBezTo", [a, b, c]) => out.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1),
                ("arcTo", _) => {
                    let (rx, ry) = (s.num("wR")? * sx, s.num("hR")? * sy);
                    let (from, sweep) = (s.num("stAng")? / 60_000.0, s.num("swAng")? / 60_000.0);
                    let (cx, cy) = (last.0 - rx * from.to_radians().cos(), last.1 - ry * from.to_radians().sin());
                    let steps = (sweep.abs() / 6.0).ceil().clamp(1.0, 120.0) as usize;
                    for i in 1..=steps {
                        let a = (from + sweep * i as f32 / steps as f32).to_radians();
                        last = (cx + rx * a.cos(), cy + ry * a.sin());
                        out.line_to(last.0, last.1);
                    }
                }
                ("close", _) => out.close(),
                _ => {}
            }
            last = pts.last().copied().unwrap_or(last);
        }
    }
    out.finish()
}

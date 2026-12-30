//! Un archivo de texto en modo de lectura: código con colores y números de línea, o Markdown con formato.
//! Lo prepara el proceso lector; sus posiciones se comprueban aquí porque pudo quedar en manos de un
//! archivo malicioso.

use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use iurefficient_ui::theme::{self, blend};
use iurefficient_ui::tokens::Palette;
use iurefficient_ui::{Icon, icons, pick};
use iurefiles_extract::view::{Block, BlockKind, Span, View, ViewKind, class, style};
use iurefiles_store::Marks;

use crate::kinds;

/// Letras de un renglón que se dibujan: un JSON sin saltos es uno solo de medio millón.
const MAX_ROW: usize = 2_000;
/// Lo que se dibuja de un bloque de código dentro de un Markdown.
const MAX_CODE: usize = 40_000;
const MAX_TABLE: usize = 500;

pub struct Doc {
    pub view: Box<View>,
    /// Principio y fin de cada renglón del código.
    lines: Vec<(usize, usize)>,
    /// Letras del renglón más largo.
    widest: usize,
    /// Alto de cada bloque del Markdown con este ancho.
    heights: Vec<Option<f32>>,
    width: f32,
}

impl Doc {
    pub fn new(view: Box<View>) -> Self {
        let (mut lines, mut widest, mut at) = (Vec::new(), 0, 0);
        for l in view.text.split_inclusive('\n') {
            let end = at + l.trim_end_matches('\n').len();
            lines.push((at, end));
            // Una tabulación ocupa cuatro letras.
            widest = widest.max(l.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>());
            at += l.len();
        }
        let heights = vec![None; view.blocks.len()];
        Self { view, lines, widest: widest.min(MAX_ROW), heights, width: 0.0 }
    }

    /// «Rust · 120 líneas · UTF-8».
    pub fn facts(&self) -> String {
        let v = &self.view;
        if v.kind == ViewKind::Binario {
            let what = v.format.as_deref().map(|f| format!(" · {}", format_label(f))).unwrap_or_default();
            return format!("{}{what}", pick("Binary", "Binario"));
        }
        let name = match (v.kind, &v.language) {
            (ViewKind::Markdown, _) => "Markdown",
            (_, Some(l)) => l.as_str(),
            _ => pick("Text", "Texto"),
        };
        let n = self.lines.len();
        let lines = if n == 1 { pick("line", "línea") } else { pick("lines", "líneas") };
        let more = if v.cut { pick("more than ", "más de ") } else { "" };
        format!("{name} · {more}{} {lines} · {}", crate::text::count(n as u64), v.encoding)
    }

    /// El código por renglones. `go`: la posición a la que hay que saltar.
    pub fn code(&self, ui: &mut Ui, marks: &Marks, go: Option<usize>) {
        let c = theme::colors(ui);
        let font = mono(ui);
        let (row_h, char_w) = ui.fonts_mut(|f| (f.row_height(&font) + 1.0, f.glyph_width(&font, '0')));
        let digits = self.lines.len().max(100).to_string().len();
        let gutter = digits as f32 * char_w + 18.0;
        let mut area = egui::ScrollArea::both().auto_shrink([false, false]).id_salt("codigo");
        if let Some(at) = go {
            let line = self.lines.partition_point(|l| l.1 < at);
            area = area.vertical_scroll_offset((line as f32 * row_h - ui.available_height() / 3.0).max(0.0));
        }
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        area.show_rows(ui, row_h, self.lines.len(), |ui, range| {
            let full = gutter + (self.widest as f32 + 2.0) * char_w;
            ui.set_min_width(full.max(ui.available_width()));
            let top = ui.max_rect().min;
            for (k, i) in range.clone().enumerate() {
                let Some(&(from, to)) = self.lines.get(i) else { break };
                let line = self.view.text.get(from..to).unwrap_or_default();
                let end = line.char_indices().nth(MAX_ROW).map(|(i, _)| i);
                let mut job = LayoutJob::default();
                let plain = TextFormat::simple(font.clone(), c.text);
                let spans = (self.view.spans.as_slice(), marks);
                styled(&mut job, &self.view.text, from, end.map_or(to, |e| from + e), spans, &c, |k| TextFormat {
                    color: class_color(&c, k),
                    italics: k == class::COMMENT,
                    ..plain.clone()
                });
                if end.is_some() {
                    job.append(" …", 0.0, TextFormat::simple(font.clone(), c.text_muted));
                }
                job.wrap.max_width = f32::INFINITY;
                let at = Rect::from_min_size(pos2(top.x + gutter, top.y + k as f32 * row_h), vec2(full, row_h));
                ui.put_at(at, job);
            }
            ui.allocate_space(vec2(1.0, range.len() as f32 * row_h));
            // Los números se quedan a la vista al desplazarse de lado.
            let left = ui.clip_rect().left();
            let strip = Rect::from_min_max(
                pos2(left, ui.clip_rect().top()),
                pos2(left + gutter - 8.0, ui.clip_rect().bottom()),
            );
            ui.painter().rect_filled(strip, 0.0, ui.visuals().panel_fill);
            ui.painter().vline(strip.right(), strip.y_range(), Stroke::new(1.0, c.separator));
            for (k, i) in range.enumerate() {
                let at = pos2(strip.right() - 6.0, top.y + k as f32 * row_h);
                ui.painter().text(at, Align2::RIGHT_TOP, i + 1, font.clone(), c.text_muted);
            }
        });
    }

    pub fn markdown(&mut self, ui: &mut Ui) {
        let c = theme::colors(ui);
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("formato").show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            // Deja aire junto a la barra de desplazamiento.
            let width = (ui.available_width() - 8.0).max(80.0);
            if self.width != width {
                self.width = width;
                self.heights.fill(None);
            }
            for (i, b) in self.view.blocks.iter().enumerate() {
                let top = ui.cursor().min;
                if let Some(Some(h)) = self.heights.get(i).copied()
                    && !ui.is_rect_visible(Rect::from_min_size(top, vec2(width, h)))
                {
                    ui.allocate_space(vec2(width, h));
                    continue;
                }
                let next = self.view.blocks.get(i + 1);
                let r = ui.push_id(i, |ui| {
                    ui.set_width(width);
                    block(ui, b, next, i == 0, &c);
                });
                if let Some(h) = self.heights.get_mut(i) {
                    *h = Some(r.response.rect.height());
                }
            }
            if self.view.cut {
                ui.add_space(8.0);
                ui.label(RichText::new(only_first()).color(c.text_muted).italics());
            }
        });
    }

    /// El aviso de un binario, en lugar de su contenido.
    pub fn binary(&self, ui: &mut Ui) {
        let c = theme::colors(ui);
        ui.vertical_centered(|ui| {
            ui.add_space(48.0);
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
            icons::paint(ui.painter(), r, Icon::Attachment, c.text_muted, c.accent);
            ui.add_space(12.0);
            ui.label(RichText::new(pick("Binary file", "Archivo binario")).font(theme::semibold_font(ui.ctx(), 15.0)));
            if let Some(f) = &self.view.format {
                ui.label(RichText::new(format_label(f)).color(c.text_muted));
            }
            ui.add_space(4.0);
            let why = pick("It has no text to show.", "No contiene texto que mostrar.");
            ui.label(RichText::new(why).color(c.text_muted));
        });
    }
}

pub fn only_first() -> &'static str {
    pick("Only the first part is shown.", "Solo se muestra la primera parte.")
}

fn format_label(f: &str) -> &'static str {
    match f {
        "elf" => pick("Linux program or library", "Programa o biblioteca de Linux"),
        "exe" => pick("Windows program or library", "Programa o biblioteca de Windows"),
        "macho" => pick("macOS program or library", "Programa o biblioteca de macOS"),
        "sqlite" => pick("SQLite database", "Base de datos SQLite"),
        "zip" => pick("ZIP container", "Contenedor ZIP"),
        "comprimido" => pick("Compressed file", "Archivo comprimido"),
        "pdf" => "PDF",
        "imagen" => pick("Image", "Imagen"),
        "office" => pick("Old Office document", "Documento antiguo de Office"),
        "wasm" => "WebAssembly",
        "letra" => pick("Font", "Tipo de letra"),
        "audio" => "Audio",
        _ => pick("Unknown format", "Formato desconocido"),
    }
}

fn mono(ui: &Ui) -> FontId {
    FontId::monospace(theme::density(ui.ctx()).body_size() * 0.92)
}

/// Colores por clase: los del tema, acercados al texto para que se lean sobre cualquier fondo.
fn class_color(c: &Palette, k: u8) -> Color32 {
    let hue = |light: Color32, dark: Color32| if c.dark { dark } else { light };
    match k {
        class::COMMENT => c.text_muted,
        class::STRING => hue(Color32::from_rgb(0x1a, 0x7f, 0x37), Color32::from_rgb(0x9e, 0xce, 0x8a)),
        class::NUMBER => hue(Color32::from_rgb(0xa8, 0x4b, 0x00), Color32::from_rgb(0xf0, 0xa8, 0x6c)),
        class::KEYWORD => hue(Color32::from_rgb(0x8a, 0x2f, 0xb8), Color32::from_rgb(0xcf, 0x9f, 0xf0)),
        class::FUNCTION => hue(Color32::from_rgb(0x0b, 0x5c, 0xb8), Color32::from_rgb(0x82, 0xb8, 0xff)),
        class::TYPE => hue(Color32::from_rgb(0x0a, 0x72, 0x80), Color32::from_rgb(0x7c, 0xd3, 0xdc)),
        _ => c.text,
    }
}

/// Agrega `text[from..to]` con el formato de cada trozo y el fondo de lo buscado.
fn styled(
    job: &mut LayoutJob,
    text: &str,
    from: usize,
    to: usize,
    (spans, marks): (&[Span], &Marks),
    c: &Palette,
    format: impl Fn(u8) -> TextFormat,
) {
    let first = spans.partition_point(|s| (s.1 as usize) <= from);
    let here = spans.get(first..).unwrap_or_default().iter().take_while(|s| (s.0 as usize) < to);
    let hits: Vec<_> = marks.iter().filter(|m| m.start < to && m.end > from).collect();
    let mut cuts = vec![from, to];
    let clamp = |i: usize| i.clamp(from, to);
    let mut kinds = Vec::new();
    for s in here {
        let (a, b) = (clamp(s.0 as usize), clamp(s.1 as usize));
        cuts.extend([a, b]);
        kinds.push((a, b, s.2));
    }
    cuts.extend(hits.iter().flat_map(|m| [clamp(m.start), clamp(m.end)]));
    cuts.sort_unstable();
    cuts.dedup();
    cuts.retain(|i| text.is_char_boundary(*i));
    let mut k = kinds.iter().peekable();
    for w in cuts.windows(2) {
        let (Some(a), Some(b)) = (w.first().copied(), w.last().copied()) else { continue };
        while k.next_if(|s| s.1 <= a).is_some() {}
        let kind = k.peek().filter(|s| s.0 <= a).map_or(0, |s| s.2);
        let mut f = format(kind);
        if hits.iter().any(|m| m.start <= a && b <= m.end) {
            f.background = kinds::mark(c);
        }
        job.append(text.get(a..b).unwrap_or_default(), 0.0, f);
    }
}

trait PutAt {
    fn put_at(&mut self, at: Rect, job: LayoutJob);
}

impl PutAt for Ui {
    /// Un renglón que se puede seleccionar y copiar, en un lugar fijo.
    fn put_at(&mut self, at: Rect, job: LayoutJob) {
        let mut ui = self.new_child(egui::UiBuilder::new().max_rect(at));
        ui.add(egui::Label::new(job).selectable(true).extend());
    }
}

fn prose(ui: &Ui, text: &str, spans: &[Span], size: f32, heading: bool, c: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let body = theme::body_font(ui.ctx());
    let (plain, bold) = (FontId::new(size, body.family), theme::semibold_font(ui.ctx(), size));
    styled(&mut job, text, 0, text.len(), (spans, &Marks::new()), c, |k| {
        let on = |s| k & s != 0;
        let font = if on(style::CODE) {
            FontId::monospace(size * 0.9)
        } else if heading || on(style::BOLD) {
            bold.clone()
        } else {
            plain.clone()
        };
        let ink = if on(style::LINK) { c.accent } else { c.text };
        TextFormat {
            italics: on(style::ITALIC),
            background: if on(style::CODE) { blend(c.surface, c.hover) } else { Color32::TRANSPARENT },
            strikethrough: if on(style::STRIKE) { Stroke::new(1.0, ink) } else { Stroke::NONE },
            line_height: Some(size * if heading { 1.25 } else { 1.5 }),
            ..TextFormat::simple(font, ink)
        }
    });
    job
}

fn block(ui: &mut Ui, b: &Block, next: Option<&Block>, first: bool, c: &Palette) {
    let size = theme::density(ui.ctx()).body_size() + 0.5;
    let width = ui.available_width();
    let start = ui.cursor().min;
    if let BlockKind::Titulo(n) = b.kind
        && !first
    {
        ui.add_space(if n <= 2 { 14.0 } else { 8.0 });
    }
    let indent = 20.0 * f32::from(b.depth) + if b.quote { 14.0 } else { 0.0 };
    ui.horizontal_top(|ui| {
        ui.add_space(indent);
        ui.vertical(|ui| {
            ui.set_width((width - indent).max(60.0));
            match b.kind {
                BlockKind::Titulo(n) => {
                    let k = match n {
                        1 => 1.65,
                        2 => 1.35,
                        3 => 1.15,
                        _ => 1.0,
                    };
                    ui.add(egui::Label::new(prose(ui, &b.text, &b.spans, size * k, true, c)).wrap());
                    if n <= 2 {
                        ui.add_space(4.0);
                        rule(ui, c);
                    }
                }
                BlockKind::Parrafo => {
                    if !b.mark.is_empty() {
                        let at = ui.cursor().min + vec2(-6.0, size * 0.12);
                        let ink = if b.mark == "•" { c.accent } else { c.text_muted };
                        ui.painter().text(at, Align2::RIGHT_TOP, &b.mark, FontId::proportional(size), ink);
                    }
                    ui.add(egui::Label::new(prose(ui, &b.text, &b.spans, size, false, c)).wrap());
                }
                BlockKind::Codigo => code_block(ui, b, c),
                BlockKind::Regla => {
                    ui.add_space(6.0);
                    rule(ui, c);
                }
                BlockKind::Tabla(cols) => table(ui, b, usize::from(cols.max(1)), size, c),
            }
        });
    });
    // Los puntos de una misma lista van juntos.
    let tight = b.depth > 0 && next.is_some_and(|n| n.depth > 0);
    ui.add_space(if tight { 3.0 } else { 10.0 });
    if b.quote {
        let end = ui.cursor().min.y - if next.is_some_and(|n| n.quote) { 0.0 } else { 10.0 };
        let bar = Rect::from_min_max(start, pos2(start.x + 3.0, end));
        ui.painter().rect_filled(bar, 1.5, blend(c.surface, c.accent.gamma_multiply(0.6)));
    }
}

fn rule(ui: &mut Ui, c: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, c.separator);
}

fn code_block(ui: &mut Ui, b: &Block, c: &Palette) {
    let font = mono(ui);
    let end = b.text.char_indices().nth(MAX_CODE).map_or(b.text.len(), |(i, _)| i);
    let mut job = LayoutJob::default();
    styled(&mut job, &b.text, 0, end, (&b.spans, &Marks::new()), c, |k| TextFormat {
        italics: k == class::COMMENT,
        ..TextFormat::simple(font.clone(), class_color(c, k))
    });
    if end < b.text.len() {
        job.append("\n…", 0.0, TextFormat::simple(font.clone(), c.text_muted));
    }
    let fill = blend(c.surface, c.hover);
    egui::Frame::new().fill(fill).corner_radius(6.0).inner_margin(10.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
            ui.add(egui::Label::new(job).selectable(true).extend());
        });
    });
}

fn table(ui: &mut Ui, b: &Block, cols: usize, size: f32, c: &Palette) {
    let max = (ui.available_width() / cols.min(3) as f32).max(120.0);
    egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
        let x = ui.max_rect().x_range();
        let grid = egui::Grid::new("tabla").min_col_width(40.0).spacing(vec2(18.0, 8.0));
        let r = grid.show(ui, |ui| {
            for (i, row) in b.cells.chunks(cols).take(MAX_TABLE).enumerate() {
                for (text, spans) in row {
                    let mut job = prose(ui, text, spans, size * 0.95, i == 0, c);
                    job.wrap.max_width = max;
                    let galley = ui.painter().layout_job(job);
                    ui.add(egui::Label::new(galley).selectable(true));
                }
                ui.end_row();
                // La raya va a la mitad del espacio entre renglones.
                let y = ui.cursor().top() - 4.0;
                let ink = if i == 0 { c.text_muted } else { c.separator };
                ui.painter().hline(x, y, Stroke::new(1.0, ink));
            }
        });
        let _ = r;
        if b.cells.len() > cols * MAX_TABLE {
            ui.label(RichText::new("…").color(c.text_muted));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trozos_y_marcas() {
        let c = iurefficient_ui::tokens::LIGHT;
        let mut job = LayoutJob::default();
        let text = "let ñ = 1;\nfin";
        // Uno cae a mitad de la «ñ» y otro se sale: se ignoran sin fallar.
        let spans = [(0, 3, class::KEYWORD), (5, 6, class::STRING), (9, 10, class::NUMBER), (90, 99, 1)];
        styled(&mut job, text, 0, 11, (&spans, &std::iter::once(4..7).collect()), &c, |k| {
            TextFormat::simple(FontId::monospace(12.0), class_color(&c, k))
        });
        assert_eq!(job.text, "let ñ = 1;");
        let hit = job.sections.iter().find(|s| s.format.background == kinds::mark(&c)).map(|s| s.byte_range.clone());
        assert!(hit.is_some_and(|r| r.start.0 <= 4), "{:?}", job.sections);
    }

    #[test]
    fn renglones() {
        let d = Doc::new(Box::new(View { text: "a\n\tbb\n".into(), encoding: "UTF-8".into(), ..View::default() }));
        assert_eq!((d.lines.as_slice(), d.widest), (&[(0, 1), (2, 5)][..], 7));
        iurefficient_ui::lang::set_lang(iurefficient_ui::Lang::Es);
        assert_eq!(d.facts(), "Texto · 2 líneas · UTF-8");
    }
}

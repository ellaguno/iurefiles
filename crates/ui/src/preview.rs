//! Panel de la derecha: la página o imagen, los datos del archivo y su texto con lo buscado resaltado.

use std::time::{Duration, Instant};

use egui::{Context, RichText, TextureHandle, Ui, vec2};
use iurefficient_ui::{Icon, icons, pick, segmented, theme};
use iurefiles_engine::{Ask, Image, Row, Want, can_preview};
use iurefiles_model::Status;
use iurefiles_store::Marks;

use crate::app::Core;
use crate::commands::Cmd;
use crate::thumbs::texture;
use crate::{kinds, text};

/// Al recorrer la lista con las flechas no se pide la vista de cada archivo.
const SETTLE: Duration = Duration::from_millis(120);
const BLOCK: usize = 2000;

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Page,
    Text,
}

struct Body {
    text: String,
    /// Principio de cada bloque: dibujar un texto enorme de una sola vez detendría la ventana.
    blocks: Vec<usize>,
    body: String,
    marks: Marks,
    cut: bool,
}

#[derive(Default)]
pub struct Preview {
    /// Archivo a la vista y su fecha.
    file: Option<(u64, i64)>,
    since: Option<Instant>,
    page: usize,
    pages: usize,
    /// Página y tamaño pedidos.
    asked: Option<(usize, u32)>,
    shown: Option<(usize, TextureHandle)>,
    error: bool,
    tab: Tab,
    asked_body: Option<String>,
    body: Option<Body>,
    /// Coincidencia a la que se saltó, y si falta desplazarse hasta ella.
    mark: usize,
    jump: bool,
}

impl Preview {
    pub fn image(&mut self, ctx: &Context, id: u64, page: usize, px: u32, image: Result<Option<Image>, String>) {
        if self.file.is_none_or(|f| f.0 != id) || self.asked != Some((page, px)) {
            return;
        }
        match image {
            Ok(Some(i)) => {
                self.pages = i.pages;
                self.shown = Some((page, texture(ctx, "vista", &i)));
                self.error = false;
            }
            Ok(None) => self.asked = None,
            Err(_) => self.error = true,
        }
    }

    pub fn body(&mut self, text: &str, id: u64, body: String, marks: Marks, cut: bool) {
        if self.file.is_none_or(|f| f.0 != id) || self.asked_body.as_deref() != Some(text) {
            return;
        }
        (self.mark, self.jump) = (0, !marks.is_empty());
        self.body = Some(Body { text: text.into(), blocks: blocks(&body, &marks), body, marks, cut });
    }

    /// Dibuja el panel. Devuelve el comando que pidió el usuario.
    pub fn show(&mut self, ui: &mut Ui, row: &Row, query: &str, core: &Core) -> Option<Cmd> {
        let file = (row.rec.id, row.rec.mtime);
        if self.file != Some(file) {
            *self = Self { file: Some(file), since: Some(Instant::now()), tab: self.tab, ..Self::default() };
        }
        let settled = self.since.is_none_or(|t| t.elapsed() >= SETTLE);
        if !settled {
            ui.ctx().request_repaint_after(SETTLE);
        }
        let cmd = self.header(ui, row);
        let (page, body) = (can_preview(&row.rec), row.rec.status == Status::Leido);
        if page && body {
            let mut i = usize::from(self.tab == Tab::Text);
            if segmented(ui, &mut i, &[(0, pick("Page", "Página")), (1, pick("Text", "Texto"))]).changed() {
                self.tab = if i == 1 { Tab::Text } else { Tab::Page };
            }
            ui.add_space(4.0);
        }
        if page && (!body || self.tab == Tab::Page) {
            self.page_ui(ui, row, core, settled);
        } else if body {
            self.text_ui(ui, row, query, core, settled);
        }
        cmd
    }

    fn header(&self, ui: &mut Ui, row: &Row) -> Option<Cmd> {
        let c = theme::colors(ui);
        let mut cmd = None;
        let name = row.path.rsplit(['/', '\\']).next().unwrap_or(&row.path);
        ui.add(egui::Label::new(RichText::new(name).font(theme::semibold_font(ui.ctx(), 15.0))).wrap());
        let facts = format!(
            "{} · {} · {}",
            text::kind_label(row.rec.kind),
            text::size(row.rec.size),
            text::full_date(row.rec.mtime)
        );
        ui.label(RichText::new(facts).font(theme::small_font(ui.ctx())).color(c.text_muted));
        let path = RichText::new(text::short_path(&row.path)).font(theme::small_font(ui.ctx())).color(c.text_muted);
        ui.add(egui::Label::new(path).wrap().selectable(true));
        if let Some(why) = text::why_no_text(&row.rec) {
            ui.label(RichText::new(why).font(theme::small_font(ui.ctx())).color(c.text_muted).italics());
        }
        ui.horizontal(|ui| {
            if ui.button(Cmd::Open.label()).clicked() {
                cmd = Some(Cmd::Open);
            }
            for x in [Cmd::Reveal, Cmd::CopyPath] {
                if icons::icon_button(ui, x.icon(), x.label(), true).clicked() {
                    cmd = Some(x);
                }
            }
        });
        ui.add_space(6.0);
        cmd
    }

    fn page_ui(&mut self, ui: &mut Ui, row: &Row, core: &Core, settled: bool) {
        if self.pages > 1 {
            ui.horizontal(|ui| {
                if icons::icon_button(ui, Icon::ChevronLeft, pick("Previous page", "Página anterior"), self.page > 0)
                    .clicked()
                {
                    self.page -= 1;
                }
                ui.label(format!("{} {} {}", self.page + 1, pick("of", "de"), self.pages));
                let more = self.page + 1 < self.pages;
                if icons::icon_button(ui, Icon::ChevronRight, pick("Next page", "Página siguiente"), more).clicked() {
                    self.page += 1;
                }
            });
        }
        let width = ui.available_width();
        // Por escalones, para no volver a dibujar la página con cada movimiento del divisor.
        let px = (((width * ui.ctx().pixels_per_point() / 256.0).ceil() as u32) * 256).clamp(512, 2048);
        let want = (self.page, px);
        if settled && self.asked != Some(want) {
            self.asked = Some(want);
            self.error = false;
            core.previews.ask(&row.path, &row.rec, Want::Page { page: self.page, px });
        }
        if self.error {
            ui.label(pick("It could not be drawn here.", "No se pudo dibujar aquí."));
            return;
        }
        match &self.shown {
            Some((page, t)) => {
                let same = *page == self.page;
                egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(("pagina", self.page)).show(
                    ui,
                    |ui| {
                        let s = t.size_vec2() / ui.ctx().pixels_per_point();
                        let k = (ui.available_width() / s.x).min(1.0);
                        let tint = if same { egui::Color32::WHITE } else { egui::Color32::from_white_alpha(120) };
                        ui.vertical_centered(|ui| {
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(t.id(), s * k)).tint(tint))
                        });
                    },
                );
            }
            None => {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    ui.add(egui::Spinner::new());
                });
            }
        }
    }

    fn text_ui(&mut self, ui: &mut Ui, row: &Row, query: &str, core: &Core, settled: bool) {
        if settled && self.asked_body.as_deref() != Some(query) {
            self.asked_body = Some(query.into());
            core.finder.ask(Ask::Body { text: query.into(), id: row.rec.id });
        }
        let Some(b) = &self.body else {
            return;
        };
        let c = theme::colors(ui);
        let n = b.marks.len();
        let mut go = 0isize;
        if n > 0 && !b.text.trim().is_empty() {
            ui.horizontal(|ui| {
                ui.label(format!("{} {} {n}", self.mark + 1, pick("of", "de")));
                if icons::icon_button(ui, Icon::ChevronUp, pick("Previous match", "Coincidencia anterior"), n > 1)
                    .clicked()
                {
                    go = -1;
                }
                if icons::icon_button(ui, Icon::ChevronDown, pick("Next match", "Coincidencia siguiente"), n > 1)
                    .clicked()
                {
                    go = 1;
                }
            });
        }
        if go != 0 {
            self.mark = (self.mark + n).saturating_add_signed(go) % n;
            self.jump = true;
        }
        let at = b.marks.get(self.mark).map(|m| m.start).filter(|_| self.jump);
        let d = theme::density(ui.ctx());
        let (font, strong) = (theme::body_font(ui.ctx()), theme::semibold_font(ui.ctx(), d.body_size()));
        let mut jumped = false;
        let id = (row.rec.id, "texto");
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(id).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let width = ui.available_width();
            for (i, from) in b.blocks.iter().enumerate() {
                let to = b.blocks.get(i + 1).copied().unwrap_or(b.body.len());
                let key = ui.scope_id().with(("alto", i, width.to_bits(), b.body.len()));
                let here = at.is_some_and(|a| a >= *from && a < to);
                // El alto se recuerda para no acomodar los bloques que no se ven.
                let known: Option<f32> = ui.data(|d| d.get_temp(key));
                let top = ui.cursor().min;
                if let Some(h) = known {
                    let r = egui::Rect::from_min_size(top, vec2(width, h));
                    if !here && !ui.is_rect_visible(r) {
                        ui.allocate_space(vec2(width, h));
                        continue;
                    }
                }
                let marks: Marks = b
                    .marks
                    .iter()
                    .skip_while(|m| m.start < *from)
                    .take_while(|m| m.start < to)
                    .map(|m| m.start - from..m.end - from)
                    .collect();
                let piece = b.body.get(*from..to).unwrap_or_default();
                let mut job =
                    text::highlighted(piece.trim_end_matches('\n'), &marks, &font, &strong, c.text, kinds::mark(&c));
                job.wrap.max_width = width;
                let galley = ui.painter().layout_job(job);
                let h = galley.size().y;
                ui.data_mut(|d| d.insert_temp(key, h));
                if let Some(a) = at.filter(|_| here) {
                    let chars = piece.get(..a - from).map_or(0, |s| s.chars().count());
                    let cur = galley.pos_from_cursor(egui::text::CCursor::new(chars));
                    ui.scroll_to_rect(cur.translate(top.to_vec2()), Some(egui::Align::Center));
                    jumped = true;
                }
                ui.add(egui::Label::new(galley).selectable(true));
            }
            if b.cut {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(pick("Only the first part is shown.", "Solo se muestra la primera parte."))
                        .color(c.text_muted)
                        .italics(),
                );
            }
        });
        if jumped {
            self.jump = false;
        }
    }
}

/// Dónde empieza cada bloque: en un salto de línea o, si no lo hay, en un espacio; nunca dentro de
/// una coincidencia.
fn blocks(body: &str, marks: &Marks) -> Vec<usize> {
    let mut out = vec![0];
    let (mut from, mut space) = (0, None);
    let mut marks = marks.iter().peekable();
    for (i, ch) in body.char_indices() {
        while marks.peek().is_some_and(|m| m.end <= i) {
            marks.next();
        }
        if !ch.is_whitespace() || marks.peek().is_some_and(|m| m.start <= i) {
            continue;
        }
        let end = i + ch.len_utf8();
        if ch == '\n' && end - from >= BLOCK || end - from >= BLOCK * 2 {
            space = Some(end);
        }
        if let Some(s) = space.take()
            && s < body.len()
        {
            out.push(s);
            from = s;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bloques() {
        assert_eq!(blocks("", &vec![]), [0]);
        assert_eq!(blocks("corto\ny ya", &vec![]), [0]);
        let lines = "una línea más\n".repeat(1000);
        let b = blocks(&lines, &vec![]);
        assert!(b.len() > 5 && b.iter().all(|i| *i == 0 || lines[..*i].ends_with('\n')));
        // Sin saltos corta en espacios; una frase marcada queda entera.
        let long = "ñu ".repeat(3000);
        let b = blocks(&long, &std::iter::once(3990..4030).collect());
        assert!(b.len() > 1 && b.iter().all(|i| !(3990 < *i && *i < 4030)), "{b:?}");
    }
}

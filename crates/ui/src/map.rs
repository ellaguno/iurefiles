//! El mapa de tamaños: cada archivo es un rectángulo tan grande como lo que ocupa, del color de su
//! tipo y dentro de su carpeta. Sale del índice, así que solo cuenta las carpetas indexadas.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::{Color32, Context, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use iurefficient_ui::tokens::Palette;
use iurefficient_ui::{EmptyState, Icon, pick, segmented, theme};
use iurefiles_engine::{Map, Node, Row, Status};
use iurefiles_model::Kind;
use iurefiles_store::Search;

use crate::app::Main;
use crate::commands::Cmd;
use crate::{kinds, text};

/// Mientras se indexa, el mapa no se rehace más seguido que esto.
const REFRESH: Duration = Duration::from_secs(5);
/// Alto del título de una carpeta.
const HEAD: f32 = 17.0;
/// Lo que mide menos que esto ya no se divide.
const SMALL: f32 = 26.0;
const MAX_CELLS: usize = 6_000;

struct Cell {
    rect: Rect,
    name: String,
    path: String,
    size: u64,
    files: u64,
    kind: Kind,
    /// Si es un archivo.
    row: Option<Row>,
    /// El título de una carpeta que se ve por dentro.
    head: bool,
    rest: bool,
}

#[derive(Default)]
pub struct MapView {
    asked: Option<(Search, bool, u64, Instant)>,
    coming: Option<Receiver<Result<Map, String>>>,
    map: Option<Map>,
    pub error: Option<String>,
    /// Los rectángulos para un tamaño de la ventana.
    cells: Vec<Cell>,
    laid: Option<Rect>,
    pub picked: Option<Row>,
}

impl MapView {
    /// Archivos y bytes en el mapa.
    pub fn total(&self) -> Option<(u64, u64)> {
        self.map.as_ref().map(|m| (m.root.files, m.root.size))
    }
}

impl Main {
    /// Pide el mapa si cambió lo que se quiere ver, o el índice.
    pub(crate) fn ask_map(&mut self, want: Search, status: &Status, ctx: &Context) {
        let m = &mut self.map;
        if let Some(rx) = &m.coming {
            match rx.try_recv() {
                Ok(r) => {
                    m.coming = None;
                    m.laid = None;
                    match r {
                        Ok(map) => (m.map, m.error) = (Some(map), None),
                        Err(e) => m.error = Some(e),
                    }
                }
                Err(TryRecvError::Disconnected) => m.coming = None,
                Err(TryRecvError::Empty) => return,
            }
        }
        let by_kind = self.prefs.map_by_kind;
        let generation = status.generation.wrapping_add(self.core.store.org().rev());
        if let Some((s, k, seen, at)) = &m.asked
            && *s == want
            && *k == by_kind
        {
            if *seen == generation {
                return;
            }
            let left = REFRESH.saturating_sub(at.elapsed());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
                return;
            }
        } else {
            m.picked = None;
        }
        m.asked = Some((want.clone(), by_kind, generation, Instant::now()));
        let ctx = ctx.clone();
        let wake = Arc::new(move || ctx.request_repaint());
        m.coming = Some(iurefiles_engine::map(Arc::clone(&self.core.store), want, by_kind, wake));
    }

    pub(crate) fn map_ui(&mut self, ui: &mut Ui) {
        let c = theme::colors(ui);
        let Some(map) = self.map.map.take() else {
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                ui.add(egui::Spinner::new());
            });
            return;
        };
        egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| self.legend(ui, &map, &c));
        if map.root.size == 0 {
            self.map.map = Some(map);
            let title = pick("Nothing to draw here", "No hay nada que dibujar aquí");
            let body = pick("The map only counts indexed folders.", "El mapa solo cuenta las carpetas indexadas.");
            let mut e = EmptyState::new(Icon::Board, title).body(body);
            if self.under.is_some() {
                e = e.action(Cmd::IndexHere.label());
            }
            if e.show(ui) {
                self.run(&ui.ctx().clone(), Cmd::IndexHere);
            }
            return;
        }
        let area = ui.available_rect_before_wrap().shrink2(vec2(8.0, 0.0));
        let area = area.with_max_y(area.bottom() - 8.0);
        if self.map.laid != Some(area) {
            self.map.cells.clear();
            lay(&map.root, area, true, &mut self.map.cells);
            self.map.laid = Some(area);
            // Lo elegido pudo irse a la papelera o cambiar de nombre.
            let cells = &self.map.cells;
            self.map.picked.take_if(|p| !cells.iter().any(|c| c.row.as_ref().is_some_and(|r| r.path == p.path)));
        }
        let r = ui.interact(area, ui.scope_id().with("mapa"), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, pick("Size map", "Mapa de tamaños")));
        let picked = self.map.picked.as_ref().map(|p| p.path.as_str());
        let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        for cell in &self.map.cells {
            draw(ui, &p, cell, picked.is_some_and(|p| !cell.head && p == cell.path), &c);
        }
        let mouse = ui.ctx().pointer_interact_pos().filter(|_| r.hovered() || r.clicked() || r.secondary_clicked());
        // El de más adentro se dibujó al final.
        let at = mouse.and_then(|m| self.map.cells.iter().rev().find(|c| c.rect.contains(m)));
        let (mut go, mut open) = (None, false);
        if let Some(cell) = at {
            p.rect_stroke(cell.rect, 2.0, Stroke::new(2.0, c.text), egui::StrokeKind::Inside);
            if r.clicked() || r.secondary_clicked() {
                self.map.picked.clone_from(&cell.row);
                // Una carpeta se abre con un clic: no hay nada más que hacer con ella.
                if r.clicked() && cell.row.is_none() && !cell.path.is_empty() {
                    go = Some(PathBuf::from(&cell.path));
                }
            }
            open = r.double_clicked() && cell.row.is_some();
            let total = map.root.size;
            r.clone().on_hover_ui_at_pointer(|ui| tip(ui, cell, total, &c));
        }
        self.map.map = Some(map);
        self.after(ui, open, Some(r));
        if go.is_some() {
            self.go(go);
        }
    }

    /// Qué color es cada tipo y cuánto ocupa. Con un clic, solo ese tipo.
    fn legend(&mut self, ui: &mut Ui, map: &Map, c: &Palette) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            let mut i = usize::from(self.prefs.map_by_kind);
            let ways = [(0, pick("By folder", "Por carpeta")), (1, pick("By type", "Por tipo"))];
            if segmented(ui, &mut i, &ways).changed() {
                self.prefs.map_by_kind = i == 1;
            }
            ui.add_space(6.0);
            let total: u64 = map.kinds.values().map(|k| k.0).sum();
            let all = format!("{} {}", pick("All", "Todos"), text::size(total));
            if ui.selectable_label(self.kind.is_none(), all).clicked() {
                self.kind = None;
            }
            let mut kinds: Vec<_> = map.kinds.iter().filter(|(_, v)| v.0 > 0).collect();
            kinds.sort_by_key(|(_, v)| std::cmp::Reverse(v.0));
            for (k, (size, files)) in kinds {
                let id = egui::IdSalt::new(("color", k.id()));
                let label = format!("{} {}", text::kind_label(*k), text::size(*size));
                let on = self.kind == Some(*k);
                let out = egui::Button::new((egui::Atom::custom(id, vec2(12.0, 12.0)), label.as_str()))
                    .selected(on)
                    .frame_when_inactive(on)
                    .atom_ui(ui);
                if let Some(r) = out.rect(id) {
                    ui.painter().rect_filled(r, 3.0, color(*k, c));
                }
                let share = percent(*size, total);
                if out.response.on_hover_text(format!("{} · {share}", text::files(*files))).clicked() {
                    self.kind = (!on).then_some(*k);
                }
            }
        });
    }
}

fn percent(part: u64, total: u64) -> String {
    let p = part as f64 * 100.0 / total.max(1) as f64;
    if p > 0.0 && p < 0.1 { "< 0.1 %".into() } else { format!("{p:.1} %") }
}

fn tip(ui: &mut Ui, cell: &Cell, total: u64, c: &Palette) {
    ui.set_max_width(380.0);
    let small = theme::small_font(ui.ctx());
    let muted = |t: String| egui::Label::new(RichText::new(t).font(small.clone()).color(c.text_muted)).wrap();
    let name = name_of(cell);
    ui.add(egui::Label::new(RichText::new(name).font(theme::semibold_font(ui.ctx(), 13.0))).wrap());
    ui.label(format!("{} · {}", text::size(cell.size), percent(cell.size, total)));
    let what = match &cell.row {
        Some(r) => text::file_label(&r.rec),
        None => text::files(cell.files),
    };
    ui.add(muted(what));
    if !cell.path.is_empty() {
        ui.add(muted(text::short_path(&cell.path)));
    }
    if cell.row.is_none() && !cell.path.is_empty() {
        ui.add(muted(pick("Click to go in", "Clic para entrar").into()));
    }
}

fn name_of(cell: &Cell) -> String {
    if cell.rest {
        return format!("{} {}", text::count(cell.files), pick("small files", "archivos pequeños"));
    }
    if cell.name.is_empty() { text::kind_label(cell.kind).into() } else { cell.name.clone() }
}

fn draw(ui: &Ui, p: &egui::Painter, cell: &Cell, picked: bool, c: &Palette) {
    let font = theme::small_font(ui.ctx());
    let write = |at: Rect, s: &str, ink: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(s.into(), font.clone(), ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width(at.width());
        let g = p.layout_job(job);
        p.galley(pos2(at.left(), at.center().y - g.size().y / 2.0), g, ink);
    };
    let r = cell.rect;
    if cell.head {
        p.rect_filled(r, 3.0, theme::blend(c.surface, c.hover));
        p.rect_stroke(r, 3.0, Stroke::new(1.0, c.separator), egui::StrokeKind::Inside);
        let at = Rect::from_min_size(r.min + vec2(5.0, 1.0), vec2((r.width() - 10.0).max(0.0), HEAD - 1.0));
        write(at, &format!("{}  {}", name_of(cell), text::size(cell.size)), c.text);
        return;
    }
    let fill = color(cell.kind, c);
    // La orilla deja ver el fondo entre dos archivos del mismo color.
    let inner = if r.width() > 4.0 && r.height() > 4.0 { r.shrink(0.75) } else { r };
    let shade = if cell.rest { fill.gamma_multiply(0.45) } else { fill };
    p.rect_filled(inner, 2.0, shade);
    if picked {
        p.rect_stroke(inner, 2.0, Stroke::new(3.0, c.text), egui::StrokeKind::Inside);
    }
    if r.width() < 44.0 || r.height() < 16.0 {
        return;
    }
    let ink = if cell.rest { c.text } else { over(fill) };
    let line = Rect::from_min_size(r.min + vec2(5.0, 2.0), vec2(r.width() - 10.0, 14.0));
    write(line, &name_of(cell), ink);
    if r.height() > 34.0 {
        write(line.translate(vec2(0.0, 14.0)), &text::size(cell.size), ink);
    }
    let side = (r.width().min(r.height()) * 0.3).min(40.0);
    if side >= 20.0 && r.height() > 60.0 && !cell.rest {
        let at = Rect::from_min_size(r.max - vec2(side + 6.0, side + 6.0), vec2(side, side));
        kinds::paint(p, at, cell.kind, ink.gamma_multiply(0.7), ink.gamma_multiply(0.7));
    }
}

/// Blanco o negro, lo que más contraste.
fn over(fill: Color32) -> Color32 {
    let lin = |v: u8| (f32::from(v) / 255.0).powf(2.2);
    let l = 0.2126 * lin(fill.r()) + 0.7152 * lin(fill.g()) + 0.0722 * lin(fill.b());
    if l > 0.2 { Color32::from_rgb(0x14, 0x16, 0x1b) } else { Color32::WHITE }
}

/// Ocho colores que se distinguen entre sí, también con daltonismo; los documentos comparten uno.
fn color(k: Kind, c: &Palette) -> Color32 {
    let (light, dark) = match k {
        Kind::Video => (0x25_7de0, 0x33_8ced),
        Kind::Imagen => (0xf4_7230, 0xe7_6624),
        Kind::Audio => (0x00_b894, 0x00_a888),
        Kind::Comprimido => (0xf2_a600, 0xd2_8e05),
        Kind::Modelo => (0xee_7fac, 0xe2_4d8b),
        Kind::Documento | Kind::Hoja | Kind::Presentacion | Kind::Texto => (0x00_8a17, 0x0a_ac23),
        Kind::Codigo | Kind::Instalador => (0x6a_4ce2, 0x98_87ef),
        Kind::Pdf => (0xec_4647, 0xeb_6263),
        Kind::Otro => (0x8a_8f98, 0x7d_838d),
    };
    let [_, r, g, b] = u32::to_be_bytes(if c.dark { dark } else { light });
    Color32::from_rgb(r, g, b)
}

/// Reparte `area` entre lo que hay en `n`, y así por dentro.
fn lay(n: &Node, area: Rect, top: bool, out: &mut Vec<Cell>) {
    if out.len() >= MAX_CELLS || area.width() < 1.0 || area.height() < 1.0 {
        return;
    }
    let split = !n.kids.is_empty() && (top || area.width() >= SMALL * 1.6 && area.height() >= SMALL + HEAD);
    if !top {
        out.push(Cell {
            rect: area,
            name: n.name.clone(),
            path: n.path.clone(),
            size: n.size,
            files: n.files,
            kind: n.kind.unwrap_or(Kind::Otro),
            row: n.row(),
            head: split,
            rest: n.rest,
        });
    }
    if !split {
        return;
    }
    let inner = if top { area } else { area.shrink(3.0).with_min_y(area.top() + HEAD) };
    let sizes: Vec<f64> = n.kids.iter().map(|k| k.size as f64).collect();
    for (k, r) in n.kids.iter().zip(squarify(&sizes, inner)) {
        lay(k, r, false, out);
    }
}

/// Un rectángulo para cada tamaño, de mayor a menor, lo más cuadrado que se pueda.
fn squarify(sizes: &[f64], area: Rect) -> Vec<Rect> {
    let total: f64 = sizes.iter().sum();
    let mut out = Vec::with_capacity(sizes.len());
    if total <= 0.0 {
        return out;
    }
    let scale = f64::from(area.width()) * f64::from(area.height()) / total;
    let mut left = area;
    let mut rest = sizes;
    while !rest.is_empty() {
        let side = f64::from(left.width().min(left.height())).max(0.001);
        let (mut n, mut sum, mut best) = (0, 0.0, f64::INFINITY);
        let first = rest.first().copied().unwrap_or(0.0) * scale;
        for s in rest {
            let s = s * scale;
            let t = sum + s;
            // Lo alargado que quedaría el peor de la tira.
            let worst = (side * side * first / (t * t)).max(t * t / (side * side * s.max(1e-9)));
            if n > 0 && worst > best {
                break;
            }
            (n, sum, best) = (n + 1, t, worst);
        }
        let (strip, after) = rest.split_at(n);
        rest = after;
        let thick = (sum / side) as f32;
        let wide = left.width() >= left.height();
        let mut at = 0.0f64;
        for s in strip {
            let long = if sum > 0.0 { side * (s * scale) / sum } else { 0.0 };
            let (a, b) = (at as f32, (at + long) as f32);
            at += long;
            out.push(if wide {
                Rect::from_min_max(left.min + vec2(0.0, a), left.min + vec2(thick, b))
            } else {
                Rect::from_min_max(left.min + vec2(a, 0.0), left.min + vec2(b, thick))
            });
        }
        if wide { left.min.x += thick } else { left.min.y += thick }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_area_es_el_tamano() {
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(600.0, 400.0));
        let sizes = [600.0, 600.0, 400.0, 300.0, 200.0, 200.0, 100.0, 0.0];
        let r = squarify(&sizes, area);
        assert_eq!(r.len(), sizes.len());
        for (s, r) in sizes.iter().zip(&r) {
            let want = s / 2400.0 * 240_000.0;
            assert!((f64::from(r.area()) - want).abs() < 5.0, "{r:?} {want}");
            assert!(area.expand(0.1).contains_rect(*r));
            let k = r.width() / r.height();
            assert!(*s == 0.0 || (0.3..3.4).contains(&k), "{r:?}");
        }
        assert!(squarify(&[], area).is_empty() && squarify(&[0.0], area).is_empty());
    }
}

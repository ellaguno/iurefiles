//! El mapa de tamaños, en mosaico (cada archivo es un rectángulo tan grande como lo que ocupa, dentro
//! de su carpeta) o en capas ([`crate::strata`]). El color es el tipo. Sale del índice, así que solo cuenta las carpetas indexadas.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::emath::RectTransform;
use egui::{Color32, Context, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};
use iurefficient_ui::theme::blend;
use iurefficient_ui::tokens::Palette;
use iurefficient_ui::{EmptyState, Icon, icons, pick, segmented, theme};
use iurefiles_engine::{Map, Node, Row, Status};
use iurefiles_model::Kind;
use iurefiles_store::Search;

use crate::app::Main;
use crate::commands::Cmd;
use crate::strata::{self, Layer};
use crate::{kinds, pane, text, tiles};

/// Mientras se indexa, el mapa no se rehace más seguido que esto.
const REFRESH: Duration = Duration::from_secs(5);
/// Alto del título de una carpeta.
const HEAD: f32 = 20.0;
/// Lo que mide menos que esto ya no se divide.
const SMALL: f32 = 30.0;
const MAX_CELLS: usize = 6_000;

/// Algo que se dibuja y se puede señalar: un archivo, una carpeta o lo que no cabe.
#[derive(Clone)]
pub(crate) struct Cell {
    /// Desde la esquina del mapa.
    pub rect: Rect,
    name: String,
    path: String,
    pub size: u64,
    files: u64,
    idle: u64,
    kind: Kind,
    /// Si es un archivo.
    row: Option<Row>,
    /// Una carpeta que se ve por dentro.
    head: bool,
    rest: bool,
    /// Los archivos que no están en ninguna de las carpetas.
    pub loose: bool,
    /// Ancho libre a su derecha para el nombre, si dentro no cabe.
    pub aside: f32,
}

impl Cell {
    pub fn of(n: &Node, rect: Rect) -> Self {
        Self {
            rect,
            name: n.name.clone(),
            path: n.path.clone(),
            size: n.size,
            files: n.files,
            idle: n.idle,
            kind: n.kind.unwrap_or(Kind::Otro),
            row: n.row(),
            head: false,
            rest: n.rest,
            loose: false,
            aside: 0.0,
        }
    }

    /// Varios juntos, del color del más grande.
    pub fn sum(all: &[&Node], rect: Rect) -> Option<Self> {
        let first = all.first()?;
        let (mut size, mut files, mut idle) = (0, 0, 0);
        for n in all {
            (size, files, idle) = (size + n.size, files + n.files, idle + n.idle);
        }
        let (name, path) = (String::new(), String::new());
        Some(Self { name, path, size, files, idle, row: None, rest: true, ..Self::of(first, rect) })
    }
}

#[derive(Default)]
pub struct MapView {
    asked: Option<(Search, bool, u64, Instant)>,
    coming: Option<Receiver<Result<Map, String>>>,
    map: Option<Map>,
    pub error: Option<String>,
    /// Lo que se dibuja, para un tamaño y una forma de verlo.
    cells: Vec<Cell>,
    layers: Vec<Layer>,
    tall: f32,
    laid: Option<(Vec2, bool)>,
    /// La entrada a una carpeta: desde qué rectángulo y cuándo empezó.
    from: Option<Rect>,
    since: Option<Instant>,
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
                        Ok(map) => {
                            // Al refrescar lo mismo, nada se mueve.
                            if m.map.as_ref().is_none_or(|o| o.search != map.search || o.by_kind != map.by_kind) {
                                m.since = Some(Instant::now());
                            }
                            (m.map, m.error) = (Some(map), None);
                        }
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
        if self.prefs.map_layers {
            egui::ScrollArea::vertical().id_salt("capas").auto_shrink([false, false]).show(ui, |ui| {
                let size = vec2(ui.available_width(), ui.available_height());
                self.canvas(ui, &map, size, &c);
            });
        } else {
            let size = ui.available_size();
            self.canvas(ui, &map, size, &c);
        }
        self.map.map = Some(map);
    }

    fn canvas(&mut self, ui: &mut Ui, map: &Map, size: Vec2, c: &Palette) {
        let layers = self.prefs.map_layers;
        let size = vec2((size.x - 16.0).max(1.0), (size.y - 8.0).max(1.0));
        let m = &mut self.map;
        // El alto de las capas depende de lo que hay, no de la ventana.
        let key = (if layers { vec2(size.x, 0.0) } else { size }, layers);
        if m.laid != Some(key) {
            m.cells.clear();
            m.layers.clear();
            m.tall = size.y;
            if layers {
                (m.layers, m.cells, m.tall) = strata::lay(&map.root, size.x);
            } else {
                lay(&map.root, Rect::from_min_size(Pos2::ZERO, size), true, &mut m.cells);
            }
            m.laid = Some(key);
            // Lo elegido pudo irse a la papelera o cambiar de nombre.
            let cells = &m.cells;
            m.picked.take_if(|p| !cells.iter().any(|c| c.row.as_ref().is_some_and(|r| r.path == p.path)));
        }
        let (full, _) = ui.allocate_exact_size(vec2(size.x + 16.0, m.tall.max(size.y) + 8.0), Sense::hover());
        let area = full.shrink2(vec2(8.0, 0.0)).with_max_y(full.bottom() - 8.0);
        let r = ui.interact(area, ui.scope_id().with("mapa"), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, pick("Size map", "Mapa de tamaños")));
        let p = ui.painter().with_clip_rect(full.intersect(ui.clip_rect()));

        // Al entrar a una carpeta, lo de dentro crece desde donde estaba.
        let long = ui.style().animation_time * 2.2;
        let t = m.since.map_or(1.0, |s| (s.elapsed().as_secs_f32() / long.max(0.001)).min(1.0));
        if t < 1.0 {
            ui.ctx().request_repaint();
        } else {
            (m.since, m.from) = (None, None);
        }
        let ease = 1.0 - (1.0 - t).powi(3);
        let whole = Rect::from_min_size(Pos2::ZERO, area.size());
        let from = m.from.unwrap_or(whole.scale_from_center(0.97)).translate(area.min.to_vec2());
        let now = from.lerp_towards(&area, ease);
        let grow = RectTransform::from_to(whole, now);
        let place = |r: Rect| if t < 1.0 { grow.transform_rect(r) } else { r.translate(area.min.to_vec2()) };

        let mouse = ui.ctx().pointer_interact_pos().filter(|_| r.hovered() || r.clicked() || r.secondary_clicked());
        let inside = |c: &&Cell| mouse.is_some_and(|m| t >= 1.0 && place(c.rect).contains(m));
        // El de más adentro se dibuja al final.
        let at = m.cells.iter().rev().find(inside).or_else(|| m.layers.iter().map(|l| &l.cell).find(inside));

        let small = theme::small_font(ui.ctx());
        let pen = Pen { p: &p, c, font: small, strong: theme::semibold_font(ui.ctx(), 12.5) };
        let seen = |r: Rect| r.intersects(p.clip_rect());
        for (i, l) in m.layers.iter().enumerate().filter(|(_, l)| seen(place(l.cell.rect))) {
            pen.layer(l, i, &place, map.root.size);
        }
        let mut chosen = None;
        for cell in m.cells.iter().filter(|c| seen(place(c.rect))) {
            let r = place(cell.rect);
            if cell.head {
                pen.panel(cell, r)
            } else {
                pen.tile(cell, r, layers)
            }
            if stale(cell, map.root.size) && (cell.head || layers) {
                pen.clock(cell, r);
            }
            if cell.row.is_some() && m.picked.as_ref().is_some_and(|p| p.path == cell.path) {
                chosen = Some((r, cell));
            }
        }
        if let Some(cell) = at {
            let on = place(cell.rect);
            let ink = tiles::shift(color(cell.kind, c), if c.dark { 0.6 } else { -0.35 });
            if !layers || !m.layers.iter().any(|l| std::ptr::eq(&l.cell, cell)) {
                p.rect_stroke(on, radius(on), Stroke::new(1.8, ink), egui::StrokeKind::Inside);
            }
        }
        if let Some((r, cell)) = chosen {
            // Encima de sus vecinos, o el resplandor quedaría tapado.
            tiles::glow(&p, r.shrink(1.0), radius(r), color(cell.kind, c));
            pen.tile(cell, r, layers);
        }

        let (mut go, mut only, mut open) = (None, None, false);
        let card = chosen.map(|(r, cell)| (r, cell.clone()));
        if let Some(cell) = at {
            let on = place(cell.rect);
            if r.clicked() || r.secondary_clicked() {
                // Una carpeta se abre con un clic: no hay nada más que hacer con ella.
                if r.clicked() && cell.row.is_none() {
                    if !cell.path.is_empty() {
                        go = Some((PathBuf::from(&cell.path), on.translate(-area.min.to_vec2())));
                    } else if cell.name.is_empty() && !cell.rest {
                        only = Some(cell.kind);
                    }
                }
                m.picked = cell.row.clone();
            }
            open = r.double_clicked() && cell.row.is_some();
            // De lo elegido ya se ven sus datos en su tarjeta.
            if card.as_ref().is_none_or(|(_, k)| k.path != cell.path || cell.row.is_none()) {
                r.clone().on_hover_ui_at_pointer(|ui| tip(ui, cell, map.root.size, c));
            }
        } else if r.clicked() {
            m.picked = None;
        }
        self.after(ui, open, Some(r));
        if let Some((at, cell)) = card.filter(|(r, _)| t >= 1.0 && seen(*r)) {
            self.card(ui, at, &cell, map.root.size, c);
        }
        if let Some((p, from)) = go {
            self.map.from = Some(from);
            self.go(Some(p));
        }
        if only.is_some() {
            self.kind = only;
        }
    }

    /// Los datos del archivo elegido y lo que se puede hacer con él, a su lado.
    fn card(&mut self, ui: &Ui, at: Rect, cell: &Cell, total: u64, c: &Palette) {
        if self.confirm.is_some() || self.dialog.is_some() || ui.ctx().any_popup_open() {
            return;
        }
        const WIDE: f32 = 304.0;
        let room = ui.clip_rect();
        // A la derecha; si no cabe, a la izquierda; y si tampoco, encima.
        let x = if at.right() + 8.0 + WIDE < room.right() {
            at.right() + 8.0
        } else if at.left() - 8.0 - WIDE > room.left() {
            at.left() - 8.0 - WIDE
        } else {
            (at.right() - WIDE - 12.0).max(room.left() + 4.0)
        };
        let y = at.top().max(room.top()) + 10.0;
        let mut run = None;
        egui::Area::new(egui::Id::unique("mapa-tarjeta"))
            .order(egui::Order::Middle)
            .fixed_pos(pos2(x, y))
            .constrain_to(room)
            .show(ui.ctx(), |ui| {
                let ink = color(cell.kind, c);
                let back = blend(c.surface, ink.gamma_multiply(if c.dark { 0.16 } else { 0.08 }));
                egui::Frame::popup(ui.style())
                    .fill(back)
                    .stroke(Stroke::new(1.0, blend(back, ink.gamma_multiply(0.55))))
                    .corner_radius(9.0)
                    .inner_margin(11.0)
                    .show(ui, |ui| {
                        ui.set_width(WIDE - 24.0);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        facts(ui, cell, total, c);
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                            // Más cortos que en el menú: van sobre el mapa.
                            let all = [
                                (Cmd::Open, Cmd::Open.label()),
                                (Cmd::Reveal, pick("Show in folder", "Ver en su carpeta")),
                                (Cmd::Trash, pick("To the trash", "A la papelera")),
                            ];
                            for (cmd, label) in all {
                                let r = ui.add(egui::Button::new(label).small());
                                if r.on_hover_text(cmd.tip(ui.ctx())).clicked() {
                                    run = Some(cmd);
                                }
                            }
                        });
                    });
            });
        if let Some(cmd) = run {
            self.run(&ui.ctx().clone(), cmd);
        }
    }

    /// Cuánto ocupa todo, repartido por tipo. Con un clic, solo ese tipo.
    fn legend(&mut self, ui: &mut Ui, map: &Map, c: &Palette) {
        let mut kinds: Vec<_> = map.kinds.iter().filter(|(_, v)| v.0 > 0).map(|(k, v)| (*k, v.0, v.1)).collect();
        kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
        let total: u64 = kinds.iter().map(|k| k.1).sum();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            // Los que comparten color van seguidos, o parecerían partes sueltas.
            let mut parts: Vec<(f64, Color32, Vec<Kind>)> = Vec::new();
            for (k, size, _) in &kinds {
                let ink = color(*k, c);
                match parts.iter_mut().find(|p| p.1 == ink) {
                    Some(p) => {
                        p.0 += *size as f64;
                        p.2.push(*k);
                    }
                    None => parts.push((*size as f64, ink, vec![*k])),
                }
            }
            let shapes: Vec<(f64, Color32)> = parts.iter().map(|p| (p.0, p.1)).collect();
            let (at, r) = ui.allocate_exact_size(vec2(58.0, 58.0), Sense::click());
            let what = pick("Space by type", "Espacio por tipo");
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, what));
            let over = r.hover_pos().and_then(|m| tiles::slice(at, &shapes, m));
            let on = over.or_else(|| self.kind.and_then(|k| parts.iter().position(|p| p.2.contains(&k))));
            tiles::donut(ui.painter(), at, &shapes, on, pane::colors(ui).surface);
            if let Some((size, _, all)) = over.and_then(|i| parts.get(i)) {
                let names: Vec<&str> = all.iter().map(|k| text::kind_label(*k)).collect();
                let tip =
                    format!("{}\n{} · {}", names.join(", "), text::size(*size as u64), percent(*size as u64, total));
                if r.on_hover_text_at_pointer(tip).clicked()
                    && let [k, ..] = all.as_slice()
                {
                    self.kind = if self.kind == Some(*k) { None } else { Some(*k) };
                }
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                    ui.label(RichText::new(text::size(total)).font(theme::semibold_font(ui.ctx(), 19.0)));
                    let mut i = usize::from(self.prefs.map_layers);
                    let ways = [(0, pick("Mosaic", "Mosaico")), (1, pick("Layers", "Capas"))];
                    if segmented(ui, &mut i, &ways).changed() {
                        self.prefs.map_layers = i == 1;
                        (self.map.from, self.map.since) = (None, Some(Instant::now()));
                    }
                    let mut i = usize::from(self.prefs.map_by_kind);
                    let ways = [(0, pick("By folder", "Por carpeta")), (1, pick("By type", "Por tipo"))];
                    if segmented(ui, &mut i, &ways).changed() {
                        self.prefs.map_by_kind = i == 1;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    if ui.selectable_label(self.kind.is_none(), pick("All", "Todos")).clicked() {
                        self.kind = None;
                    }
                    for (k, size, files) in kinds {
                        let id = egui::IdSalt::new(("color", k.id()));
                        let label = format!("{} {}", text::kind_label(k), text::size(size));
                        let on = self.kind == Some(k);
                        let out = egui::Button::new((egui::Atom::custom(id, vec2(11.0, 11.0)), label.as_str()))
                            .selected(on)
                            .frame_when_inactive(on)
                            .atom_ui(ui);
                        if let Some(r) = out.rect(id) {
                            let ink = color(k, c);
                            ui.painter().rect_filled(r, 3.0, ink);
                        }
                        let share = percent(size, total);
                        if out.response.on_hover_text(format!("{} · {share}", text::files(files))).clicked() {
                            self.kind = (!on).then_some(k);
                        }
                    }
                });
            });
        });
    }
}

fn percent(part: u64, total: u64) -> String {
    let p = part as f64 * 100.0 / total.max(1) as f64;
    if p > 0.0 && p < 0.1 {
        "< 0.1 %".into()
    } else if p > 99.95 {
        "100 %".into()
    } else {
        format!("{p:.1} %")
    }
}

/// Lo que no se ha tocado en medio año y ocupa bastante. Solo se señala; borrar es de la persona.
fn stale(cell: &Cell, total: u64) -> bool {
    cell.size >= (total / 100).max(50_000_000) && cell.idle as f64 >= cell.size as f64 * 0.6
}

fn facts(ui: &mut Ui, cell: &Cell, total: u64, c: &Palette) {
    let small = theme::small_font(ui.ctx());
    let muted = |t: String| egui::Label::new(RichText::new(t).font(small.clone()).color(c.text_muted)).wrap();
    ui.add(egui::Label::new(RichText::new(name_of(cell)).font(theme::semibold_font(ui.ctx(), 13.0))).wrap());
    ui.label(format!("{} · {}", text::size(cell.size), percent(cell.size, total)));
    match &cell.row {
        Some(r) => {
            ui.add(muted(text::file_label(&r.rec)));
            ui.add(muted(format!("{} {}", pick("Modified", "Modificado"), text::full_date(r.rec.mtime))));
        }
        None => {
            ui.add(muted(text::files(cell.files)));
            if cell.idle > 0 {
                let old = percent(cell.idle, cell.size);
                ui.add(muted(format!(
                    "{old} {}",
                    pick("unchanged for over 6 months", "sin cambios en más de 6 meses")
                )));
            }
        }
    }
    if !cell.path.is_empty() {
        ui.add(muted(text::short_path(&cell.path)));
    }
    if stale(cell, total) {
        ui.add_space(3.0);
        let t = RichText::new(pick("Worth cleaning up?", "¿Conviene limpiarlo?")).font(small.clone()).color(c.warning);
        egui::Frame::new()
            .stroke(Stroke::new(1.0, c.warning))
            .fill(c.warning.gamma_multiply(0.12))
            .corner_radius(5.0)
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| ui.label(t));
    }
}

fn tip(ui: &mut Ui, cell: &Cell, total: u64, c: &Palette) {
    ui.set_max_width(320.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    facts(ui, cell, total, c);
    if cell.row.is_none() && !cell.path.is_empty() {
        let t = RichText::new(pick("Click to go in", "Clic para entrar"));
        ui.label(t.font(theme::small_font(ui.ctx())).color(c.text_muted));
    }
}

fn name_of(cell: &Cell) -> String {
    if cell.loose {
        return pick("Loose files", "Archivos sueltos").into();
    }
    if cell.rest {
        return format!("{} {}", text::count(cell.files), pick("more files", "archivos más"));
    }
    if cell.name.is_empty() { text::kind_label(cell.kind).into() } else { cell.name.clone() }
}

/// Las esquinas se cierran con el tamaño: en algo muy chico, un radio grande lo haría un punto.
fn radius(r: Rect) -> f32 {
    (r.width().min(r.height()) * 0.12).clamp(1.5, 7.0)
}

/// Con qué y de qué color se dibuja.
struct Pen<'a> {
    p: &'a egui::Painter,
    c: &'a Palette,
    font: egui::FontId,
    strong: egui::FontId,
}

impl Pen<'_> {
    /// Un renglón, cortado al ancho de `at`.
    fn write(&self, at: Rect, s: &str, font: &egui::FontId, ink: Color32) {
        if at.width() < 14.0 {
            return;
        }
        let mut job = egui::text::LayoutJob::simple_singleline(s.into(), font.clone(), ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width(at.width());
        let g = self.p.layout_job(job);
        self.p.galley(pos2(at.left(), at.center().y - g.size().y / 2.0), g, ink);
    }

    /// El primero de `all` que quepa completo; si ninguno, el último cortado o nada, según `cut`.
    fn fit(&self, at: Rect, all: &[&str], cut: bool, ink: Color32) {
        let wide = |s: &str| self.p.layout_no_wrap(s.into(), self.font.clone(), ink).size().x;
        if let Some(s) = all.iter().find(|s| wide(s) <= at.width()).or(all.last().filter(|_| cut)) {
            self.write(at, s, &self.font, ink);
        }
    }

    /// Un reloj en lo que lleva mucho tiempo sin cambios.
    fn clock(&self, cell: &Cell, r: Rect) {
        if r.width() < 110.0 {
            return;
        }
        let y = if cell.head { r.top() + HEAD / 2.0 } else { r.center().y };
        let at = Rect::from_center_size(pos2(r.right() - 14.0, y), vec2(13.0, 13.0));
        let fill = tiles::shift(color(cell.kind, self.c), -0.12);
        let ink = if cell.head { self.c.text } else { over(fill, fill) };
        icons::paint(self.p, at, Icon::Clock, ink, ink);
    }

    fn over_surface(&self, k: Kind, amount: f32) -> Color32 {
        blend(self.c.surface, color(k, self.c).gamma_multiply(amount))
    }

    /// Una carpeta que se ve por dentro: lleva el color de lo que más tiene.
    fn panel(&self, cell: &Cell, r: Rect) {
        let k = cell.kind;
        let round = radius(r).max(4.0);
        let (a, b) = if self.c.dark { (0.30, 0.17) } else { (0.24, 0.13) };
        tiles::tile(self.p, r, round, self.over_surface(k, a), self.over_surface(k, b));
        self.p.rect_stroke(r, round, Stroke::new(1.0, self.over_surface(k, a + 0.22)), egui::StrokeKind::Inside);
        let size = text::size(cell.size);
        let at = Rect::from_min_size(r.min + vec2(7.0, 1.0), vec2(r.width() - 14.0, HEAD - 1.0));
        let name = name_of(cell);
        self.fit(at, &[&format!("{name} · {size}"), &name], true, self.c.text);
    }

    fn tile(&self, cell: &Cell, r: Rect, bar: bool) {
        let fill = color(cell.kind, self.c);
        // La orilla deja ver el fondo entre dos archivos del mismo color.
        let r = if r.width() > 5.0 && r.height() > 5.0 && !bar { r.shrink(1.25) } else { r };
        let fill = if cell.rest { self.over_surface(cell.kind, 0.38) } else { fill };
        let from = tiles::shift(fill, 0.13);
        if r.width() < 5.0 || r.height() < 5.0 {
            self.p.rect_filled(r, 0.5, fill);
            return;
        }
        let round = if bar { 5.0 } else { radius(r) };
        // Sobre fondo claro, una orilla clara se perdería.
        let (low, edge) = if self.c.dark { (-0.24, 0.34) } else { (-0.18, -0.24) };
        let to = tiles::shift(fill, low);
        tiles::tile(self.p, r, round, from, to);
        self.p.rect_stroke(r, round, Stroke::new(1.0, tiles::shift(fill, edge)), egui::StrokeKind::Inside);
        let size = text::size(cell.size);
        let both = format!("{} · {size}", name_of(cell));
        if cell.aside > 0.0 {
            let at = Rect::from_min_size(r.right_top() + vec2(7.0, 0.0), vec2(cell.aside - 7.0, r.height()));
            self.fit(at, &[&both], true, self.c.text);
            return;
        }
        if r.width() < 40.0 || r.height() < 16.0 {
            return;
        }
        let ink = over(from, to);
        if bar {
            let at = r.shrink2(vec2(8.0, 0.0));
            if cell.rest {
                self.fit(at, &[&format!("+{}", text::count(cell.files))], true, ink);
            } else {
                self.fit(at, &[&both, &name_of(cell)], true, ink);
            }
            return;
        }
        let line = Rect::from_min_size(r.min + vec2(6.0, 3.0), vec2(r.width() - 12.0, 14.0));
        self.write(line, &name_of(cell), &self.font, ink);
        if r.height() > 36.0 {
            self.fit(line.translate(vec2(0.0, 14.0)), &[&size], false, ink.gamma_multiply(0.85));
        }
        let side = (r.width().min(r.height()) * 0.3).min(40.0);
        if side >= 20.0 && r.height() > 64.0 && !cell.rest {
            let at = Rect::from_min_size(r.max - vec2(side + 8.0, side + 8.0), vec2(side, side));
            kinds::paint(self.p, at, cell.kind, ink.gamma_multiply(0.55), ink.gamma_multiply(0.55));
        }
    }

    fn layer(&self, l: &Layer, i: usize, place: &impl Fn(Rect) -> Rect, total: u64) {
        let (cell, c) = (&l.cell, self.c);
        let (r, ink) = (place(cell.rect), color(cell.kind, c));
        let (a, b) = if c.dark { (0.22, 0.42) } else { (0.14, 0.32) };
        let fill = (self.over_surface(cell.kind, a), self.over_surface(cell.kind, b));
        tiles::layer(self.p, r, i as f32 * 0.7, fill, ink);
        let side = strata::side(r.width());
        let top = r.center().y - 28.0;
        let line = |y: f32| Rect::from_min_size(pos2(r.left() + 18.0, top + y), vec2(side - 44.0, 16.0));
        self.write(line(0.0), &name_of(cell), &self.strong, c.text);
        let share = cell.size as f32 / total.max(1) as f32;
        let facts = format!("{} · {}", text::size(cell.size), percent(cell.size, total));
        self.write(line(18.0), &facts, &self.font, c.text);
        let track = line(39.0).with_max_y(top + 44.0);
        self.p.rect_filled(track, 2.5, tiles::shift(fill.0, if c.dark { 0.14 } else { -0.10 }));
        let done = track.with_max_x(track.left() + (track.width() * share).max(5.0));
        self.p.rect_filled(done, 2.5, ink);
        for at in &l.rows {
            let to = place(Rect::from_min_size(*at, vec2(1.0, 24.0))).left_center();
            tiles::link(self.p, track.right_center() + vec2(2.0, 0.0), to, ink.gamma_multiply(0.7));
        }
    }
}

/// Blanco o negro, lo que más contraste entre esos dos colores.
fn over(a: Color32, b: Color32) -> Color32 {
    let lin = |v: u8| (f32::from(v) / 255.0).powf(2.2);
    let l = |c: Color32| 0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b());
    if (l(a) + l(b)) / 2.0 > 0.19 { Color32::from_rgb(0x14, 0x16, 0x1b) } else { Color32::WHITE }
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
        out.push(Cell { head: split, ..Cell::of(n, area) });
    }
    if !split {
        return;
    }
    let inner = if top { area } else { area.shrink(4.0).with_min_y(area.top() + HEAD) };
    let sizes: Vec<f64> = n.kids.iter().map(|k| k.size as f64).collect();
    for (k, r) in n.kids.iter().zip(squarify(&sizes, inner)) {
        // Entre los paneles de afuera, más aire.
        let r = if top && !k.kids.is_empty() && r.width() > 40.0 && r.height() > 40.0 { r.shrink(3.0) } else { r };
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

//! Una reunión en la vista previa: su minuta, su resumen y lo que se dijo, al compás de la grabación.

use std::path::Path;

use egui::{Align2, Color32, RichText, Sense, Ui, pos2, vec2};
use iurefficient_ui::{Icon, icons, pick, segmented, theme};
use iurefiles_engine::meetings::Talk;
use iurefiles_engine::{Image, Want};
use iurefiles_extract::view::View;
use iurefiles_store::Marks;

use crate::app::Core;
use crate::doc::{Doc, only_first};
use crate::{kinds, text};

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Minutes,
    Summary,
    Said,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Part::Minutes => pick("Minutes", "Minuta"),
            Part::Summary => pick("Summary", "Resumen"),
            Part::Said => pick("Transcript", "Transcripción"),
        }
    }
}

/// La minuta o el resumen.
#[derive(Default)]
struct Paper {
    doc: Option<Doc>,
    asked: bool,
    failed: bool,
}

pub struct TalkUi {
    pub talk: Box<Talk>,
    /// Quienes hablan, por orden de aparición.
    voices: Vec<String>,
    part: Option<Part>,
    minutes: Paper,
    summary: Paper,
    /// Con qué se calcularon las marcas.
    query: Option<String>,
    marks: Vec<Marks>,
    /// Frases donde aparece lo buscado, en cuál se está, y si falta llegar a ella.
    hits: Vec<usize>,
    hit: usize,
    jump: Option<usize>,
    /// Alto de cada frase con este ancho; de las que no se han visto, uno aproximado.
    heights: Vec<(f32, bool)>,
    width: f32,
    /// La última frase que se siguió.
    followed: Option<usize>,
}

impl TalkUi {
    pub fn new(talk: Box<Talk>) -> Self {
        let mut voices: Vec<String> = Vec::new();
        for w in talk.segments.iter().filter_map(|s| s.who.as_ref()) {
            if !voices.contains(w) {
                voices.push(w.clone());
            }
        }
        Self {
            voices,
            talk,
            part: None,
            minutes: Paper::default(),
            summary: Paper::default(),
            query: None,
            marks: Vec::new(),
            hits: Vec::new(),
            hit: 0,
            jump: None,
            heights: Vec::new(),
            width: 0.0,
            followed: None,
        }
    }

    /// `true` si era para alguno de sus papeles.
    pub fn doc(&mut self, id: u64, view: Option<Box<View>>, photos: Vec<Option<Image>>, failed: bool) -> Option<()> {
        let is = |r: &Option<iurefiles_engine::Row>| r.as_ref().is_some_and(|r| r.rec.id == id);
        let paper = if is(&self.talk.minutes) {
            &mut self.minutes
        } else if is(&self.talk.summary) {
            &mut self.summary
        } else {
            return None;
        };
        match view {
            Some(v) => paper.doc = Some(Doc::new(v, photos)),
            // Sin vista ni falla, se descartó: se pide de nuevo si aún se ve.
            None => (paper.asked, paper.failed) = (failed, failed),
        }
        Some(())
    }

    fn parts(&self) -> Vec<Part> {
        let t = &self.talk;
        let all = [
            (Part::Minutes, t.minutes.is_some()),
            (Part::Summary, t.summary.is_some()),
            (Part::Said, !t.segments.is_empty()),
        ];
        all.into_iter().filter(|(_, there)| *there).map(|(p, _)| p).collect()
    }

    /// Dibuja el panel. `now`: por dónde va la grabación, y si está sonando. Devuelve a qué segundo saltar.
    pub fn show(&mut self, ui: &mut Ui, core: &Core, query: &str, now: Option<(f64, bool)>) -> Option<f64> {
        self.mark(core, query);
        let parts = self.parts();
        // Lo buscado se enseña donde se dijo.
        let first = if self.hits.is_empty() { parts.first().copied() } else { Some(Part::Said) };
        let part = self.part.filter(|p| parts.contains(p)).or(first)?;
        let c = theme::colors(ui);
        let who = self.talk.people.join(", ");
        let facts: Vec<&str> = [who.as_str(), &self.talk.place].into_iter().filter(|s| !s.is_empty()).collect();
        if !facts.is_empty() {
            let t = RichText::new(facts.join(" · ")).font(theme::small_font(ui.ctx())).color(c.text_muted);
            ui.add(egui::Label::new(t).wrap());
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let mut i = parts.iter().position(|p| *p == part).unwrap_or(0);
            let names: Vec<(usize, &str)> = parts.iter().map(|p| p.name()).enumerate().collect();
            if segmented(ui, &mut i, &names).changed() {
                self.part = parts.get(i).copied();
            }
            if part == Part::Said && !self.hits.is_empty() {
                self.hits_bar(ui);
            }
        });
        ui.add_space(6.0);
        match part {
            Part::Said => return self.said(ui, now),
            Part::Minutes => paper(ui, "minuta", &mut self.minutes, &self.talk.minutes, core),
            Part::Summary => paper(ui, "resumen", &mut self.summary, &self.talk.summary, core),
        }
        None
    }

    fn hits_bar(&mut self, ui: &mut Ui) {
        let n = self.hits.len();
        let mut go = 0isize;
        ui.label(format!("{} {} {n}", self.hit + 1, pick("of", "de")));
        if icons::icon_button(ui, Icon::ChevronUp, pick("Previous match", "Coincidencia anterior"), n > 1).clicked() {
            go = -1;
        }
        if icons::icon_button(ui, Icon::ChevronDown, pick("Next match", "Coincidencia siguiente"), n > 1).clicked() {
            go = 1;
        }
        if go != 0 {
            self.hit = (self.hit + n).saturating_add_signed(go) % n;
            self.jump = self.hits.get(self.hit).copied();
        }
    }

    fn mark(&mut self, core: &Core, query: &str) {
        if self.query.as_deref() == Some(query) {
            return;
        }
        self.query = Some(query.into());
        self.marks = vec![Marks::new(); self.talk.segments.len()];
        self.hits.clear();
        (self.hit, self.jump) = (0, None);
        if query.trim().is_empty() {
            return;
        }
        // De una vez, y no frase por frase: preparar el buscador cuesta más que recorrerlas.
        let mut body = String::new();
        let mut starts = Vec::new();
        for s in &self.talk.segments {
            starts.push(body.len());
            body.push_str(&s.text);
            body.push('\n');
        }
        for m in core.store.marks(query, &body) {
            let i = starts.partition_point(|s| *s <= m.start).saturating_sub(1);
            let (Some(from), Some(list)) = (starts.get(i), self.marks.get_mut(i)) else { continue };
            let len = self.talk.segments.get(i).map_or(0, |s| s.text.len());
            // Una búsqueda entre comillas puede cruzar dos frases.
            list.push(m.start - from..(m.end - from).min(len));
            if self.hits.last() != Some(&i) {
                self.hits.push(i);
            }
        }
        self.jump = self.hits.first().copied();
    }

    fn said(&mut self, ui: &mut Ui, now: Option<(f64, bool)>) -> Option<f64> {
        let c = theme::colors(ui);
        let ctx = ui.ctx().clone();
        let d = theme::density(&ctx);
        let (font, strong) = (theme::body_font(&ctx), theme::semibold_font(&ctx, d.body_size()));
        let (small, name) = (theme::tabular_font(&ctx, d.small_size()), theme::semibold_font(&ctx, d.small_size()));
        let line = d.body_size() * 1.4;
        let segments = &self.talk.segments;
        let timed = self.talk.timed;
        let hours = segments.last().is_some_and(|s| s.end >= 3_600_000);
        let left = if !timed { 8.0 } else { 46.0 + if hours { 14.0 } else { 0.0 } };
        let width = (ui.available_width() - 10.0).max(120.0);
        let changes = |i: usize| i == 0 || segments.get(i - 1).map(|p| &p.who) != segments.get(i).map(|s| &s.who);
        if self.width != width || self.heights.len() != segments.len() {
            self.width = width;
            let per_line = ((width - left - 8.0) / (d.body_size() * 0.52)).max(8.0);
            let guess = |(i, s): (usize, &iurefiles_engine::meetings::Segment)| {
                let lines = (s.text.chars().count() as f32 / per_line).ceil().max(1.0);
                let who = if s.who.is_some() && changes(i) { line + 6.0 } else { 0.0 };
                (lines * line + who + 6.0, false)
            };
            self.heights = segments.iter().enumerate().map(guess).collect();
        }
        // La última frase que ya empezó.
        let playing = now.is_some_and(|n| n.1);
        let current = now.filter(|(at, on)| timed && (*on || *at > 0.0)).and_then(|(at, _)| {
            let ms = (at * 1000.0) as i64 + 50;
            segments.partition_point(|s| s.start <= ms).checked_sub(1)
        });
        // Sigue a la voz, salvo mientras el puntero está encima: ahí alguien lee a su paso.
        let reading = ui.rect_contains_pointer(ui.available_rect_before_wrap());
        if playing && !reading && self.jump.is_none() && self.followed != current {
            self.jump = current;
            self.followed = current;
        }
        let ink = kinds::mark(&c);
        let mut go = None;
        let mut copy = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("dicho").show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for (i, s) in segments.iter().enumerate() {
                let Some(high) = self.heights.get_mut(i) else { break };
                let top = ui.cursor().min;
                let guess = egui::Rect::from_min_size(top, vec2(width, high.0));
                if self.jump == Some(i) {
                    ui.scroll_to_rect(guess, Some(egui::Align::Center));
                }
                if !ui.is_rect_visible(guess) {
                    ui.allocate_space(guess.size());
                    continue;
                }
                if self.jump == Some(i) {
                    self.jump = None;
                }
                let who = s.who.as_deref().filter(|_| changes(i));
                let none = Marks::new();
                let marks = self.marks.get(i).unwrap_or(&none);
                let mut job = text::highlighted(&s.text, marks, &font, &strong, c.text, ink);
                job.wrap.max_width = width - left - 8.0;
                let galley = ui.painter().layout_job(job);
                let head = if who.is_some() { line + 6.0 } else { 0.0 };
                let h = galley.size().y + head + 6.0;
                *high = (h, true);
                let (rect, r) = ui.allocate_exact_size(vec2(width, h), Sense::click());
                let on = current == Some(i);
                let body = rect.with_min_y(rect.top() + head);
                if on || r.hovered() && timed {
                    ui.painter().rect_filled(body, 5.0, if on { c.selection } else { c.hover });
                }
                if on {
                    let bar = egui::Rect::from_min_size(body.min, vec2(3.0, body.height()));
                    ui.painter().rect_filled(bar, 1.5, c.accent);
                }
                if r.has_focus() {
                    let ring = egui::Stroke::new(1.5, c.focus);
                    ui.painter().rect_stroke(body, 5.0, ring, egui::StrokeKind::Inside);
                }
                if let Some(w) = who {
                    let nth = self.voices.iter().position(|v| v == w).unwrap_or(0);
                    let at = pos2(rect.left() + left, rect.top() + 6.0);
                    ui.painter().text(at, Align2::LEFT_TOP, w, name.clone(), voice(nth, &c));
                }
                let at = body.min + vec2(left, 3.0);
                let clock = clock(s.start);
                if timed {
                    let ink = if on { c.accent } else { c.text_muted };
                    let at = pos2(body.left() + left - 8.0, at.y + 1.0);
                    ui.painter().text(at, Align2::RIGHT_TOP, &clock, small.clone(), ink);
                }
                ui.painter().galley(at, galley, c.text);
                let spoken = match (timed, &s.who) {
                    (true, Some(w)) => format!("{clock} {w}: {}", s.text),
                    (true, None) => format!("{clock} {}", s.text),
                    (false, _) => s.text.clone(),
                };
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &spoken));
                let r = if timed { r.on_hover_cursor(egui::CursorIcon::PointingHand) } else { r };
                if r.clicked() && timed {
                    go = Some(s.start as f64 / 1000.0);
                }
                r.context_menu(|ui| {
                    if ui.button(pick("Copy this line", "Copiar esta frase")).clicked() {
                        copy = Some(spoken.clone());
                    }
                    if ui.button(pick("Copy the whole transcript", "Copiar toda la transcripción")).clicked() {
                        copy = Some(whole(&self.talk));
                    }
                });
            }
            if self.talk.cut {
                ui.add_space(8.0);
                ui.label(RichText::new(only_first()).color(c.text_muted).italics());
            }
        });
        if self.jump.is_some() {
            ctx.request_repaint();
        }
        if let Some(t) = copy {
            ctx.copy_text(t);
        }
        go
    }
}

fn whole(t: &Talk) -> String {
    let line = |s: &iurefiles_engine::meetings::Segment| match &s.who {
        Some(w) => format!("{w}: {}", s.text),
        None => s.text.clone(),
    };
    t.segments.iter().map(line).collect::<Vec<_>>().join("\n")
}

fn paper(ui: &mut Ui, id: &str, p: &mut Paper, row: &Option<iurefiles_engine::Row>, core: &Core) {
    if let Some(d) = &mut p.doc {
        ui.push_id(id, |ui| d.markdown(ui));
        return;
    }
    if p.failed {
        ui.label(pick("It could not be read.", "No se pudo leer."));
        return;
    }
    if let Some(r) = row.as_ref().filter(|_| !p.asked) {
        p.asked = true;
        core.previews.ask(&r.path, &r.rec, Want::View);
    }
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        ui.add(egui::Spinner::new());
    });
}

/// Un color por voz.
fn voice(nth: usize, c: &iurefficient_ui::tokens::Palette) -> Color32 {
    const HUES: [(u8, u8, u8); 6] =
        [(41, 128, 235), (214, 104, 24), (0, 158, 134), (148, 84, 214), (206, 58, 110), (110, 140, 20)];
    let (r, g, b) = HUES.get(nth % HUES.len()).copied().unwrap_or_default();
    // Un poco hacia el color del texto, para leerse igual en claro y en oscuro.
    theme::blend(Color32::from_rgb(r, g, b), c.text.gamma_multiply(0.25))
}

/// `1:05`, `1:02:09`.
pub fn clock(ms: i64) -> String {
    crate::media::clock(ms as f64 / 1000.0)
}

/// ¿Es uno de los archivos de esta reunión que se oyen?
pub fn is_media(t: &Talk, path: &str) -> bool {
    t.media.as_ref().is_some_and(|m| Path::new(&m.path) == Path::new(path))
}

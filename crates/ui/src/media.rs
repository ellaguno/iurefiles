//! El reproductor de la vista previa.

use std::path::Path;
use std::sync::Arc;

use egui::{Color32, ColorImage, Pos2, Rect, Sense, Shape, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2};
use iurefficient_ui::{pick, theme};
use iurefiles_media::{Launch, Player, State};
use iurefiles_model::Kind;

use crate::kinds;

/// Lado mayor de la imagen que se decodifica: el panel no enseña más.
const MAX_PX: u32 = 1280;

#[derive(Default)]
pub struct Media {
    player: Option<Player>,
    frame: Option<TextureHandle>,
}

impl Media {
    /// Dibuja el reproductor. `poster` es la imagen del video mientras no se toca.
    /// Con `slim` deja lugar para algo más debajo.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        path: &Path,
        kind: Kind,
        poster: Option<&TextureHandle>,
        launch: &Launch,
        volume: &mut u8,
        slim: bool,
    ) {
        let video = kind == Kind::Video;
        let width = ui.available_width();
        // De un audio se abre ya, en pausa, para saber cuánto dura; un video espera a que lo pidan.
        if !video && self.player.is_none() {
            self.open(ui, path, None, launch, *volume);
        }
        let state = self.player.as_mut().map(|p| {
            if let Some(f) = p.picture() {
                let img = ColorImage::from_rgba_unmultiplied([f.width, f.height], &f.rgba);
                match &mut self.frame {
                    Some(t) => t.set(img, TextureOptions::LINEAR),
                    None => self.frame = Some(ui.ctx().load_texture("video", img, TextureOptions::LINEAR)),
                }
            }
            if let Some(t) = p.next() {
                ui.ctx().request_repaint_after(t);
            }
            p.state()
        });
        let s = state.unwrap_or_default();
        let mut toggle = false;
        if video {
            let t = self.frame.as_ref().or(poster);
            let ratio = t.map_or(9.0 / 16.0, |t| t.size_vec2().y / t.size_vec2().x.max(1.0));
            let most = ui.available_height() * if slim { 0.4 } else { 1.0 };
            let high = (width * ratio).min((most - 76.0).max(120.0));
            let (rect, r) = ui.allocate_exact_size(vec2(width, high), Sense::click());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 6.0, Color32::BLACK);
            if let Some(t) = t {
                let k = (rect.width() / t.size_vec2().x).min(rect.height() / t.size_vec2().y);
                let at = Rect::from_center_size(rect.center(), t.size_vec2() * k);
                p.image(t.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            if self.player.is_some() && s.loading && s.no_video.is_none() {
                ui.put(
                    Rect::from_center_size(rect.center(), vec2(32.0, 32.0)),
                    egui::Spinner::new().size(32.0).color(Color32::WHITE),
                );
            } else if !s.playing || r.hovered() {
                p.circle_filled(rect.center(), 28.0, Color32::from_black_alpha(150));
                play_icon(&p, rect.center(), 11.0, s.playing, Color32::WHITE);
            }
            toggle |= r.clicked();
            let name = pick("Video", "Video");
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
        } else if !slim {
            let c = theme::colors(ui);
            let (rect, _) = ui.allocate_exact_size(vec2(width, 120.0), Sense::hover());
            ui.painter().rect_filled(rect, 8.0, c.surface_alt);
            let at = Rect::from_center_size(rect.center(), vec2(52.0, 52.0));
            kinds::paint(ui.painter(), at, Kind::Audio, c.text_muted, c.accent);
        }
        ui.add_space(6.0);
        toggle |= self.controls(ui, &s, volume);
        if toggle {
            if self.player.is_none() {
                self.open(ui, path, Some(picture_px(ui, width)), launch, *volume);
            }
            if let Some(p) = &mut self.player {
                p.toggle();
            }
            ui.ctx().request_repaint();
        }
        notes(ui, video, &s);
    }

    /// Por qué segundo va, y si está sonando.
    pub fn now(&mut self) -> Option<(f64, bool)> {
        let s = self.player.as_mut()?.state();
        Some((s.position, s.playing))
    }

    /// Toca desde ese segundo.
    pub fn play_at(&mut self, ui: &Ui, path: &Path, video: bool, launch: &Launch, volume: u8, at: f64) {
        if self.player.is_none() {
            let px = video.then(|| picture_px(ui, ui.available_width()));
            self.open(ui, path, px, launch, volume);
        }
        if let Some(p) = &mut self.player {
            p.set_playing(true);
            p.seek(at);
        }
        ui.ctx().request_repaint();
    }

    fn open(&mut self, ui: &Ui, path: &Path, px: Option<u32>, launch: &Launch, volume: u8) {
        let ctx = ui.ctx().clone();
        let mut p = Player::open(launch.clone(), path, px, Arc::new(move || ctx.request_repaint()));
        p.set_volume(loudness(volume));
        self.player = Some(p);
    }

    /// Devuelve `true` si se pidió tocar o pausar.
    fn controls(&mut self, ui: &mut Ui, s: &State, volume: &mut u8) -> bool {
        let c = theme::colors(ui);
        let total = s.duration.unwrap_or(0.0);
        let done = if total > 0.0 { (s.position / total) as f32 } else { 0.0 };
        let mut toggle = false;
        let id = ui.scope_id().with("avance");
        // Mientras se arrastra solo se mueve la marca; se salta al soltar.
        let held: Option<f32> = ui.data(|d| d.get_temp(id));
        let (at, dragging) = track(ui, ui.available_width(), held.unwrap_or(done), pick("Position", "Avance"));
        match at {
            Some(x) if dragging => {
                ui.data_mut(|d| d.insert_temp(id, x));
            }
            _ => {
                if let Some(x) = at.or(held)
                    && let Some(p) = &mut self.player
                    && total > 0.0
                {
                    p.seek(f64::from(x) * total);
                }
                ui.data_mut(|d| d.remove::<f32>(id));
            }
        }
        ui.horizontal(|ui| {
            let (rect, r) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
            let fill = if r.hovered() { theme::blend(c.accent, Color32::from_white_alpha(36)) } else { c.accent };
            ui.painter().circle_filled(rect.center(), 16.0, fill);
            if r.has_focus() {
                ui.painter().circle_stroke(rect.center(), 18.0, Stroke::new(2.0, c.focus));
            }
            play_icon(ui.painter(), rect.center(), 6.5, s.playing, c.on_accent);
            let name = if s.playing { pick("Pause", "Pausar") } else { pick("Play", "Reproducir") };
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            toggle = r.on_hover_text(name).clicked();
            let now = held.map_or(s.position, |x| f64::from(x) * total);
            let of = s.duration.map_or("–:––".to_string(), clock);
            let font = theme::tabular_font(ui.ctx(), theme::density(ui.ctx()).small_size());
            ui.label(egui::RichText::new(format!("{} / {of}", clock(now))).font(font).color(c.text_muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (v, _) = track(ui, 64.0, f32::from(*volume) / 100.0, pick("Volume", "Volumen"));
                if let Some(v) = v {
                    *volume = (v * 100.0).round() as u8;
                }
                let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                speaker(ui.painter(), rect, c.text_muted, *volume);
            });
        });
        if let Some(p) = &mut self.player {
            p.set_volume(loudness(*volume));
        }
        toggle
    }
}

fn picture_px(ui: &Ui, width: f32) -> u32 {
    let px = (width * ui.ctx().pixels_per_point()).ceil() as u32;
    px.next_multiple_of(64).min(MAX_PX)
}

/// Lo que no se pudo, dicho una vez.
fn notes(ui: &mut Ui, video: bool, s: &State) {
    let c = theme::colors(ui);
    let mut say = |t: &str| {
        ui.label(egui::RichText::new(t).font(theme::small_font(ui.ctx())).color(c.text_muted));
    };
    if video && s.no_video.is_some() {
        say(pick(
            "This video’s format cannot be played here. Open it with another program.",
            "El formato de este video no se puede reproducir aquí. Ábrelo con otro programa.",
        ));
    } else if s.no_audio.as_deref() == Some("no hay salida de sonido") {
        say(pick("No sound output was found.", "No se encontró una salida de sonido."));
    } else if s.no_audio.is_some() {
        say(if video {
            pick("It has no sound, or it cannot be played here.", "No tiene sonido, o aquí no se puede reproducir.")
        } else {
            pick(
                "This audio cannot be played here. Open it with another program.",
                "Este audio no se puede reproducir aquí. Ábrelo con otro programa.",
            )
        });
    }
    if s.slow {
        say(pick("This video is too heavy to play smoothly here.", "Este video es muy pesado para verlo fluido aquí."));
    }
}

/// El oído no es lineal: a la mitad debe sonar a la mitad.
fn loudness(pct: u8) -> f32 {
    (f32::from(pct.min(100)) / 100.0).powi(2)
}

/// `3:07`, `1:02:09`.
pub(crate) fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Una barra delgada que se arrastra. Devuelve dónde quedó (0 a 1), si se tocó, y si sigue el arrastre.
fn track(ui: &mut Ui, width: f32, value: f32, name: &str) -> (Option<f32>, bool) {
    let c = theme::colors(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(width, 16.0), Sense::click_and_drag());
    let value = value.clamp(0.0, 1.0);
    let inner = rect.shrink2(vec2(5.0, 0.0));
    let at = |x: f32| pos2(inner.left() + inner.width() * x, inner.center().y);
    let p = ui.painter();
    p.line_segment([at(0.0), at(1.0)], Stroke::new(4.0, c.separator));
    p.line_segment([at(0.0), at(value)], Stroke::new(4.0, c.accent));
    p.circle_filled(at(value), if r.hovered() || r.dragged() || r.has_focus() { 6.0 } else { 4.5 }, c.accent);
    if r.has_focus() {
        p.circle_stroke(at(value), 8.0, Stroke::new(1.5, c.focus));
    }
    r.widget_info(|| egui::WidgetInfo::slider(true, f64::from(value * 100.0), name));
    let mut out = None;
    if (r.dragged() || r.clicked() || r.drag_stopped())
        && let Some(x) = r.interact_pointer_pos()
    {
        out = Some(((x.x - inner.left()) / inner.width().max(1.0)).clamp(0.0, 1.0));
    }
    if r.has_focus() {
        let step = |k| ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, k)) as f32;
        let by = step(egui::Key::ArrowRight) - step(egui::Key::ArrowLeft);
        ui.memory_mut(|m| {
            let keep = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            m.set_focus_lock_filter(r.id, keep);
        });
        if by != 0.0 {
            out = Some((value + by * 0.05).clamp(0.0, 1.0));
        }
    }
    (out, r.dragged() && !r.drag_stopped())
}

fn play_icon(p: &egui::Painter, at: Pos2, side: f32, playing: bool, ink: Color32) {
    if playing {
        for x in [-0.55, 0.55] {
            let bar = Rect::from_center_size(at + vec2(x * side, 0.0), vec2(side * 0.55, side * 1.7));
            p.rect_filled(bar, side * 0.12, ink);
        }
    } else {
        // Un poco a la derecha, para que el triángulo se vea centrado.
        let pts = [(-0.55, -0.95), (1.05, 0.0), (-0.55, 0.95)].map(|(x, y)| at + vec2(x, y) * side);
        p.add(Shape::convex_polygon(pts.to_vec(), ink, Stroke::NONE));
    }
}

fn speaker(p: &egui::Painter, r: Rect, ink: Color32, volume: u8) {
    let at = |x: f32, y: f32| r.min + vec2(x, y) * (r.width() / 16.0);
    let s = Stroke::new(1.3, ink);
    p.add(Shape::convex_polygon(
        [(1.5, 6.0), (4.0, 6.0), (4.0, 10.0), (1.5, 10.0)].map(|(x, y)| at(x, y)).to_vec(),
        ink,
        Stroke::NONE,
    ));
    p.add(Shape::convex_polygon(
        [(4.0, 6.0), (7.5, 3.0), (7.5, 13.0), (4.0, 10.0)].map(|(x, y)| at(x, y)).to_vec(),
        ink,
        Stroke::NONE,
    ));
    if volume == 0 {
        p.line_segment([at(10.0, 6.0), at(14.0, 10.0)], s);
        p.line_segment([at(14.0, 6.0), at(10.0, 10.0)], s);
        return;
    }
    let arc = |r: f32| {
        (-3..=3).map(|i| f32::from(i as i8) * 0.28).map(|a| at(7.5 + r * a.cos(), 8.0 + r * a.sin())).collect()
    };
    p.add(Shape::line(arc(3.0), s));
    if volume > 50 {
        p.add(Shape::line(arc(6.0), s));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reloj() {
        assert_eq!([0.0, 187.9, 3729.0, -1.0].map(super::clock), ["0:00", "3:07", "1:02:09", "0:00"]);
    }
}

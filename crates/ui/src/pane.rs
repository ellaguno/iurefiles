//! Paneles que pueden llevar un color elegido por el usuario. El texto de encima se pone claro u
//! oscuro según el color.

use std::ops::RangeInclusive;

use egui::{Color32, Panel, Ui};
use iurefficient_ui::split::{self, PaneKind};
use iurefficient_ui::theme::{self, blend};
use iurefficient_ui::tokens::Palette;

pub type Rgb = Option<[u8; 3]>;

/// El color y si pide texto claro.
pub fn tint(rgb: Rgb) -> Option<(Color32, bool)> {
    let [r, g, b] = rgb?;
    let light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
    Some((Color32::from_rgb(r, g, b), light < 127.5))
}

/// Pasa `ui` al tema que se lee sobre ese color, con los campos y botones teñidos de él.
pub fn ink(ui: &mut Ui, rgb: Rgb) {
    let Some((fill, dark)) = tint(rgb) else { return };
    ui.set_style(ui.ctx().style_of(if dark { egui::Theme::Dark } else { egui::Theme::Light }));
    let over = |c: Color32, k: f32| blend(fill, c.gamma_multiply(k));
    let v = ui.visuals_mut();
    let (field, ink) =
        if dark { (over(Color32::BLACK, 0.28), Color32::WHITE) } else { (over(Color32::WHITE, 0.6), Color32::BLACK) };
    v.panel_fill = fill;
    v.extreme_bg_color = field;
    v.text_edit_bg_color = Some(field);
    for (w, k) in [(&mut v.widgets.inactive, 0.10), (&mut v.widgets.hovered, 0.18), (&mut v.widgets.active, 0.24)] {
        (w.bg_fill, w.weak_bg_fill) = (over(ink, k), over(ink, k));
        w.bg_stroke.color = over(ink, k + 0.08);
    }
}

/// Los colores del tema, ajustados si el panel tiene color propio: ahí el acento podría no distinguirse.
pub fn colors(ui: &Ui) -> Palette {
    let mut c = theme::colors(ui);
    let fill = ui.visuals().panel_fill;
    let theme = if c.dark { egui::Theme::Dark } else { egui::Theme::Light };
    if fill != ui.ctx().style_of(theme).visuals.panel_fill {
        let ink = if c.dark { Color32::WHITE } else { Color32::BLACK };
        let over = |k: f32| blend(fill, ink.gamma_multiply(k));
        c.accent = blend(c.text, c.accent.gamma_multiply(0.25));
        c.text_muted = over(0.72);
        (c.surface, c.selection, c.hover) = (fill, over(0.2), over(0.08));
    }
    c
}

fn frame(ui: &Ui, kind: PaneKind, rgb: Rgb) -> egui::Frame {
    let f = split::frame(ui, kind);
    match tint(rgb) {
        Some((c, _)) => f.fill(c),
        None => f,
    }
}

fn show<R>(panel: Panel, ui: &mut Ui, kind: PaneKind, rgb: Rgb, add: impl FnOnce(&mut Ui) -> R) -> R {
    let f = frame(ui, kind, rgb);
    let add = |ui: &mut Ui| {
        ink(ui, rgb);
        // Si no, el panel se encoge al ancho de lo que contenga.
        ui.set_min_width(ui.available_width());
        add(ui)
    };
    panel.frame(f).show(ui, add).inner
}

pub fn left<R>(
    ui: &mut Ui,
    id: &'static str,
    (width, range): (f32, RangeInclusive<f32>),
    rgb: Rgb,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let p = Panel::left(id).default_size(width).size_range(range).resizable(true);
    show(p, ui, PaneKind::Sidebar, rgb, add)
}

pub fn right<R>(
    ui: &mut Ui,
    id: &'static str,
    (width, range): (f32, RangeInclusive<f32>),
    rgb: Rgb,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let p = Panel::right(id).default_size(width).size_range(range).resizable(true);
    show(p, ui, PaneKind::Detail, rgb, add)
}

pub fn center<R>(ui: &mut Ui, kind: PaneKind, rgb: Rgb, add: impl FnOnce(&mut Ui) -> R) -> R {
    let f = frame(ui, kind, rgb);
    let add = |ui: &mut Ui| {
        ink(ui, rgb);
        add(ui)
    };
    egui::CentralPanel::default().frame(f).show(ui, add).inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texto_legible() {
        assert!(tint(None).is_none());
        assert!(tint(Some([0x1e, 0x3a, 0x8a])).is_some_and(|(_, dark)| dark));
        assert!(tint(Some([0xf5, 0xf0, 0xe6])).is_some_and(|(_, dark)| !dark));
    }
}

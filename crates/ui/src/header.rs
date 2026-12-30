//! La barra de título de la ventana y la de la aplicación en una sola fila, como en IureDesk:
//! marca, búsqueda al centro, y a la derecha los botones de la aplicación y los de la ventana.

use egui::{
    Align, Color32, Frame, Id, Layout, Margin, Panel, Rect, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2,
};
use iurefficient_ui::tokens::brand;
use iurefficient_ui::window::{self, ControlStyle, WindowChrome};
use iurefficient_ui::{a11y, theme};

use crate::pane::{self, Rgb};

/// Dibuja la barra. `chrome` es `None` si la ventana conserva la barra del sistema. `right` va en
/// orden de derecha a izquierda; `middle` recibe lo que quede.
pub fn show(
    ui: &mut Ui,
    chrome: Option<&WindowChrome>,
    color: Rgb,
    right: impl FnOnce(&mut Ui),
    middle: impl FnOnce(&mut Ui),
) {
    let ctx = ui.ctx().clone();
    let h = window::title_bar_height(&ctx) + 4.0;
    let flush = chrome.is_some_and(|c| c.style == ControlStyle::Windows);
    let fill = pane::tint(color).map_or(theme::colors(ui).surface_alt, |(c, _)| c);
    let margin = Margin { left: 10, right: if flush { 0 } else { 8 }, top: 0, bottom: 0 };
    let bar = Panel::top("cabecera").exact_size(h).resizable(false).frame(Frame::new().fill(fill).inner_margin(margin));
    bar.show(ui, |ui| {
        pane::ink(ui, color);
        let r = ui.max_rect();
        if chrome.is_some() {
            // Primero el fondo: los controles que siguen tienen prioridad.
            let all = Rect::from_min_max(pos2(r.left() - 10.0, r.top()), pos2(r.right() + 8.0, r.bottom()));
            window::drag_area(ui, all, Id::unique("iurefiles-arrastre"));
        }
        let side = |ui: &mut Ui, l| ui.new_child(UiBuilder::new().max_rect(r).layout(l));

        let mut l = side(ui, Layout::left_to_right(Align::Center));
        l.spacing_mut().item_spacing.x = 8.0;
        if let Some(c) = chrome {
            l.add_space(c.left_inset(&ctx));
            if !c.layout.left.is_empty() {
                window::window_buttons(&mut l, c, false, h);
                l.add_space(6.0);
            }
        }
        mark(&mut l);
        if r.width() > 860.0 {
            let name = RichText::new("IureFiles").font(theme::semibold_font(&ctx, 13.5));
            l.add(egui::Label::new(name).selectable(false));
        }

        let mut e = side(ui, Layout::right_to_left(Align::Center));
        if let Some(c) = chrome.filter(|c| !c.layout.right.is_empty()) {
            window::window_buttons(&mut e, c, true, h);
            e.add_space(8.0);
        }
        e.spacing_mut().item_spacing.x = 4.0;
        right(&mut e);

        // La búsqueda queda al centro de la ventana mientras quepa.
        let (lo, hi) = (l.min_rect().right() + 14.0, e.min_rect().left() - 14.0);
        let w = (hi - lo).clamp(80.0, 600.0);
        let x = (r.center().x - w / 2.0).clamp(lo, (hi - w).max(lo));
        let at = Rect::from_min_size(pos2(x, r.top()), vec2(w, r.height()));
        middle(&mut ui.new_child(UiBuilder::new().max_rect(at).layout(Layout::left_to_right(Align::Center))));
    });
}

/// El icono de IureFiles, con sus mismas medidas (sobre 1024).
fn mark(ui: &mut Ui) {
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
    a11y::label(&resp, "IureFiles");
    let k = r.width() / 1024.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * k;
    let p = ui.painter();
    p.rect_filled(r, 200.0 * k, brand::NAVY);
    p.rect_filled(Rect::from_min_max(at(144.0, 248.0), at(500.0, 420.0)), 60.0 * k, brand::BLUE);
    p.rect_filled(Rect::from_min_max(at(144.0, 336.0), at(880.0, 500.0)), 60.0 * k, brand::BLUE);
    p.rect_filled(Rect::from_min_max(at(144.0, 420.0), at(880.0, 800.0)), 60.0 * k, Color32::WHITE);
    p.circle_stroke(at(488.0, 584.0), 104.0 * k, Stroke::new(1.3, brand::NAVY));
    p.line_segment([at(566.0, 662.0), at(658.0, 754.0)], Stroke::new(1.5, brand::NAVY));
}

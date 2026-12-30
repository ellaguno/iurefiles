//! Iconos de cada tipo de archivo y colores que comparten las vistas.

use egui::{Color32, Painter, Rect, Shape, Stroke, pos2, vec2};
use iurefficient_ui::theme::blend;
use iurefficient_ui::tokens::Palette;
use iurefficient_ui::{Icon, icons};
use iurefiles_engine::Row;
use iurefiles_model::Kind;

use crate::apps::Apps;

fn icon(k: Kind) -> Icon {
    match k {
        Kind::Hoja => Icon::Sheet,
        Kind::Presentacion => Icon::Board,
        Kind::Codigo => Icon::List,
        Kind::Video => Icon::Video,
        Kind::Comprimido => Icon::Archive,
        Kind::Otro => Icon::Attachment,
        Kind::Pdf | Kind::Documento | Kind::Texto | Kind::Imagen | Kind::Audio => Icon::Notes,
    }
}

/// El icono de un tipo. La suite no tiene los de imagen, PDF y audio: se dibujan aquí con su mismo trazo.
pub fn paint(p: &Painter, r: Rect, k: Kind, ink: Color32, accent: Color32) {
    let side = r.width().min(r.height());
    let u = side / 24.0;
    let at = |x: f32, y: f32| r.center() + vec2((x - 12.0) * u, (y - 12.0) * u);
    let s = Stroke::new((1.6 * u).max(1.2), ink);
    match k {
        Kind::Imagen => {
            let frame = Rect::from_two_pos(at(3.0, 5.0), at(21.0, 19.0));
            p.rect_stroke(frame, 2.0 * u, s, egui::StrokeKind::Middle);
            p.circle_filled(at(8.5, 9.5), 1.7 * u, accent);
            let hills = [(4.0, 17.0), (9.5, 12.5), (13.0, 15.5), (16.0, 11.5), (20.5, 16.0)];
            p.add(Shape::line(hills.map(|(x, y)| at(x, y)).to_vec(), s));
        }
        Kind::Pdf => {
            let page = [(5.0, 3.0), (14.0, 3.0), (19.0, 8.0), (19.0, 21.0), (5.0, 21.0)];
            p.add(Shape::closed_line(page.map(|(x, y)| at(x, y)).to_vec(), s));
            p.add(Shape::line([(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)].map(|(x, y)| at(x, y)).to_vec(), s));
            p.rect_filled(Rect::from_two_pos(at(7.5, 12.0), at(16.5, 17.5)), 1.0, accent);
        }
        Kind::Audio => {
            p.add(Shape::line([(9.0, 17.5), (9.0, 5.5), (19.0, 3.5), (19.0, 15.5)].map(|(x, y)| at(x, y)).to_vec(), s));
            p.line_segment([at(9.0, 9.0), at(19.0, 7.0)], s);
            p.circle_filled(at(6.7, 17.7), 2.9 * u, accent);
            p.circle_filled(at(16.7, 15.7), 2.9 * u, accent);
        }
        _ => icons::paint(p, r, icon(k), ink, accent),
    }
}

/// El icono de un renglón: el de su tipo, o una carpeta.
pub fn paint_row(p: &Painter, r: Rect, row: &Row, ink: Color32, accent: Color32) {
    if row.dir { icons::paint(p, r, Icon::Folder, accent, accent) } else { paint(p, r, row.rec.kind, ink, accent) }
}

/// De lo que no tiene icono propio, el de la aplicación que lo abre.
pub fn app_icon(p: &Painter, r: Rect, row: &Row, apps: &mut Apps) -> bool {
    if row.dir || row.rec.kind != Kind::Otro || row.rec.ext.is_empty() {
        return false;
    }
    let app = apps.of(p.ctx(), row.name(), &row.rec.ext, false).flatten();
    app.is_some_and(|a| a.paint(p, r))
}

/// Fondo de las palabras que se buscaron.
pub fn mark(c: &Palette) -> Color32 {
    blend(c.surface, c.accent.gamma_multiply(if c.dark { 0.45 } else { 0.25 }))
}

/// Un cuadro de lado `side` centrado en `r`.
pub fn centered(r: Rect, side: f32) -> Rect {
    Rect::from_center_size(pos2(r.center().x, r.center().y), vec2(side, side))
}

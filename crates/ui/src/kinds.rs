//! Iconos de cada tipo de archivo y colores que comparten las vistas.

use egui::{Atom, Button, Color32, IdSalt, Painter, Rect, Response, Shape, Stroke, Ui, pos2, vec2};
use iurefficient_ui::theme::{self, blend};
use iurefficient_ui::tokens::Palette;
use iurefficient_ui::{Icon, icons};
use iurefiles_engine::Row;
use iurefiles_model::Kind;

use crate::apps::Apps;
use crate::commands::Cmd;

fn icon(k: Kind) -> Icon {
    match k {
        Kind::Hoja => Icon::Sheet,
        Kind::Presentacion => Icon::Board,
        Kind::Codigo => Icon::List,
        Kind::Video => Icon::Video,
        Kind::Comprimido => Icon::Archive,
        Kind::Otro => Icon::Attachment,
        Kind::Pdf | Kind::Documento | Kind::Texto | Kind::Imagen | Kind::Audio | Kind::Instalador | Kind::Modelo => {
            Icon::Notes
        }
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
        Kind::Instalador => {
            // Una caja con una flecha que baja.
            let side = [(4.0, 11.0), (4.0, 21.0), (20.0, 21.0), (20.0, 11.0)];
            p.add(Shape::line(side.map(|(x, y)| at(x, y)).to_vec(), s));
            let down = Stroke::new((2.0 * u).max(1.2), accent);
            p.line_segment([at(12.0, 3.0), at(12.0, 15.0)], down);
            p.add(Shape::line([(8.0, 11.0), (12.0, 15.5), (16.0, 11.0)].map(|(x, y)| at(x, y)).to_vec(), down));
        }
        Kind::Modelo => {
            let edge = [(12.0, 2.5), (20.5, 7.0), (20.5, 17.0), (12.0, 21.5), (3.5, 17.0), (3.5, 7.0)];
            let top = [(12.0, 2.5), (20.5, 7.0), (12.0, 11.5), (3.5, 7.0)].map(|(x, y)| at(x, y)).to_vec();
            p.add(Shape::convex_polygon(top, accent.gamma_multiply(0.45), Stroke::NONE));
            p.add(Shape::closed_line(edge.map(|(x, y)| at(x, y)).to_vec(), s));
            p.add(Shape::line([(3.5, 7.0), (12.0, 11.5), (20.5, 7.0)].map(|(x, y)| at(x, y)).to_vec(), s));
            p.line_segment([at(12.0, 11.5), at(12.0, 21.5)], s);
        }
        _ => icons::paint(p, r, icon(k), ink, accent),
    }
}

/// Un disco compacto, para las imágenes de disco.
pub fn disc(p: &Painter, r: Rect, ink: Color32, accent: Color32) {
    let u = r.width().min(r.height()) / 24.0;
    let (at, s) = (r.center(), Stroke::new((1.4 * u).max(1.2), ink));
    p.circle_filled(at, 10.0 * u, ink.gamma_multiply(0.12));
    // El reflejo: dos gajos opuestos.
    for turn in [-0.9f32, 2.24] {
        let arc = (0..=8).map(|i| turn + i as f32 * 0.09);
        let near = arc.clone().map(|a| at + vec2(a.cos(), a.sin()) * 4.2 * u);
        let far = arc.rev().map(|a| at + vec2(a.cos(), a.sin()) * 9.2 * u);
        let ring: Vec<_> = near.chain(far).collect();
        p.add(Shape::Path(egui::epaint::PathShape {
            points: ring,
            closed: true,
            fill: accent.gamma_multiply(0.5),
            stroke: egui::epaint::PathStroke::NONE,
        }));
    }
    p.circle_stroke(at, 10.0 * u, s);
    p.circle_stroke(at, 3.2 * u, s);
    p.circle_filled(at, 1.2 * u, ink);
}

/// El icono de un comando. Los de copiar, cortar, pegar y carpeta nueva tampoco están en la suite.
pub fn paint_cmd(p: &Painter, r: Rect, cmd: Cmd, ink: Color32, accent: Color32) {
    let u = r.width().min(r.height()) / 24.0;
    let at = |x: f32, y: f32| r.center() + vec2((x - 12.0) * u, (y - 12.0) * u);
    let (s, sa) = (Stroke::new((1.6 * u).max(1.0), ink), Stroke::new((1.8 * u).max(1.0), accent));
    let line = |pts: &[(f32, f32)], s: Stroke| {
        p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), s));
    };
    let sheet = |a: (f32, f32), b: (f32, f32), s: Stroke| {
        p.rect_stroke(Rect::from_two_pos(at(a.0, a.1), at(b.0, b.1)), 2.0 * u, s, egui::StrokeKind::Middle);
    };
    match cmd {
        Cmd::NewFolder => {
            line(&[(12.0, 19.0), (3.0, 19.0), (3.0, 5.0), (9.0, 5.0), (11.0, 7.5), (21.0, 7.5), (21.0, 12.0)], s);
            line(&[(18.0, 15.0), (18.0, 22.0)], sa);
            line(&[(14.5, 18.5), (21.5, 18.5)], sa);
        }
        Cmd::Copy => {
            line(&[(6.0, 16.0), (4.0, 16.0), (4.0, 3.0), (15.0, 3.0), (15.0, 5.0)], s);
            sheet((9.0, 8.0), (20.0, 21.0), sa);
        }
        Cmd::Cut => {
            line(&[(6.0, 3.0), (15.5, 16.0)], s);
            line(&[(18.0, 3.0), (8.5, 16.0)], s);
            p.circle_stroke(at(6.5, 18.5), 2.8 * u, sa);
            p.circle_stroke(at(17.5, 18.5), 2.8 * u, sa);
        }
        Cmd::Paste => {
            sheet((5.0, 5.0), (19.0, 21.0), s);
            p.rect_filled(Rect::from_two_pos(at(8.5, 2.5), at(15.5, 7.0)), 1.5 * u, accent);
            line(&[(8.5, 12.0), (15.5, 12.0)], s);
            line(&[(8.5, 16.0), (13.5, 16.0)], s);
        }
        Cmd::ViewMap => {
            sheet((3.0, 4.0), (21.0, 20.0), s);
            line(&[(13.0, 4.0), (13.0, 20.0)], s);
            line(&[(13.0, 13.0), (21.0, 13.0)], s);
            p.rect_filled(Rect::from_two_pos(at(5.0, 6.0), at(11.0, 18.0)), 1.0, accent);
        }
        _ => icons::paint(p, r, cmd.icon(), ink, accent),
    }
}

/// Un renglón de menú, con su atajo.
pub fn menu_item(ui: &mut Ui, cmd: Cmd) -> Response {
    let id = IdSalt::new("icono");
    let mut b = Button::new((Atom::custom(id, vec2(16.0, 16.0)), cmd.label()));
    let keys = cmd.shortcut().map(|s| ui.ctx().format_shortcut(&s));
    if let Some(k) = keys.or_else(|| (cmd == Cmd::Open).then(|| "Enter".into())) {
        b = b.shortcut_text(k);
    }
    let out = b.atom_ui(ui);
    if let Some(r) = out.rect(id) {
        let c = theme::colors(ui);
        paint_cmd(ui.painter(), r, cmd, c.text, c.accent);
    }
    out.response
}

/// Un botón con solo el icono.
pub fn cmd_button(ui: &mut Ui, cmd: Cmd) -> Response {
    let id = IdSalt::new("icono");
    let side = theme::density(ui.ctx()).icon_size();
    let out = Button::new(Atom::custom(id, vec2(side, side))).frame_when_inactive(false).atom_ui(ui);
    if let Some(r) = out.rect(id) {
        let c = crate::pane::colors(ui);
        paint_cmd(ui.painter(), r, cmd, c.text, c.accent);
    }
    let tip = cmd.tip(ui.ctx());
    out.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip.clone()));
    out.response.on_hover_text(tip)
}

/// El icono de un renglón: el de su tipo, o una carpeta.
pub fn paint_row(p: &Painter, r: Rect, row: &Row, ink: Color32, accent: Color32) {
    match row.rec.ext.as_str() {
        _ if row.dir => icons::paint(p, r, Icon::Folder, accent, accent),
        "iso" | "img" | "dmg" => disc(p, r, ink, accent),
        "iurp" | "mpp" | "mpt" | "mpx" => icons::paint(p, r, Icon::Gantt, ink, accent),
        _ => paint(p, r, row.rec.kind, ink, accent),
    }
}

/// De lo que no tiene icono propio, el de la aplicación que lo abre.
pub fn app_icon(p: &Painter, r: Rect, row: &Row, apps: &mut Apps) -> bool {
    if row.dir || row.rec.kind != Kind::Otro || row.rec.ext.is_empty() {
        return false;
    }
    let app = apps.of(p.ctx(), row.name(), &row.rec.ext, false).flatten();
    app.is_some_and(|a| a.paint(p, r))
}

/// La miniatura centrada en `r`, sin agrandarla.
pub fn thumb(p: &Painter, r: Rect, t: &egui::TextureHandle, c: &Palette) {
    let s = t.size_vec2();
    let k = (r.width() / s.x).min(r.height() / s.y).min(1.0);
    let at = Rect::from_center_size(r.center(), s * k);
    p.image(t.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    p.rect_stroke(at, 0.0, Stroke::new(1.0, c.separator), egui::StrokeKind::Outside);
}

/// Fondo de las palabras que se buscaron.
pub fn mark(c: &Palette) -> Color32 {
    blend(c.surface, c.accent.gamma_multiply(if c.dark { 0.45 } else { 0.25 }))
}

/// Un cuadro de lado `side` centrado en `r`.
pub fn centered(r: Rect, side: f32) -> Rect {
    Rect::from_center_size(pos2(r.center().x, r.center().y), vec2(side, side))
}

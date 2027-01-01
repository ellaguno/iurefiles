//! Los datos de un archivo al dejar el mouse encima, los mismos que hay sobre la vista previa.

use egui::{RichText, Ui, vec2};
use iurefficient_ui::{pick, theme};
use iurefiles_engine::mail::Letter;
use iurefiles_engine::{Row, is_indexed};
use iurefiles_model::Kind;
use iurefiles_store::org::State;

use crate::apps::Apps;
use crate::text;

/// «PDF · 1.2 MB · 3 de mayo de 2026, 10:15». `what` sustituye al tipo si ya se sabe más.
pub fn facts(row: &Row, what: Option<String>) -> String {
    let date = text::full_date(row.rec.mtime);
    if row.dir {
        return format!("{} · {date}", pick("Folder", "Carpeta"));
    }
    let what = what.unwrap_or_else(|| match row.rec.size {
        0 => pick("Empty file", "Archivo vacío").into(),
        _ => text::file_label(&row.rec),
    });
    format!("{what} · {} · {date}", text::size(row.rec.size))
}

/// Por qué no se busca en su contenido, si toca decirlo.
pub fn why(row: &Row) -> Option<&'static str> {
    let known = is_indexed(&row.rec) || row.rec.remote && !row.dir;
    text::why_no_text(&row.rec).filter(|_| known)
}

/// `letter`: el mensaje, si es un anexo del correo.
pub fn tip(ui: &mut Ui, row: &Row, apps: &mut Apps, org: &State, letter: Option<&Letter>) {
    let c = theme::colors(ui);
    ui.set_max_width(380.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    let small = theme::small_font(ui.ctx());
    ui.add(egui::Label::new(RichText::new(row.name()).font(theme::semibold_font(ui.ctx(), 13.0))).wrap());
    let muted = |t: String| egui::Label::new(RichText::new(t).font(small.clone()).color(c.text_muted)).wrap();
    ui.add(muted(facts(row, None)));
    ui.add(muted(match letter {
        Some(l) => [crate::mail::who(l), l.subject.clone()].join(" · "),
        None => text::short_path(&row.path),
    }));
    if let Some(w) = why(row) {
        ui.add(muted(w.into()));
    }
    let labels: Vec<&str> = org.labels_of(&row.path).iter().map(|l| l.name.as_str()).collect();
    if !labels.is_empty() {
        ui.add(egui::Label::new(RichText::new(labels.join(" · ")).font(small.clone()).color(c.text)).wrap());
    }
    if !crate::apps::KNOWS || row.dir {
        return;
    }
    let is_text = matches!(row.rec.kind, Kind::Texto | Kind::Codigo);
    if let Some(Some(a)) = apps.of(ui.ctx(), row.name(), &row.rec.ext, is_text) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if a.icon.is_some() {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
                a.paint(ui.painter(), r);
            }
            ui.add(muted(format!("{} {}", pick("Opens with", "Se abre con"), a.name)));
        });
    }
}

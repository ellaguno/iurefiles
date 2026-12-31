//! Archivos repetidos: una lista en grupos, con todo lo que se puede hacer en cualquier otra.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use egui::{Align, Layout, RichText, Ui, vec2};
use iurefficient_ui::{EmptyState, Icon, pick, theme};
use iurefiles_engine::Row;
use iurefiles_engine::prints::{Group, Repeated};

use crate::app::Main;
use crate::text;

pub(crate) struct Copies {
    /// Mientras se busca.
    work: Option<Repeated>,
    pub groups: Vec<Group>,
    error: Option<String>,
    /// Hay que rehacer la lista.
    pub changed: bool,
}

impl Copies {
    fn extra(&self) -> u64 {
        let of = |g: &Group| g.first().map_or(0, |r| r.rec.size) * (g.len() as u64).saturating_sub(1);
        self.groups.iter().map(of).sum()
    }

    /// Los renglones, y a qué grupo pertenece cada uno.
    pub fn rows(&self) -> (Vec<Row>, Vec<usize>) {
        self.groups.iter().enumerate().flat_map(|(i, g)| g.iter().map(move |r| (r.clone(), i))).unzip()
    }

    /// Lo que se fue o cambió de nombre no obliga a buscar de nuevo.
    pub fn forget(&mut self, gone: &[PathBuf], moved: &[(PathBuf, PathBuf)]) {
        let under = |p: &str, dirs: &[PathBuf]| dirs.iter().any(|d| std::path::Path::new(p).starts_with(d));
        for g in &mut self.groups {
            g.retain_mut(|r| {
                for (from, to) in moved {
                    if let Ok(rest) = std::path::Path::new(&r.path).strip_prefix(from) {
                        let to = if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) };
                        r.path = to.to_string_lossy().into_owned();
                        break;
                    }
                }
                !under(&r.path, gone)
            });
        }
        self.groups.retain(|g| g.len() > 1);
        self.changed = true;
    }
}

impl Main {
    pub(crate) fn find_repeated(&mut self, ctx: &egui::Context) {
        self.text.clear();
        (self.kind, self.label) = (None, None);
        self.go(None);
        let ctx = ctx.clone();
        let work = Repeated::start(Arc::clone(&self.core.store), Arc::new(move || ctx.request_repaint()));
        self.repeated = Some(Copies { work: Some(work), groups: Vec::new(), error: None, changed: true });
    }

    pub(crate) fn leave_repeated(&mut self) {
        self.repeated = None;
    }

    pub(crate) fn receive_repeated(&mut self) {
        let Some(c) = &mut self.repeated else { return };
        let Some(r) = c.work.as_ref().and_then(|w| w.found.try_recv().ok()) else { return };
        match r {
            Ok(g) => c.groups = g,
            Err(e) => c.error = Some(e),
        }
        (c.work, c.changed) = (None, true);
    }

    /// Lo que va en lugar de la ruta.
    pub(crate) fn repeated_bar(&mut self, ui: &mut Ui) {
        let Some(copies) = &self.repeated else { return };
        let c = crate::pane::colors(ui);
        let (mut choose, mut again) = (false, false);
        let margin = egui::Margin { left: 12, right: 8, top: 5, bottom: 5 };
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(theme::density(ui.ctx()).control_height());
                ui.label(RichText::new(pick("Duplicate files", "Archivos repetidos")).color(c.text));
                if !copies.groups.is_empty() {
                    let n = copies.groups.len() as u64;
                    let what = if n == 1 { pick("group", "grupo") } else { pick("groups", "grupos") };
                    let extra = pick("in copies", "en copias");
                    let t = format!("{} {what} · {} {extra}", text::count(n), text::size(copies.extra()));
                    ui.label(RichText::new(t).small().color(c.text_muted));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if copies.work.is_none() {
                        again = ui.button(pick("Search again", "Buscar otra vez")).clicked();
                    }
                    if !copies.groups.is_empty() {
                        let tip = pick(
                            "Selects all but the oldest of each group. Nothing is deleted until you say so.",
                            "Elige todos menos el más antiguo de cada grupo. No se borra nada hasta que tú lo digas.",
                        );
                        choose = ui.button(pick("Choose the copies", "Elegir las copias")).on_hover_text(tip).clicked();
                    }
                });
            });
        });
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, c.separator));
        ui.add_space(1.0);
        if choose {
            self.choose_copies();
        }
        if again {
            self.find_repeated(&ui.ctx().clone());
        }
    }

    fn choose_copies(&mut self) {
        let Some(c) = &self.repeated else { return };
        let copies: HashSet<&str> = c.groups.iter().flat_map(|g| g.iter().skip(1)).map(|r| r.path.as_str()).collect();
        let (rows, _) = c.rows();
        let key = |i: usize| rows.get(i).map_or(0, |r| r.rec.id);
        self.list.selection.clear();
        for (i, _) in rows.iter().enumerate().filter(|(_, r)| copies.contains(r.path.as_str())) {
            self.list.selection.click(i, egui::Modifiers::COMMAND, &key);
        }
    }

    /// Mientras se busca, o si no hay nada. `false` si hay una lista que enseñar.
    pub(crate) fn repeated_empty(&mut self, ui: &mut Ui) -> bool {
        let Some(c) = &self.repeated else { return false };
        if let Some(w) = &c.work {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() / 3.0).max(16.0));
                ui.label(pick("Comparing the contents of your files…", "Comparando el contenido de tus archivos…"));
                ui.add_space(8.0);
                ui.add_sized(vec2(260.0, 8.0), egui::ProgressBar::new(w.progress()));
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
            return true;
        }
        if c.groups.is_empty() {
            let body = c.error.clone().unwrap_or_else(|| {
                pick(
                    "No two files in your folders have the same contents.",
                    "En tus carpetas no hay dos archivos con el mismo contenido.",
                )
                .into()
            });
            EmptyState::new(Icon::Check, pick("No duplicates", "No hay repetidos")).body(&body).show(ui);
            return true;
        }
        false
    }
}

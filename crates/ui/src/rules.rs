//! Las reglas por carpeta: cuáles hay y cómo quitarlas.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use egui::{Context, RichText, Ui};
use iurefficient_ui::{Severity, icons, icons::Icon, pick, primary_button, theme};
use iurefiles_engine::organize::{Order, Outcome};
use iurefiles_model::{Label, Rule};
use iurefiles_store::org::State;

use crate::app::{Main, folder_name};
use crate::organize::chip;
use crate::text;
use crate::work::{Dialog, buttons, modal};

/// La ventanita de las reglas.
pub(crate) struct Rules {
    /// Las carpetas que ya no están. Se pregunta aparte: un disco de red puede tardar.
    asking: Receiver<HashSet<String>>,
    missing: HashSet<String>,
    /// Vínculos que puso cada una, de este momento.
    count: HashMap<u64, u64>,
    of: Option<Arc<State>>,
    /// La que se está por quitar.
    leaving: Option<u64>,
}

impl Main {
    pub(crate) fn show_rules(&mut self, ctx: &Context) {
        let folders: Vec<String> = self.shelf.now.rules.values().map(|r| r.folder.clone()).collect();
        if folders.is_empty() {
            let msg = pick(
                "There are no rules yet. Choose a folder, press Tag or link, and tick «Also what arrives later».",
                "Todavía no hay reglas. Elige una carpeta, entra a Etiquetar o ligar y marca «También lo que llegue después».",
            );
            self.toasts.push(Severity::Info, msg, None, 9.0);
            return;
        }
        let (tx, asking) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let gone = folders.into_iter().filter(|f| !Path::new(f).is_dir()).collect();
            let _ = tx.send(gone);
            ctx.request_repaint();
        });
        let (missing, count) = (HashSet::new(), HashMap::new());
        self.dialog = Some(Dialog::Rules(Rules { asking, missing, count, of: None, leaving: None }));
    }

    /// Cómo salió crear o quitar una regla.
    pub(crate) fn ruled(&mut self, o: &Outcome) {
        match &o.order {
            Order::Rule { .. } if o.skipped > 0 => {
                let msg = pick(
                    "That folder is not in your index. Add it first.",
                    "Esa carpeta no está en tu índice. Agrégala primero.",
                );
                self.toasts.push(Severity::Warning, msg, None, 6.0);
            }
            Order::Rule { folder, label } => {
                let mut msg = format!(
                    "{} «{}» {} «{}»",
                    pick("What arrives in", "Lo que llegue a"),
                    folder_name(folder),
                    pick("will be linked to", "se ligará a"),
                    label.name
                );
                if o.n > 0 {
                    msg = format!("{msg} · {}", text::files(o.n));
                }
                let id = self.toasts.push(Severity::Success, msg, Some(pick("Undo", "Deshacer")), 8.0);
                self.rule_toasts.insert(id, (folder.clone(), label.name.clone()));
            }
            _ => {
                let msg = pick("Rule removed", "Regla quitada");
                self.toasts.push(Severity::Success, msg, None, 4.0);
            }
        }
    }

    pub(crate) fn undo_rule(&self, folder: &Path, label: &str) {
        let now = self.core.store.org().now();
        let mine = |r: &&Rule| now.labels.get(&r.label).is_some_and(|l| l.name == label);
        if let Some(r) = now.rules_at(&folder.to_string_lossy()).find(mine) {
            self.core.org.send(Order::RemoveRule { id: r.id, links: true });
        }
    }

    pub(crate) fn send_rules(&self, folders: &[PathBuf], labels: &[Label]) {
        for folder in folders {
            for label in labels {
                self.core.org.send(Order::Rule { folder: folder.clone(), label: label.clone() });
            }
        }
    }

    /// Dejar de ligar lo nuevo; lo ya ligado se queda.
    pub(crate) fn stop_rules(&self, folders: &[PathBuf]) {
        for f in folders {
            for r in self.shelf.now.rules_at(&f.to_string_lossy()) {
                self.core.org.send(Order::RemoveRule { id: r.id, links: false });
            }
        }
    }

    pub(crate) fn rules_ui(&mut self, ctx: &Context, mut d: Rules) -> Option<Dialog> {
        let now = Arc::clone(&self.shelf.now);
        if now.rules.is_empty() {
            return None;
        }
        if let Ok(m) = d.asking.try_recv() {
            d.missing = m;
        }
        if !d.of.as_ref().is_some_and(|o| Arc::ptr_eq(o, &now)) {
            d.count = count(&now);
            d.of = Some(Arc::clone(&now));
        }
        let mut all: Vec<&Rule> = now.rules.values().collect();
        all.sort_by(|a, b| (&a.folder, a.id).cmp(&(&b.folder, b.id)));
        let (mut done, mut go) = (false, None);
        let closed = modal(ctx, "reglas", 560.0, |ui| {
            let c = theme::colors(ui);
            ui.heading(pick("Folder rules", "Reglas por carpeta"));
            ui.add_space(4.0);
            ui.label(
                RichText::new(pick(
                    "What is in these folders, or arrives later, is linked by itself. What you say about a particular file always wins.",
                    "Lo que está en estas carpetas, o llegue después, se liga solo. Lo que digas de un archivo en particular siempre manda.",
                ))
                .color(c.text_muted),
            );
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for r in all {
                    if self.rule_row(ui, r, &now, &mut d) {
                        go = Some(PathBuf::from(&r.folder));
                    }
                    ui.separator();
                }
            });
            ui.add_space(8.0);
            buttons(ui, |ui| done = primary_button(ui, pick("Close", "Cerrar")).clicked());
        });
        if go.is_some() {
            self.go(go);
            return None;
        }
        (!done && !closed).then_some(Dialog::Rules(d))
    }

    /// `true` para ir a su carpeta.
    fn rule_row(&mut self, ui: &mut Ui, r: &Rule, now: &State, d: &mut Rules) -> bool {
        let c = theme::colors(ui);
        let gone = d.missing.contains(&r.folder);
        let n = d.count.get(&r.id).copied().unwrap_or(0);
        let mut go = false;
        ui.horizontal(|ui| {
            let name = RichText::new(folder_name(Path::new(&r.folder))).strong();
            let link = ui.add_enabled(!gone, egui::Link::new(name));
            go = link.on_hover_text(pick("Go to the folder", "Ir a la carpeta")).clicked();
            if let Some(l) = now.labels.get(&r.label) {
                chip(ui, l, false);
            }
            // Los que ligó el usuario no se cuentan: no son de la regla.
            if n > 0 {
                ui.label(RichText::new(text::files(n)).small().color(c.text_muted));
            }
            buttons(ui, |ui| {
                let remove = pick("Remove", "Quitar");
                let b = icons::icon_button(ui, Icon::Close, remove, true);
                if b.clicked() {
                    d.leaving = (d.leaving != Some(r.id)).then_some(r.id);
                }
            });
        });
        let path = RichText::new(text::short_path(&r.folder)).small().color(c.text_muted);
        ui.add(egui::Label::new(path).truncate());
        if gone {
            let t = pick("This folder is no longer there.", "Esta carpeta ya no está.");
            ui.label(RichText::new(t).small().color(c.warning));
        }
        if d.leaving == Some(r.id) {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let remove = |links| self.core.org.send(Order::RemoveRule { id: r.id, links });
                let only = pick("Remove only the rule", "Quitar solo la regla");
                let tip = pick("What is already linked stays that way", "Lo que ya está ligado se queda así");
                if ui.button(only).on_hover_text(tip).clicked() {
                    remove(false);
                }
                let too = format!("{} ({})", pick("Also its links", "También sus vínculos"), text::count(n));
                let tip = pick("The ones you made stay", "Los que pusiste tú se quedan");
                if n > 0 && ui.button(too).on_hover_text(tip).clicked() {
                    remove(true);
                }
            });
        }
        go
    }
}

fn count(s: &State) -> HashMap<u64, u64> {
    let mut by: HashMap<(&Path, u64), u64> = HashMap::new();
    s.rules.values().for_each(|r| {
        by.insert((Path::new(&r.folder), r.label), r.id);
    });
    let mut out = HashMap::new();
    for f in s.files.values().filter(|f| f.here().is_some()) {
        for l in &f.ruled {
            // La más cercana que lo diga.
            if let Some(r) = Path::new(&f.path).ancestors().skip(1).find_map(|d| by.get(&(d, *l))) {
                *out.entry(*r).or_default() += 1;
            }
        }
    }
    out
}

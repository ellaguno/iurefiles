//! Sugerencias: de quién parece ser cada archivo y por qué. El motor las calcula; aquí se contestan.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Align, Color32, Layout, RichText, Ui};
use iurefficient_ui::{EmptyState, Icon, Severity, pick, primary_button, segmented, theme};
use iurefiles_engine::organize::Order;
use iurefiles_engine::suggest::{Hint, Suggested, Trust, Why};
use iurefiles_engine::{Row, Status};
use iurefiles_model::{Label, LabelKind};
use iurefiles_store::{Marks, Part};

use crate::app::Main;
use crate::organize::chip;
use crate::text;

/// Mientras se indexa, no se rehacen más seguido que esto.
const REFRESH: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct Hints {
    /// Con ellas a la vista.
    pub on: bool,
    /// También las de confianza media.
    all: bool,
    now: Vec<Suggested>,
    ready: bool,
    error: Option<String>,
    /// Con qué versión del índice y de los vínculos se pidieron, y cuándo.
    asked: Option<(u64, u64, Instant)>,
    /// Lo contestado que quizá el motor todavía no sabe.
    answered: HashSet<(String, u64)>,
    /// Hay que rehacer la lista.
    pub changed: bool,
    /// Seguras y todas.
    pub count: (usize, usize),
}

/// Por qué se sugiere: el nombre, marcado en su color, y el motivo.
#[derive(Clone)]
pub(crate) struct Told {
    pub text: String,
    pub marks: Marks,
    pub ink: Color32,
}

/// Lo que se enseña en la lista: los archivos, su grupo y el motivo de cada uno.
pub(crate) type Listed = (Vec<Row>, Vec<usize>, Vec<Told>);

pub(crate) fn reason(w: &Why) -> String {
    match w {
        Why::Key { key, at: Part::Body } => format!("{} «{key}»", pick("The text says", "El texto dice")),
        Why::Key { key, at: Part::Name } => format!("{} «{key}»", pick("Its name has", "Su nombre tiene")),
        Why::Key { key, at: Part::Folder } => format!("{} «{key}»", pick("Its folder has", "Su carpeta tiene")),
        Why::Name { name, at: Part::Body } => format!("{} «{name}»", pick("The text mentions", "El texto menciona a")),
        Why::Name { name, at: Part::Name } => format!("{} «{name}»", pick("The file is named", "El archivo se llama")),
        Why::Name { name, at: Part::Folder } => {
            format!("{} «{name}»", pick("It is in the folder", "Está en la carpeta"))
        }
        Why::Siblings { n, all } => {
            let (n, all) = (text::count(*n as u64), text::count(*all as u64));
            format!(
                "{n} {} {all} {}",
                pick("of", "de"),
                pick("files in its folder already are", "archivos de su carpeta ya lo son")
            )
        }
    }
}

fn reasons(h: &Hint) -> String {
    h.why.iter().take(3).map(reason).collect::<Vec<_>>().join(" · ")
}

impl Main {
    /// Recoge lo calculado y lo vuelve a pedir si cambió el índice o algún vínculo.
    pub(crate) fn refresh_hints(&mut self, ctx: &egui::Context, status: &Status) {
        let h = &mut self.hints;
        while let Ok(r) = self.core.suggester.found.try_recv() {
            match r {
                Ok(all) => (h.now, h.error) = (all, None),
                Err(e) => h.error = Some(e),
            }
            (h.ready, h.changed) = (true, true);
        }
        if self.hints.changed {
            self.count_hints();
            // A la vista, falta rehacer la lista.
            self.hints.changed = self.hints.on;
        }
        let org = self.core.store.org();
        let (seen, rev) = (status.generation, org.rev());
        let due = match self.hints.asked {
            Some((s, r, _)) if (s, r) == (seen, rev) => return,
            Some((_, r, at)) if r == rev => REFRESH.saturating_sub(at.elapsed()),
            _ => Duration::ZERO,
        };
        if !due.is_zero() {
            ctx.request_repaint_after(due);
            return;
        }
        if status.ready {
            self.hints.asked = Some((seen, rev, Instant::now()));
            self.core.suggester.ask();
        }
    }

    fn count_hints(&mut self) {
        self.hints.count = (self.shown_hints(false).count(), self.shown_hints(true).count());
    }

    /// Lo que falta por contestar de un archivo.
    fn open_hints<'a>(&'a self, s: &'a Suggested, all: bool) -> impl Iterator<Item = (&'a Label, &'a Hint)> {
        let f = self.shelf.now.at_path(&s.row.path);
        s.hints.iter().filter(move |h| all || h.trust == Trust::High).filter_map(move |h| {
            let known = f.is_some_and(|f| f.labels.contains(&h.label) || f.refused.contains(&h.label));
            let known = known || self.hints.answered.contains(&(s.row.path.clone(), h.label));
            Some((self.shelf.now.labels.get(&h.label).filter(|_| !known)?, h))
        })
    }

    fn shown_hints(&self, all: bool) -> impl Iterator<Item = (&Suggested, &Label, &Hint)> {
        self.hints.now.iter().filter_map(move |s| self.open_hints(s, all).next().map(|(l, h)| (s, l, h)))
    }

    /// Juntos los de la misma carpeta y la misma etiqueta: así se contestan de una vez.
    pub(crate) fn list_hints(&mut self) -> Listed {
        self.count_hints();
        let (mut rows, mut groups, mut told) = (Vec::new(), Vec::new(), Vec::new());
        let mut last: Option<(u64, Option<&Path>)> = None;
        let mut n = 0;
        for (s, l, h) in self.shown_hints(self.hints.all) {
            let at = (l.id, Path::new(&s.row.path).parent());
            n += usize::from(last.is_some_and(|x| x != at));
            last = Some(at);
            rows.push(s.row.clone());
            groups.push(n);
            let text = format!("{}  {}", l.name, reasons(h));
            told.push(Told { text, marks: std::iter::once(0..l.name.len()).collect(), ink: crate::organize::color(l) });
        }
        (rows, groups, told)
    }

    /// Las del archivo que se está viendo.
    pub(crate) fn hints_of(&self, path: &str) -> Vec<(Label, Hint)> {
        let one = self.hints.now.iter().find(|s| s.row.path == path);
        one.into_iter().flat_map(|s| self.open_hints(s, true)).map(|(l, h)| (l.clone(), h.clone())).take(3).collect()
    }

    pub(crate) fn show_hints(&mut self) {
        self.text.clear();
        (self.kind, self.label) = (None, None);
        self.go(None);
        self.show_results();
        (self.hints.on, self.hints.changed) = (true, true);
    }

    pub(crate) fn answer(&mut self, pairs: Vec<(PathBuf, u64)>, yes: bool) {
        let Some((_, label)) = pairs.first() else { return };
        let name = self.shelf.now.labels.get(label).map(|l| l.name.clone()).unwrap_or_default();
        let one = pairs.iter().all(|(_, l)| l == label);
        let n = text::files(pairs.len() as u64);
        let msg = match (yes, one) {
            (true, true) => format!("{n} {} «{name}»", pick("linked to", "con")),
            (true, false) => format!("{n} {}", pick("linked", "con su cliente, proyecto o contacto")),
            (false, _) => format!("{n}: {}", pick("it won't be suggested again", "no se vuelve a sugerir")),
        };
        self.hints.answered.extend(pairs.iter().map(|(p, l)| (p.to_string_lossy().into_owned(), *l)));
        self.hints.changed = true;
        // Lo siguiente queda en el mismo renglón.
        self.keep_place = self.first_chosen().filter(|_| self.hints.on);
        self.core.org.send(Order::Answer { pairs: pairs.clone(), yes: Some(yes) });
        let id = self.toasts.push(Severity::Success, msg, Some(pick("Undo", "Deshacer")), 8.0);
        self.hint_toasts.insert(id, pairs);
    }

    /// Como si no se hubiera contestado.
    pub(crate) fn unanswer(&mut self, pairs: Vec<(PathBuf, u64)>) {
        for (p, l) in &pairs {
            self.hints.answered.remove(&(p.to_string_lossy().into_owned(), *l));
        }
        self.core.org.send(Order::Answer { pairs, yes: None });
    }

    /// Nada de lo contestado llegó a guardarse.
    pub(crate) fn answers_failed(&mut self, pairs: &[(PathBuf, u64)]) {
        for (p, l) in pairs {
            self.hints.answered.remove(&(p.to_string_lossy().into_owned(), *l));
        }
        self.hints.changed = true;
    }

    /// Lo que va en lugar de la ruta.
    pub(crate) fn hints_bar(&mut self, ui: &mut Ui) {
        let c = crate::pane::colors(ui);
        let chosen: HashSet<u64> = self.chosen_rows().map(|r| r.rec.id).collect();
        let (mut yes, mut no) = (false, false);
        let (sure, all) = self.hints.count;
        let n = if chosen.is_empty() { if self.hints.all { all } else { sure } } else { chosen.len() };
        let margin = egui::Margin { left: 12, right: 8, top: 5, bottom: 5 };
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(theme::density(ui.ctx()).control_height());
                ui.label(RichText::new(pick("Suggestions", "Sugerencias")).color(c.text));
                if all > 0 {
                    let mut i = usize::from(self.hints.all);
                    let ways = [
                        (0, format!("{} {}", pick("Sure", "Seguras"), text::count(sure as u64))),
                        (1, format!("{} {}", pick("All", "Todas"), text::count(all as u64))),
                    ];
                    let ways = ways.each_ref().map(|(i, t)| (*i, t.as_str()));
                    if segmented(ui, &mut i, &ways).changed() {
                        (self.hints.all, self.hints.changed) = (i == 1, true);
                        self.list.selection.clear();
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Lo menos seguro se acepta mirándolo, no todo de golpe.
                    if n == 0 || self.hints.all && chosen.is_empty() {
                        return;
                    }
                    let label = match n {
                        1 => pick("Link it", "Ligarlo").to_string(),
                        _ => format!("{} {}", pick("Link the", "Ligar los"), text::count(n as u64)),
                    };
                    yes = primary_button(ui, &label).clicked();
                    if !chosen.is_empty() {
                        let tip = pick("It won't be suggested again", "No se vuelve a sugerir");
                        let label = if n == 1 { pick("It isn't", "No es") } else { pick("They aren't", "No son") };
                        no = ui.button(label).on_hover_text(tip).clicked();
                    }
                });
            });
        });
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, c.separator));
        ui.add_space(1.0);
        if yes || no {
            let all = self.shown_hints(self.hints.all);
            let on = |s: &Suggested| chosen.is_empty() || chosen.contains(&s.row.rec.id);
            let pairs = all.filter(|(s, _, _)| on(s)).map(|(s, l, _)| (PathBuf::from(&s.row.path), l.id)).collect();
            self.answer(pairs, yes);
        }
    }

    /// Si no hay nada que sugerir. `false` si hay una lista que enseñar.
    pub(crate) fn hints_empty(&mut self, ui: &mut Ui) -> bool {
        if !self.hints.on {
            return false;
        }
        let (sure, all) = self.hints.count;
        if if self.hints.all { all } else { sure } > 0 {
            return false;
        }
        let none = !self.shelf.now.labels.values().any(|l| l.kind != LabelKind::Etiqueta);
        let (title, body, action) = if let Some(e) = &self.hints.error {
            (pick("No suggestions", "Sin sugerencias"), e.as_str(), None)
        } else if !self.hints.ready {
            (pick("Looking…", "Buscando…"), "", None)
        } else if none {
            (
                pick("Whose are your files?", "¿De quién son tus archivos?"),
                pick(
                    "Bring your clients and projects from Iurefficient, or create them here with their tax ID, email or case number, and IureFiles will find their files. The comparison happens on your computer.",
                    "Trae tus clientes y proyectos de Iurefficient, o créalos aquí con su RFC, correo o número de expediente, e IureFiles encuentra sus archivos. La comparación se hace en tu equipo.",
                ),
                Some(if self.has_catalog() {
                    pick("Bring them…", "Traerlos…")
                } else {
                    pick("Create…", "Crear…")
                }),
            )
        } else if all > 0 {
            (
                pick("No sure suggestions left", "No quedan sugerencias seguras"),
                pick("There are others worth a look.", "Hay otras que conviene revisar."),
                Some(pick("See them all", "Ver todas")),
            )
        } else {
            (
                pick("All caught up", "Todo al día"),
                pick(
                    "To get more, edit a client, project or contact and add its tax ID, email or case number.",
                    "Para tener más, edita un cliente, proyecto o contacto y agrega su RFC, correo o número de expediente.",
                ),
                None,
            )
        };
        let mut e = EmptyState::new(Icon::Sparkle, title).body(body);
        if let Some(a) = action {
            e = e.action(a);
        }
        if e.show(ui) {
            if none && self.has_catalog() {
                self.show_accounts(ui.ctx());
            } else if none {
                self.ask_new_client();
            } else {
                (self.hints.all, self.hints.changed) = (true, true);
            }
        }
        true
    }
}

/// Lo sugerido para el archivo a la vista. Devuelve la respuesta, si la hubo.
pub(crate) fn ask_ui(ui: &mut Ui, hints: &[(Label, Hint)]) -> Option<(u64, bool)> {
    let c = theme::colors(ui);
    let mut out = None;
    for (l, h) in hints {
        ui.add_space(6.0);
        let frame = egui::Frame::new().fill(theme::blend(c.surface, c.accent.gamma_multiply(0.07)));
        frame.corner_radius(8.0).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal_wrapped(|ui| {
                ui.label(pick("Is it from", "¿Es de"));
                chip(ui, l, false);
                ui.label("?");
            });
            let why = RichText::new(reasons(h)).font(theme::small_font(ui.ctx())).color(c.text_muted);
            ui.add(egui::Label::new(why).wrap());
            ui.horizontal(|ui| {
                if ui.button(pick("Yes, link it", "Sí, ligarlo")).clicked() {
                    out = Some((l.id, true));
                }
                if ui.button(pick("It isn't", "No es")).clicked() {
                    out = Some((l.id, false));
                }
            });
        });
        ui.add_space(4.0);
    }
    out
}

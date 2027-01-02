//! Etiquetas, clientes, proyectos y contactos: sus colores, sus secciones en la barra lateral y las
//! ventanitas para ligarlos. Los cambios los hace el organizador del motor; aquí se piden.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Color32, Context, Key, Painter, Rect, Response, RichText, Sense, Stroke, TextEdit, Ui, pos2, vec2};
use iurefficient_ui::{Icon, Severity, icons, pick, primary_button, sidebar_item, theme};
use iurefiles_engine::organize::{Order, Outcome};
use iurefiles_model::{Label, LabelKind, Linked, Saved};
use iurefiles_store::Org;
use iurefiles_store::org::{State, fold};

use crate::app::{Confirm, Main, Picking, folder_name};
use crate::commands::Cmd;
use crate::sidebar::{paint_icon, side_row};
use crate::work::{Dialog, buttons, modal};
use crate::{desktop, text};

/// Se distinguen entre sí y se leen en los dos temas.
const COLORS: [[u8; 3]; 10] = [
    [0x3b, 0x82, 0xf6],
    [0x10, 0xa3, 0x7f],
    [0xe0, 0x7b, 0x12],
    [0xd9, 0x46, 0x6f],
    [0x8b, 0x5c, 0xf6],
    [0x0e, 0x9f, 0xb8],
    [0xb4, 0x8a, 0x0b],
    [0xdc, 0x44, 0x37],
    [0x6b, 0x8e, 0x23],
    [0x7a, 0x86, 0x99],
];
/// Puntos de color que se pintan junto a un nombre.
const DOTS: usize = 4;
/// Renglones de la lista para ligar; con más, se escribe para encontrar.
const MAX_ROWS: usize = 200;

pub fn color(l: &Label) -> Color32 {
    let [r, g, b] = COLORS.get(usize::from(l.color) % COLORS.len()).copied().unwrap_or([0x7a, 0x86, 0x99]);
    Color32::from_rgb(r, g, b)
}

pub fn icon(k: LabelKind) -> Icon {
    match k {
        LabelKind::Etiqueta => Icon::Tag,
        LabelKind::Cliente => Icon::Person,
        LabelKind::Proyecto => Icon::Board,
        LabelKind::Contacto => Icon::Contacts,
    }
}

pub fn kind_name(k: LabelKind) -> &'static str {
    match k {
        LabelKind::Etiqueta => pick("Tag", "Etiqueta"),
        LabelKind::Cliente => pick("Client", "Cliente"),
        LabelKind::Proyecto => pick("Project", "Proyecto"),
        LabelKind::Contacto => pick("Contact", "Contacto"),
    }
}

fn section_name(k: LabelKind) -> &'static str {
    match k {
        LabelKind::Etiqueta => pick("Tags", "Etiquetas"),
        LabelKind::Cliente => pick("Clients", "Clientes"),
        LabelKind::Proyecto => pick("Projects", "Proyectos"),
        LabelKind::Contacto => pick("Contacts", "Contactos"),
    }
}

/// Lo organizado, listo para dibujarse.
#[derive(Default)]
pub struct Shelf {
    rev: Option<u64>,
    pub now: Arc<State>,
    /// Por tipo y por nombre.
    pub sorted: Vec<(LabelKind, Vec<Label>)>,
    /// Sus nombres, listos para comparar: con un catálogo grande, rehacerlos en cada cuadro se nota.
    plain: HashMap<u64, Vec<String>>,
    /// Secciones que también enseñan lo que no tiene archivos.
    whole: HashSet<LabelKind>,
}

impl Shelf {
    pub fn refresh(&mut self, org: &Org) {
        let rev = org.rev();
        if self.rev != Some(rev) {
            self.now = org.now();
            let of = |k| (k, self.now.of_kind(k).into_iter().cloned().collect());
            self.sorted = LabelKind::ALL.map(of).into();
            let names = |l: &Label| std::iter::once(&l.name).chain(&l.aliases).map(|n| fold(n)).collect();
            self.plain = self.now.labels.values().map(|l| (l.id, names(l))).collect();
            self.rev = Some(rev);
        }
    }

    fn all(&self) -> impl Iterator<Item = &Label> {
        self.sorted.iter().flat_map(|(_, v)| v)
    }

    /// Su nombre y como también se le conoce, sin acentos ni mayúsculas.
    fn plain(&self, id: u64) -> &[String] {
        self.plain.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Lo del catálogo que todavía no tiene archivos no estorba en la barra.
    fn is_used(&self, l: &Label) -> bool {
        l.remote.as_ref().is_none_or(|r| r.own) || self.now.counts.get(&l.id).is_some_and(|n| *n > 0)
    }
}

/// Los colores de lo que tiene un archivo.
fn dots(s: &State, path: &str) -> Vec<Color32> {
    let Some(f) = s.at_path(path) else { return Vec::new() };
    f.labels.iter().filter_map(|l| s.labels.get(l)).take(DOTS).map(color).collect()
}

/// Pinta los puntos de un archivo, pegados a la derecha de `r`; devuelve lo que ocupan.
pub fn paint_dots(p: &Painter, r: Rect, s: &State, path: &str) -> f32 {
    let all = dots(s, path);
    let mut x = r.right() - 6.0;
    for c in all.iter().rev() {
        p.circle_filled(pos2(x, r.center().y), 4.0, *c);
        x -= 10.0;
    }
    if all.is_empty() { 0.0 } else { all.len() as f32 * 10.0 + 6.0 }
}

/// Una etiqueta como píldora de su color. Con `close`, lleva una cruz.
pub fn chip(ui: &mut Ui, l: &Label, close: bool) -> Response {
    let c = theme::colors(ui);
    let font = theme::small_font(ui.ctx());
    let max = ui.available_width().clamp(60.0, 200.0);
    let g = iurefficient_ui::widgets::text::elided(ui, &l.name, font, c.text, max - 34.0);
    let more = if close { 14.0 } else { 0.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 30.0 + more, g.size().y + 6.0), Sense::click());
    let p = ui.painter();
    let ink = color(l);
    let strong = if resp.hovered() { 0.32 } else { 0.18 };
    p.rect_filled(r, r.height() / 2.0, theme::blend(c.surface, ink.gamma_multiply(strong)));
    if resp.has_focus() {
        p.rect_stroke(r, r.height() / 2.0, Stroke::new(2.0, c.focus), egui::StrokeKind::Outside);
    }
    let at = Rect::from_center_size(pos2(r.left() + 13.0, r.center().y), vec2(12.0, 12.0));
    icons::paint(p, at, icon(l.kind), ink, ink);
    p.galley(pos2(at.right() + 4.0, r.center().y - g.size().y / 2.0), g, c.text);
    if close {
        let at = Rect::from_center_size(pos2(r.right() - 11.0, r.center().y), vec2(9.0, 9.0));
        icons::paint(p, at, Icon::Close, c.text_muted, c.text_muted);
    }
    let spoken = format!("{} «{}»", kind_name(l.kind), l.name);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &spoken));
    resp
}

/// Para la lista de «Etiquetar o ligar».
pub(crate) struct Assign {
    paths: Vec<PathBuf>,
    typed: String,
    fresh: bool,
    /// Lo que se acaba de marcar, mientras el organizador termina.
    marked: HashMap<u64, bool>,
    /// Son carpetas del índice: se puede pedir que lo que llegue después también.
    folders: bool,
    always: bool,
    /// Lo que se ligó desde esta ventanita, por si después se marca `always`.
    linked: Vec<Label>,
}

/// Para crear o cambiar una etiqueta.
pub(crate) struct Edit {
    label: Label,
    aliases: String,
    keys: String,
    /// Para encontrar a su cliente entre muchos.
    find: String,
    fresh: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    No,
    Some,
    All,
}

impl Main {
    fn shelf_label(&self, id: u64) -> Option<&Label> {
        self.shelf.now.labels.get(&id)
    }

    /// Filtra por una etiqueta, o deja de hacerlo si ya era esa.
    pub(crate) fn toggle_label(&mut self, id: u64, status: &iurefiles_engine::Status) {
        self.leave_lists();
        self.show_results();
        if self.label == Some(id) {
            self.label = None;
            return;
        }
        self.label = Some(id);
        // Fuera del índice no hay nada ligado.
        if self.under.as_ref().is_some_and(|u| !self.is_indexed(u, status)) {
            self.go(None);
        }
    }

    pub(crate) fn label_sections(&mut self, ui: &mut Ui, status: &iurefiles_engine::Status) {
        let mut toggle = None;
        for (kind, all) in std::mem::take(&mut self.shelf.sorted) {
            let id = kind.id();
            if !all.is_empty() && self.section(ui, id, section_name(kind)) {
                let whole = self.shelf.whole.contains(&kind);
                let shown = |l: &&Label| whole || self.label == Some(l.id) || self.shelf.is_used(l);
                let shown: Vec<Label> = all.iter().filter(shown).cloned().collect();
                if whole {
                    self.more_row(ui, kind, all.len(), true);
                }
                for l in shown.iter().take(MAX_ROWS) {
                    self.label_row(ui, l, 0.0, &mut toggle);
                    // Lo de un cliente se ve al elegirlo, o al elegir algo suyo.
                    let chosen = self.label.and_then(|c| self.shelf_label(c));
                    if kind == LabelKind::Cliente && chosen.is_some_and(|c| c.id == l.id || c.client == Some(l.id)) {
                        let now = Arc::clone(&self.shelf.now);
                        for k in [LabelKind::Proyecto, LabelKind::Contacto] {
                            let own = |x: &&Label| x.client == Some(l.id) && self.shelf.is_used(x);
                            let own: Vec<&Label> = now.of_kind(k).into_iter().filter(own).collect();
                            for x in own {
                                self.label_row(ui, x, 16.0, &mut toggle);
                            }
                        }
                    }
                }
                if !whole && all.len() > shown.len() {
                    self.more_row(ui, kind, all.len(), false);
                }
                if shown.len() > MAX_ROWS {
                    let c = crate::pane::colors(ui);
                    let n = text::count((shown.len() - MAX_ROWS) as u64);
                    let t = format!(
                        "{} {n} {} {}:…",
                        pick("And", "Y"),
                        pick("more. Search for them with", "más. Búscalos con"),
                        kind.id()
                    );
                    ui.label(RichText::new(t).small().color(c.text_muted));
                }
            }
            self.shelf.sorted.push((kind, all));
        }
        if let Some(id) = toggle {
            self.toggle_label(id, status);
        }
    }

    /// Para ver también lo del catálogo que no tiene archivos.
    fn more_row(&mut self, ui: &mut Ui, kind: LabelKind, all: usize, whole: bool) {
        let label = if whole {
            pick("Only those with files", "Solo los que tienen archivos").to_string()
        } else {
            format!("{} {}", pick("See all", "Ver todos:"), text::count(all as u64))
        };
        let i = if whole { Icon::ChevronUp } else { Icon::ChevronDown };
        if sidebar_item(ui, Some(i), &label, 0, false).clicked() && !self.shelf.whole.remove(&kind) {
            self.shelf.whole.insert(kind);
        }
    }

    fn label_row(&mut self, ui: &mut Ui, l: &Label, indent: f32, toggle: &mut Option<u64>) {
        let n = self.shelf.now.counts.get(&l.id).copied().unwrap_or(0);
        let on = self.label == Some(l.id);
        // En una barra oscura, los tonos profundos no se verían.
        let ink = if crate::pane::colors(ui).dark {
            theme::blend(color(l), Color32::from_white_alpha(120))
        } else {
            color(l)
        };
        let r = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(indent);
                side_row(ui, |p, r, _, _| icons::paint(p, r, icon(l.kind), ink, ink), &l.name, n, on)
            })
            .inner;
        if r.clicked() {
            *toggle = Some(l.id);
        }
        r.context_menu(|ui| {
            if ui.button(pick("Edit…", "Editar…")).clicked() {
                self.dialog = Some(edit(l.clone()));
            }
            ui.separator();
            if ui.button(pick("Delete…", "Borrar…")).clicked() {
                self.confirm = Some(Confirm::RemoveLabel(l.id));
            }
        });
        let client = l.client.and_then(|c| self.shelf_label(c)).map(|c| format!("{}: {}", kind_name(c.kind), c.name));
        let also = (!l.aliases.is_empty())
            .then(|| format!("{} {}", pick("Also known as", "También conocido como"), l.aliases.join(", ")));
        let from = l.remote.as_ref().map(|r| format!("{} {}", pick("From", "Viene de"), r.instance));
        let tip: Vec<String> = client.into_iter().chain(also).chain(from).collect();
        if !tip.is_empty() {
            r.on_hover_text(tip.join("\n"));
        }
    }

    /// Búsquedas guardadas, repetidos, lo que no se encuentra, y crear algo nuevo.
    pub(crate) fn organize_section(&mut self, ui: &mut Ui) {
        if !self.section(ui, "organizar", pick("Organize", "Organizar")) {
            return;
        }
        let ctx = ui.ctx().clone();
        let now = Arc::clone(&self.shelf.now);
        let current = self.as_saved();
        for s in now.saved.values() {
            let on = Saved { id: 0, name: String::new(), ..s.clone() } == current;
            let r = sidebar_item(ui, Some(Icon::Star), &s.name, 0, on);
            if r.clicked() {
                self.open_saved(s);
            }
            r.context_menu(|ui| {
                if ui.button(pick("Rename…", "Renombrar…")).clicked() {
                    self.dialog = Some(Dialog::Save { saved: s.clone(), fresh: true });
                }
                if ui.button(pick("Delete", "Borrar")).clicked() {
                    self.core.org.send(Order::RemoveSaved(s.id));
                }
            });
            r.on_hover_text(self.describe(s));
        }
        let (sure, all) = self.hints.count;
        let name = pick("Suggestions", "Sugerencias");
        let spark = |p: &_, r, ink, a| icons::paint(p, r, Icon::Sparkle, ink, a);
        let r = side_row(ui, spark, name, (sure > 0).then_some(sure as u64), self.hints.on);
        let tip = pick(
            "Which client or project your files seem to be from",
            "De qué cliente o proyecto parecen ser tus archivos",
        );
        let more = format!(
            "{tip}\n{} {}",
            text::count(all as u64),
            pick("in all, with the less sure", "en total, con las menos seguras")
        );
        if r.on_hover_text(if all > sure { &more } else { tip }).clicked() {
            self.run(&ctx, Cmd::Hints);
        }
        let map = self.on_map();
        let paint = |p: &_, r, ink, a| crate::kinds::paint_cmd(p, r, Cmd::ViewMap, ink, a);
        let r = paint_icon(ui, &paint, pick("What takes up space", "Qué ocupa espacio"), map);
        if r.on_hover_text(Cmd::ViewMap.tip(&ctx)).clicked() {
            self.run(&ctx, if map { Cmd::ViewList } else { Cmd::ViewMap });
        }
        let copies = pick("Duplicate files", "Archivos repetidos");
        if row_with(ui, Icon::Sheet, copies, self.repeated.is_some()).clicked() {
            self.run(&ctx, Cmd::Repeated);
        }
        if !now.rules.is_empty() {
            let folder = |p: &_, r, ink, a| icons::paint(p, r, Icon::Folder, ink, a);
            let r = side_row(ui, folder, Cmd::Rules.label(), now.rules.len() as u64, false);
            let tip = pick("What is linked by itself when it arrives", "Lo que se liga solo cuando llega");
            if r.on_hover_text(tip).clicked() {
                self.run(&ctx, Cmd::Rules);
            }
        }
        if now.lost > 0 {
            let warn = theme::colors(ui).warning;
            let name = pick("Not found", "Sin encontrar");
            let r = side_row(ui, |p, r, _, _| icons::paint(p, r, Icon::Warning, warn, warn), name, now.lost, false);
            let tip = pick(
                "Files with tags or links that were moved or deleted outside IureFiles",
                "Archivos con etiquetas o vínculos que se movieron o borraron fuera de IureFiles",
            );
            if r.on_hover_text(tip).clicked() {
                self.run(&ctx, Cmd::Lost);
            }
        }
        if sidebar_item(ui, Some(Icon::Plus), Cmd::NewLabel.label(), 0, false).clicked() {
            self.run(&ctx, Cmd::NewLabel);
        }
    }

    /// Lo que se está buscando, como se guardaría.
    pub(crate) fn as_saved(&self) -> Saved {
        Saved {
            text: self.text.trim().to_string(),
            kind: self.kind,
            under: self.under.as_ref().map(|u| u.to_string_lossy().into_owned()),
            label: self.label,
            ..Saved::default()
        }
    }

    fn describe(&self, s: &Saved) -> String {
        let label = s.label.and_then(|l| self.shelf_label(l)).map(|l| l.name.clone());
        let kind = s.kind.map(|k| text::kind_label(k).to_string());
        let parts = [Some(s.text.clone()).filter(|t| !t.is_empty()), label, kind, s.under.clone()];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    fn open_saved(&mut self, s: &Saved) {
        self.go(s.under.as_ref().map(PathBuf::from));
        (self.text, self.kind, self.label) = (s.text.clone(), s.kind, s.label);
    }

    pub(crate) fn ask_save_search(&mut self) {
        let mut s = self.as_saved();
        if s == Saved::default() {
            let msg = pick("First search or filter something.", "Primero busca o filtra algo.");
            self.toasts.push(Severity::Info, msg, None, 3.0);
            return;
        }
        let label = s.label.and_then(|l| self.shelf_label(l)).map(|l| l.name.clone());
        let place = s.under.as_deref().map(|u| folder_name(Path::new(u)));
        let kind = s.kind.map(|k| text::kind_label(k).to_string());
        let names = [Some(s.text.clone()).filter(|t| !t.is_empty()), label, kind, place];
        s.name = names.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        self.dialog = Some(Dialog::Save { saved: s, fresh: true });
    }

    pub(crate) fn ask_assign(&mut self) {
        let paths = self.chosen();
        if !paths.is_empty() {
            let status = self.core.engine.status();
            let folders = self.chosen_dirs() && paths.iter().all(|p| self.is_indexed(p, &status));
            let ruled = |p: &PathBuf| self.shelf.now.rules_at(&p.to_string_lossy()).next().is_some();
            let always = folders && paths.iter().any(ruled);
            let (typed, marked) = (String::new(), HashMap::new());
            self.dialog =
                Some(Dialog::Assign(Assign { paths, typed, fresh: true, marked, folders, always, linked: Vec::new() }));
        }
    }

    pub(crate) fn ask_new_label(&mut self) {
        self.dialog = Some(edit(self.new_label(LabelKind::Etiqueta, "")));
    }

    pub(crate) fn ask_new_client(&mut self) {
        self.dialog = Some(edit(self.new_label(LabelKind::Cliente, "")));
    }

    fn new_label(&self, kind: LabelKind, name: &str) -> Label {
        // Un color distinto cada vez, mientras alcancen.
        let color = (self.shelf.now.labels.len() % COLORS.len()) as u8;
        Label { kind, name: name.trim().to_string(), color, ..Label::default() }
    }

    /// Recoge lo que terminó el organizador.
    pub(crate) fn receive_org(&mut self) {
        while let Ok(o) = self.core.org.done.try_recv() {
            self.organized(o);
        }
        if self.label.is_some_and(|l| !self.core.store.org().now().labels.contains_key(&l)) {
            self.label = None;
        }
    }

    fn organized(&mut self, o: Outcome) {
        if let Some(e) = o.error {
            let msg = format!("{} {e}", pick("It could not be saved:", "No se pudo guardar:"));
            self.toasts.push(Severity::Error, msg, None, 9.0);
            if let Order::Answer { pairs, .. } = &o.order {
                self.answers_failed(pairs);
            }
            return;
        }
        let msg = match &o.order {
            Order::Link { .. } if o.n == 0 && o.skipped > 0 => {
                let msg = pick(
                    "Not in your index yet: add its folder to tag it.",
                    "Todavía no está en tu índice: agrega su carpeta para poder etiquetarlo.",
                );
                self.toasts.push(Severity::Warning, msg, None, 6.0);
                return;
            }
            Order::Link { paths, label, on } if o.skipped > 0 || o.n != paths.len() as u64 => {
                let verb = if *on { pick("linked to", "con") } else { pick("no longer in", "ya sin") };
                let mut m = format!("{} {verb} «{}»", text::files(o.n), label.name);
                if o.skipped > 0 {
                    m = format!("{m} · {} {}", text::count(o.skipped), pick("not in the index", "fuera del índice"));
                }
                m
            }
            Order::Rule { .. } | Order::RemoveRule { .. } => return self.ruled(&o),
            Order::Export(p) => {
                format!("{} «{}» · {}", pick("Exported to", "Exportado a"), folder_name(p), text::files(o.n))
            }
            Order::Import(_) => {
                let mut m = format!("{} {}", pick("Imported:", "Importado:"), text::files(o.n));
                if o.skipped > 0 {
                    let rest = pick("will be looked for by their contents", "se buscarán por su contenido");
                    m = format!("{m} · {} {rest}", text::count(o.skipped));
                    self.core.engine.send(iurefiles_engine::Command::Rescan);
                }
                m
            }
            Order::Found { .. } if o.skipped > 0 => {
                let msg = pick(
                    "That file is not in your index. Add its folder first.",
                    "Ese archivo no está en tu índice. Agrega primero su carpeta.",
                );
                self.toasts.push(Severity::Warning, msg, None, 6.0);
                return;
            }
            _ => return,
        };
        self.toasts.push(Severity::Success, msg, None, 5.0);
    }

    pub(crate) fn assign_ui(&mut self, ctx: &Context, mut a: Assign) -> Option<Dialog> {
        let now = Arc::clone(&self.shelf.now);
        let marks = marks(&now, &a.paths);
        let mark = |a: &Assign, id: u64| match a.marked.get(&id) {
            Some(true) => Mark::All,
            Some(false) => Mark::No,
            None => marks.get(&id).copied().unwrap_or(Mark::No),
        };
        let typed = fold(&a.typed);
        let hit = |l: &&Label| typed.is_empty() || self.shelf.plain(l.id).iter().any(|n| n.contains(&typed));
        let mut rows: Vec<&Label> = self.shelf.all().filter(hit).collect();
        if typed.is_empty() {
            // Lo que ya tiene, a la vista.
            rows.sort_by_key(|l| (marks.get(&l.id).copied().unwrap_or(Mark::No) == Mark::No, !self.shelf.is_used(l)));
        }
        let exact: Vec<LabelKind> =
            rows.iter().filter(|l| self.shelf.plain(l.id).first() == Some(&typed)).map(|l| l.kind).collect();
        let name = a.typed.split_whitespace().collect::<Vec<_>>().join(" ");
        let (mut toggle, mut create, mut done) = (None, None, false);
        let was = a.always;
        let closed = modal(ctx, "ligar", 400.0, |ui| {
            let c = theme::colors(ui);
            let what = match a.paths.as_slice() {
                [one] => format!("«{}»", text::shortened(&folder_name(one), 40)),
                all => format!("{} {}", text::count(all.len() as u64), pick("items", "elementos")),
            };
            ui.heading(format!("{} {what}", pick("Tag or link", "Etiquetar o ligar")));
            ui.add_space(8.0);
            let hint = pick("Type to find or create", "Escribe para encontrar o crear");
            let r = ui.add(TextEdit::singleline(&mut a.typed).hint_text(hint).desired_width(f32::INFINITY));
            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(hint));
            if std::mem::take(&mut a.fresh) {
                r.request_focus();
            }
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(6.0);
            // Siempre del mismo alto: si no, la ventanita brincaría al escribir.
            let list = egui::ScrollArea::vertical().max_height(250.0).min_scrolled_height(250.0);
            list.auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for l in rows.iter().take(MAX_ROWS) {
                    let m = mark(&a, l.id);
                    let client = l.client.and_then(|c| now.labels.get(&c)).map(|c| c.name.as_str());
                    if check_row(ui, l, client, m).clicked() {
                        toggle = Some(((*l).clone(), m != Mark::All));
                    }
                }
                if rows.is_empty() && name.is_empty() {
                    let none = pick(
                        "Nothing yet. Type a name to create the first one.",
                        "Todavía no hay nada. Escribe un nombre para crear lo primero.",
                    );
                    ui.label(RichText::new(none).color(c.text_muted));
                }
                if !name.is_empty() {
                    ui.add_space(4.0);
                    for k in [LabelKind::Etiqueta, LabelKind::Cliente, LabelKind::Proyecto, LabelKind::Contacto] {
                        if exact.contains(&k) {
                            continue;
                        }
                        let what = match k {
                            LabelKind::Etiqueta => pick("Create tag", "Crear etiqueta"),
                            LabelKind::Cliente => pick("Create client", "Crear cliente"),
                            LabelKind::Proyecto => pick("Create project", "Crear proyecto"),
                            LabelKind::Contacto => pick("Create contact", "Crear contacto"),
                        };
                        if plain_row(ui, icon(k), &format!("{what} «{name}»")).clicked() {
                            create = Some(k);
                        }
                    }
                }
            });
            if enter {
                match rows.first() {
                    Some(l) if !typed.is_empty() => toggle = Some(((*l).clone(), mark(&a, l.id) != Mark::All)),
                    None if !name.is_empty() => create = Some(LabelKind::Etiqueta),
                    _ => done = true,
                }
            }
            if a.folders {
                ui.add_space(6.0);
                let t = if a.paths.len() == 1 {
                    pick("Also what arrives in this folder later", "También lo que llegue después a esta carpeta")
                } else {
                    pick("Also what arrives in these folders later", "También lo que llegue después a estas carpetas")
                };
                ui.checkbox(&mut a.always, t).on_hover_text(pick(
                    "It is linked by itself, including subfolders. What you say about a particular file always wins.",
                    "Se liga solo, también en sus subcarpetas. Lo que digas de un archivo en particular siempre manda.",
                ));
            }
            ui.add_space(12.0);
            buttons(ui, |ui| done |= primary_button(ui, pick("Done", "Listo")).clicked());
        });
        if was && !a.always {
            self.stop_rules(&a.paths);
        } else if !was && a.always {
            self.send_rules(&a.paths, &a.linked);
        }
        let next = match (toggle, create) {
            (Some((l, on)), _) => {
                a.marked.insert(l.id, on);
                Some((l, on))
            }
            (None, Some(k)) => Some((self.new_label(k, &name), true)),
            _ => None,
        };
        if let Some((label, on)) = next {
            if on && a.always {
                self.send_rules(&a.paths, &[label]);
            } else {
                a.linked.retain(|l| (l.kind, &l.name) != (label.kind, &label.name));
                if on {
                    a.linked.push(label.clone());
                }
                self.core.org.send(Order::Link { paths: a.paths.clone(), label, on });
            }
            // Listo para escribir la siguiente.
            a.typed.clear();
            a.fresh = true;
        }
        (!done && !closed).then_some(Dialog::Assign(a))
    }

    pub(crate) fn edit_ui(&mut self, ctx: &Context, mut e: Box<Edit>) -> Option<Dialog> {
        let (mut save, mut cancel) = (false, false);
        let clients: Vec<(u64, String)> = {
            let all = self.shelf.sorted.iter().filter(|(k, _)| *k == LabelKind::Cliente).flat_map(|(_, v)| v);
            all.filter(|l| l.id != e.label.id).map(|l| (l.id, l.name.clone())).collect()
        };
        let taken = |l: &Label| {
            let name = fold(&l.name);
            let same = |o: &Label| self.shelf.plain(o.id).first() == Some(&name);
            self.shelf.all().any(|o| o.id != l.id && o.kind == l.kind && same(o))
        };
        let closed = modal(ctx, "etiqueta", 420.0, |ui| {
            let c = theme::colors(ui);
            let new = e.label.id == 0;
            ui.heading(if new { pick("New", "Crear") } else { pick("Edit", "Editar") });
            ui.add_space(8.0);
            egui::Grid::new("etiqueta").num_columns(2).spacing(vec2(14.0, 10.0)).show(ui, |ui| {
                let muted = |t: &str| RichText::new(t).color(c.text_muted);
                ui.label(muted(pick("Type", "Tipo")));
                ui.horizontal_wrapped(|ui| {
                    for k in [LabelKind::Etiqueta, LabelKind::Cliente, LabelKind::Proyecto, LabelKind::Contacto] {
                        ui.selectable_value(&mut e.label.kind, k, kind_name(k));
                    }
                });
                ui.end_row();
                let name = pick("Name", "Nombre");
                ui.label(muted(name));
                let r = ui.add(TextEdit::singleline(&mut e.label.name).desired_width(280.0));
                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
                if std::mem::take(&mut e.fresh) {
                    r.request_focus();
                }
                ui.end_row();
                if e.label.kind.has_client() && !clients.is_empty() {
                    ui.label(muted(kind_name(LabelKind::Cliente)));
                    let none = pick("None", "Ninguno");
                    let of = |id: Option<u64>| clients.iter().find(|(c, _)| Some(*c) == id).map_or(none, |(_, n)| n);
                    let now = of(e.label.client).to_string();
                    let combo = egui::ComboBox::from_id_salt("cliente").width(280.0).selected_text(now);
                    let combo = combo.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                    combo.show_ui(ui, |ui| {
                        let many = clients.len() > 12;
                        if many {
                            let hint = pick("Type to find", "Escribe para encontrar");
                            let r = ui.add(TextEdit::singleline(&mut e.find).hint_text(hint).desired_width(250.0));
                            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(hint));
                        }
                        let typed = if many { fold(&e.find) } else { String::new() };
                        if typed.is_empty() {
                            ui.selectable_value(&mut e.label.client, None, none);
                        }
                        let hit = |id: u64| typed.is_empty() || self.shelf.plain(id).iter().any(|n| n.contains(&typed));
                        for (id, n) in clients.iter().filter(|(id, _)| hit(*id)).take(MAX_ROWS) {
                            if ui.selectable_value(&mut e.label.client, Some(*id), n).clicked() {
                                ui.close();
                            }
                        }
                    });
                    ui.end_row();
                }
                let also = pick("Also known as", "También como");
                ui.label(muted(also));
                let hint = pick("Separated by commas", "Separados por comas");
                let r = ui.add(TextEdit::singleline(&mut e.aliases).hint_text(hint).desired_width(280.0));
                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(also));
                ui.end_row();
                // Una etiqueta no es de nadie: no hay con qué reconocerla.
                if e.label.kind != LabelKind::Etiqueta {
                    let keys = pick("Recognize by", "Se reconoce por");
                    ui.label(muted(keys));
                    let hint = pick("Tax ID, email, case number…", "RFC, correo, número de expediente…");
                    let r = ui.add(TextEdit::singleline(&mut e.keys).hint_text(hint).desired_width(280.0));
                    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(keys));
                    r.on_hover_text(pick(
                        "Separated by commas. Files that have any of these are suggested as theirs.",
                        "Separados por comas. Los archivos que tengan alguno de estos datos se sugieren como suyos.",
                    ));
                    ui.end_row();
                }
                ui.label(muted(pick("Color", "Color")));
                swatches(ui, &mut e.label.color);
                ui.end_row();
            });
            ui.add_space(4.0);
            let twice = taken(&e.label);
            let note =
                if twice { pick("There is already one with that name.", "Ya hay uno con ese nombre.") } else { " " };
            ui.label(RichText::new(note).small().color(c.danger));
            ui.add_space(8.0);
            let fits = !twice && !e.label.name.trim().is_empty();
            buttons(ui, |ui| {
                ui.add_enabled_ui(fits, |ui| save = primary_button(ui, pick("Save", "Guardar")).clicked());
                cancel = ui.button(pick("Cancel", "Cancelar")).clicked();
            });
            save |= fits && ui.input(|i| i.key_pressed(Key::Enter));
        });
        if save {
            let list = |t: &str| t.split(',').map(str::trim).filter(|a| !a.is_empty()).map(Into::into).collect();
            (e.label.aliases, e.label.keys) = (list(&e.aliases), list(&e.keys));
            self.core.org.send(Order::Label(e.label));
            return None;
        }
        (!cancel && !closed).then_some(Dialog::Label(e))
    }

    pub(crate) fn save_ui(&mut self, ctx: &Context, mut s: Saved, mut fresh: bool) -> Option<Dialog> {
        let (mut save, mut cancel) = (false, false);
        let what = self.describe(&s);
        let closed = modal(ctx, "guardar-busqueda", 380.0, |ui| {
            ui.heading(pick("Save this search", "Guardar esta búsqueda"));
            ui.add_space(4.0);
            ui.label(RichText::new(what).small().color(theme::colors(ui).text_muted));
            ui.add_space(8.0);
            let r = ui.add(TextEdit::singleline(&mut s.name).desired_width(f32::INFINITY));
            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(pick("Name", "Nombre")));
            if std::mem::take(&mut fresh) {
                r.request_focus();
            }
            ui.add_space(12.0);
            let fits = !s.name.trim().is_empty();
            buttons(ui, |ui| {
                ui.add_enabled_ui(fits, |ui| save = primary_button(ui, pick("Save", "Guardar")).clicked());
                cancel = ui.button(pick("Cancel", "Cancelar")).clicked();
            });
            save |= fits && ui.input(|i| i.key_pressed(Key::Enter));
        });
        if save {
            s.name = s.name.trim().to_string();
            self.core.org.send(Order::Save(s));
            return None;
        }
        (!cancel && !closed).then_some(Dialog::Save { saved: s, fresh })
    }

    pub(crate) fn lost_ui(&mut self, ctx: &Context) -> Option<Dialog> {
        let now = Arc::clone(&self.shelf.now);
        let lost: Vec<&Linked> = now.files.values().filter(|f| f.is_lost()).collect();
        if lost.is_empty() {
            return None;
        }
        let mut done = false;
        let closed = modal(ctx, "sin-encontrar", 560.0, |ui| {
            let c = theme::colors(ui);
            ui.heading(pick("Not found", "Sin encontrar"));
            ui.add_space(4.0);
            ui.label(
                RichText::new(pick(
                    "These files had tags or links and are no longer where they were. If they come back, or appear in another of your folders, they are recognized by themselves; in doubt, you decide.",
                    "Estos archivos tenían etiquetas o vínculos y ya no están donde estaban. Si vuelven, o aparecen en otra de tus carpetas, se reconocen solos; si hay duda, decides tú.",
                ))
                .color(c.text_muted),
            );
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                for f in lost.iter().take(MAX_ROWS) {
                    self.lost_row(ui, f, &now);
                    ui.separator();
                }
            });
            ui.add_space(8.0);
            buttons(ui, |ui| done = primary_button(ui, pick("Close", "Cerrar")).clicked());
        });
        (!done && !closed).then_some(Dialog::Lost)
    }

    fn lost_row(&mut self, ui: &mut Ui, f: &Linked, now: &State) {
        let c = theme::colors(ui);
        let path = Path::new(&f.path);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(folder_name(path)).strong()).truncate());
        });
        let was = format!("{} {}", pick("It was in", "Estaba en"), short_parent(&f.path));
        ui.add(egui::Label::new(RichText::new(was).small().color(c.text_muted)).truncate());
        ui.horizontal_wrapped(|ui| {
            for l in f.labels.iter().filter_map(|l| now.labels.get(l)) {
                chip(ui, l, false);
            }
        });
        if let iurefiles_model::Place::Lost { maybe, .. } = &f.place {
            for m in maybe {
                ui.horizontal(|ui| {
                    if ui.button(pick("It is this one", "Es este")).clicked() {
                        self.core.org.send(Order::Found { file: f.id, path: m.clone() });
                    }
                    if ui.small_button(pick("View", "Ver")).clicked() {
                        let p = PathBuf::from(m);
                        std::thread::spawn(move || desktop::open(&p));
                    }
                    ui.add(egui::Label::new(text::short_path(m)).truncate());
                });
            }
        }
        ui.horizontal(|ui| {
            if ui.button(pick("Choose the file…", "Elegir el archivo…")).clicked() {
                self.pick(ui.ctx(), Picking::Found(f.id));
            }
            if ui.button(pick("Remove its links", "Quitar sus vínculos")).clicked() {
                self.core.org.send(Order::Drop(vec![f.id]));
            }
        });
        ui.add_space(4.0);
    }
}

fn edit(label: Label) -> Dialog {
    let aliases = label.aliases.join(", ");
    let keys = label.keys.join(", ");
    Dialog::Label(Box::new(Edit { label, aliases, keys, find: String::new(), fresh: true }))
}

fn short_parent(path: &str) -> String {
    Path::new(path).parent().map(|p| text::short_path(&p.to_string_lossy())).unwrap_or_default()
}

/// Qué tienen ya unos archivos. De una carpeta solo se sabe si hay algo dentro.
fn marks(s: &State, paths: &[PathBuf]) -> HashMap<u64, Mark> {
    let mut n: HashMap<u64, usize> = HashMap::new();
    let mut some: HashSet<u64> = HashSet::new();
    for p in paths {
        if let Some(f) = s.at_path(&p.to_string_lossy()) {
            f.labels.iter().for_each(|l| *n.entry(*l).or_default() += 1);
        }
    }
    // Comparar con cada archivo ligado es barato mientras se eligen pocas cosas.
    if paths.len() <= 50 {
        for f in s.files.values().filter(|f| f.here().is_some()) {
            let at = Path::new(&f.path);
            if paths.iter().any(|p| at != p && at.starts_with(p)) {
                some.extend(&f.labels);
            }
        }
    }
    for p in paths {
        s.rules_at(&p.to_string_lossy()).for_each(|r| *n.entry(r.label).or_default() += 1);
    }
    let all = |c| if c >= paths.len() { Mark::All } else { Mark::Some };
    some.into_iter().map(|l| (l, Mark::Some)).chain(n.into_iter().map(|(l, c)| (l, all(c)))).collect()
}

fn row_with(ui: &mut Ui, i: Icon, label: &str, on: bool) -> Response {
    paint_icon(ui, &|p, r, ink, a| icons::paint(p, r, i, ink, a), label, on)
}

fn plain_row(ui: &mut Ui, i: Icon, label: &str) -> Response {
    let c = theme::colors(ui);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(r, 5.0, c.hover);
    }
    let at = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(16.0, 16.0));
    icons::paint(p, at, i, c.text_muted, c.accent);
    let left = at.right() + 10.0;
    let g = iurefficient_ui::widgets::text::elided(ui, label, theme::body_font(ui.ctx()), c.text, r.right() - left);
    p.galley(pos2(left, r.center().y - g.size().y / 2.0), g, c.text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

fn check_row(ui: &mut Ui, l: &Label, client: Option<&str>, m: Mark) -> Response {
    let c = theme::colors(ui);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(r, 5.0, c.hover);
    }
    let box_ = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(16.0, 16.0));
    if m == Mark::No {
        p.rect_stroke(box_, 4.0, Stroke::new(1.0, c.text_muted), egui::StrokeKind::Inside);
    } else {
        p.rect_filled(box_, 4.0, c.accent);
        if m == Mark::All {
            icons::paint(p, box_.shrink(2.0), Icon::Check, c.on_accent, c.on_accent);
        } else {
            p.hline(box_.shrink(4.0).x_range(), box_.center().y, Stroke::new(2.0, c.on_accent));
        }
    }
    let ink = color(l);
    let at = Rect::from_center_size(pos2(box_.right() + 18.0, r.center().y), vec2(16.0, 16.0));
    icons::paint(p, at, icon(l.kind), ink, ink);
    let side = client.unwrap_or_else(|| kind_name(l.kind));
    let small = theme::small_font(ui.ctx());
    let g = iurefficient_ui::widgets::text::elided(ui, side, small, c.text_muted, 130.0);
    let right = r.right() - 8.0 - g.size().x;
    p.galley(pos2(right, r.center().y - g.size().y / 2.0), g, c.text_muted);
    let left = at.right() + 8.0;
    let g = iurefficient_ui::widgets::text::elided(ui, &l.name, theme::body_font(ui.ctx()), c.text, right - left - 8.0);
    p.galley(pos2(left, r.center().y - g.size().y / 2.0), g, c.text);
    let name = format!("{} ({})", l.name, kind_name(l.kind));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, m == Mark::All, &name));
    resp
}

fn swatches(ui: &mut Ui, value: &mut u8) {
    let c = theme::colors(ui);
    ui.horizontal(|ui| {
        for i in 0..COLORS.len() {
            let i = i as u8;
            let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
            let on = *value == i;
            ui.painter().circle_filled(r.center(), 8.0, color(&Label { color: i, ..Label::default() }));
            if on || resp.hovered() || resp.has_focus() {
                ui.painter().circle_stroke(r.center(), 10.0, Stroke::new(2.0, if on { c.accent } else { c.separator }));
            }
            let name = format!("Color {}", i + 1);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name));
            if resp.clicked() {
                *value = i;
            }
        }
    });
}

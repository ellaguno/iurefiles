//! La ventana mientras se abre el índice: ya se recorren las carpetas, se abren archivos y se
//! escribe lo que se va a buscar. Al abrir, [`Main`] sigue donde esto se quedó.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::{Align, Context, Key, KeyboardShortcut, Modifiers, RichText, Spinner, Ui, vec2};
use iurefficient_ui::list::{Column, ListState, ListView};
use iurefficient_ui::split::{self, PaneKind};
use iurefficient_ui::window::WindowChrome;
use iurefficient_ui::{EmptyState, Icon, SearchField, icons, pick, sidebar_item, theme};
use iurefiles_engine::{Listing, Look, Row};
use iurefiles_model::Kind;
use iurefiles_store::Sort;

use crate::app::{Main, Prefs, folder_name};
use crate::commands::Cmd;
use crate::pathbar::crumbs;
use crate::sidebar::{Known, kind_row, place_name, title};
use crate::{desktop, header, kinds, pane, text};

/// Si abre antes que esto, la lista no alcanza a parpadear.
const CALM: Duration = Duration::from_millis(250);
/// Desde cuándo se explica la espera: casi siempre es el llavero.
const EXPLAIN: Duration = Duration::from_secs(2);

pub struct Early {
    prefs: Prefs,
    known: Known,
    text: String,
    under: Option<PathBuf>,
    back: Vec<Option<PathBuf>>,
    fwd: Vec<Option<PathBuf>>,
    /// La persona ya fue a algún lado: ahí se queda.
    moved: bool,
    asked: Option<Look>,
    reading: Option<Receiver<Result<Listing, String>>>,
    found: Option<Result<Listing, String>>,
    list: ListState,
    columns: Vec<Column>,
    since: Instant,
    focused: bool,
}

impl Early {
    /// `prefs`: con las que se cerró la ventana la última vez.
    pub fn new(ctx: &Context, prefs: Option<Prefs>, text: String) -> Self {
        if let Some(p) = &prefs {
            p.apply(ctx, None);
        }
        let known = Known::new();
        Self {
            under: known.home.clone(),
            known,
            prefs: prefs.unwrap_or_default(),
            text,
            back: Vec::new(),
            fwd: Vec::new(),
            moved: false,
            asked: None,
            reading: None,
            found: None,
            list: ListState::default(),
            columns: crate::app::columns(true),
            since: Instant::now(),
            focused: false,
        }
    }

    pub fn native_frame(&self) -> bool {
        self.prefs.native_frame
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Le deja a la ventana completa lo que ya se había hecho aquí.
    pub fn hand_over(mut self, m: &mut Main) {
        let picked = self.current().map(|r| r.path.clone());
        m.known = self.known;
        // También si solo eligió algo: que no se le vaya de debajo del ratón.
        if self.moved || picked.is_some() {
            (m.under, m.back, m.fwd) = (self.under, self.back, self.fwd);
            m.select.extend(picked);
            m.focus_search = !self.text.is_empty();
            if self.text.is_empty()
                && let Some(Ok(l)) = self.found.take()
            {
                // Sin parpadeo: lo que se veía sigue a la vista mientras se vuelve a leer.
                m.listed(l);
            }
        }
    }

    fn go(&mut self, p: PathBuf) {
        self.moved = true;
        if self.under.as_ref() != Some(&p) {
            self.back.push(self.under.replace(p));
            self.fwd.clear();
        }
    }

    fn step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.back, &mut self.fwd) } else { (&mut self.fwd, &mut self.back) };
        if let Some(p) = from.pop() {
            to.push(std::mem::replace(&mut self.under, p));
            self.moved = true;
        }
    }

    fn up(&mut self) {
        if let Some(p) = self.under.as_ref().and_then(|u| u.parent()).map(Path::to_path_buf) {
            self.go(p);
        }
    }

    fn rows(&self) -> &[Row] {
        self.found.as_ref().and_then(|f| f.as_ref().ok()).map_or(&[], |l| &l.rows)
    }

    fn current(&self) -> Option<&Row> {
        let s = &self.list.selection;
        self.rows().get(s.cursor()?).filter(|r| s.is_selected(r.rec.id))
    }

    fn open(&mut self) {
        let Some(r) = self.current().cloned() else { return };
        let p = PathBuf::from(&r.path);
        if r.dir {
            self.text.clear();
            self.go(p);
        } else {
            std::thread::spawn(move || desktop::open(&p));
        }
    }

    /// Pide la carpeta a la vista y recoge la que ya se leyó.
    fn read(&mut self, ctx: &Context) {
        if let Some(rx) = &self.reading {
            match rx.try_recv() {
                Ok(r) => {
                    self.list.selection.clear();
                    self.list.scroll_to(0);
                    (self.found, self.reading) = (Some(r), None);
                }
                Err(TryRecvError::Disconnected) => self.reading = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some(dir) = self.under.clone() else { return };
        let want = Look {
            remote: self.known.is_drive(&dir),
            dir,
            filter: self.text.clone(),
            kind: None,
            sort: Sort::Best,
            hidden: self.prefs.hidden,
        };
        if self.asked.as_ref() != Some(&want) {
            let ctx = ctx.clone();
            self.reading = Some(iurefiles_engine::list(None, want.clone(), Arc::new(move || ctx.request_repaint())));
            self.asked = Some(want);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, chrome: Option<&WindowChrome>) {
        let ctx = ui.ctx().clone();
        self.known.refresh(&ctx);
        self.read(&ctx);
        let chrome = chrome.filter(|_| !self.prefs.native_frame);
        let id = egui::Id::unique("buscar");
        header::show(ui, chrome, self.prefs.header_color, |_| {}, |ui| self.search_field(ui, id));
        split::bottom_bar(ui, "abajo", |ui| self.status_bar(ui));
        let (side, list) = (self.prefs.sidebar_color, self.prefs.list_color);
        pane::left(ui, "filtros", (210.0, 150.0..=360.0), side, |ui| self.sidebar(ui));
        pane::center(ui, PaneKind::Content, list, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.path_bar(ui);
            self.files(ui);
        });
        let steps = [(Key::ArrowLeft, 0), (Key::ArrowRight, 1), (Key::ArrowUp, 2)];
        for (k, what) in steps {
            if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, k)) {
                if what == 2 { self.up() } else { self.step(what == 0) }
            }
        }
        if self.since.elapsed() < EXPLAIN {
            ctx.request_repaint_after(EXPLAIN);
        }
    }

    fn search_field(&mut self, ui: &mut Ui, salt: egui::Id) {
        // El mismo que en la ventana completa: el cursor no se mueve de su lugar.
        let id = ui.make_persistent_id(salt);
        if !std::mem::replace(&mut self.focused, true) {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let enter = ui.memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let w = ui.available_width();
        SearchField::new(&mut self.text)
            .id_salt("buscar")
            .hint(pick("Search by name or content", "Busca por nombre o contenido"))
            .desired_width(w - if w > 420.0 { 130.0 } else { 0.0 })
            .shortcut(KeyboardShortcut::new(Modifiers::COMMAND, Key::F))
            .show(ui);
        if enter {
            if let Some(id) = self.rows().first().filter(|_| self.current().is_none()).map(|r| r.rec.id) {
                self.list.selection.click(0, Modifiers::NONE, &|_| id);
            }
            self.open();
        }
    }

    fn status_bar(&self, ui: &mut Ui) {
        let c = theme::colors(ui);
        let font = theme::small_font(ui.ctx());
        ui.horizontal(|ui| {
            ui.add(Spinner::new().size(12.0));
            let mut t = pick("Opening your index…", "Abriendo tu índice…").to_string();
            if self.since.elapsed() >= EXPLAIN {
                t.push(' ');
                t.push_str(pick(
                    "Your system may ask you to unlock its keyring.",
                    "Quizá tu sistema te pida desbloquear su llavero.",
                ));
            } else if !self.text.trim().is_empty() {
                t.push(' ');
                t.push_str(pick(
                    "Your search will continue inside the files.",
                    "Tu búsqueda seguirá dentro de los archivos.",
                ));
            }
            ui.label(RichText::new(t).font(font).color(c.text_muted));
        });
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut go = None;
            let open = |s: &Self, id: &str| !s.prefs.collapsed.iter().any(|c| c == id);
            let all = self.known.personal.iter().map(|(p, _, _)| p).chain(&self.known.now.disks);
            let all = all.chain(self.known.now.drives.iter().map(|d| &d.path));
            let under = self.under.clone().unwrap_or_default();
            let here = all.filter(|p| under.starts_with(p)).max_by_key(|p| p.as_os_str().len()).cloned();
            let on = |p: &Path| here.as_deref() == Some(p);
            if title(ui, pick("Places", "Lugares"), open(self, "lugares")).clicked() {
                self.fold("lugares");
            }
            if open(self, "lugares") {
                for (p, id, icon) in &self.known.personal {
                    let name = place_name(id);
                    let r = match *id {
                        "pictures" => kind_row(ui, name, Kind::Imagen, on(p)),
                        "music" => kind_row(ui, name, Kind::Audio, on(p)),
                        _ => sidebar_item(ui, Some(*icon), name, 0, on(p)),
                    };
                    if r.clicked() {
                        go = Some(p.clone());
                    }
                }
                for p in &self.known.now.disks {
                    if sidebar_item(ui, Some(Icon::Archive), &folder_name(p), 0, on(p)).clicked() {
                        go = Some(p.clone());
                    }
                }
            }
            if self.known.now.drives.iter().any(|d| d.mounted) {
                if title(ui, "IureDav", open(self, "iuredav")).clicked() {
                    self.fold("iuredav");
                }
                if open(self, "iuredav") {
                    for d in self.known.now.drives.iter().filter(|d| d.mounted) {
                        if sidebar_item(ui, Some(Icon::Cloud), &d.name, 0, on(&d.path)).clicked() {
                            go = Some(d.path.clone());
                        }
                    }
                }
            }
            if let Some(p) = go {
                self.go(p);
            }
        });
    }

    fn fold(&mut self, id: &str) {
        let n = self.prefs.collapsed.len();
        self.prefs.collapsed.retain(|c| c != id);
        if self.prefs.collapsed.len() == n {
            self.prefs.collapsed.push(id.into());
        }
    }

    fn path_bar(&mut self, ui: &mut Ui) {
        let c = pane::colors(ui);
        let margin = egui::Margin { left: 8, right: 8, top: 5, bottom: 5 };
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let up = self.under.as_ref().is_some_and(|u| u.parent().is_some());
                for (cmd, on) in
                    [(Cmd::Back, !self.back.is_empty()), (Cmd::Forward, !self.fwd.is_empty()), (Cmd::Up, up)]
                {
                    if icons::icon_button(ui, cmd.icon(), &cmd.tip(ui.ctx()), on).clicked() {
                        match cmd {
                            Cmd::Up => self.up(),
                            c => self.step(c == Cmd::Back),
                        }
                    }
                }
                ui.add_space(6.0);
                let Some(under) = self.under.clone() else { return };
                let all = crumbs(&under, self.known.root_of(&under));
                // Los del final son los que importan.
                for (i, (p, name)) in all.iter().enumerate().skip(all.len().saturating_sub(4)) {
                    let last = i + 1 == all.len();
                    let t = RichText::new(name).color(if last { c.text } else { c.text_muted });
                    if ui.add(egui::Button::new(t).frame_when_inactive(false).truncate()).clicked() && !last {
                        self.go(p.clone());
                    }
                    if !last {
                        let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
                        icons::paint(ui.painter(), r, Icon::ChevronRight, c.text_muted, c.text_muted);
                    }
                }
            });
        });
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, c.separator));
        ui.add_space(1.0);
    }

    fn files(&mut self, ui: &mut Ui) {
        if let Some(left) = CALM.checked_sub(self.since.elapsed()) {
            ui.ctx().request_repaint_after(left);
            return;
        }
        let rows = match &self.found {
            None => return,
            Some(Err(e)) => {
                let title = pick("This folder could not be opened", "No se pudo abrir esta carpeta");
                EmptyState::new(Icon::Warning, title).body(e).show(ui);
                return;
            }
            Some(Ok(l)) if l.rows.is_empty() => {
                let t = if l.look.filter.trim().is_empty() {
                    pick("This folder is empty", "Esta carpeta está vacía")
                } else {
                    pick("Nothing with that name here", "Aquí no hay nada con ese nombre")
                };
                EmptyState::new(Icon::Folder, t).show(ui);
                return;
            }
            Some(Ok(l)) => &l.rows,
        };
        let line = theme::density(ui.ctx()).row_height();
        let (body, small) = (theme::body_font(ui.ctx()), theme::small_font(ui.ctx()));
        let now = chrono::Local::now();
        let key = |i: usize| rows.get(i).map_or(0, |r| r.rec.id);
        let out = ListView::new("al-abrir", &mut self.columns, rows.len())
            .row_height(line)
            .label(pick("Files", "Archivos"))
            .show(ui, &mut self.list, key, |row| {
                let Some(r) = rows.get(row.index) else { return };
                let c = *row.colors();
                kinds::paint_row(row.painter(), kinds::centered(row.cell(0), 18.0), r, c.text_muted, c.accent);
                row.text_in(row.cell(1), Align::Min, r.name(), body.clone(), c.text);
                let kind = if r.dir { pick("Folder", "Carpeta").to_string() } else { text::file_label(&r.rec) };
                row.text_in(row.cell(2), Align::Min, &kind, small.clone(), c.text_muted);
                row.text_muted_tabular(3, &text::date(r.rec.mtime, now));
                if !r.dir {
                    row.text_muted_tabular(4, &text::size(r.rec.size));
                }
            });
        if out.activated.is_some() {
            self.open();
        }
    }
}

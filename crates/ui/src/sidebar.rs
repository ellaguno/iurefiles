//! La barra lateral: carpetas del índice, lugares del equipo, unidades de IureDav y tipos. Cada
//! sección se pliega, y así se queda.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use egui::{Context, Ui, vec2};
use iurefficient_ui::{Icon, Severity, icons, pick, sidebar_item, theme};
use iurefiles_engine::Status;
use iurefiles_engine::places::{self, Places};
use iurefiles_model::Kind;

use crate::app::{Confirm, Main, folder_name};
use crate::commands::Cmd;
use crate::{kinds, pane, text};

/// Cada cuánto se mira si se conectó un disco o se montó una unidad.
const EVERY: Duration = Duration::from_secs(5);

/// Los lugares conocidos: las carpetas personales, fijas, y lo que se conecta.
pub struct Known {
    pub home: Option<PathBuf>,
    pub personal: Vec<(PathBuf, &'static str, Icon)>,
    pub now: Places,
    iuredav: Option<PathBuf>,
    reading: Option<Receiver<Places>>,
    at: Option<Instant>,
}

impl Known {
    pub fn new() -> Self {
        let base = directories::BaseDirs::new();
        let home = base.as_ref().map(|b| b.home_dir().to_path_buf());
        Self {
            personal: personal(home.as_deref()),
            iuredav: base.map(|b| places::iuredav_config(b.config_dir())),
            home,
            now: Places::default(),
            reading: None,
            at: None,
        }
    }

    pub fn refresh(&mut self, ctx: &Context) {
        if let Some(rx) = &self.reading {
            match rx.try_recv() {
                Ok(p) => (self.now, self.reading) = (p, None),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.reading = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // Sin la ventana al frente no hace falta estar al tanto.
        let due = self.at.is_none_or(|t| t.elapsed() >= EVERY && ctx.input(|i| i.focused));
        if self.reading.is_none() && due {
            let ctx = ctx.clone();
            let wake = std::sync::Arc::new(move || ctx.request_repaint());
            self.reading = Some(places::find(self.iuredav.clone(), wake));
            self.at = Some(Instant::now());
        }
        ctx.request_repaint_after(EVERY);
    }

    /// ¿Está en una unidad de IureDav?
    pub fn is_drive(&self, p: &Path) -> bool {
        self.now.drives.iter().any(|d| p.starts_with(&d.path))
    }

    /// Desde dónde se cuenta una ruta, y cómo se llama ese lugar.
    pub fn root_of(&self, p: &Path) -> Option<(PathBuf, String)> {
        let drives = self.now.drives.iter().map(|d| (d.path.clone(), d.name.clone()));
        let disks = self.now.disks.iter().map(|d| (d.clone(), folder_name(d)));
        let home = self.home.iter().map(|h| (h.clone(), pick("Home", "Inicio").to_string()));
        drives.chain(disks).chain(home).filter(|(r, _)| p.starts_with(r)).max_by_key(|(r, _)| r.as_os_str().len())
    }
}

fn personal(home: Option<&Path>) -> Vec<(PathBuf, &'static str, Icon)> {
    let mut out = Vec::new();
    let mut add = |p: Option<&Path>, name, icon| {
        if let Some(p) = p.filter(|p| p.is_dir()) {
            out.push((p.to_path_buf(), name, icon));
        }
    };
    add(home, "home", Icon::Person);
    if let Some(d) = directories::UserDirs::new() {
        add(d.desktop_dir(), "desktop", Icon::Board);
        add(d.document_dir(), "documents", Icon::Notes);
        add(d.download_dir(), "downloads", Icon::MoveDown);
        add(d.picture_dir(), "pictures", Icon::Folder);
        add(d.audio_dir(), "music", Icon::Folder);
        add(d.video_dir(), "videos", Icon::Video);
    }
    out
}

/// El nombre se elige al dibujar, para que siga al idioma.
pub fn place_name(id: &str) -> &'static str {
    match id {
        "home" => pick("Home", "Inicio"),
        "desktop" => pick("Desktop", "Escritorio"),
        "documents" => pick("Documents", "Documentos"),
        "downloads" => pick("Downloads", "Descargas"),
        "pictures" => pick("Pictures", "Imágenes"),
        "music" => pick("Music", "Música"),
        _ => "Videos",
    }
}

impl Main {
    pub(crate) fn sidebar(&mut self, ui: &mut Ui, s: &Status) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let here = self.highlighted(s);
            let on = |p: &Path| here.as_deref() == Some(p);
            let mut go: Option<Option<PathBuf>> = None;

            if self.section(ui, "carpetas", pick("Folders", "Carpetas")) {
                let all = self.under.is_none() && self.repeated.is_none() && !self.meet.on && !self.mail.on;
                let files = s.ready.then_some(s.files);
                if row(ui, &|p, r, i, a| icons::paint(p, r, Icon::Inbox, i, a), pick("All", "Todas"), files, all)
                    .clicked()
                {
                    go = Some(None);
                }
                for src in &s.sources {
                    let note = text::source_note(src);
                    let icon = if note.is_some() { Icon::Warning } else { Icon::Folder };
                    let paint = |p: &_, r, i, a| icons::paint(p, r, icon, i, a);
                    let r = row(ui, &paint, &folder_name(&src.path), s.ready.then_some(src.files), on(&src.path));
                    if r.clicked() {
                        go = Some(Some(src.path.clone()));
                    }
                    r.context_menu(|ui| {
                        if ui.button(Cmd::Open.label()).clicked() {
                            go = Some(Some(src.path.clone()));
                        }
                        if ui.button(Cmd::Reveal.label()).clicked() {
                            let p = src.path.clone();
                            std::thread::spawn(move || crate::desktop::reveal(&p));
                        }
                        ui.separator();
                        if ui.button(pick("Remove from IureFiles…", "Quitar de IureFiles…")).clicked() {
                            self.confirm = Some(Confirm::Forget(src.path.clone()));
                        }
                    });
                    let tip = src.path.display().to_string();
                    r.on_hover_text(note.map_or(tip.clone(), |n| format!("{tip}\n{n}")));
                }
                if sidebar_item(ui, Some(Icon::Plus), Cmd::AddFolder.label(), 0, false).clicked() {
                    self.pick_folder(&ui.ctx().clone());
                }
            }
            self.label_sections(ui, s);
            self.apps_section(ui);
            self.organize_section(ui);
            if self.section(ui, "lugares", pick("Places", "Lugares")) {
                let mine = |p: &Path| s.sources.iter().any(|s| s.path == p);
                for (p, id, icon) in self.known.personal.iter().filter(|(p, _, _)| !mine(p)) {
                    let name = place_name(id);
                    let r = match *id {
                        "pictures" => kind_row(ui, name, Kind::Imagen, on(p)),
                        "music" => kind_row(ui, name, Kind::Audio, on(p)),
                        _ => sidebar_item(ui, Some(*icon), name, 0, on(p)),
                    };
                    if r.on_hover_text(p.display().to_string()).clicked() {
                        go = Some(Some(p.clone()));
                    }
                }
                for p in self.known.now.disks.iter().filter(|p| !mine(p)) {
                    let r = sidebar_item(ui, Some(Icon::Archive), &folder_name(p), 0, on(p));
                    if r.on_hover_text(p.display().to_string()).clicked() {
                        go = Some(Some(p.clone()));
                    }
                }
            }
            if !self.known.now.drives.is_empty() && self.section(ui, "iuredav", "IureDav") {
                for d in self.known.now.drives.clone() {
                    let icon = if d.mounted { Icon::Cloud } else { Icon::Offline };
                    let state = match (d.mounted, d.writable) {
                        (false, _) => pick("Not mounted", "Sin montar"),
                        (true, true) => pick("Mounted", "Montada"),
                        (true, false) => pick("Mounted, read only", "Montada, solo lectura"),
                    };
                    let r = ui.scope(|ui| {
                        if !d.mounted {
                            ui.set_opacity(0.6);
                        }
                        sidebar_item(ui, Some(icon), &d.name, 0, on(&d.path))
                    });
                    if r.inner.on_hover_text(format!("{state}\n{}", d.path.display())).clicked() {
                        if d.mounted {
                            go = Some(Some(d.path));
                        } else {
                            let msg = pick(
                                "This drive is not mounted. Mount it in IureDav.",
                                "Esta unidad no está montada. Móntala en IureDav.",
                            );
                            self.toasts.push(Severity::Info, msg, None, 4.0);
                        }
                    }
                }
            }
            if s.kinds.values().any(|n| *n > 0) && self.section(ui, "tipos", pick("Types", "Tipos")) {
                let n: u64 = s.kinds.values().sum();
                let all = self.kind.is_none();
                let icon = |p: &_, r, i, a| icons::paint(p, r, Icon::Inbox, i, a);
                if side_row(ui, icon, pick("All types", "Todos los tipos"), n, all).clicked() {
                    self.kind = None;
                }
                for k in Kind::ALL {
                    let n = s.kinds.get(&k).copied().unwrap_or(0);
                    let on = self.kind == Some(k);
                    if (n > 0 || on)
                        && side_row(ui, |p, r, i, a| kinds::paint(p, r, k, i, a), text::kind_label(k), n, on).clicked()
                    {
                        self.leave_lists();
                        self.kind = (!on).then_some(k);
                    }
                }
            }
            if let Some(p) = go {
                self.go(p);
            }
        });
    }

    /// El renglón que se marca: el lugar más cercano que contiene la carpeta actual.
    fn highlighted(&self, s: &Status) -> Option<PathBuf> {
        let u = self.under.as_ref()?;
        let k = &self.known;
        let all = s.sources.iter().map(|s| &s.path);
        let all = all.chain(k.personal.iter().map(|(p, _, _)| p)).chain(&k.now.disks);
        let all = all.chain(k.now.drives.iter().map(|d| &d.path));
        all.filter(|p| u.starts_with(p)).max_by_key(|p| p.as_os_str().len()).cloned()
    }

    /// El título de una sección, que la pliega. Devuelve si está abierta.
    pub(crate) fn section(&mut self, ui: &mut Ui, id: &str, name: &str) -> bool {
        let open = !self.prefs.collapsed.iter().any(|c| c == id);
        if title(ui, name, open).clicked() {
            if open {
                self.prefs.collapsed.push(id.into());
            } else {
                self.prefs.collapsed.retain(|c| c != id);
            }
        }
        open
    }
}

/// El título de una sección. Un clic la pliega.
pub(crate) fn title(ui: &mut Ui, name: &str, open: bool) -> egui::Response {
    let c = pane::colors(ui);
    if ui.cursor().top() > ui.max_rect().top() + 1.0 {
        ui.add_space(10.0);
    }
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), egui::Sense::click());
    let p = ui.painter();
    if r.hovered() {
        p.rect_filled(rect, 5.0, c.hover);
    }
    if r.has_focus() {
        p.rect_stroke(rect, 5.0, egui::Stroke::new(2.0, c.focus), egui::StrokeKind::Inside);
    }
    let font = theme::semibold_font(ui.ctx(), theme::density(ui.ctx()).small_size());
    let left = rect.left_center() + vec2(8.0, 0.0);
    p.text(left, egui::Align2::LEFT_CENTER, name.to_uppercase(), font, c.text_muted);
    let at = egui::Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), vec2(12.0, 12.0));
    icons::paint(p, at, if open { Icon::ChevronDown } else { Icon::ChevronRight }, c.text_muted, c.text_muted);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, name));
    r
}

type Paint<'a> = &'a dyn Fn(&egui::Painter, egui::Rect, egui::Color32, egui::Color32);

pub(crate) fn kind_row(ui: &mut Ui, label: &str, k: Kind, on: bool) -> egui::Response {
    row(ui, &|p, r, i, a| kinds::paint(p, r, k, i, a), label, None, on)
}

/// Renglón con su propio icono.
pub(crate) fn paint_icon(ui: &mut Ui, icon: Paint<'_>, label: &str, on: bool) -> egui::Response {
    row(ui, icon, label, None, on)
}

/// Renglón con su cuenta en gris a la derecha.
pub(crate) fn side_row(
    ui: &mut Ui,
    icon: impl Fn(&egui::Painter, egui::Rect, egui::Color32, egui::Color32),
    label: &str,
    n: impl Into<Option<u64>>,
    on: bool,
) -> egui::Response {
    row(ui, &icon, label, n.into(), on)
}

fn row(ui: &mut Ui, icon: Paint<'_>, label: &str, n: Option<u64>, on: bool) -> egui::Response {
    let c = pane::colors(ui);
    let d = theme::density(ui.ctx());
    let size = vec2(ui.available_width(), d.row_height().max(24.0));
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
    let p = ui.painter();
    if on || r.hovered() {
        p.rect_filled(rect, 5.0, if on { c.selection } else { c.hover });
    }
    if r.has_focus() {
        p.rect_stroke(rect, 5.0, egui::Stroke::new(2.0, c.focus), egui::StrokeKind::Inside);
    }
    let side = d.icon_size();
    let at = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.center().y - side / 2.0), vec2(side, side));
    icon(p, at, if on { c.accent } else { c.text_muted }, c.accent);
    let font = theme::tabular_font(ui.ctx(), d.small_size());
    let g = p.layout_no_wrap(n.map(text::count).unwrap_or_default(), font, c.text_muted);
    let (left, right) = (at.right() + 8.0, rect.right() - 8.0 - g.size().x);
    p.galley(egui::pos2(right, rect.center().y - g.size().y / 2.0), g, c.text_muted);
    let mut job = egui::text::LayoutJob::simple_singleline(label.into(), theme::body_font(ui.ctx()), c.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - left - 8.0).max(0.0));
    let g = p.layout_job(job);
    p.galley(egui::pos2(left, rect.center().y - g.size().y / 2.0), g, c.text);
    let spoken = n.map_or(label.to_string(), |n| format!("{label} ({n})"));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &spoken));
    r
}

//! Panel de la derecha: la página o imagen, los datos del archivo y su texto con lo buscado resaltado.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Context, RichText, TextureHandle, Ui, vec2};
use iurefficient_ui::{Icon, icons, pick, segmented, theme};
use iurefiles_engine::meetings::may_be_talk;
use iurefiles_engine::{Ask, Image, Row, Want, can_preview, can_read_now, can_view_now, is_indexed};
use iurefiles_extract::view::{View, ViewKind};
use iurefiles_extract::{MAX_WEB_PAGES, is_web};
use iurefiles_media::can_play;
use iurefiles_model::{Kind, Status};
use iurefiles_store::Marks;
use iurefiles_store::org::State;

use crate::app::Core;
use crate::apps::Apps;
use crate::commands::Cmd;
use crate::doc::{Doc, only_first};
use crate::mail::Note;
use crate::media::Media;
use crate::talk::{self, TalkUi};
use crate::thumbs::texture;
use crate::{details, kinds, text};

/// Al recorrer la lista con las flechas no se pide la vista de cada archivo.
const SETTLE: Duration = Duration::from_millis(120);
const BLOCK: usize = 2000;
/// Pedazos de una página web que se conservan a cada lado de lo que se ve.
const NEAR: usize = 3;

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Page,
    Text,
}

struct Body {
    text: String,
    /// Principio de cada bloque: dibujar un texto enorme de una sola vez detendría la ventana.
    blocks: Vec<usize>,
    body: String,
    marks: Marks,
    cut: bool,
}

#[derive(Default)]
enum Drawing {
    #[default]
    No,
    Asked,
    Ready(TextureHandle),
    Failed(String),
}

#[derive(Default)]
pub struct Preview {
    /// Archivo a la vista y su fecha.
    file: Option<(u64, i64)>,
    path: Option<std::path::PathBuf>,
    since: Option<Instant>,
    /// Es una página web.
    web: bool,
    page: usize,
    pages: usize,
    /// Página y tamaño pedidos.
    asked: Option<(usize, u32)>,
    shown: Option<(usize, TextureHandle)>,
    error: bool,
    /// Los pedazos dibujados de una página web y el ancho con que se pidieron.
    tiles: HashMap<usize, (u32, TextureHandle)>,
    /// No se dejó dibujar: queda su código.
    no_web: bool,
    tab: Tab,
    asked_body: Option<String>,
    body: Option<Body>,
    /// Coincidencia a la que se saltó, y si falta desplazarse hasta ella.
    mark: usize,
    jump: bool,
    media: Media,
    /// La reunión de la que es parte, si se preguntó y la hay.
    talk: Option<TalkUi>,
    asked_talk: bool,
    /// Con la reunión a la vista, aunque este archivo no sea la grabación.
    with_talk: bool,
    /// El archivo por su contenido, si se muestra así, y si ya se pidió.
    doc: Option<Doc>,
    asked_doc: bool,
    /// Hoja a la vista de un libro.
    sheet: usize,
    /// La escena dibujada por Blender, si se pidió.
    drawing: Drawing,
    /// El usuario eligió la pestaña para este archivo.
    chose: bool,
    /// El usuario aceptó descargarlo de la red para verlo.
    fetch: bool,
    /// Etiqueta que se tocó, para ver todo lo suyo.
    pub label: Option<u64>,
    /// Cómo se llama la reunión elegida, si se eligió entre las reuniones.
    pub meeting: Option<String>,
    /// De qué mensaje es, si es un anexo del correo.
    pub note: Option<Note>,
    /// Hay que volver a pedir la copia del anexo.
    pub again: bool,
    /// Un archivo igual al que se quiere ir, o de quién ver todo.
    pub go: Option<std::path::PathBuf>,
    pub only: Option<(String, String)>,
    /// De quién parece ser, y lo que se contestó.
    pub hints: Vec<(iurefiles_model::Label, iurefiles_engine::suggest::Hint)>,
    pub answer: Option<(u64, bool)>,
}

impl Preview {
    pub fn image(&mut self, ctx: &Context, id: u64, page: usize, px: u32, image: Result<Option<Image>, String>) {
        if self.file.is_none_or(|f| f.0 != id) || self.asked != Some((page, px)) {
            return;
        }
        let web = self.web;
        match image {
            Ok(Some(i)) if web => {
                self.pages = i.pages;
                self.tiles.insert(page, (px, texture(ctx, "web", &i)));
                self.asked = None;
            }
            Err(_) if web => (self.no_web, self.asked) = (true, None),
            Ok(Some(i)) => {
                self.pages = i.pages;
                self.shown = Some((page, texture(ctx, "vista", &i)));
                self.error = false;
            }
            Ok(None) => self.asked = None,
            Err(_) => self.error = true,
        }
    }

    pub fn drawn(&mut self, ctx: &Context, id: u64, image: Result<Option<Image>, String>) {
        if self.file.is_none_or(|f| f.0 != id) {
            return;
        }
        self.drawing = match image {
            Ok(Some(i)) => Drawing::Ready(texture(ctx, "escena", &i)),
            Ok(None) => Drawing::No,
            Err(e) => Drawing::Failed(e),
        };
    }

    pub fn body(&mut self, text: &str, id: u64, body: String, marks: Marks, cut: bool) {
        if self.file.is_none_or(|f| f.0 != id) || self.asked_body.as_deref() != Some(text) {
            return;
        }
        (self.mark, self.jump) = (0, !marks.is_empty());
        self.body = Some(Body { text: text.into(), blocks: blocks(&body, &marks), body, marks, cut });
    }

    /// El texto de un archivo que no está en el índice.
    pub fn loose_text(&mut self, id: u64, body: String, failed: bool) {
        if self.file.is_none_or(|f| f.0 != id) {
            return;
        }
        self.error |= failed;
        let marks = Marks::new();
        self.body = Some(Body { text: String::new(), blocks: blocks(&body, &marks), body, marks, cut: false });
    }

    pub fn talk(&mut self, path: &std::path::Path, talk: Option<Box<iurefiles_engine::meetings::Talk>>) {
        if self.path.as_deref() == Some(path) {
            self.talk = talk.map(TalkUi::new);
        }
    }

    pub fn doc(&mut self, id: u64, view: Option<Box<View>>, photos: Vec<Option<Image>>, failed: bool) {
        // La minuta de una reunión también puede ser el archivo elegido.
        if self.talk_shown()
            && let Some(t) = &mut self.talk
        {
            t.doc(id, view, photos, failed);
            return;
        }
        if self.file.is_none_or(|f| f.0 != id) {
            return;
        }
        match view {
            Some(v) => self.doc = Some(Doc::new(v, photos)),
            None => {
                self.asked_doc = failed;
                self.error |= failed;
            }
        }
    }

    /// Dibuja el panel. Devuelve el comando que pidió el usuario.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        row: &Row,
        query: &str,
        core: &Core,
        apps: &mut Apps,
        volume: &mut u8,
    ) -> Option<Cmd> {
        let file = (row.rec.id, row.rec.mtime);
        if self.file != Some(file) {
            *self = Self {
                file: Some(file),
                path: Some(row.path.clone().into()),
                since: Some(Instant::now()),
                web: is_web(&row.rec.ext),
                tab: self.tab,
                label: self.label,
                meeting: self.meeting.take(),
                note: self.note.take(),
                hints: std::mem::take(&mut self.hints),
                ..Self::default()
            };
        }
        let settled = self.since.is_none_or(|t| t.elapsed() >= SETTLE);
        if !settled {
            ui.ctx().request_repaint_after(SETTLE);
        }
        let there = local(row);
        let ask = !row.dir
            && row.rec.remote
            && (can_play(&there.ext) || can_preview(&there) || can_read_now(&there) || can_view_now(&there));
        let mut row = row.clone();
        if ask && self.fetch {
            row.rec = there;
        }
        if settled && !self.asked_talk && self.note.is_none() && (self.meeting.is_some() || may_be_talk(&row)) {
            self.asked_talk = true;
            core.meetings.open(std::path::Path::new(&row.path));
        }
        self.with_talk |= self.meeting.is_some();
        let cmd = self.header(ui, &row, query, apps, &core.store.org().now());
        if row.dir {
            return cmd;
        }
        if let Some(n) = &self.note {
            if n.waiting {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    ui.add(egui::Spinner::new());
                });
                return cmd;
            }
            if let Some(f) = &n.fail {
                let closed = pick(
                    "The attachment itself is in your mail. Open IureDesk to see it.",
                    "El anexo está en tu correo. Abre IureDesk para verlo.",
                );
                self.again = crate::mail::fail_ui(ui, f, closed);
                if has_text(&row) {
                    self.text_ui(ui, &row, query, core, settled);
                }
                return cmd;
            }
        }
        if ask && !self.fetch {
            let label = pick("Download to preview", "Descargar para verlo aquí");
            self.fetch = ui.button(label).clicked();
            return cmd;
        }
        let row = &row;
        if self.talk_shown() {
            self.talk_ui(ui, row, query, core, settled, volume);
            return cmd;
        }
        if can_play(&row.rec.ext) {
            self.media_ui(ui, row, core, settled, volume, false);
            return cmd;
        }
        if self.draws_web(row) && !self.on_text(row, query) {
            self.web_ui(ui, row, core, settled);
            return cmd;
        }
        if self.by_content(row) {
            if self.no_web {
                let why = pick(
                    "It cannot be drawn here: it may need JavaScript or be too complex. This is its code.",
                    "No se puede dibujar aquí: quizá necesita JavaScript o es demasiado compleja. Este es su código.",
                );
                ui.label(RichText::new(why).color(theme::colors(ui).text_muted).italics());
            }
            self.doc_ui(ui, row, query, core, settled);
            return cmd;
        }
        let (page, body) = (can_preview(&row.rec), has_text(row));
        if page && (!body || self.tab == Tab::Page) {
            self.page_ui(ui, row, core, settled);
        } else if body {
            self.text_ui(ui, row, query, core, settled);
        }
        cmd
    }

    /// La grabación enseña su reunión sola; una transcripción o una minuta, si se pide.
    fn talk_shown(&self) -> bool {
        let own = |t: &TalkUi| self.path.as_ref().is_some_and(|p| talk::is_media(&t.talk, &p.to_string_lossy()));
        self.talk.as_ref().is_some_and(|t| self.with_talk || own(t))
    }

    fn talk_ui(&mut self, ui: &mut Ui, row: &Row, query: &str, core: &Core, settled: bool, volume: &mut u8) {
        let media = self.talk.as_ref().and_then(|t| t.talk.media.clone()).filter(|m| can_play(&m.rec.ext));
        if let Some(m) = &media {
            self.media_ui(ui, m, core, settled, volume, true);
        }
        let now = self.media.now();
        let go = self.talk.as_mut().and_then(|t| t.show(ui, core, query, now));
        if let (Some(at), Some(m)) = (go, media.filter(|m| !m.rec.remote || m.path == row.path)) {
            let video = m.rec.kind == Kind::Video;
            self.media.play_at(ui, std::path::Path::new(&m.path), video, &core.media, *volume, at);
        }
    }

    /// ¿Se muestra por su contenido? Si el lector no pudo, queda el texto del índice.
    fn by_content(&self, row: &Row) -> bool {
        can_view_now(&row.rec) && !(self.error && row.rec.status == Status::Leido)
    }

    /// ¿Se dibuja como en un navegador?
    fn draws_web(&self, row: &Row) -> bool {
        self.web && !self.no_web && self.by_content(row)
    }

    /// Cómo se llama la primera pestaña, si este archivo tiene dos.
    fn tabs(&self, row: &Row) -> Option<&'static str> {
        if row.dir || can_play(&row.rec.ext) || self.talk_shown() {
            return None;
        }
        if !self.by_content(row) {
            return (can_preview(&row.rec) && has_text(row)).then(|| pick("Page", "Página"));
        }
        if self.draws_web(row) {
            return Some(pick("Page", "Página"));
        }
        let d = self.doc.as_ref()?;
        let text = has_text(row) || !d.view.text.is_empty();
        match d.view.kind {
            ViewKind::Markdown | ViewKind::Documento if text => Some(pick("Formatted", "Con formato")),
            ViewKind::Ficha if has_text(row) => Some(pick("Card", "Ficha")),
            ViewKind::Hoja if text => Some(pick("Table", "Tabla")),
            _ => None,
        }
    }

    /// ¿Va el texto? Lo buscado se resalta en él: ahí se empieza si se llegó buscando.
    fn on_text(&self, row: &Row, query: &str) -> bool {
        if self.chose || !self.by_content(row) { self.tab == Tab::Text } else { !query.trim().is_empty() }
    }

    /// Sus etiquetas y vínculos, y el botón para ponerle más.
    fn labels_ui(&mut self, ui: &mut Ui, row: &Row, org: &State) -> Option<Cmd> {
        let mut cmd = None;
        let labels = org.labels_of(&row.path);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            for l in &labels {
                let all = pick("See everything with this", "Ver todo lo que la tiene");
                let by_rule = org.at_path(&row.path).is_some_and(|f| f.ruled.contains(&l.id));
                let tip = if by_rule {
                    format!("{}\n{all}", pick("Linked by a folder rule", "La puso la regla de su carpeta"))
                } else {
                    all.to_string()
                };
                if crate::organize::chip(ui, l, false).on_hover_text(tip).clicked() {
                    self.label = Some(l.id);
                }
            }
            let tip = Cmd::Assign.tip(ui.ctx());
            let add = if labels.is_empty() { pick("+ Tag or link", "+ Etiquetar o ligar") } else { "+" };
            if ui.small_button(add).on_hover_text(tip).clicked() {
                cmd = Some(Cmd::Assign);
            }
        });
        cmd
    }

    fn header(&mut self, ui: &mut Ui, row: &Row, query: &str, apps: &mut Apps, org: &State) -> Option<Cmd> {
        let c = theme::colors(ui);
        let mut cmd = None;
        let name = self.meeting.as_deref().unwrap_or(row.name());
        ui.add(egui::Label::new(RichText::new(name).font(theme::semibold_font(ui.ctx(), 15.0))).wrap());
        let facts = details::facts(row, self.doc.as_ref().map(Doc::facts));
        ui.label(RichText::new(facts).font(theme::small_font(ui.ctx())).color(c.text_muted));
        if let Some(n) = &self.note {
            let (go, only) = crate::mail::note_ui(ui, n);
            (self.go, self.only) = (go, only);
        } else {
            let path = RichText::new(text::short_path(&row.path)).font(theme::small_font(ui.ctx())).color(c.text_muted);
            ui.add(egui::Label::new(path).wrap().selectable(true));
        }
        if let Some(why) = details::why(row) {
            ui.label(RichText::new(why).font(theme::small_font(ui.ctx())).color(c.text_muted).italics());
        }
        if !row.dir {
            self.app_ui(ui, row, apps);
        }
        if is_indexed(&row.rec) && !row.dir && self.note.is_none() {
            cmd = self.labels_ui(ui, row, org);
            self.answer = crate::hints::ask_ui(ui, &self.hints);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(Cmd::Open.label()).clicked() {
                cmd = Some(Cmd::Open);
            }
            let more = if self.note.is_some() { [Cmd::SeeMail, Cmd::SaveTo] } else { [Cmd::Reveal, Cmd::CopyPath] };
            for x in more {
                if icons::icon_button(ui, x.icon(), x.label(), true).clicked() {
                    cmd = Some(x);
                }
            }
            let more = self.talk.as_ref().is_some_and(|t| t.talk.media.is_some()) && self.meeting.is_none();
            if more && !can_play(&row.rec.ext) {
                let (yes, no) =
                    (pick("With its recording", "Con su grabación"), pick("Only this file", "Solo este archivo"));
                if ui.button(if self.with_talk { no } else { yes }).clicked() {
                    self.with_talk = !self.with_talk;
                }
            }
            if let Some(first) = self.tabs(row) {
                let mut i = usize::from(self.on_text(row, query));
                let second = if self.web { pick("Code", "Código") } else { pick("Text", "Texto") };
                if segmented(ui, &mut i, &[(0, first), (1, second)]).changed() {
                    (self.tab, self.chose) = (if i == 1 { Tab::Text } else { Tab::Page }, true);
                }
            }
        });
        ui.add_space(6.0);
        cmd
    }

    /// Con qué programa se abre, con su icono.
    fn app_ui(&self, ui: &mut Ui, row: &Row, apps: &mut Apps) {
        if !crate::apps::KNOWS {
            return;
        }
        let known = matches!(row.rec.kind, Kind::Texto | Kind::Codigo);
        let text = self
            .doc
            .as_ref()
            .map_or(known, |d| matches!(d.view.kind, ViewKind::Texto | ViewKind::Codigo | ViewKind::Markdown));
        // Lo que se va a mirar por su contenido espera a saber qué es.
        let waiting = !known && self.doc.is_none() && !self.error && can_view_now(&row.rec);
        let Some(app) = (!waiting).then(|| apps.of(ui.ctx(), row.name(), &row.rec.ext, text)).flatten() else {
            return;
        };
        let c = theme::colors(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let label = match &app {
                Some(a) => {
                    if a.icon.is_some() {
                        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover());
                        a.paint(ui.painter(), r);
                    }
                    format!("{} {}", pick("Opens with", "Se abre con"), a.name)
                }
                None => pick("No app is associated with it", "Ninguna aplicación asociada").into(),
            };
            ui.label(RichText::new(label).font(theme::small_font(ui.ctx())).color(c.text_muted));
        });
        ui.add_space(4.0);
    }

    fn doc_ui(&mut self, ui: &mut Ui, row: &Row, query: &str, core: &Core, settled: bool) {
        if settled && !self.asked_doc {
            self.asked_doc = true;
            core.previews.ask(&row.path, &row.rec, Want::View);
        }
        if self.error {
            ui.label(pick("It could not be read.", "No se pudo leer."));
            return;
        }
        let Some(kind) = self.doc.as_ref().map(|d| d.view.kind) else {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.add(egui::Spinner::new());
            });
            return;
        };
        let read = row.rec.status == Status::Leido;
        match kind {
            ViewKind::Binario => {
                if let Some(d) = &self.doc {
                    d.binary(ui);
                }
            }
            ViewKind::Ficha if self.tabs(row).is_some() && self.on_text(row, query) => {
                self.text_ui(ui, row, query, core, settled);
            }
            ViewKind::Ficha => {
                let Some(d) = &mut self.doc else { return };
                let blend = d.view.format.as_deref() == Some("blend");
                let drawn = if let Drawing::Ready(t) = &self.drawing { Some(t.clone()) } else { None };
                let state = &self.drawing;
                let mut ask = false;
                d.card(ui, drawn, |ui| {
                    if blend {
                        ask = blender_ui(ui, state);
                    }
                });
                if ask {
                    self.drawing = Drawing::Asked;
                    core.previews.ask(&row.path, &row.rec, Want::Blender);
                }
            }
            ViewKind::Texto => self.text_ui(ui, row, query, core, settled),
            ViewKind::Markdown | ViewKind::Documento | ViewKind::Hoja => {
                if self.tabs(row).is_some() && self.on_text(row, query) {
                    self.text_ui(ui, row, query, core, settled);
                } else if let Some(d) = &mut self.doc {
                    if kind == ViewKind::Hoja { d.sheets(ui, &mut self.sheet) } else { d.markdown(ui) }
                }
            }
            ViewKind::Codigo => {
                if read && settled && !query.trim().is_empty() && self.asked_body.as_deref() != Some(query) {
                    self.asked_body = Some(query.into());
                    core.finder(&row.rec).ask(Ask::Body { text: query.into(), id: row.rec.id });
                }
                let Some(doc) = self.doc.as_ref() else { return };
                let marks = self.body.as_ref().map(|b| same_marks(b, &doc.view.text)).unwrap_or_default();
                let n = marks.len();
                if n > 0 {
                    self.marks_bar(ui, n);
                    ui.add_space(4.0);
                }
                let go = marks.get(self.mark).map(|m| m.start).filter(|_| self.jump);
                self.jump &= go.is_none();
                if let Some(d) = &self.doc {
                    d.code(ui, &marks, go);
                    if d.view.cut {
                        ui.label(RichText::new(only_first()).color(theme::colors(ui).text_muted).italics());
                    }
                }
            }
        }
    }

    fn marks_bar(&mut self, ui: &mut Ui, n: usize) {
        let mut go = 0isize;
        ui.horizontal(|ui| {
            ui.label(format!("{} {} {n}", self.mark + 1, pick("of", "de")));
            if icons::icon_button(ui, Icon::ChevronUp, pick("Previous match", "Coincidencia anterior"), n > 1).clicked()
            {
                go = -1;
            }
            if icons::icon_button(ui, Icon::ChevronDown, pick("Next match", "Coincidencia siguiente"), n > 1).clicked()
            {
                go = 1;
            }
        });
        if go != 0 {
            self.mark = (self.mark + n).saturating_add_signed(go) % n;
            self.jump = true;
        }
    }

    fn media_ui(&mut self, ui: &mut Ui, row: &Row, core: &Core, settled: bool, volume: &mut u8, slim: bool) {
        if !settled {
            return;
        }
        if can_preview(&row.rec) && self.asked.is_none() {
            let px = 1024;
            self.asked = Some((0, px));
            core.previews.ask(&row.path, &row.rec, Want::Page { page: 0, px });
        }
        let poster = self.shown.as_ref().map(|(_, t)| t);
        // Hay videos con extensión de audio y al revés, pero el panel sigue al nombre.
        let kind = if row.rec.kind == Kind::Audio { Kind::Audio } else { Kind::Video };
        self.media.show(ui, std::path::Path::new(&row.path), kind, poster, &core.media, volume, slim);
    }

    fn page_ui(&mut self, ui: &mut Ui, row: &Row, core: &Core, settled: bool) {
        if self.pages > 1 {
            ui.horizontal(|ui| {
                if icons::icon_button(ui, Icon::ChevronLeft, pick("Previous page", "Página anterior"), self.page > 0)
                    .clicked()
                {
                    self.page -= 1;
                }
                ui.label(format!("{} {} {}", self.page + 1, pick("of", "de"), self.pages));
                let more = self.page + 1 < self.pages;
                if icons::icon_button(ui, Icon::ChevronRight, pick("Next page", "Página siguiente"), more).clicked() {
                    self.page += 1;
                }
            });
        }
        let px = drawn_px(ui, ui.available_width());
        let want = (self.page, px);
        if settled && self.asked != Some(want) {
            self.asked = Some(want);
            self.error = false;
            core.previews.ask(&row.path, &row.rec, Want::Page { page: self.page, px });
        }
        if self.error {
            ui.label(pick("It could not be drawn here.", "No se pudo dibujar aquí."));
            return;
        }
        match &self.shown {
            Some((page, t)) => {
                let same = *page == self.page;
                egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(("pagina", self.page)).show(
                    ui,
                    |ui| {
                        let s = t.size_vec2() / ui.ctx().pixels_per_point();
                        let k = (ui.available_width() / s.x).min(1.0);
                        let tint = if same { egui::Color32::WHITE } else { egui::Color32::from_white_alpha(120) };
                        ui.vertical_centered(|ui| {
                            let r = ui.add(egui::Image::new(egui::load::SizedTexture::new(t.id(), s * k)).tint(tint));
                            // Una página blanca sobre un panel blanco no se distingue.
                            let line = egui::Stroke::new(1.0, theme::colors(ui).separator);
                            ui.painter().rect_stroke(r.rect, 0.0, line, egui::StrokeKind::Inside);
                        });
                    },
                );
            }
            None => {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    ui.add(egui::Spinner::new());
                });
            }
        }
    }

    /// Una página web, de corrido. Se dibuja por pedazos, solo los que se ven y el que sigue.
    fn web_ui(&mut self, ui: &mut Ui, row: &Row, core: &Core, settled: bool) {
        let c = theme::colors(ui);
        let mut want = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt((row.rec.id, "web")).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            // Deja aire junto a la barra de desplazamiento.
            let width = (ui.available_width() - 8.0).max(80.0);
            let px = drawn_px(ui, width);
            let top = ui.cursor().min;
            let mut seen: Option<(usize, usize)> = None;
            for i in 0..self.pages.max(1) {
                let tile = self.tiles.get(&i);
                let h = tile.map_or(width, |(_, t)| width * t.size_vec2().y / t.size_vec2().x.max(1.0));
                let (r, _) = ui.allocate_exact_size(vec2(width, h), egui::Sense::hover());
                let visible = ui.is_rect_visible(r);
                if visible {
                    seen = Some((seen.map_or(i, |s| s.0), i));
                }
                let next = seen.is_some_and(|s| s.1 + 1 == i);
                if (visible || next) && want.is_none() && tile.is_none_or(|t| t.0 != px) {
                    want = Some((i, px));
                }
                if let Some((_, t)) = tile {
                    egui::Image::new(egui::load::SizedTexture::new(t.id(), r.size())).paint_at(ui, r);
                } else if visible {
                    ui.painter().rect_filled(r, 0.0, egui::Color32::WHITE);
                    let at = egui::Rect::from_center_size(egui::pos2(r.center().x, r.top() + 60.0), vec2(20.0, 20.0));
                    egui::Spinner::new().color(egui::Color32::GRAY).paint_at(ui, at);
                }
            }
            // Una página blanca sobre un panel blanco no se distingue.
            let all = egui::Rect::from_min_max(top, egui::pos2(top.x + width, ui.cursor().min.y));
            ui.painter().rect_stroke(all, 0.0, egui::Stroke::new(1.0, c.separator), egui::StrokeKind::Inside);
            if let Some((first, last)) = seen {
                self.tiles.retain(|i, _| *i + NEAR >= first && *i <= last + NEAR);
            }
            if self.pages > 0 {
                ui.add_space(8.0);
                if self.pages >= MAX_WEB_PAGES {
                    ui.label(RichText::new(only_first()).color(c.text_muted).italics());
                }
                let how = pick(
                    "Drawn here without JavaScript or network. It may look different in a browser.",
                    "Dibujada aquí, sin JavaScript ni red. En un navegador puede verse distinta.",
                );
                ui.label(RichText::new(how).font(theme::small_font(ui.ctx())).color(c.text_muted));
            }
        });
        if let Some((page, px)) = want.filter(|_| settled && self.asked.is_none()) {
            self.asked = Some((page, px));
            core.previews.ask(&row.path, &row.rec, Want::Page { page, px });
        }
    }

    fn text_ui(&mut self, ui: &mut Ui, row: &Row, query: &str, core: &Core, settled: bool) {
        if settled && self.asked_body.as_deref() != Some(query) {
            self.asked_body = Some(query.into());
            if let Some(d) = self.doc.as_ref().filter(|d| row.rec.status != Status::Leido && !d.view.text.is_empty()) {
                let (body, marks) = (d.view.text.clone(), Marks::new());
                self.body =
                    Some(Body { text: String::new(), blocks: blocks(&body, &marks), body, marks, cut: d.view.cut });
            } else if can_read_now(&row.rec) {
                if self.body.is_none() {
                    core.previews.ask(&row.path, &row.rec, Want::Text);
                }
            } else {
                core.finder(&row.rec).ask(Ask::Body { text: query.into(), id: row.rec.id });
            }
        }
        let Some(b) = &self.body else {
            return;
        };
        let c = theme::colors(ui);
        let n = b.marks.len();
        if n > 0 && !b.text.trim().is_empty() {
            self.marks_bar(ui, n);
        }
        let Some(b) = &self.body else {
            return;
        };
        let at = b.marks.get(self.mark).map(|m| m.start).filter(|_| self.jump);
        let d = theme::density(ui.ctx());
        let (font, strong) = (theme::body_font(ui.ctx()), theme::semibold_font(ui.ctx(), d.body_size()));
        let mut jumped = false;
        let id = (row.rec.id, "texto");
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(id).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let width = ui.available_width();
            for (i, from) in b.blocks.iter().enumerate() {
                let to = b.blocks.get(i + 1).copied().unwrap_or(b.body.len());
                let key = ui.scope_id().with(("alto", i, width.to_bits(), b.body.len()));
                let here = at.is_some_and(|a| a >= *from && a < to);
                // El alto se recuerda para no acomodar los bloques que no se ven.
                let known: Option<f32> = ui.data(|d| d.get_temp(key));
                let top = ui.cursor().min;
                if let Some(h) = known {
                    let r = egui::Rect::from_min_size(top, vec2(width, h));
                    if !here && !ui.is_rect_visible(r) {
                        ui.allocate_space(vec2(width, h));
                        continue;
                    }
                }
                let marks: Marks = b
                    .marks
                    .iter()
                    .skip_while(|m| m.start < *from)
                    .take_while(|m| m.start < to)
                    .map(|m| m.start - from..m.end - from)
                    .collect();
                let piece = b.body.get(*from..to).unwrap_or_default();
                let mut job =
                    text::highlighted(piece.trim_end_matches('\n'), &marks, &font, &strong, c.text, kinds::mark(&c));
                job.wrap.max_width = width;
                let galley = ui.painter().layout_job(job);
                let h = galley.size().y;
                ui.data_mut(|d| d.insert_temp(key, h));
                if let Some(a) = at.filter(|_| here) {
                    let chars = piece.get(..a - from).map_or(0, |s| s.chars().count());
                    let cur = galley.pos_from_cursor(egui::text::CCursor::new(chars));
                    ui.scroll_to_rect(cur.translate(top.to_vec2()), Some(egui::Align::Center));
                    jumped = true;
                }
                ui.add(egui::Label::new(galley).selectable(true));
            }
            if b.cut {
                ui.add_space(8.0);
                ui.label(RichText::new(only_first()).color(c.text_muted).italics());
            }
        });
        if jumped {
            self.jump = false;
        }
    }
}

/// Pixeles para llenar este ancho. Por escalones, para no volver a dibujar con cada movimiento del divisor.
fn drawn_px(ui: &Ui, width: f32) -> u32 {
    (((width * ui.ctx().pixels_per_point() / 256.0).ceil() as u32) * 256).clamp(512, 2048)
}

/// Dibujar la escena puede tardar: solo si se pide. Devuelve si se pidió.
fn blender_ui(ui: &mut Ui, state: &Drawing) -> bool {
    let c = theme::colors(ui);
    let mut ask = false;
    ui.vertical_centered(|ui| match state {
        Drawing::Ready(_) => {}
        Drawing::Asked => {
            ui.add(egui::Spinner::new());
            let wait = pick("Blender is drawing it (one minute at most)…", "Blender la está dibujando (a lo más un minuto)…");
            ui.label(RichText::new(wait).color(c.text_muted));
        }
        Drawing::No | Drawing::Failed(_) if iurefiles_engine::blender().is_none() => {
            let why = pick("With Blender installed, the scene can be drawn here.", "Con Blender instalado, la escena se puede dibujar aquí.");
            ui.label(RichText::new(why).color(c.text_muted));
        }
        s => {
            if let Drawing::Failed(e) = s {
                ui.label(RichText::new(format!("{} {e}.", pick("It could not be drawn:", "No se pudo dibujar:"))).color(c.text_muted));
            }
            let tip = pick(
                "One quick frame, without lights or materials. It stops after a minute, and the scripts in the file do not run.",
                "Un cuadro rápido, sin luces ni materiales. Se detiene al minuto, y los guiones del archivo no se ejecutan.",
            );
            ask = ui.button(pick("Draw with Blender", "Dibujar con Blender")).on_hover_text(tip).clicked();
        }
    });
    ui.add_space(6.0);
    ask
}

/// Lo buscado, con las posiciones del texto que se muestra: el del índice conserva los saltos de Windows.
/// Vacío si el archivo cambió desde que se leyó.
fn same_marks(b: &Body, shown: &str) -> Marks {
    let mut out = Marks::new();
    let mut returns = b.body.match_indices("\r\n").map(|(i, _)| i).peekable();
    let mut less = 0;
    for m in &b.marks {
        while returns.next_if(|i| *i < m.start).is_some() {
            less += 1;
        }
        let (from, to) = (m.start - less, m.end - less);
        let same = b.body.get(m.clone()).is_some_and(|t| t.contains('\r') || shown.get(from..to) == Some(t));
        if to > shown.len() || !same {
            break;
        }
        out.push(from..to);
    }
    out
}

fn has_text(row: &Row) -> bool {
    row.rec.status == Status::Leido || can_read_now(&row.rec)
}

/// Los datos del archivo como si ya no hiciera falta descargarlo.
fn local(row: &Row) -> iurefiles_model::FileRecord {
    iurefiles_model::FileRecord { remote: false, ..row.rec.clone() }
}

/// Dónde empieza cada bloque: en un salto de línea o, si no lo hay, en un espacio; nunca dentro de
/// una coincidencia.
fn blocks(body: &str, marks: &Marks) -> Vec<usize> {
    let mut out = vec![0];
    let (mut from, mut space) = (0, None);
    let mut marks = marks.iter().peekable();
    for (i, ch) in body.char_indices() {
        while marks.peek().is_some_and(|m| m.end <= i) {
            marks.next();
        }
        if !ch.is_whitespace() || marks.peek().is_some_and(|m| m.start <= i) {
            continue;
        }
        let end = i + ch.len_utf8();
        if ch == '\n' && end - from >= BLOCK || end - from >= BLOCK * 2 {
            space = Some(end);
        }
        if let Some(s) = space.take()
            && s < body.len()
        {
            out.push(s);
            from = s;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marcas_con_saltos_de_windows() {
        let of = |body: &str, marks: &[(usize, usize)]| {
            let marks = marks.iter().map(|m| m.0..m.1).collect();
            Body { text: "x".into(), blocks: vec![0], body: body.into(), marks, cut: false }
        };
        let b = of("uno\r\ndos\r\ndos", &[(5, 8), (10, 13)]);
        assert_eq!(same_marks(&b, "uno\ndos\ndos"), [4..7, 8..11]);
        assert!(same_marks(&b, "otro contenido").is_empty(), "el archivo cambió");
    }

    #[test]
    fn bloques() {
        assert_eq!(blocks("", &vec![]), [0]);
        assert_eq!(blocks("corto\ny ya", &vec![]), [0]);
        let lines = "una línea más\n".repeat(1000);
        let b = blocks(&lines, &vec![]);
        assert!(b.len() > 5 && b.iter().all(|i| *i == 0 || lines[..*i].ends_with('\n')));
        // Sin saltos corta en espacios; una frase marcada queda entera.
        let long = "ñu ".repeat(3000);
        let b = blocks(&long, &std::iter::once(3990..4030).collect());
        assert!(b.len() > 1 && b.iter().all(|i| !(3990 < *i && *i < 4030)), "{b:?}");
    }
}

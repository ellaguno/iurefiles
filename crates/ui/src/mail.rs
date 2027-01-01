//! Los anexos del correo que IureDesk ya descargó: una lista aparte, con quién mandó cada uno y en qué
//! mensaje. Viven en el correo, así que de aquí solo se abren, se buscan y se guardan en una carpeta.

use std::path::PathBuf;

use egui::{Align, Context, Layout, RichText, Ui, vec2};
use iurefficient_ui::list::Column;
use iurefficient_ui::{Banner, EmptyState, Icon, Severity, icons, pick, primary_button, theme};
use iurefiles_engine::mail::{Fail, Home, Letter, Said, State, under, under_sender};
use iurefiles_engine::{Row, Status};
use iurefiles_model::Kind;
use iurefiles_ops::Op;
use iurefiles_store::{Search, StoreKey};

use crate::app::{Main, Picking};
use crate::commands::Cmd;
use crate::sidebar::side_row;
use crate::{desktop, text};

/// Abrir esto ejecuta algo. Como en IureDesk, aunque la lista de allá es más larga: lo demás pregunta
/// el sistema.
const RUNS: [&str; 62] = [
    "exe", "com", "bat", "cmd", "scr", "pif", "cpl", "msi", "msp", "msc", "dll", "lnk", "url", "scf", "reg", "inf",
    "hta", "chm", "appx", "msix", "js", "jse", "vbs", "vbe", "wsf", "wsh", "ps1", "psm1", "sh", "bash", "zsh",
    "command", "py", "pyw", "pl", "rb", "php", "jar", "jnlp", "desktop", "appimage", "run", "bin", "deb", "rpm",
    "snap", "app", "pkg", "dmg", "scpt", "terminal", "webloc", "iso", "img", "vhd", "vhdx", "docm", "dotm", "xlsm",
    "xltm", "pptm", "potm",
];
/// Remitentes en el menú: los que más han mandado.
const MAX_SENDERS: usize = 30;

/// Dónde está IureDesk en este equipo.
pub fn desk(index: PathBuf, key: Option<StoreKey>) -> Option<Home> {
    let base = directories::BaseDirs::new()?;
    let own = std::env::var_os("IUREDESK_RUNTIME_DIR").map(PathBuf::from);
    let desk = own.unwrap_or_else(|| base.runtime_dir().unwrap_or(base.cache_dir()).join("iuredesk"));
    Some(Home { index, key, desk, data: base.data_dir().join("iuredesk").join("store") })
}

/// Un anexo, para decir de quién es y qué falta para verlo.
#[derive(Clone, Default)]
pub(crate) struct Note {
    pub letter: Letter,
    /// Archivos tuyos con lo mismo.
    pub same: Vec<String>,
    /// Todavía no llega su copia.
    pub waiting: bool,
    pub fail: Option<Fail>,
}

#[derive(Default)]
pub(crate) struct MailUi {
    /// Con los anexos a la vista.
    pub on: bool,
    pub now: State,
    /// Solo los de este buzón, de esta persona (su dirección y su nombre) o de este tipo.
    pub account: Option<u64>,
    pub sender: Option<(String, String)>,
    pub kind: Option<Kind>,
    /// Con los buzones a la vista, para encenderlos o apagarlos.
    choosing: bool,
    /// La copia del que se está viendo, si ya llegó.
    copy: Option<(u64, Option<Result<PathBuf, Fail>>)>,
    same: Vec<String>,
    /// Lo que se guardará cuando se elija dónde.
    saving: Vec<(String, i64)>,
}

impl MailUi {
    pub fn letter(&self, id: u64) -> Option<&Letter> {
        self.now.letters.get(&id).filter(|_| self.on)
    }

    pub fn filtered(&self) -> bool {
        self.on && (self.account.is_some() || self.sender.is_some() || self.kind.is_some())
    }

    pub fn clear(&mut self) {
        (self.account, self.sender, self.kind) = (None, None, None);
    }

    /// Dónde se busca.
    pub fn narrow(&self, s: Search) -> Search {
        let boxes = self.now.on().map(|b| b.id).filter(|id| self.account.is_none_or(|a| a == *id));
        let within = boxes.map(|id| match &self.sender {
            Some((address, _)) => under_sender(id, address),
            None => under(id),
        });
        Search { kinds: self.kind.into_iter().collect(), under: None, label: None, within: Some(within.collect()), ..s }
    }
}

pub(crate) fn columns() -> Vec<Column> {
    vec![
        Column::new("", 30.0).fixed().not_sortable(),
        Column::new(pick("Attachment", "Anexo"), 300.0).grow().min_width(200.0),
        Column::new(pick("From", "De"), 150.0).min_width(60.0).not_sortable(),
        Column::new(pick("Date", "Fecha"), 92.0).right().min_width(60.0),
        Column::new(pick("Size", "Tamaño"), 76.0).right().min_width(50.0),
    ]
}

/// De quién es, para la columna y las fichas.
pub(crate) fn who(l: &Letter) -> String {
    if l.sent { pick("You", "Tú").into() } else { l.who().to_string() }
}

fn why(f: &Fail) -> String {
    match f {
        Fail::Closed => pick("IureDesk is closed.", "IureDesk está cerrado.").into(),
        Fail::Old => pick(
            "Update IureDesk: this version does not share its attachments yet.",
            "Actualiza IureDesk: esta versión todavía no comparte sus anexos.",
        )
        .into(),
        Fail::Other(e) => format!("{} {e}", pick("IureDesk did not answer:", "IureDesk no contestó:")),
    }
}

pub(crate) fn count(n: usize) -> String {
    format!(
        "{} {}",
        text::count(n as u64),
        if n == 1 { pick("attachment", "anexo") } else { pick("attachments", "anexos") }
    )
}

/// Por qué no se puede, y cómo arreglarlo; `closed`: qué decir si IureDesk está cerrado. `true` si se
/// quiere intentar otra vez.
pub(crate) fn fail_ui(ui: &mut Ui, f: &Fail, closed: &str) -> bool {
    let (shut, again) = (*f == Fail::Closed, pick("Try again", "Volver a intentar"));
    let msg = if shut { closed.to_string() } else { why(f) };
    let action = if shut { pick("Open IureDesk", "Abrir IureDesk") } else { again };
    let clicked = Banner::new(Severity::Info, &msg).action(action).show(ui).action;
    if clicked && shut {
        let _ = desktop::open_link("iuredesk://");
    }
    let retry = shut && ui.link(again).clicked();
    ui.add_space(6.0);
    clicked || retry
}

impl Main {
    pub(crate) fn show_mail(&mut self) {
        let was = self.mail.on;
        self.text.clear();
        (self.kind, self.label) = (None, None);
        self.go(None);
        self.mail.on = true;
        self.mail.choosing = false;
        if !was {
            self.mail.clear();
        }
        self.core.mail.look();
        self.focus_search = true;
    }

    pub(crate) fn receive_mail(&mut self, ctx: &Context, status: &Status) {
        let now = self.core.mail.state();
        if now.fail != self.mail.now.fail {
            // Lo que no se pudo ver quizá ya se puede.
            self.mail.copy.take_if(|(_, c)| matches!(c, Some(Err(_))));
            self.thumbs.retry();
        }
        self.mail.now = now;
        if self.mail.account.is_some_and(|a| !self.mail.now.on().any(|b| b.id == a)) {
            self.mail.account = None;
        }
        self.core.mail.hold(status.paused.is_some());
        self.core.mail.seen(self.mail.on);
        while let Ok(s) = self.core.mail.said.try_recv() {
            match s {
                Said::Shelf(s) => self.core.shelf = s.map(|b| *b),
                Said::Copy { id, path } => {
                    if let Some((_, c)) = self.mail.copy.as_mut().filter(|(i, _)| *i == id) {
                        *c = Some(path);
                    }
                }
                Said::Same { id, paths } => {
                    if self.mail.copy.as_ref().is_some_and(|(i, _)| *i == id) {
                        self.mail.same = paths;
                    }
                }
                Said::Open(Ok(p)) => {
                    if let Err(e) = desktop::open(&p) {
                        self.failed_open(&e);
                    }
                }
                Said::Open(Err(f)) => self.mail_failed(&f),
                Said::Save { files, into, failed } => {
                    if !files.is_empty() {
                        self.core.ops.run(Op::Copy { paths: files, into });
                    }
                    if let Some((n, f)) = failed {
                        let msg = format!("{} {}. {}", pick("Not saved:", "Sin guardar:"), count(n), why(&f));
                        self.toasts.push(Severity::Warning, msg, None, 6.0);
                    }
                }
                Said::NotShown(link) => {
                    // Cerrado, el sistema lo abre con el enlace.
                    if desktop::open_link(&link).is_err() {
                        self.mail_failed(&Fail::Closed);
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    fn mail_failed(&mut self, f: &Fail) {
        self.toasts.push(Severity::Warning, why(f), None, 5.0);
    }

    /// Lo que se hace con un anexo. `false`: la orden es como en cualquier lista.
    pub(crate) fn run_mail(&mut self, ctx: &Context, c: Cmd) -> bool {
        match c {
            Cmd::ClearFilters => {
                self.text.clear();
                self.mail.clear();
                self.focus_search = true;
            }
            Cmd::Open => {
                let Some(r) = self.current().cloned() else { return true };
                if RUNS.contains(&r.rec.ext.as_str()) {
                    let msg = pick(
                        "It is a program or has macros, so it is not opened from here. If you trust who sent it, save it to a folder.",
                        "Es un programa o trae macros, así que no se abre desde aquí. Si confías en quien lo mandó, guárdalo en una carpeta.",
                    );
                    self.toasts.push(Severity::Warning, msg, None, 8.0);
                } else {
                    self.core.mail.open(&r.rec, &r.path);
                }
            }
            Cmd::SeeMail => {
                let id = self.current().map(|r| r.rec.id);
                match id.and_then(|i| self.mail.letter(i)).map(|l| l.message.clone()) {
                    Some(Some(m)) => self.core.mail.show(&m),
                    Some(None) => {
                        let msg = pick(
                            "This message cannot be opened by link.",
                            "Ese mensaje no se puede abrir con un enlace.",
                        );
                        self.toasts.push(Severity::Info, msg, None, 4.0);
                    }
                    None => {}
                }
            }
            Cmd::SaveTo => {
                self.mail.saving = self.chosen_rows().map(|r| (r.path.clone(), r.rec.mtime)).collect();
                if !self.mail.saving.is_empty() {
                    self.pick(ctx, Picking::Mail);
                }
            }
            Cmd::Reveal
            | Cmd::CopyPath
            | Cmd::OnlyThisFolder
            | Cmd::GoToFolder
            | Cmd::Rename
            | Cmd::Copy
            | Cmd::Cut
            | Cmd::Trash
            | Cmd::Assign => {
                if self.current().is_some() {
                    let msg = pick(
                        "It lives in your mail. Save it to a folder and do anything with that copy.",
                        "Vive en tu correo. Guárdalo en una carpeta y con esa copia haz lo que quieras.",
                    );
                    self.toasts.push(Severity::Info, msg, None, 5.0);
                }
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn save_mail_to(&mut self, into: PathBuf) {
        self.core.mail.save(std::mem::take(&mut self.mail.saving), into);
    }

    /// Sus renglones en la barra lateral.
    pub(crate) fn mail_rows(&mut self, ui: &mut Ui) {
        // Sin encender no es que haya cero.
        let n = self.mail.now.on().next().map(|_| self.mail.now.letters.len() as u64);
        let all = self.mail.on && self.mail.account.is_none();
        let icon = |p: &_, r, i, a| icons::paint(p, r, Icon::Attachment, i, a);
        let r = side_row(ui, icon, pick("Mail attachments", "Anexos del correo"), n, all);
        let tip = pick(
            "The files in the messages IureDesk has already downloaded",
            "Los archivos de los mensajes que IureDesk ya descargó",
        );
        if r.on_hover_text(tip).clicked() {
            self.show_mail();
            self.mail.account = None;
        }
        let boxes: Vec<_> = self.mail.now.on().cloned().collect();
        if boxes.len() < 2 {
            return;
        }
        for b in boxes {
            let on = self.mail.on && self.mail.account == Some(b.id);
            let r = ui.horizontal(|ui| {
                ui.add_space(14.0);
                side_row(ui, |p, r, i, a| icons::paint(p, r, Icon::Mail, i, a), &b.name, b.files, on)
            });
            if r.inner.on_hover_text(&b.email).clicked() {
                self.show_mail();
                self.mail.account = Some(b.id);
            }
        }
    }

    /// Lo que va en lugar de la ruta: qué se está viendo, y cómo ver menos.
    pub(crate) fn mail_bar(&mut self, ui: &mut Ui) {
        let c = crate::pane::colors(ui);
        let m = &mut self.mail;
        let margin = egui::Margin { left: 12, right: 8, top: 5, bottom: 5 };
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(theme::density(ui.ctx()).control_height());
                ui.label(RichText::new(pick("Mail attachments", "Anexos del correo")).color(c.text));
                if m.now.on().next().is_none() {
                    return;
                }
                ui.add_space(6.0);
                filters(ui, m);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = pick("Mailboxes", "Buzones");
                    if ui.selectable_label(m.choosing, label).clicked() {
                        m.choosing = !m.choosing;
                    }
                    let small = |t: String| RichText::new(t).small().color(c.text_muted);
                    if let Some(f) = &m.now.fail {
                        let tip = pick(
                            "This is the list from the last time. Open IureDesk to see new ones.",
                            "Esta es la lista de la última vez. Abre IureDesk para ver los nuevos.",
                        );
                        ui.label(small(why(f))).on_hover_text(tip);
                    } else if m.now.pending > 0 {
                        ui.label(small(format!(
                            "{} {}",
                            pick("Left to read:", "Por leer:"),
                            text::count(m.now.pending)
                        )));
                    }
                });
            });
        });
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, c.separator));
        ui.add_space(1.0);
    }

    /// Si no hay lista que enseñar, lo que va en su lugar. `false` si la hay.
    pub(crate) fn mail_empty(&mut self, ui: &mut Ui) -> bool {
        if !self.mail.on {
            return false;
        }
        let any = self.mail.now.on().next().is_some();
        if self.mail.choosing || !any {
            self.mail_setup(ui, any);
            return true;
        }
        if !self.mail.now.letters.is_empty() {
            return false;
        }
        if !self.mail.now.asked {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.add(egui::Spinner::new());
            });
            return true;
        }
        let body = self.mail.now.fail.as_ref().map_or_else(
            || {
                pick(
                    "The files in the messages IureDesk downloads to this mailbox will show up here.",
                    "Aquí aparecerán los archivos de los mensajes que IureDesk descargue a este buzón.",
                )
                .to_string()
            },
            why,
        );
        EmptyState::new(Icon::Attachment, pick("No attachments yet", "Todavía no hay anexos")).body(&body).show(ui);
        true
    }

    /// Qué buzones, explicado antes de encender el primero.
    fn mail_setup(&mut self, ui: &mut Ui, any: bool) {
        let c = theme::colors(ui);
        // Encender el primero no quita la lista de la vista: quizá falta otro.
        self.mail.choosing = true;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.set_max_width(ui.available_width().min(480.0));
                ui.add_space((ui.available_height() / 7.0).max(16.0));
                let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
                icons::paint(ui.painter(), r, Icon::Attachment, c.text_muted, c.accent);
                ui.add_space(8.0);
                ui.heading(pick("Which mailboxes do you want to see here?", "¿De qué buzones quieres ver los anexos?"));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(pick(
                        "You will find the files people sent you by name, sender, subject or content. Your mail stays in IureDesk; IureFiles only keeps what it needs to search, encrypted on this computer. AI assistants do not see it, and turning a mailbox off deletes it.",
                        "Encontrarás lo que te mandaron por nombre, remitente, asunto o contenido. Tu correo se queda en IureDesk; IureFiles solo guarda lo necesario para buscar, cifrado en este equipo. Los asistentes de IA no lo ven, y apagar un buzón lo borra.",
                    ))
                    .color(c.text_muted),
                );
                ui.add_space(14.0);
                self.mailboxes(ui);
                ui.add_space(14.0);
                if any && primary_button(ui, pick("See the attachments", "Ver los anexos")).clicked() {
                    self.mail.choosing = false;
                }
            });
        });
    }

    /// Los buzones con su interruptor; también van en los ajustes.
    pub(crate) fn mailboxes(&mut self, ui: &mut Ui) {
        let c = theme::colors(ui);
        let muted = |t: &str| RichText::new(t).small().color(c.text_muted);
        for b in self.mail.now.boxes.clone() {
            ui.horizontal(|ui| {
                let mut on = b.on;
                let name = if b.name.is_empty() { &b.email } else { &b.name };
                if ui.checkbox(&mut on, name).changed() {
                    self.core.mail.allow(b.id, on);
                }
                if b.email != *name {
                    ui.label(muted(&b.email));
                }
                if b.on {
                    ui.label(muted(&count(usize::try_from(b.files).unwrap_or(0))));
                }
            });
        }
        if let Some(f) = self.mail.now.fail.clone() {
            let closed = pick(
                "Open IureDesk to choose its mailboxes and see new attachments.",
                "Abre IureDesk para elegir sus buzones y ver los anexos nuevos.",
            );
            if fail_ui(ui, &f, closed) {
                self.core.mail.look();
            }
        } else if self.mail.now.boxes.is_empty() {
            let msg = if self.mail.now.asked {
                pick("IureDesk has no mailboxes yet.", "IureDesk todavía no tiene buzones.")
            } else {
                pick("Asking IureDesk…", "Preguntando a IureDesk…")
            };
            ui.label(muted(msg));
        }
    }

    /// El anexo elegido, con la copia que haga falta para verlo.
    pub(crate) fn mail_preview(&mut self, row: &mut Row) -> Option<Note> {
        let letter = self.mail.letter(row.rec.id)?.clone();
        let id = row.rec.id;
        if self.mail.copy.as_ref().is_none_or(|(i, _)| *i != id) {
            self.mail.copy = Some((id, None));
            self.mail.same.clear();
            if row.rec.size > 0 {
                self.core.mail.copy(&row.rec, &row.path);
            }
        }
        let copy = self.mail.copy.as_ref().and_then(|(_, c)| c.as_ref());
        let fail = copy.and_then(|c| c.as_ref().err()).cloned();
        if let Some(Ok(p)) = copy {
            row.path = p.to_string_lossy().into_owned();
        }
        let waiting = copy.is_none() && row.rec.size > 0;
        Some(Note { letter, same: self.mail.same.clone(), waiting, fail })
    }

    pub(crate) fn mail_again(&mut self) {
        self.mail.copy = None;
        self.core.mail.look();
    }
}

/// Los tres filtros. Lo elegido se lee en el propio botón.
fn filters(ui: &mut Ui, m: &mut MailUi) {
    let boxes: Vec<(u64, String)> = m.now.on().map(|b| (b.id, b.name.clone())).collect();
    if boxes.len() > 1 {
        let all = pick("All mailboxes", "Todos los buzones");
        let now = boxes.iter().find(|(id, _)| Some(*id) == m.account).map_or(all, |(_, n)| n);
        menu(ui, now, |ui| {
            option(ui, all, &mut m.account, None);
            for (id, name) in &boxes {
                option(ui, name, &mut m.account, Some(*id));
            }
        });
    }
    let all = pick("From anyone", "De cualquiera");
    let now = m.sender.as_ref().map_or(all.to_string(), |(a, n)| if n.is_empty() { a.clone() } else { n.clone() });
    let senders = std::sync::Arc::clone(&m.now.senders);
    menu(ui, &now, |ui| {
        option(ui, all, &mut m.sender, None);
        let mut shown: Vec<&str> = Vec::new();
        for (account, address, name, n) in senders.iter() {
            if m.account.is_some_and(|a| a != *account) || shown.contains(&address.as_str()) {
                continue;
            }
            shown.push(address);
            let who = if name.is_empty() { address } else { name };
            let label = format!("{who} ({})", text::count(*n));
            option(ui, &label, &mut m.sender, Some((address.clone(), name.clone())));
            if shown.len() == MAX_SENDERS {
                break;
            }
        }
    });
    let all = pick("Any type", "Cualquier tipo");
    menu(ui, m.kind.map_or(all, text::kind_label), |ui| {
        option(ui, all, &mut m.kind, None);
        for k in Kind::ALL {
            option(ui, text::kind_label(k), &mut m.kind, Some(k));
        }
    });
}

fn menu(ui: &mut Ui, now: &str, add: impl FnOnce(&mut Ui)) {
    let short: String = now.chars().take(28).collect();
    ui.menu_button(format!("{short} ⏷"), |ui| {
        egui::ScrollArea::vertical().max_height(360.0).show(ui, add);
    });
}

fn option<T: PartialEq>(ui: &mut Ui, label: &str, value: &mut Option<T>, this: Option<T>) {
    if ui.selectable_label(*value == this, label).clicked() {
        *value = this;
        ui.close();
    }
}

/// De quién es, en qué mensaje venía, y si ya lo tienes. Devuelve la carpeta a la que se quiere ir.
pub(crate) fn note_ui(ui: &mut Ui, n: &Note) -> (Option<PathBuf>, Option<(String, String)>) {
    let c = theme::colors(ui);
    let small = theme::small_font(ui.ctx());
    let (mut go, mut only) = (None, None);
    let l = &n.letter;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let from = if l.sent { pick("Sent by you", "Lo mandaste tú") } else { pick("From", "De") };
        ui.label(RichText::new(from).font(small.clone()).color(c.text_muted));
        if !l.sent {
            let tip = format!("{}\n{}", l.address, pick("See everything they sent", "Ver todo lo que te ha mandado"));
            if ui.link(RichText::new(l.who()).font(small.clone())).on_hover_text(tip).clicked() {
                only = Some((l.address.clone(), l.name.clone()));
            }
        }
    });
    if !l.subject.is_empty() {
        ui.add(egui::Label::new(RichText::new(&l.subject).font(small.clone()).color(c.text)).wrap());
    }
    if let Some(p) = n.same.first() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(
                RichText::new(pick("You already have it in", "Ya lo tienes en")).font(small.clone()).color(c.success),
            );
            if ui.link(RichText::new(text::short_path(p)).font(small.clone())).clicked() {
                go = Some(PathBuf::from(p));
            }
            if n.same.len() > 1 {
                let more = format!("+{}", n.same.len() - 1);
                ui.label(RichText::new(more).font(small).color(c.text_muted)).on_hover_text(n.same.join("\n"));
            }
        });
    }
    (go, only)
}

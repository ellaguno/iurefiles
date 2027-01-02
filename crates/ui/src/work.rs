//! Lo que el usuario hace con sus archivos: carpeta nueva, renombrar, copiar, mover, papelera y
//! deshacer. El trabajo es de `iurefiles-ops`; aquí se pide, se pregunta y se cuenta cómo salió.

use std::path::PathBuf;
use std::time::Duration;

use egui::{Align, Context, Key, Layout, Modifiers, RichText, Ui, vec2};
use iurefficient_ui::{Icon, Severity, icons, pick, primary_button, theme};
use iurefiles_engine::Command;
use iurefiles_model::Saved;
use iurefiles_ops::{BadName, Decision, Error, Event, Kind, Op, Question, Report, Side, names};

use crate::account::SignIn;
use crate::app::{Main, folder_name};
use crate::clip::Asked;
use crate::commands::Cmd;
use crate::organize::{Assign, Edit};
use crate::rules::Rules;
use crate::text;

/// Lo que dura menos que esto no enseña su avance.
const QUIET: Duration = Duration::from_millis(400);
/// Razones que se enseñan cuando varios fallan.
const MAX_REASONS: usize = 200;

/// Una ventanita que espera algo del usuario.
pub(crate) enum Dialog {
    Name {
        of: Naming,
        text: String,
        fresh: bool,
    },
    Question {
        q: Question,
        all: bool,
    },
    Failed(Vec<(String, String)>),
    Assign(Assign),
    Label(Box<Edit>),
    Save {
        saved: Saved,
        fresh: bool,
    },
    Lost,
    Rules(Rules),
    SignIn(SignIn),
    /// Se soltaron aquí desde otra aplicación.
    Dropped {
        paths: Vec<PathBuf>,
        into: PathBuf,
    },
}

pub(crate) enum Naming {
    NewFolder(PathBuf),
    Rename { path: PathBuf, dir: bool },
}

impl Main {
    /// Las teclas de copiar, cortar y pegar, que egui entrega aparte.
    pub(crate) fn clip_keys(&mut self, ctx: &Context, typing: bool) {
        let Some(asked) = self.clip.asked(ctx) else { return };
        let selected = ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection();
        let event = |cut: bool| {
            move |e: &egui::Event| !matches!((e, cut), (egui::Event::Copy, false) | (egui::Event::Cut, true))
        };
        match asked {
            // El texto elegido en la vista previa va antes que el archivo.
            Asked::Copy if !typing && !selected => {
                ctx.input_mut(|i| i.events.retain(event(false)));
                self.run(ctx, Cmd::Copy);
            }
            Asked::Cut if !typing => {
                ctx.input_mut(|i| i.events.retain(event(true)));
                self.run(ctx, Cmd::Cut);
            }
            // Con el cursor en la búsqueda, el texto se pega ahí.
            Asked::Paste(t) if !typing && (t.is_none() || !ctx.text_edit_focused()) => self.paste(t.as_deref()),
            _ => {}
        }
    }

    pub(crate) fn copy_chosen(&mut self, ctx: &Context, cut: bool) {
        let paths = self.chosen();
        if paths.is_empty() {
            return;
        }
        let what = things(&paths);
        self.clip.put(ctx, paths, cut);
        let what = if cut {
            format!("{} {what}", pick("Ready to move:", "Para mover:"))
        } else {
            format!("{} {what}", pick("Copied:", "Copiado:"))
        };
        self.toasts.push(Severity::Info, what, None, 2.5);
    }

    pub(crate) fn paste_from_menu(&mut self, ctx: &Context) {
        if self.clip.needs_text() {
            // Vuelve como si se hubiera oprimido Ctrl+V.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        } else {
            self.paste(None);
        }
    }

    fn paste(&mut self, text: Option<&str>) {
        let Some(p) = self.clip.get(text) else {
            // Un texto cualquiera en el portapapeles no es un error.
            if text.is_none() {
                let msg = pick("There are no files to paste.", "No hay archivos que pegar.");
                self.toasts.push(Severity::Info, msg, None, 3.0);
            }
            return;
        };
        let Some(into) = self.here() else { return };
        if p.cut {
            self.clip.clear_cut();
            self.core.ops.run(Op::Move { paths: p.paths, into });
        } else {
            self.core.ops.run(Op::Copy { paths: p.paths, into });
        }
    }

    /// La carpeta donde se pone algo nuevo.
    fn here(&mut self) -> Option<PathBuf> {
        if self.under.is_none() {
            let msg = pick("First open the folder where it should go.", "Abre primero la carpeta donde va.");
            self.toasts.push(Severity::Info, msg, None, 4.0);
        }
        self.under.clone()
    }

    pub(crate) fn ask_new_folder(&mut self) {
        if let Some(dir) = self.here() {
            let text = pick("New folder", "Carpeta nueva").to_string();
            self.dialog = Some(Dialog::Name { of: Naming::NewFolder(dir), text, fresh: true });
        }
    }

    pub(crate) fn ask_rename(&mut self) {
        if self.meet.on {
            self.meeting_name_note();
            return;
        }
        let Some(r) = self.current() else { return };
        let of = Naming::Rename { path: PathBuf::from(&r.path), dir: r.dir };
        self.dialog = Some(Dialog::Name { of, text: r.name().to_string(), fresh: true });
    }

    pub(crate) fn trash_chosen(&mut self, ctx: &Context) {
        let paths = self.chosen();
        if !paths.is_empty() && self.copies_are_safe(ctx, &paths) {
            self.keep_place = self.first_chosen();
            self.core.ops.run(Op::Trash { paths });
        }
    }

    /// Recoge las preguntas y los resultados.
    pub(crate) fn receive_work(&mut self) {
        // Una pregunta espera a que se cierre lo que esté abierto.
        while self.dialog.is_none() {
            match self.core.ops.events.try_recv() {
                Ok(Event::Ask(q)) => self.dialog = Some(Dialog::Question { q, all: false }),
                Ok(Event::Done(r)) => self.finished(r),
                Err(_) => return,
            }
        }
    }

    fn finished(&mut self, r: Report) {
        // La lista se vuelve a leer ya, y con lo nuevo elegido.
        (self.looked, self.reading) = (None, None);
        if let Some(c) = &mut self.repeated {
            c.forget(&r.gone, &r.moved);
        }
        self.meet.again();
        let here = |p: &&PathBuf| p.parent() == self.under.as_deref();
        self.select = r.made.iter().filter(here).map(|p| p.to_string_lossy().into_owned()).collect();
        if !r.moved.is_empty() {
            self.follow(&r.moved);
            self.core.engine.send(Command::Moved(r.moved.clone()));
        }
        if !r.gone.is_empty() {
            self.core.engine.send(Command::Gone(r.gone.clone()));
        }
        if r.done > 0
            && let Some(msg) = summary(&r)
        {
            let undo = (!r.undoing && r.undoable).then(|| pick("Undo", "Deshacer"));
            let t = self.toasts.push(Severity::Success, msg, undo, if undo.is_some() { 8.0 } else { 3.0 });
            // Un solo «Deshacer» a la vista: el de lo último.
            for (old, _) in self.undo_toasts.drain() {
                self.toasts.dismiss(old);
            }
            if undo.is_some() {
                self.undo_toasts.insert(t, r.id);
            }
        } else if r.cancelled {
            self.toasts.push(Severity::Info, pick("Cancelled", "Cancelado"), None, 2.5);
        }
        match r.failed.as_slice() {
            [] => {}
            [(p, e)] => {
                let msg = format!("«{}»: {}", folder_name(p), reason(e));
                self.toasts.push(Severity::Error, msg, None, 9.0);
            }
            all => {
                let line = |(p, e): &(PathBuf, Error)| (folder_name(p), reason(e));
                self.dialog = Some(Dialog::Failed(all.iter().map(line).collect()));
            }
        }
    }

    /// Si se movió o renombró la carpeta abierta, la ventana va con ella.
    fn follow(&mut self, moves: &[(PathBuf, PathBuf)]) {
        let go = |p: &mut Option<PathBuf>| {
            for (from, to) in moves {
                if let Some(rest) = p.as_ref().and_then(|p| p.strip_prefix(from).ok()) {
                    *p = Some(if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) });
                }
            }
        };
        go(&mut self.under);
        self.back.iter_mut().chain(&mut self.fwd).for_each(go);
    }

    /// Se soltaron archivos en la ventana.
    pub(crate) fn dropped(&mut self, ctx: &Context) {
        let paths: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if paths.is_empty() || self.dialog.is_some() {
            return;
        }
        match self.under.clone().filter(|_| !self.on_settings()) {
            Some(into) => self.dialog = Some(Dialog::Dropped { paths, into }),
            // Sin una carpeta abierta, lo que se arrastra es para indexarse.
            None => paths.iter().for_each(|d| self.add_folder(d)),
        }
    }

    /// Lo que se está haciendo, en la barra de abajo. `false` si no hay nada que enseñar.
    pub(crate) fn progress_ui(&mut self, ui: &mut Ui) -> bool {
        let Some(p) = self.core.ops.progress() else { return false };
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        if p.since.elapsed() < QUIET {
            return false;
        }
        let c = theme::colors(ui);
        let what = match (p.undoing, p.kind) {
            (true, _) => pick("Undoing", "Deshaciendo"),
            (_, Kind::Copy) => pick("Copying", "Copiando"),
            (_, Kind::Move) => pick("Moving", "Moviendo"),
            (_, Kind::Trash) => pick("Moving to the trash", "Enviando a la papelera"),
            (_, Kind::Rename | Kind::NewFolder) => pick("Working", "Trabajando"),
        };
        let done = if p.total > 0 { (p.bytes as f64 / p.total as f64).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let font = theme::small_font(ui.ctx());
        let small = |t: String| RichText::new(t).font(font.clone()).color(c.text);
        let mut label = what.to_string();
        if !p.name.is_empty() {
            label = format!("{what} «{}»", text::shortened(&p.name, 40));
        }
        ui.label(small(label));
        let (r, bar) = ui.allocate_exact_size(vec2(120.0, 4.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 2.0, c.separator);
        ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * done), 2.0, c.accent);
        bar.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, what));
        if p.total > 0 {
            ui.label(small(format!("{} {} {}", text::size(p.bytes), pick("of", "de"), text::size(p.total))));
        }
        if ui.small_button(pick("Cancel", "Cancelar")).clicked() {
            self.core.ops.cancel();
        }
        true
    }

    pub(crate) fn dialog_ui(&mut self, ctx: &Context) {
        let Some(d) = self.dialog.take() else { return };
        let keep = match d {
            Dialog::Name { of, text, fresh } => self.name_ui(ctx, of, text, fresh),
            Dialog::Question { q, all } => question_ui(ctx, q, all),
            Dialog::Failed(v) => failed_ui(ctx, &v).then_some(Dialog::Failed(v)),
            Dialog::Dropped { paths, into } => self.dropped_ui(ctx, paths, into),
            Dialog::Assign(a) => self.assign_ui(ctx, a),
            Dialog::Label(e) => self.edit_ui(ctx, e),
            Dialog::Save { saved, fresh } => self.save_ui(ctx, saved, fresh),
            Dialog::Lost => self.lost_ui(ctx),
            Dialog::Rules(r) => self.rules_ui(ctx, r),
            Dialog::SignIn(s) => self.sign_in_ui(ctx, s),
        };
        if keep.is_none() {
            ctx.request_repaint();
        }
        self.dialog = keep;
    }

    fn name_ui(&mut self, ctx: &Context, of: Naming, mut text: String, fresh: bool) -> Option<Dialog> {
        let (title, yes, old, dir) = match &of {
            Naming::NewFolder(_) => (pick("New folder", "Carpeta nueva"), pick("Create", "Crear"), None, true),
            Naming::Rename { path, dir } => {
                (pick("Rename", "Renombrar"), pick("Rename", "Renombrar"), Some(folder_name(path)), *dir)
            }
        };
        let place = match &of {
            Naming::NewFolder(d) => d.clone(),
            Naming::Rename { path, .. } => path.parent().unwrap_or(path).to_path_buf(),
        };
        let (mut accept, mut cancel) = (false, false);
        let r = modal(ctx, "nombre", 380.0, |ui| {
            let c = theme::colors(ui);
            ui.heading(title);
            ui.add_space(8.0);
            let id = egui::Id::unique("nombre-nuevo");
            let edit = egui::TextEdit::singleline(&mut text).id(id).desired_width(f32::INFINITY);
            let mut out = edit.show(ui);
            out.response.response.widget_info(|| egui::WidgetInfo::text_edit(true, "", &text, pick("Name", "Nombre")));
            if fresh {
                out.response.request_focus();
                // Elegido sin la extensión, para escribir encima.
                let end = if dir { text.len() } else { names::stem_len(&text) };
                let end = text.get(..end).unwrap_or(&text).chars().count();
                let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(end));
                out.state.cursor.set_char_range(Some(range));
                out.state.store(ui.ctx(), out.response.id);
            }
            let name = text.trim();
            let known = |n: &str| self.is_shown(&place.join(n));
            let bad = names::check(name).err();
            let (note, color) = match bad {
                Some(BadName::Empty) => (String::new(), c.text_muted),
                Some(b) => (bad_name(b), c.danger),
                None if old.as_deref() != Some(name) && known(name) => {
                    (pick("There is already something with that name.", "Ya hay algo con ese nombre.").into(), c.danger)
                }
                None if !dir && old.as_ref().is_some_and(|o| ext(o) != ext(name)) => {
                    let note = pick(
                        "The extension changes: it may open with another application.",
                        "Cambia la extensión: quizá se abra con otra aplicación.",
                    );
                    (note.into(), c.text_muted)
                }
                None => (String::new(), c.text_muted),
            };
            ui.add_space(4.0);
            // Aunque esté vacío, para que la ventanita no brinque.
            ui.label(RichText::new(if note.is_empty() { " " } else { &note }).small().color(color));
            ui.add_space(8.0);
            let fits = bad.is_none();
            buttons(ui, |ui| {
                ui.add_enabled_ui(fits, |ui| accept = primary_button(ui, yes).clicked());
                cancel = ui.button(pick("Cancel", "Cancelar")).clicked();
            });
            accept |= fits && ui.input(|i| i.key_pressed(Key::Enter));
        });
        if accept {
            let name = text.trim().to_string();
            self.core.ops.run(match of {
                Naming::NewFolder(dir) => Op::NewFolder { dir, name },
                Naming::Rename { path, .. } => Op::Rename { path, name },
            });
            return None;
        }
        (!cancel && !r).then_some(Dialog::Name { of, text, fresh: false })
    }

    fn dropped_ui(&mut self, ctx: &Context, paths: Vec<PathBuf>, into: PathBuf) -> Option<Dialog> {
        let mut act = None;
        let closed = modal(ctx, "soltado", 400.0, |ui| {
            ui.heading(format!("{} «{}»?", pick("Copy to", "¿Copiar a"), folder_name(&into)));
            ui.add_space(6.0);
            ui.label(things(&paths));
            ui.add_space(12.0);
            buttons(ui, |ui| {
                if primary_button(ui, pick("Copy", "Copiar")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    act = Some(0);
                }
                if ui.button(pick("Move", "Mover")).clicked() {
                    act = Some(1);
                }
                if ui.button(pick("Cancel", "Cancelar")).clicked() {
                    act = Some(2);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if ui.link(pick("Add to the index", "Agregar al índice")).clicked() {
                        act = Some(3);
                    }
                });
            });
        });
        match act {
            Some(0) => self.core.ops.run(Op::Copy { paths, into }),
            Some(1) => self.core.ops.run(Op::Move { paths, into }),
            Some(3) => paths.iter().for_each(|d| self.add_folder(d)),
            Some(_) => {}
            None if closed => {}
            None => return Some(Dialog::Dropped { paths, into }),
        }
        None
    }
}

/// Una ventanita al centro; devuelve si se cerró con Escape o con un clic afuera.
pub(crate) fn modal(ctx: &Context, id: &str, width: f32, add: impl FnOnce(&mut Ui)) -> bool {
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(18.0).corner_radius(10.0);
    let r = egui::Modal::new(egui::Id::unique(id)).frame(frame).show(ctx, |ui| {
        ui.set_width(width);
        add(ui);
    });
    r.should_close()
}

/// Los botones de una ventanita, en un renglón y de derecha a izquierda.
pub(crate) fn buttons(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), add));
}

fn question_ui(ctx: &Context, q: Question, mut all: bool) -> Option<Dialog> {
    let mut choice = None;
    let closed = modal(ctx, "choque", 460.0, |ui| {
        let c = theme::colors(ui);
        let name = folder_name(&q.there.path);
        ui.heading(if q.can_merge() {
            pick("There is already a folder with that name", "Ya hay una carpeta con ese nombre")
        } else {
            pick("There is already something with that name", "Ya hay algo con ese nombre")
        });
        ui.add_space(4.0);
        ui.label(RichText::new(name).font(theme::semibold_font(ui.ctx(), theme::body_font(ui.ctx()).size)));
        ui.add_space(8.0);
        let newer = |a: &Side, b: &Side| !a.dir && !b.dir && a.mtime > b.mtime;
        let sides = [
            (pick("Already there", "Ya está ahí"), &q.there, newer(&q.there, &q.from)),
            (pick("Arriving", "Llega"), &q.from, newer(&q.from, &q.there)),
        ];
        egui::Grid::new("lados").num_columns(2).spacing(vec2(14.0, 6.0)).show(ui, |ui| {
            for (label, s, newer) in sides {
                ui.label(RichText::new(label).color(c.text_muted));
                let mut t = text::full_date(s.mtime);
                if !s.dir {
                    t = format!("{} · {t}", text::size(s.len));
                }
                if newer {
                    t = format!("{t} · {}", pick("newer", "más reciente"));
                }
                let place = if iurefiles_engine::mail::is_copy(&s.path) {
                    pick("Your mail", "Tu correo").to_string()
                } else {
                    s.path.parent().map(folder_name).unwrap_or_default()
                };
                ui.vertical(|ui| {
                    ui.label(t);
                    ui.label(RichText::new(place).small().color(c.text_muted));
                });
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        if q.more {
            ui.checkbox(&mut all, pick("Do the same with the others", "Hacer lo mismo con los demás"));
            ui.add_space(8.0);
        }
        buttons(ui, |ui| {
            let mut button = |ui: &mut Ui, main: bool, label: &str, tip: &str, d: Decision| {
                let r = if main { primary_button(ui, label) } else { ui.button(label) };
                if r.on_hover_text(tip).clicked() {
                    choice = Some(d);
                }
            };
            if q.can_merge() {
                let tip = pick("Puts everything in one folder", "Pone todo en una sola carpeta");
                button(ui, true, pick("Merge", "Juntar"), tip, Decision::Merge);
            }
            let tip = pick("The arriving one gets a number", "La que llega lleva un número");
            button(ui, !q.can_merge(), pick("Keep both", "Conservar ambos"), tip, Decision::KeepBoth);
            let tip = pick("The one already there goes to the trash", "Lo que está ahí se va a la papelera");
            button(ui, false, pick("Replace", "Reemplazar"), tip, Decision::Replace);
            button(
                ui,
                false,
                pick("Skip", "Omitir"),
                pick("Leaves both as they are", "Deja los dos como están"),
                Decision::Skip,
            );
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                button(ui, false, pick("Cancel", "Cancelar"), pick("Stops here", "Hasta aquí"), Decision::Cancel);
            });
        });
    });
    match choice {
        Some(d) => q.answer(d, all),
        None if closed => q.answer(Decision::Cancel, false),
        None => return Some(Dialog::Question { q, all }),
    }
    None
}

/// `true` para seguir a la vista.
fn failed_ui(ctx: &Context, all: &[(String, String)]) -> bool {
    let mut done = false;
    let closed = modal(ctx, "fallas", 460.0, |ui| {
        let c = theme::colors(ui);
        let n = text::count(all.len() as u64);
        ui.heading(format!("{n} {}", pick("could not be done", "no se pudieron")));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for (name, why) in all.iter().take(MAX_REASONS) {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                    icons::paint(ui.painter(), r, Icon::Warning, c.danger, c.danger);
                    ui.add(egui::Label::new(name).truncate());
                });
                ui.label(RichText::new(why).small().color(c.text_muted));
                ui.add_space(4.0);
            }
        });
        ui.add_space(8.0);
        buttons(ui, |ui| {
            done = primary_button(ui, pick("Close", "Cerrar")).clicked()
                || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        });
    });
    !done && !closed
}

fn ext(name: &str) -> &str {
    name.get(names::stem_len(name)..).unwrap_or_default()
}

/// «contrato.pdf» o «3 elementos».
fn things(paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("«{}»", folder_name(one)),
        all => items(all.len()),
    }
}

fn items(n: usize) -> String {
    let what = if n == 1 { pick("item", "elemento") } else { pick("items", "elementos") };
    format!("{} {what}", text::count(n as u64))
}

fn summary(r: &Report) -> Option<String> {
    if r.undoing {
        let what = match r.kind {
            Kind::NewFolder => pick("Undone: the new folder is gone", "Deshecho: se quitó la carpeta nueva"),
            Kind::Rename => pick("Undone: it has its old name", "Deshecho: tiene su nombre de antes"),
            Kind::Copy => pick("Undone: the copies are in the trash", "Deshecho: las copias están en la papelera"),
            Kind::Move => pick("Undone: everything is back in its place", "Deshecho: todo volvió a su lugar"),
            Kind::Trash => pick("Undone: brought back from the trash", "Deshecho: salió de la papelera"),
        };
        return Some(what.to_string());
    }
    let (what, one) = match r.made.as_slice() {
        [one] if r.done == 1 => (format!("«{}»", folder_name(one)), true),
        _ => (items(r.done), r.done == 1),
    };
    let verb = |one_en, one_es, all_en, all_es| if one { pick(one_en, one_es) } else { pick(all_en, all_es) };
    let into = || r.made.first().and_then(|p| p.parent()).map(|p| format!(" {} «{}»", pick("to", "a"), folder_name(p)));
    let into = || into().unwrap_or_default();
    Some(match r.kind {
        // Se ve en la lista.
        Kind::NewFolder => return None,
        Kind::Rename => format!("{} {what}", pick("Now it is called", "Ahora se llama")),
        Kind::Copy => format!("{} {what}{}", verb("Copied", "Se copió", "Copied", "Se copiaron"), into()),
        Kind::Move => format!("{} {what}{}", verb("Moved", "Se movió", "Moved", "Se movieron"), into()),
        Kind::Trash => {
            let what = match r.gone.as_slice() {
                [one] => format!("«{}»", folder_name(one)),
                all => items(all.len()),
            };
            format!("{} {what}", pick("In the trash:", "En la papelera:"))
        }
    })
}

fn bad_name(b: BadName) -> String {
    match b {
        BadName::Empty => pick("It needs a name.", "Le falta un nombre.").into(),
        BadName::Sign(c) if c.is_control() => {
            pick("It has invisible characters.", "Tiene caracteres invisibles.").into()
        }
        BadName::Sign(c) => format!("{} «{c}»", pick("A name cannot have", "Un nombre no puede llevar")),
        BadName::TooLong => pick("It is too long.", "Es demasiado largo.").into(),
        BadName::Reserved => pick("The system reserves that name.", "Ese nombre lo reserva el sistema.").into(),
        BadName::Ending => {
            pick("It cannot end with a dot or a space.", "No puede terminar en punto ni en espacio.").into()
        }
    }
}

/// Qué pasó, para quien no sabe de discos.
fn reason(e: &Error) -> String {
    use std::io::ErrorKind as K;
    let known = match e {
        Error::Exists => pick("There is already something with that name.", "Ya hay algo con ese nombre."),
        Error::Gone => pick("It is no longer there.", "Ya no está ahí."),
        Error::IntoItself => pick("A folder cannot go inside itself.", "Una carpeta no puede ir dentro de sí misma."),
        Error::Protected => pick("This one is not touched from IureFiles.", "Esto no se toca desde IureFiles."),
        Error::BadName(b) => return bad_name(*b),
        Error::Changed => {
            pick("It changed while it was being copied. Try again.", "Cambió mientras se copiaba. Vuelve a intentarlo.")
        }
        Error::Special => pick(
            "It is not a file or folder that can be copied.",
            "No es un archivo ni una carpeta que se pueda copiar.",
        ),
        Error::Left => pick(
            "It was copied, but the original could not be removed completely.",
            "Se copió, pero no se pudo quitar todo el original.",
        ),
        Error::NotEmpty => pick("It already has something inside; it stays.", "Ya tiene algo dentro; se queda."),
        Error::NoTrash(why) => {
            let what = pick(
                "It could not go to the trash and was not deleted.",
                "No se pudo enviar a la papelera y no se borró.",
            );
            return format!("{what} ({why})");
        }
        Error::Cancelled => pick("Cancelled", "Cancelado"),
        Error::Io(e) => match e.kind() {
            K::PermissionDenied => pick("You do not have permission.", "No tienes permiso."),
            K::StorageFull | K::QuotaExceeded => pick("The disk is full.", "El disco está lleno."),
            K::ReadOnlyFilesystem => pick("That disk is read only.", "Ese disco es de solo lectura."),
            _ => return e.to_string(),
        },
    };
    known.to_string()
}

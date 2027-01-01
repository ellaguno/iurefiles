//! Las reuniones de IureTranscribe: una lista con un renglón por reunión, y no un archivo por cada cosa
//! que dejó. Buscar ahí es buscar en lo que se dijo.

use std::time::{Duration, Instant};

use egui::{Align, Layout, RichText, Ui};
use iurefficient_ui::list::Column;
use iurefficient_ui::{EmptyState, Icon, Severity, icons, pick, theme};
use iurefiles_engine::meetings::{Homes, List, Meeting, Said};
use iurefiles_engine::{Command, Status};

use crate::app::Main;
use crate::commands::Cmd;
use crate::sidebar::side_row;
use crate::text;

/// Con la lista a la vista, cada cuánto se mira si hay algo nuevo.
const AGAIN: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Meet {
    /// Con las reuniones a la vista.
    pub on: bool,
    pub list: Option<List>,
    /// Lo último que se pidió, y cuándo.
    asked: Option<(String, Instant)>,
    /// Hay que rehacer la lista.
    pub changed: bool,
}

pub(crate) fn columns() -> Vec<Column> {
    vec![
        Column::new("", 30.0).fixed().not_sortable(),
        Column::new(pick("Meeting", "Reunión"), 300.0).grow().min_width(220.0).not_sortable(),
        Column::new(pick("Attendees", "Participantes"), 130.0).min_width(60.0).not_sortable(),
        Column::new(pick("Date", "Fecha"), 92.0).right().min_width(60.0).not_sortable(),
        Column::new(pick("Length", "Duración"), 76.0).right().min_width(50.0).not_sortable(),
    ]
}

/// Lo que hay de una reunión, para su segundo renglón.
pub(crate) fn has(m: &Meeting) -> String {
    let p = &m.parts;
    let all = [
        (p.minutes.is_some(), pick("Minutes", "Minuta")),
        (p.summary.is_some(), pick("Summary", "Resumen")),
        (!p.transcripts.is_empty(), pick("Transcript", "Transcripción")),
    ];
    let have: Vec<&str> = all.into_iter().filter(|(on, _)| *on).map(|(_, n)| n).collect();
    match (have.is_empty(), p.media.is_some()) {
        (true, _) => pick("Not transcribed yet", "Sin transcribir").into(),
        (false, true) => have.join(" · "),
        (false, false) => {
            format!("{} · {}", have.join(" · "), pick("the recording is gone", "ya no está la grabación"))
        }
    }
}

/// Dónde deja IureTranscribe sus cosas en este equipo.
pub fn transcribe() -> Option<Homes> {
    let base = directories::BaseDirs::new()?;
    let user = directories::UserDirs::new();
    let music = user.as_ref().and_then(|u| u.audio_dir()).unwrap_or(base.data_dir());
    Some(Homes::new(base.config_dir(), base.data_dir(), music))
}

impl Meet {
    /// Algo cambió en el disco: la lista se vuelve a leer.
    pub fn again(&mut self) {
        self.asked = None;
    }
}

impl Main {
    pub(crate) fn show_meetings(&mut self) {
        self.text.clear();
        (self.kind, self.label) = (None, None);
        self.go(None);
        self.meet.on = true;
        (self.meet.asked, self.meet.changed) = (None, true);
        self.focus_search = true;
    }

    pub(crate) fn receive_meetings(&mut self) {
        while let Ok(s) = self.core.meetings.said.try_recv() {
            match s {
                Said::Open(p, t) => self.preview.talk(&p, t),
                Said::List(l) => {
                    if self.meet.asked.as_ref().is_none_or(|(t, _)| *t == l.text) {
                        self.meet.list = Some(l);
                        self.meet.changed = true;
                    }
                }
            }
        }
    }

    /// Lo que se escribe busca en las reuniones. `false` si no son lo que se está viendo.
    pub(crate) fn search_meetings(&mut self, ctx: &egui::Context) -> bool {
        if !self.meet.on {
            return false;
        }
        let same = self.meet.asked.as_ref().filter(|(t, _)| *t == self.text);
        let due = same.is_none_or(|(_, at)| at.elapsed() >= AGAIN && ctx.input(|i| i.focused));
        if due {
            let again = same.is_some() || self.meet.asked.is_none();
            self.core.meetings.list(&self.text, again);
            self.meet.asked = Some((self.text.clone(), Instant::now()));
        }
        ctx.request_repaint_after(AGAIN);
        if std::mem::take(&mut self.meet.changed)
            && let Some(l) = &self.meet.list
        {
            let (text, all) = (l.text.clone(), l.meetings.clone());
            self.found_meetings(text, all);
        }
        true
    }

    /// Lo de otra aplicación que se puede ver aquí.
    pub(crate) fn apps_section(&mut self, ui: &mut Ui) {
        let talks = self.meet.list.as_ref().filter(|l| l.installed || l.total > 0).map(|l| l.total as u64);
        let mail = self.mail.now.installed || self.mail.now.on().next().is_some();
        if (talks.is_none() && !mail) || !self.section(ui, "apps", pick("From your apps", "De tus apps")) {
            return;
        }
        if let Some(n) = talks {
            let icon = |p: &_, r, i, a| icons::paint(p, r, Icon::Comment, i, a);
            let r = side_row(ui, icon, pick("Meetings", "Reuniones"), n, self.meet.on);
            let tip = pick(
                "Recordings, transcripts, summaries and minutes from IureTranscribe",
                "Grabaciones, transcripciones, resúmenes y minutas de IureTranscribe",
            );
            if r.on_hover_text(tip).clicked() {
                self.run(&ui.ctx().clone(), Cmd::Meetings);
            }
        }
        if mail {
            self.mail_rows(ui);
        }
    }

    /// Lo que va en lugar de la ruta.
    pub(crate) fn meetings_bar(&mut self, ui: &mut Ui, status: &Status) {
        let Some(l) = &self.meet.list else { return };
        let c = crate::pane::colors(ui);
        let out: Vec<_> = l.folders.iter().filter(|d| !self.is_indexed(d, status)).cloned().collect();
        let mut add = false;
        let margin = egui::Margin { left: 12, right: 8, top: 5, bottom: 5 };
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(theme::density(ui.ctx()).control_height());
                ui.label(RichText::new(pick("Meetings", "Reuniones")).color(c.text));
                ui.label(RichText::new(pick("from IureTranscribe", "de IureTranscribe")).small().color(c.text_muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !out.is_empty() && status.ready {
                        let dirs: Vec<String> = out.iter().map(|d| d.display().to_string()).collect();
                        let tip = format!(
                            "{}\n{}",
                            pick(
                                "Adds its folder to your index, so any search also finds what was said:",
                                "Agrega su carpeta a tu índice, para que cualquier búsqueda encuentre también lo que se dijo:",
                            ),
                            dirs.join("\n")
                        );
                        let label = pick("Include in every search", "Incluir en todas las búsquedas");
                        add = ui.button(label).on_hover_text(tip).clicked();
                    }
                });
            });
        });
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, c.separator));
        ui.add_space(1.0);
        if add {
            for d in &out {
                if let Ok(p) = self.core.engine.check(d) {
                    self.core.engine.send(Command::Add(p));
                }
            }
            let msg = pick("Reading what was said in your meetings…", "Leyendo lo que se dijo en tus reuniones…");
            self.toasts.push(Severity::Success, msg, None, 4.0);
        }
    }

    /// Si no hay nada que enseñar, por qué. `false` si hay una lista.
    pub(crate) fn meetings_empty(&mut self, ui: &mut Ui) -> bool {
        if !self.meet.on {
            return false;
        }
        let Some(l) = &self.meet.list else {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.add(egui::Spinner::new());
            });
            return true;
        };
        if !l.meetings.is_empty() {
            return false;
        }
        if l.total > 0 {
            let body = pick(
                "Nobody said it, and it is not in a title, attendee, summary or minutes.",
                "Nadie lo dijo, ni está en un título, participante, resumen o minuta.",
            );
            let clear = EmptyState::new(Icon::Search, pick("Nothing found", "No se encontró nada"))
                .body(body)
                .action(pick("Clear the search", "Quitar la búsqueda"))
                .show(ui);
            if clear {
                self.text.clear();
            }
            return true;
        }
        let body = if l.installed {
            pick(
                "What you record or transcribe with IureTranscribe will show up here.",
                "Aquí aparecerá lo que grabes o transcribas con IureTranscribe.",
            )
        } else {
            pick(
                "IureTranscribe records and transcribes meetings on your own computer. With it installed, they show up here.",
                "IureTranscribe graba y transcribe reuniones en tu propio equipo. Con él instalado, aparecen aquí.",
            )
        };
        EmptyState::new(Icon::Comment, pick("No meetings yet", "Todavía no hay reuniones")).body(body).show(ui);
        true
    }

    /// Una reunión son varios archivos: sus nombres van juntos.
    pub(crate) fn meeting_name_note(&mut self) {
        let msg = pick(
            "Rename it in IureTranscribe, which changes all of its files together.",
            "Cámbiale el nombre en IureTranscribe, que cambia todos sus archivos juntos.",
        );
        self.toasts.push(Severity::Info, msg, None, 5.0);
    }

    /// Cuántas hay, para la barra de abajo.
    pub(crate) fn meetings_count(n: usize) -> String {
        format!(
            "{} {}",
            text::count(n as u64),
            if n == 1 { pick("meeting", "reunión") } else { pick("meetings", "reuniones") }
        )
    }
}

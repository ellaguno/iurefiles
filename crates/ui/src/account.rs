//! El catálogo de Iurefficient: las cuentas en los ajustes y el inicio de sesión.

use egui::{Context, Key, RichText, TextEdit, Ui, vec2};
use iurefficient_ui::{Lang, Severity, lang, pick, primary_button, section_label, theme};
use iurefiles_catalog::{Known, Order, Phase, Sign};
use iurefiles_model::LabelKind;

use crate::app::Main;
use crate::commands::Cmd;
use crate::work::{Dialog, buttons, modal};
use crate::{desktop, text};

/// Lo que se escribe para entrar.
#[derive(Default)]
pub(crate) struct SignIn {
    domain: String,
    email: String,
    password: String,
    code: String,
    fresh: bool,
}

fn kinds(all: &[LabelKind]) -> String {
    let name = |k: &LabelKind| match k {
        LabelKind::Cliente => pick("clients", "clientes"),
        LabelKind::Proyecto => pick("projects", "proyectos"),
        LabelKind::Contacto => pick("contacts", "contactos"),
        LabelKind::Etiqueta => pick("tags", "etiquetas"),
    };
    all.iter().map(name).collect::<Vec<_>>().join(", ")
}

impl Main {
    pub(crate) fn has_catalog(&self) -> bool {
        self.core.catalog.is_some()
    }

    pub(crate) fn ask_sign_in(&mut self, known: Option<&Known>) {
        let Some(c) = &self.core.catalog else { return };
        c.spanish(lang::lang() == Lang::Es);
        c.send(Order::Leave);
        let (domain, email) = known.map(|k| (k.domain.clone(), k.email.clone())).unwrap_or_default();
        self.dialog = Some(Dialog::SignIn(SignIn { domain, email, fresh: true, ..SignIn::default() }));
    }

    /// La sección de los ajustes.
    pub(crate) fn accounts(&mut self, ui: &mut Ui) {
        let Some(catalog) = &self.core.catalog else { return };
        let (c, state) = (theme::colors(ui), catalog.state());
        let muted = |t: &str| RichText::new(t).small().color(c.text_muted);
        ui.add_space(16.0);
        let title = section_label(ui, "Iurefficient");
        if std::mem::take(&mut self.to_accounts) {
            title.scroll_to_me(Some(egui::Align::TOP));
        }
        ui.label(pick(
            "Brings your clients, contacts and projects, so IureFiles can tell whose each file is. Nothing about your files is sent.",
            "Trae tus clientes, contactos y proyectos, para que IureFiles reconozca de quién es cada archivo. De tus archivos no se envía nada.",
        ));
        ui.add_space(4.0);
        let mut sign = None;
        for a in &state.accounts {
            let mut on = a.on;
            ui.horizontal_wrapped(|ui| {
                if ui.checkbox(&mut on, &a.name).changed() {
                    let (domain, email) = (a.domain.clone(), a.email.clone());
                    catalog.send(Order::Turn { domain, email, on });
                }
                ui.label(muted(&a.email));
            });
            if !a.on && !matches!(a.phase, Phase::Failed(_)) {
                continue;
            }
            ui.horizontal_wrapped(|ui| {
                ui.add_space(24.0);
                let warn = |t: &str| RichText::new(t).small().color(c.warning);
                match &a.phase {
                    Phase::Working => {
                        ui.add(egui::Spinner::new().size(12.0));
                        ui.label(muted(pick("Bringing your catalogue…", "Trayendo tu catálogo…")));
                    }
                    Phase::SignIn => {
                        ui.label(warn(pick("You have to sign in.", "Hay que iniciar sesión.")));
                        if ui.small_button(pick("Sign in…", "Iniciar sesión…")).clicked() {
                            sign = Some(Some(a.clone()));
                        }
                    }
                    Phase::Terms => {
                        let t = "Iurefficient has new terms to accept on its page.";
                        ui.label(warn(pick(t, "Iurefficient tiene términos nuevos que aceptar en su página.")));
                        if ui.small_button(pick("Open", "Abrir")).clicked() {
                            let _ = desktop::open_link(&format!("https://{}/", a.domain));
                        }
                    }
                    Phase::Offline => {
                        let t = "It did not answer. It will be tried again by itself.";
                        ui.label(warn(pick(t, "No contestó. Se vuelve a intentar solo.")));
                    }
                    Phase::Failed(e) => {
                        ui.label(warn(e));
                    }
                    Phase::Idle => {
                        let mine = |k| {
                            let all = self.shelf.sorted.iter().filter(move |(x, _)| *x == k).flat_map(|(_, v)| v);
                            all.filter(|l| l.remote.as_ref().is_some_and(|r| r.instance == a.domain)).count() as u64
                        };
                        let n = [LabelKind::Cliente, LabelKind::Contacto, LabelKind::Proyecto]
                            .map(|k| format!("{} {}", text::count(mine(k)), kinds(&[k])));
                        let at = a.at.map(|t| format!(" · {}", text::full_date(t))).unwrap_or_default();
                        ui.label(muted(&format!("{}{at}", n.join(", "))));
                    }
                }
            });
            if a.on && !a.denied.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(24.0);
                    let t = pick("This account has no permission to see:", "Esta cuenta no tiene permiso para ver:");
                    ui.label(muted(&format!("{t} {}", kinds(&a.denied))));
                });
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let busy = state.accounts.iter().any(|a| a.phase == Phase::Working);
            if state.accounts.iter().any(|a| a.on) {
                let b = ui.add_enabled(!busy, egui::Button::new(pick("Update now", "Actualizar ahora")));
                if b.on_hover_text(pick("It also does it every hour", "También lo hace cada hora")).clicked() {
                    catalog.send(Order::Now);
                }
            }
            let none = state.accounts.is_empty();
            let add = if none {
                pick("Sign in…", "Iniciar sesión…")
            } else {
                pick("Another account…", "Otra cuenta…")
            };
            if ui.button(add).clicked() {
                sign = Some(None);
            }
        });
        if let Some(known) = sign {
            self.ask_sign_in(known.as_ref());
        }
    }

    pub(crate) fn sign_in_ui(&mut self, ctx: &Context, mut s: SignIn) -> Option<Dialog> {
        let catalog = self.core.catalog.as_ref()?;
        let sign = catalog.state().sign;
        if sign == Sign::Done {
            catalog.send(Order::Leave);
            let msg = pick("Connected. Bringing your catalogue…", "Conectado. Trayendo tu catálogo…");
            self.toasts.push(Severity::Success, msg, None, 5.0);
            return None;
        }
        let (mut go, mut cancel) = (false, false);
        let busy = sign == Sign::Working;
        let code = matches!(sign, Sign::Code(_));
        let closed = modal(ctx, "entrar", 400.0, |ui| {
            let c = theme::colors(ui);
            ui.heading(pick("Sign in to Iurefficient", "Iniciar sesión en Iurefficient"));
            ui.add_space(8.0);
            let mut field = |ui: &mut Ui, name: &str, hint: &str, value: &mut String, secret: bool, first: bool| {
                ui.label(RichText::new(name).color(c.text_muted));
                let edit = TextEdit::singleline(value).hint_text(hint).password(secret).desired_width(260.0);
                let r = ui.add_enabled(!busy, edit);
                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
                if first && std::mem::take(&mut s.fresh) {
                    r.request_focus();
                }
                ui.end_row();
            };
            egui::Grid::new("entrar").num_columns(2).spacing(vec2(14.0, 10.0)).show(ui, |ui| {
                if code {
                    let name = pick("Code", "Código");
                    let hint = pick("From your authenticator app", "El de tu app de verificación");
                    field(ui, name, hint, &mut s.code, false, true);
                    return;
                }
                let known = !s.domain.is_empty() && !s.email.is_empty();
                let at = pick("Address", "Dirección");
                field(ui, at, "despacho.iurefficient.com", &mut s.domain, false, !known);
                field(ui, pick("Email", "Correo"), "", &mut s.email, false, false);
                field(ui, pick("Password", "Contraseña"), "", &mut s.password, true, known);
            });
            ui.add_space(6.0);
            let note = match &sign {
                Sign::Wrong(e) | Sign::Code(Some(e)) => RichText::new(e).color(c.danger),
                _ => RichText::new(pick(
                    "Your password is not stored. The session goes to the system keyring, shared with your other Iurefficient apps.",
                    "Tu contraseña no se guarda. La sesión queda en el llavero del sistema, compartida con tus otras apps de Iurefficient.",
                ))
                .color(c.text_muted),
            };
            ui.label(note.small());
            ui.add_space(12.0);
            let filled = |t: &String| !t.trim().is_empty();
            let fits = !busy
                && if code { filled(&s.code) } else { [&s.domain, &s.email, &s.password].into_iter().all(filled) };
            buttons(ui, |ui| {
                ui.add_enabled_ui(fits, |ui| {
                    go = primary_button(ui, pick("Sign in", "Entrar")).clicked();
                });
                cancel = ui.button(pick("Cancel", "Cancelar")).clicked();
                if busy {
                    ui.add(egui::Spinner::new().size(16.0));
                }
            });
            go |= fits && ui.input(|i| i.key_pressed(Key::Enter));
        });
        if cancel || closed {
            catalog.send(Order::Leave);
            return None;
        }
        if go && code {
            catalog.send(Order::Code(std::mem::take(&mut s.code)));
            s.fresh = true;
        } else if go {
            let (domain, email) = (s.domain.trim().to_string(), s.email.trim().to_string());
            catalog.send(Order::Login { domain, email, password: std::mem::take(&mut s.password) });
            s.fresh = true;
        }
        Some(Dialog::SignIn(s))
    }

    /// Abre los ajustes en las cuentas.
    pub(crate) fn show_accounts(&mut self, ctx: &Context) {
        if self.has_catalog() {
            self.to_accounts = true;
            self.run(ctx, Cmd::Settings);
        }
    }
}

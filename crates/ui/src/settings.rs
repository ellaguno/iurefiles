//! Ajustes: carpetas, exclusiones, lectura, aspecto y privacidad.

use std::path::{Path, PathBuf};

use egui::{RichText, Ui};
use iurefficient_ui::{Density, Icon, ThemeMode, icons, pick, primary_button, section_label, theme};
use iurefiles_engine::{Command, Config, Status};

use crate::app::{Confirm, Main, folder_name};
use crate::{desktop, text};

/// Las carpetas donde la gente guarda sus documentos, sin las que ya están.
pub fn suggested(have: &[PathBuf]) -> Vec<PathBuf> {
    let Some(d) = directories::UserDirs::new() else { return Vec::new() };
    [d.document_dir(), d.desktop_dir(), d.download_dir()]
        .into_iter()
        .flatten()
        .filter(|p| {
            // La carpeta agregada se guarda sin enlaces simbólicos.
            let real = std::fs::canonicalize(p).map(iurefiles_engine::clean).unwrap_or_default();
            p.is_dir() && !have.iter().any(|h| real.starts_with(h))
        })
        .map(Path::to_path_buf)
        .collect()
}

#[derive(Default)]
pub struct SettingsPage {
    exclude: String,
    typed: String,
    errors: Vec<String>,
}

impl SettingsPage {
    pub fn new(c: &Config) -> Self {
        Self { exclude: c.exclude.join("\n"), ..Self::default() }
    }

    /// Devuelve `true` si el usuario cerró los ajustes.
    pub fn show(&mut self, ui: &mut Ui, m: &mut Main, status: &Status) -> bool {
        let mut close = false;
        ui.horizontal(|ui| {
            close = icons::icon_button(ui, Icon::ChevronLeft, pick("Back to search", "Volver a la búsqueda"), true)
                .clicked();
            ui.heading(pick("Settings", "Ajustes"));
        });
        close |= ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(640.0));
            let config = m.core.engine.config();
            self.folders(ui, m, status, &config);
            self.exclusions(ui, m, &config);
            ui.add_space(16.0);
            section_label(ui, pick("Reading", "Lectura"));
            let mut spare = config.spare_battery;
            let label = pick("Pause reading while on battery", "Pausar la lectura al usar batería");
            if ui.checkbox(&mut spare, label).changed() {
                m.core.engine.send(Command::SpareBattery(spare));
            }
            look(ui, m);
            privacy(ui, m);
        });
        close
    }

    fn folders(&mut self, ui: &mut Ui, m: &mut Main, status: &Status, config: &Config) {
        let c = theme::colors(ui);
        section_label(ui, pick("Folders", "Carpetas"));
        for s in &status.sources {
            ui.horizontal(|ui| {
                if ui
                    .button(pick("Forget", "Olvidar"))
                    .on_hover_text(pick(
                        "Deletes it from the index, not from disk",
                        "La borra del índice, no del disco",
                    ))
                    .clicked()
                {
                    m.confirm = Some(Confirm::Forget(s.path.clone()));
                }
                ui.label(folder_name(&s.path));
                ui.label(
                    RichText::new(format!(
                        "{} · {}",
                        text::files(s.files),
                        text::short_path(&s.path.to_string_lossy())
                    ))
                    .small()
                    .color(c.text_muted),
                );
            });
            if let Some(n) = text::source_note(s) {
                ui.label(RichText::new(n).small().color(c.warning));
            }
        }
        for d in suggested(&config.sources) {
            if ui.button(format!("{} {}", pick("Add", "Agregar"), folder_name(&d))).clicked() {
                m.add_folder(&d);
            }
        }
        ui.horizontal(|ui| {
            let hint = pick("Path of a folder", "Ruta de una carpeta");
            let r = ui.add(egui::TextEdit::singleline(&mut self.typed).hint_text(hint).desired_width(300.0));
            named(&r, hint);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let go = ui.button(pick("Add", "Agregar")).clicked() || enter;
            if go && !self.typed.trim().is_empty() {
                m.add_folder(Path::new(self.typed.trim()));
                self.typed.clear();
            }
            if ui.button(pick("Choose…", "Elegir…")).clicked() {
                m.pick_folder(&ui.ctx().clone());
            }
        });
    }

    fn exclusions(&mut self, ui: &mut Ui, m: &mut Main, config: &Config) {
        let c = theme::colors(ui);
        ui.add_space(16.0);
        section_label(ui, pick("Never index", "Nunca indexar"));
        ui.label(
            RichText::new(pick(
                "One per line, as in .gitignore: Private/ or *.bak. Hidden files, system folders and private keys are always left out.",
                "Uno por renglón, como en .gitignore: Privado/ o *.bak. Los archivos ocultos, las carpetas del sistema y las llaves privadas siempre quedan fuera.",
            ))
            .small()
            .color(c.text_muted),
        );
        let edit = egui::TextEdit::multiline(&mut self.exclude).desired_rows(3).desired_width(420.0).code_editor();
        named(&ui.add(edit), pick("Never index", "Nunca indexar"));
        let lines: Vec<String> =
            self.exclude.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
        for e in &self.errors {
            ui.label(RichText::new(e).small().color(c.danger));
        }
        let changed = lines != config.exclude;
        if changed && primary_button(ui, pick("Apply", "Aplicar")).clicked() {
            self.errors = lines.iter().filter_map(|l| iurefiles_scan::check_exclude(l).err()).collect();
            if self.errors.is_empty() {
                m.core.engine.send(Command::Exclude(lines));
            }
        }
    }
}

/// Nombre de un campo para el lector de pantalla.
fn named(r: &egui::Response, name: &str) {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
}

fn look(ui: &mut Ui, m: &mut Main) {
    ui.add_space(16.0);
    section_label(ui, pick("Appearance", "Aspecto"));
    let mut choice = |label: &str, value: &mut String, options: &[(&str, &str)]| {
        ui.horizontal(|ui| {
            ui.label(label);
            for (key, name) in options {
                ui.selectable_value(value, (*key).to_string(), *name);
            }
        });
    };
    choice(
        pick("Theme", "Tema"),
        &mut m.prefs.theme,
        &[
            (ThemeMode::System.key(), pick("System", "Del sistema")),
            (ThemeMode::Light.key(), pick("Light", "Claro")),
            (ThemeMode::Dark.key(), pick("Dark", "Oscuro")),
        ],
    );
    choice(
        pick("Density", "Densidad"),
        &mut m.prefs.density,
        &[
            (Density::Dense.key(), pick("Dense", "Densa")),
            (Density::Compact.key(), pick("Compact", "Compacta")),
            (Density::Comfortable.key(), pick("Comfortable", "Cómoda")),
        ],
    );
    choice(
        pick("Language", "Idioma"),
        &mut m.prefs.lang,
        &[("", pick("System", "Del sistema")), ("es", "Español"), ("en", "English")],
    );
}

fn privacy(ui: &mut Ui, m: &mut Main) {
    let c = theme::colors(ui);
    ui.add_space(16.0);
    section_label(ui, pick("Privacy", "Privacidad"));
    ui.label(pick(
        "The index is stored encrypted, with its key in the system keyring. IureFiles does not connect to the internet.",
        "El índice se guarda cifrado, con su llave en el llavero del sistema. IureFiles no se conecta a internet.",
    ));
    ui.horizontal(|ui| {
        ui.label(RichText::new(text::short_path(&m.index_dir.to_string_lossy())).small().color(c.text_muted));
        if icons::icon_button(ui, Icon::Folder, pick("Show folder", "Mostrar carpeta"), true).clicked() {
            let _ = desktop::open(&m.index_dir);
        }
    });
    ui.add_space(6.0);
    let label = RichText::new(pick("Delete the whole index…", "Borrar todo el índice…")).color(c.danger);
    if ui.button(label).clicked() {
        m.confirm = Some(Confirm::Wipe);
    }
}

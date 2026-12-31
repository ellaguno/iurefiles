//! Los permisos de los asistentes de IA, en los ajustes.

use egui::{RichText, Ui};
use iurefficient_ui::{Severity, pick, section_label, theme};
use iurefiles_engine::{Assistants, Config};
use iurefiles_store::org::LogEntry;

use crate::app::{Main, folder_name};
use crate::text;

#[derive(Default)]
pub struct Panel {
    /// Lo consultado, mientras se tiene abierto.
    log: Option<Vec<LogEntry>>,
}

/// Lo que se pega en la configuración del asistente.
fn snippet() -> String {
    // Dentro de un AppImage, el programa está en una carpeta temporal que cambia cada vez.
    let app = std::env::var("APPIMAGE").ok().filter(|_| cfg!(target_os = "linux"));
    let exe = || std::env::current_exe().map(|p| p.to_string_lossy().into_owned());
    let program = app.or_else(|| exe().ok()).unwrap_or_else(|| "iurefiles".into());
    let v = serde_json::json!({"mcpServers": {"iurefiles": {"command": program, "args": ["--mcp"]}}});
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

impl Panel {
    pub fn show(&mut self, ui: &mut Ui, m: &mut Main, config: &Config) {
        let c = theme::colors(ui);
        let muted = |t: &str| RichText::new(t).small().color(c.text_muted);
        ui.add_space(16.0);
        section_label(ui, pick("AI assistants", "Asistentes de IA"));
        let mut now = config.assistants.clone();
        ui.checkbox(
            &mut now.on,
            pick(
                "Let an assistant on this computer search and read my files (MCP)",
                "Dejar que un asistente de este equipo busque y lea mis archivos (MCP)",
            ),
        );
        ui.label(muted(pick(
            "It can only read, never change anything, and only in the folders you check here. If the assistant works in the cloud, what it reads leaves this computer.",
            "Solo puede leer, nunca cambiar nada, y solo en las carpetas que marques aquí. Si el asistente trabaja en la nube, lo que lea sale de este equipo.",
        )));
        if now.on {
            ui.add_space(4.0);
            for f in &config.sources {
                let mut on = now.folders.contains(f);
                let r = ui.checkbox(&mut on, folder_name(f)).on_hover_text(f.display().to_string());
                if r.changed() {
                    now.folders.retain(|x| x != f);
                    if on {
                        now.folders.push(f.clone());
                    }
                }
            }
            if now.folders.is_empty() {
                let none = pick("No folder yet: it sees nothing.", "Todavía ninguna carpeta: no ve nada.");
                ui.label(RichText::new(none).small().color(c.warning));
            }
            if let Some(e) = &m.core.bridge_error {
                let t = pick("It only works with this window closed:", "Solo funciona con esta ventana cerrada:");
                ui.label(RichText::new(format!("{t} {e}")).small().color(c.warning));
            }
            ui.add_space(6.0);
            ui.collapsing(pick("How to connect it", "Cómo conectarlo"), |ui| {
                ui.label(muted(pick(
                    "Paste this in the MCP configuration of your assistant:",
                    "Pega esto en la configuración MCP de tu asistente:",
                )));
                let mut s = snippet();
                ui.add(egui::TextEdit::multiline(&mut s).code_editor().desired_rows(8).desired_width(460.0));
                if ui.button(pick("Copy", "Copiar")).clicked() {
                    ui.ctx().copy_text(snippet());
                    m.toasts.push(Severity::Success, pick("Copied", "Copiado"), None, 2.0);
                }
            });
        }
        let r = ui.collapsing(pick("What they have looked up", "Lo que han consultado"), |ui| self.log_ui(ui, m));
        if r.fully_closed() {
            self.log = None;
        }
        if now != config.assistants {
            m.allow(now);
        }
    }

    fn log_ui(&mut self, ui: &mut Ui, m: &Main) {
        let c = theme::colors(ui);
        let org = m.core.store.org();
        // Son pocos y ya están en memoria del sistema: leerlos es inmediato.
        let log = self.log.get_or_insert_with(|| org.log_entries().unwrap_or_default());
        if log.is_empty() {
            ui.label(RichText::new(pick("Nothing yet.", "Todavía nada.")).color(c.text_muted));
            return;
        }
        let mut clear = false;
        ui.horizontal(|ui| {
            if ui.small_button(pick("Refresh", "Actualizar")).clicked() {
                *log = org.log_entries().unwrap_or_default();
            }
            clear = ui.small_button(pick("Clear", "Borrar")).clicked();
        });
        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            egui::Grid::new("consultas").num_columns(3).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                for e in log.iter() {
                    ui.label(RichText::new(text::full_date(e.at)).small().color(c.text_muted));
                    ui.label(match e.tool.as_str() {
                        "buscar_archivos" => pick("Searched", "Buscó"),
                        "leer_archivo" => pick("Read", "Leyó"),
                        _ => pick("Index state", "Estado del índice"),
                    });
                    ui.label(text::shortened(&e.what, 60));
                    ui.end_row();
                }
            });
        });
        if clear {
            let _ = org.clear_log();
            log.clear();
        }
    }
}

impl Main {
    fn allow(&mut self, a: Assistants) {
        self.core.engine.allow(a);
        self.core.sync_bridge();
    }
}

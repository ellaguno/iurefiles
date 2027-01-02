//! Lo que se ve desde IureDesk: el permiso, y lo que pide mostrar en esta ventana.

use egui::{Context, RichText, Ui, ViewportCommand};
use iurefficient_ui::{pick, theme};
use iurefiles_engine::{Config, Status};
use iurefiles_mcp::Show;

use crate::app::Main;
use crate::commands::Cmd;

impl Main {
    pub(crate) fn desk_permission(&mut self, ui: &mut Ui, config: &Config) {
        let mut on = config.desk;
        let r = ui.checkbox(
            &mut on,
            pick(
                "Show the files I have linked next to each email in IureDesk",
                "Mostrar en IureDesk, junto a cada correo, los archivos que ya ligué",
            ),
        );
        if std::mem::take(&mut self.to_desk) {
            r.scroll_to_me(Some(egui::Align::Center));
            r.request_focus();
        }
        if r.changed() {
            self.core.engine.allow_desk(on);
            self.core.sync_bridge();
        }
        let muted = |t: &str| RichText::new(t).small().color(theme::colors(ui).text_muted);
        let t = muted(pick(
            "Only those of the person who wrote, and only inside this computer.",
            "Solo los de la persona que escribe, y solo dentro de este equipo.",
        ));
        ui.label(t);
        if on && let Some(e) = &self.core.bridge_error {
            ui.label(RichText::new(e).small().color(theme::colors(ui).warning));
        }
    }

    /// Lo que pidió ver IureDesk, con la ventana al frente si el sistema lo permite.
    pub(crate) fn receive_desk(&mut self, ctx: &Context, status: &Status) {
        let Some(s) = self.core.shows.try_iter().last() else { return };
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        // A medio diálogo no se cambia lo que hay detrás.
        if self.confirm.is_some() || self.dialog.is_some() {
            return;
        }
        match s {
            Show::Label(id) => {
                self.run(ctx, Cmd::ClearFilters);
                self.label = None;
                self.toggle_label(id, status);
            }
            Show::Permission => {
                self.to_desk = true;
                if !self.in_settings() {
                    self.run(ctx, Cmd::Settings);
                }
            }
        }
    }
}

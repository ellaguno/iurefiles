//! Lo que filtra la búsqueda, a la vista: un filtro olvidado no debe esconder lo que se busca.

use egui::{Atom, Button, IdSalt, RichText, Ui, vec2};
use iurefficient_ui::{Icon, icons, pick, theme};

use crate::app::Main;
use crate::{kinds, text};

impl Main {
    /// Encima de los resultados, si algo filtra. `more`: los que hay además sin filtros.
    pub(crate) fn filters(&mut self, ui: &mut Ui, more: usize) {
        let what = self.understood_label();
        if self.kind.is_none() && what.is_none() && more == 0 {
            return;
        }
        let c = crate::pane::colors(ui);
        let mut clear = false;
        egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                if let Some(k) = self.kind {
                    let (icon, close) = (IdSalt::new("tipo"), IdSalt::new("quitar"));
                    let side = vec2(14.0, 14.0);
                    let name = text::kind_label(k);
                    let out = Button::new((Atom::custom(icon, side), name, Atom::custom(close, vec2(10.0, 10.0))))
                        .corner_radius(12.0)
                        .selected(true)
                        .atom_ui(ui);
                    if let Some(r) = out.rect(icon) {
                        kinds::paint(ui.painter(), r, k, c.text, c.accent);
                    }
                    if let Some(r) = out.rect(close) {
                        icons::paint(ui.painter(), r, Icon::Close, c.text, c.text);
                    }
                    let tip = format!("{} {name}", pick("Remove the filter:", "Quitar el filtro:"));
                    out.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
                    clear = out.response.on_hover_text(&tip).clicked();
                }
                if let Some(w) = &what {
                    ui.label(RichText::new(w).font(theme::small_font(ui.ctx())).color(c.text_muted));
                }
                if more > 0 {
                    let label =
                        format!("{} {}", text::count(more as u64), pick("more without filters", "más sin filtros"));
                    if ui.link(label).clicked() {
                        self.search_everywhere();
                    }
                }
            });
        });
        if clear {
            self.kind = None;
        }
    }

    /// Conserva lo que se escribió y quita lo demás.
    pub(crate) fn search_everywhere(&mut self) {
        (self.kind, self.label) = (None, None);
        if self.under.is_some() {
            self.go(None);
        }
    }

    /// Cómo se entendió la búsqueda, si nombra tipos: «Archivos .mid, .midi».
    fn understood_label(&mut self) -> Option<String> {
        if self.understood.0 != self.text {
            self.understood = (self.text.clone(), iurefiles_store::understood(&self.text));
        }
        let u = &self.understood.1;
        let mut all: Vec<String> = u.kinds.iter().map(|k| text::kind_label(*k).to_string()).collect();
        all.extend(u.exts.iter().map(|e| format!(".{e}")));
        (!all.is_empty()).then(|| format!("{} {}", pick("Only:", "Solo:"), all.join(", ")))
    }
}

//! La ruta de la carpeta actual, con sus botones de atrás, adelante y subir.

use std::path::{Path, PathBuf};

use egui::{Align, Layout, RichText, Ui};
use iurefficient_ui::{Icon, icons, pick, theme};

use crate::app::{Main, folder_name};
use crate::commands::Cmd;
use crate::kinds;

const GAP: f32 = 18.0;

impl Main {
    pub(crate) fn path_bar(&mut self, ui: &mut Ui, indexed: bool) {
        let c = crate::pane::colors(ui);
        let mut run = None;
        let mut go: Option<Option<PathBuf>> = None;
        let margin = egui::Margin { left: 8, right: 8, top: 5, bottom: 5 };
        egui::Frame::new().inner_margin(margin).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let steps =
                    [(Cmd::Back, !self.back.is_empty()), (Cmd::Forward, !self.fwd.is_empty()), (Cmd::Up, self.can_go_up())];
                for (cmd, on) in steps {
                    if icons::icon_button(ui, cmd.icon(), &cmd.tip(ui.ctx()), on).clicked() {
                        run = Some(cmd);
                    }
                }
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.under.is_some() && kinds::cmd_button(ui, Cmd::NewFolder).clicked() {
                        run = Some(Cmd::NewFolder);
                    }
                    if let Some(l) = self.label.and_then(|l| self.shelf.now.labels.get(&l)) {
                        let tip = pick("Remove this filter", "Quitar este filtro");
                        if crate::organize::chip(ui, l, true).on_hover_text(tip).clicked() {
                            self.label = None;
                        }
                    }
                    if self.under.is_some() && !indexed {
                        let tip = pick(
                            "This folder is not in your index: only names are searched here. Add it to search inside files.",
                            "Esta carpeta no está en tu índice: aquí solo se buscan nombres. Agrégala para buscar dentro de los archivos.",
                        );
                        if ui.small_button(pick("Index it", "Indexarla")).on_hover_text(tip).clicked() {
                            run = Some(Cmd::IndexHere);
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let Some(under) = self.under.clone() else {
                            ui.label(RichText::new(pick("All indexed folders", "Todas las carpetas indexadas")).color(c.text_muted));
                            return;
                        };
                        let all = crumbs(&under, self.known.root_of(&under));
                        // Los del final son los que importan; los que no caben van en un menú.
                        let font = theme::body_font(ui.ctx());
                        let width = |s: &str| ui.painter().layout_no_wrap(s.into(), font.clone(), c.text).size().x + GAP + 8.0;
                        let (mut room, mut first) = (ui.available_width() - 30.0, all.len());
                        for (i, (_, name)) in all.iter().enumerate().rev() {
                            room -= width(name);
                            if room < 0.0 && first < all.len() {
                                break;
                            }
                            first = i;
                        }
                        let (hidden, shown) = all.split_at(first);
                        if !hidden.is_empty() {
                            ui.menu_button("…", |ui| {
                                for (p, name) in hidden {
                                    if icons::menu_item(ui, Some(Icon::Folder), name).clicked() {
                                        go = Some(Some(p.clone()));
                                        ui.close();
                                    }
                                }
                            });
                        }
                        for (i, (p, name)) in shown.iter().enumerate() {
                            if i > 0 || !hidden.is_empty() {
                                let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                                icons::paint(ui.painter(), r, Icon::ChevronRight, c.text_muted, c.text_muted);
                            }
                            let last = i + 1 == shown.len();
                            let t = RichText::new(name).color(if last { c.text } else { c.text_muted });
                            let b = egui::Button::new(t).frame_when_inactive(false).truncate();
                            if ui.add(b).clicked() && !last {
                                go = Some(Some(p.clone()));
                            }
                        }
                    });
                });
            });
        });
        let line = ui.available_rect_before_wrap();
        ui.painter().hline(line.x_range(), line.top(), egui::Stroke::new(1.0, c.separator));
        ui.add_space(1.0);
        if let Some(p) = go {
            self.go(p);
        }
        if let Some(cmd) = run {
            self.run(&ui.ctx().clone(), cmd);
        }
    }
}

/// Las carpetas de una ruta, desde su lugar conocido más cercano o desde la raíz.
pub(crate) fn crumbs(p: &Path, root: Option<(PathBuf, String)>) -> Vec<(PathBuf, String)> {
    let mut out: Vec<(PathBuf, String)> = Vec::new();
    for a in p.ancestors() {
        match &root {
            Some((r, name)) if a == r => {
                out.push((a.to_path_buf(), name.clone()));
                break;
            }
            _ => out.push((a.to_path_buf(), folder_name(a))),
        }
    }
    out.reverse();
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn ruta() {
        let names = |p: &str, r: Option<(&str, &str)>| {
            let r = r.map(|(p, n)| (PathBuf::from(p), n.to_string()));
            crumbs(Path::new(p), r).into_iter().map(|(_, n)| n).collect::<Vec<_>>()
        };
        assert_eq!(names("/home/ana/Docs/Acme", Some(("/home/ana", "Inicio"))), ["Inicio", "Docs", "Acme"]);
        assert_eq!(names("/etc/x", None), ["/", "etc", "x"]);
        assert_eq!(names("/home/ana", Some(("/home/ana", "Inicio"))), ["Inicio"]);
    }
}

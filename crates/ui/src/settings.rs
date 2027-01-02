//! Ajustes: carpetas, exclusiones, lectura, aspecto y privacidad.

use std::path::{Path, PathBuf};

use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, vec2};
use iurefficient_ui::fonts::{self, FontChoice};
use iurefficient_ui::{Density, Icon, ThemeMode, icons, pick, primary_button, section_label, theme};
use iurefiles_engine::{Command, Config, Status};

use crate::app::{Confirm, Main, Prefs, folder_name};
use crate::assistants::Panel;
use crate::commands::Cmd;
use crate::pane::Rgb;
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
    /// Las fuentes instaladas y la del escritorio; se buscan al abrir los ajustes.
    fonts: Option<(Vec<String>, Option<String>)>,
    dragged_pct: Option<u32>,
    assistants: Panel,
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
            ui.set_max_width(ui.available_width().min(720.0));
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
            m.accounts(ui);
            if m.mail.now.installed || m.mail.now.on().next().is_some() || config.desk || m.to_desk {
                ui.add_space(16.0);
                section_label(ui, "IureDesk");
                m.desk_permission(ui, &config);
                ui.add_space(8.0);
                ui.label(pick("See here the attachments of:", "Ver aquí los anexos de:"));
                m.mailboxes(ui);
            }
            self.look(ui, m);
            links(ui, m);
            self.assistants.show(ui, m, &config);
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
                    .button(pick("Remove", "Quitar"))
                    .on_hover_text(pick(
                        "Removes it from the index, not from disk",
                        "La quita del índice, no del disco",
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

/// Tonos que se leen bien en los dos temas.
const SWATCHES: [[u8; 3]; 7] = [
    [0x1f, 0x29, 0x37],
    [0x1e, 0x3a, 0x8a],
    [0x0f, 0x76, 0x6e],
    [0x6d, 0x28, 0xd9],
    [0x9f, 0x12, 0x39],
    [0xe0, 0xe7, 0xff],
    [0xf5, 0xf0, 0xe6],
];

/// Combinaciones hechas: nombre, barra lateral, barra de título y acento.
type Look = (&'static str, &'static str, [Rgb; 3]);
const LOOKS: [Look; 6] = [
    ("Theme", "Del tema", [None, None, None]),
    ("Night", "Noche", [Some([0x1f, 0x29, 0x37]), Some([0x11, 0x18, 0x27]), Some([0x3b, 0x82, 0xf6])]),
    ("Ocean", "Océano", [Some([0x1e, 0x3a, 0x8a]), Some([0x17, 0x2b, 0x66]), Some([0x25, 0x63, 0xeb])]),
    ("Forest", "Bosque", [Some([0x13, 0x4e, 0x4a]), Some([0x0f, 0x3d, 0x3a]), Some([0x0d, 0x94, 0x88])]),
    ("Plum", "Ciruela", [Some([0x4c, 0x1d, 0x95]), Some([0x3b, 0x17, 0x73]), Some([0x7c, 0x3a, 0xed])]),
    ("Sand", "Arena", [Some([0xf5, 0xf0, 0xe6]), Some([0xeb, 0xe3, 0xd3]), Some([0xb4, 0x53, 0x09])]),
];

fn paint(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

fn choice(ui: &mut Ui, label: &str, value: &mut String, options: &[(&str, &str)]) {
    ui.label(label);
    ui.horizontal(|ui| {
        for (key, name) in options {
            ui.selectable_value(value, (*key).to_string(), *name);
        }
    });
    ui.end_row();
}

fn themes() -> [(&'static str, &'static str); 4] {
    [
        (ThemeMode::System.key(), pick("System", "Del sistema")),
        (ThemeMode::Light.key(), pick("Light", "Claro")),
        (ThemeMode::Dark.key(), pick("Dark", "Oscuro")),
        (ThemeMode::HighContrast.key(), pick("High contrast", "Alto contraste")),
    ]
}

fn densities() -> [(&'static str, &'static str); 3] {
    [Density::Comfortable, Density::Compact, Density::Dense].map(|d| (d.key(), d.label()))
}

/// El menú de aspecto de la cabecera: lo que más se cambia, sin entrar a los ajustes.
pub fn quick_menu(ui: &mut Ui, p: &mut Prefs) {
    let r = icons::icon_button(ui, Icon::Sliders, pick("Appearance", "Aspecto"), true);
    egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_min_width(200.0);
        section_label(ui, pick("Theme", "Tema"));
        for (key, name) in themes() {
            ui.radio_value(&mut p.theme, key.to_string(), name);
        }
        ui.separator();
        section_label(ui, pick("Density", "Densidad"));
        for (key, name) in densities() {
            ui.radio_value(&mut p.density, key.to_string(), name);
        }
        ui.separator();
        section_label(ui, pick("Colors", "Colores"));
        looks(ui, p, 3);
    });
}

/// Miniaturas de las combinaciones de color.
fn looks(ui: &mut Ui, p: &mut Prefs, per_row: usize) {
    for row in LOOKS.chunks(per_row) {
        ui.horizontal(|ui| {
            for (en, es, colors) in row {
                let c = theme::colors(ui);
                let [side, top, accent] = *colors;
                let on = [p.sidebar_color, p.header_color, p.accent] == *colors;
                let (r, resp) = ui.allocate_exact_size(vec2(58.0, 52.0), Sense::click());
                let box_ = Rect::from_min_size(r.min + vec2(2.0, 2.0), vec2(54.0, 32.0));
                let q = ui.painter();
                q.rect_filled(box_, 5.0, c.surface);
                let at = |x0: f32, y0: f32, x1: f32, y1: f32| {
                    Rect::from_min_max(box_.min + vec2(x0, y0), box_.min + vec2(x1, y1))
                };
                let side_corner = egui::CornerRadius { sw: 5, ..Default::default() };
                let top_corner = egui::CornerRadius { nw: 5, ne: 5, ..Default::default() };
                q.rect_filled(at(0.0, 9.0, 17.0, 32.0), side_corner, side.map_or(c.surface_alt, paint));
                q.rect_filled(at(0.0, 0.0, 54.0, 9.0), top_corner, top.map_or(c.surface_alt, paint));
                q.rect_filled(at(22.0, 15.0, 48.0, 19.0), 2.0, accent.map_or(c.accent, paint));
                q.rect_filled(at(22.0, 23.0, 42.0, 26.0), 1.5, c.separator);
                let line = if on || resp.hovered() || resp.has_focus() { c.accent } else { c.separator };
                q.rect_stroke(box_, 5.0, Stroke::new(if on { 2.0 } else { 1.0 }, line), egui::StrokeKind::Outside);
                let name = pick(en, es);
                let ink = if on { c.text } else { c.text_muted };
                q.text(r.center_bottom(), egui::Align2::CENTER_BOTTOM, name, theme::small_font(ui.ctx()), ink);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
                if resp.clicked() {
                    (p.sidebar_color, p.header_color, p.accent) = (side, top, accent);
                }
            }
        });
    }
}

impl SettingsPage {
    fn look(&mut self, ui: &mut Ui, m: &mut Main) {
        let c = theme::colors(ui);
        let p = &mut m.prefs;
        ui.add_space(16.0);
        section_label(ui, pick("Appearance", "Aspecto"));
        let grid = |id: &str| egui::Grid::new(id.to_string()).num_columns(2).spacing([16.0, 8.0]);
        grid("aspecto").show(ui, |ui| {
            choice(ui, pick("Theme", "Tema"), &mut p.theme, &themes());
            choice(ui, pick("Density", "Densidad"), &mut p.density, &densities());
            let langs = [("", pick("System", "Del sistema")), ("es", "Español"), ("en", "English")];
            choice(ui, pick("Language", "Idioma"), &mut p.lang, &langs);
        });
        // En macOS la barra del sistema no se puede quitar y poner con la ventana abierta.
        if !cfg!(target_os = "macos") {
            ui.checkbox(&mut p.native_frame, pick("Use the system title bar", "Usar la barra de título del sistema"));
        }

        ui.add_space(16.0);
        section_label(ui, pick("Typography", "Tipografía"));
        let (families, desktop) =
            self.fonts.get_or_insert_with(|| (fonts::available_families(), fonts::desktop_font().map(|(f, _)| f)));
        grid("letra").show(ui, |ui| {
            ui.label(pick("Font", "Fuente"));
            let label = |f: &FontChoice| match (f, &desktop) {
                (FontChoice::Bundled, _) => pick("Inter (included)", "Inter (incluida)").to_string(),
                (FontChoice::Desktop, Some(d)) => format!("{} ({d})", pick("System font", "La del sistema")),
                (FontChoice::Desktop, None) => pick("System font", "La del sistema").to_string(),
                (FontChoice::Family(f), _) => f.clone(),
            };
            let now = FontChoice::from_key(&p.font);
            let combo = egui::ComboBox::from_id_salt("fuente").width(260.0).selected_text(label(&now));
            let r = combo.show_ui(ui, |ui| {
                let all = families.iter().cloned().map(FontChoice::Family);
                for f in [FontChoice::Bundled, FontChoice::Desktop].into_iter().chain(all) {
                    ui.selectable_value(&mut p.font, f.key(), label(&f));
                }
            });
            named(&r.response, pick("Font", "Fuente"));
            ui.end_row();
            ui.label(pick("Text size", "Tamaño del texto"));
            ui.horizontal(|ui| {
                // Se aplica al soltar: si no, el control se movería debajo del ratón.
                let mut pct = self.dragged_pct.unwrap_or(p.text_pct);
                ui.spacing_mut().slider_width = 200.0;
                let r = ui.add(egui::Slider::new(&mut pct, 80..=150).step_by(5.0).show_value(false));
                named(&r, pick("Text size", "Tamaño del texto"));
                ui.label(format!("{pct} %"));
                if r.dragged() {
                    self.dragged_pct = Some(pct);
                } else {
                    self.dragged_pct = None;
                    p.text_pct = pct;
                }
            });
            ui.end_row();
        });
        ui.checkbox(&mut p.crisp, pick("Sharper text", "Texto más nítido")).on_hover_text(pick(
            "Fits the letters to the pixels of the screen. Helps most with 125 % or 150 % scaling.",
            "Ajusta las letras a los pixeles de la pantalla. Se nota sobre todo con escalas de 125 % o 150 %.",
        ));

        ui.add_space(16.0);
        section_label(ui, pick("Colors", "Colores"));
        looks(ui, p, LOOKS.len());
        ui.add_space(8.0);
        grid("colores").show(ui, |ui| {
            let mut one = |name: &str, value: &mut Rgb| {
                ui.label(name);
                ui.horizontal(|ui| {
                    if ui.selectable_label(value.is_none(), pick("Theme", "Del tema")).clicked() {
                        *value = None;
                    }
                    for s in SWATCHES {
                        let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
                        ui.painter().rect_filled(r, 4.0, paint(s));
                        let on = *value == Some(s);
                        let line = if on { Stroke::new(2.0, c.accent) } else { Stroke::new(1.0, c.separator) };
                        ui.painter().rect_stroke(r.expand(1.0), 5.0, line, egui::StrokeKind::Outside);
                        let label = format!("{name} #{:02x}{:02x}{:02x}", s[0], s[1], s[2]);
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &label));
                        if resp.clicked() {
                            *value = Some(s);
                        }
                    }
                    let mut v = value.unwrap_or(SWATCHES[0]);
                    let r = ui.color_edit_button_srgb(&mut v).on_hover_text(pick("Another color…", "Otro color…"));
                    if r.changed() {
                        *value = Some(v);
                    }
                });
                ui.end_row();
            };
            one(pick("Accent", "Acento"), &mut p.accent);
            one(pick("Sidebar", "Barra lateral"), &mut p.sidebar_color);
            one(pick("Title bar", "Barra de título"), &mut p.header_color);
            one(pick("File list", "Lista de archivos"), &mut p.list_color);
            one(pick("Preview", "Vista previa"), &mut p.preview_color);
        });
    }
}

fn links(ui: &mut Ui, m: &mut Main) {
    let c = theme::colors(ui);
    ui.add_space(16.0);
    section_label(ui, pick("Tags and links", "Etiquetas y vínculos"));
    ui.label(pick(
        "They are kept encrypted next to the index, never inside your files. An exported file is not encrypted: keep it somewhere safe.",
        "Se guardan cifrados junto al índice, nunca dentro de tus archivos. Un archivo exportado no va cifrado: guárdalo en un lugar seguro.",
    ));
    ui.add_space(4.0);
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        for cmd in [Cmd::ExportLinks, Cmd::ImportLinks] {
            if ui.button(cmd.label()).clicked() {
                m.run(&ctx, cmd);
            }
        }
        let lost = m.shelf.now.lost;
        if lost > 0 {
            let t = format!("{} {}", text::count(lost), pick("not found", "sin encontrar"));
            if ui.link(RichText::new(t).color(c.warning)).clicked() {
                m.run(&ctx, Cmd::Lost);
            }
        }
    });
}

fn privacy(ui: &mut Ui, m: &mut Main) {
    let c = theme::colors(ui);
    ui.add_space(16.0);
    section_label(ui, pick("Privacy", "Privacidad"));
    ui.label(pick(
        "The index is stored encrypted, with its key in the system keyring. IureFiles only connects to the internet to bring your Iurefficient catalogue, if you turn it on; your files are never sent.",
        "El índice se guarda cifrado, con su llave en el llavero del sistema. IureFiles solo se conecta a internet para traer tu catálogo de Iurefficient, si lo enciendes; tus archivos nunca se envían.",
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

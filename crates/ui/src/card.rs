//! La ficha de lo que no es texto ni imagen: su vista o su icono, sus datos y lo que lleva dentro.

use std::collections::BTreeSet;

use chrono::DateTime;
use egui::{Align2, Color32, Rect, RichText, Sense, Stroke, TextureHandle, Ui, pos2, vec2};
use iurefficient_ui::tokens::Palette;
use iurefficient_ui::{Icon, icons, pick, theme};
use iurefiles_extract::card::{Card, Task};
use iurefiles_model::Kind;

use crate::{kinds, text};

const MAX_IMAGE: f32 = 420.0;
const ICON: f32 = 72.0;

/// Un renglón del contenido: a qué profundidad, cómo se llama y cuánto mide.
#[derive(Debug, PartialEq)]
struct Line {
    depth: usize,
    name: String,
    size: u64,
    dir: bool,
}

pub struct CardUi {
    lines: Vec<Line>,
    /// Del primer comienzo al último fin.
    span: (i64, i64),
}

impl CardUi {
    pub fn new(card: &Card) -> Self {
        let from = card.tasks.iter().map(|t| t.start).min().unwrap_or(0);
        let to = card.tasks.iter().map(|t| t.finish).max().unwrap_or(0);
        Self { lines: lines(card), span: (from, to.max(from.saturating_add(1))) }
    }

    /// `more` va debajo de la imagen: lo que se puede hacer con este archivo.
    pub fn show(
        &self,
        ui: &mut Ui,
        card: &Card,
        format: &str,
        image: Option<&TextureHandle>,
        cut: bool,
        more: impl FnOnce(&mut Ui),
    ) {
        let c = theme::colors(ui);
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("ficha").show(ui, |ui| {
            // Deja aire junto a la barra de desplazamiento.
            ui.set_max_width((ui.available_width() - 8.0).max(80.0));
            picture(ui, card, format, image, &c);
            more(ui);
            if let Some((_, app)) = card.facts.iter().find(|(k, _)| k == "falta") {
                let why = pick("Install it to see this plan here:", "Instálalo para ver este plan aquí:");
                ui.label(RichText::new(format!("{why} {app}")).color(c.text_muted));
            }
            facts(ui, card, &c);
            if !card.tasks.is_empty() {
                self.gantt(ui, &card.tasks, &c);
            }
            if !self.lines.is_empty() {
                self.inside(ui, card, &c);
            }
            if cut {
                ui.add_space(6.0);
                ui.label(RichText::new(crate::doc::only_first()).color(c.text_muted).italics());
            }
        });
    }

    /// Lo que lleva dentro. Solo se dibuja lo que se ve.
    fn inside(&self, ui: &mut Ui, card: &Card, c: &Palette) {
        let mut head = text::files(card.files);
        if card.bytes > 0 {
            head = format!("{head} · {}", text::size(card.bytes));
        }
        title(ui, pick("Contents", "Contenido"), &head, c);
        let d = theme::density(ui.ctx());
        let row_h = d.row_height().max(20.0);
        let (font, tab) = (theme::body_font(ui.ctx()), theme::tabular_font(ui.ctx(), d.small_size()));
        let (all, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), row_h * self.lines.len() as f32), Sense::hover());
        let p = ui.painter();
        let clip = ui.clip_rect();
        let first = (((clip.top() - all.top()) / row_h).floor().max(0.0) as usize).min(self.lines.len());
        let last = (((clip.bottom() - all.top()) / row_h).ceil().max(0.0) as usize).clamp(first, self.lines.len());
        let mouse = ui.ctx().pointer_hover_pos().filter(|m| clip.contains(*m));
        let mut tip = None;
        for (i, l) in self.lines.iter().enumerate().take(last).skip(first) {
            let r = Rect::from_min_size(all.min + vec2(0.0, i as f32 * row_h), vec2(all.width(), row_h));
            let x = r.left() + 14.0 * l.depth.min(12) as f32;
            let at = Rect::from_center_size(pos2(x + 8.0, r.center().y), vec2(15.0, 15.0));
            if l.dir {
                icons::paint(p, at, Icon::Folder, c.accent, c.accent);
            } else {
                let ext = l.name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
                kinds::paint(p, at, Kind::of_ext(&ext), c.text_muted, c.accent);
            }
            let mut right = r.right();
            if l.size > 0 {
                let g = p.layout_no_wrap(text::size(l.size), tab.clone(), c.text_muted);
                right -= g.size().x;
                p.galley(pos2(right, r.center().y - g.size().y / 2.0), g, c.text_muted);
            }
            let room = (right - x - 30.0).max(0.0);
            if fit(ui, pos2(x + 22.0, r.center().y), &l.name, room, font.clone(), c.text)
                && mouse.is_some_and(|m| r.contains(m))
            {
                tip = Some((i, r, &l.name));
            }
        }
        if let Some((i, r, name)) = tip {
            ui.interact(r, ui.scope_id().with(("dentro", i)), Sense::hover()).on_hover_text(name);
        }
    }

    /// Las barras del plan, como en IureProject.
    fn gantt(&self, ui: &mut Ui, tasks: &[Task], c: &Palette) {
        let (from, to) = self.span;
        title(ui, pick("Plan", "Plan"), &format!("{} – {}", day(from), day(to)), c);
        let d = theme::density(ui.ctx());
        let row_h = d.row_height().max(20.0);
        let width = ui.available_width();
        let names = (width * 0.45).clamp(90.0, 260.0);
        let (all, _) = ui.allocate_exact_size(vec2(width, row_h * tasks.len() as f32), Sense::hover());
        let clip = ui.clip_rect();
        let first = (((clip.top() - all.top()) / row_h).floor().max(0.0) as usize).min(tasks.len());
        let last = (((clip.bottom() - all.top()) / row_h).ceil().max(0.0) as usize).clamp(first, tasks.len());
        let bars = Rect::from_min_max(pos2(all.left() + names + 8.0, all.top()), pos2(all.right() - 6.0, all.bottom()));
        let x_of = |t: i64| bars.left() + bars.width() * (t.saturating_sub(from) as f64 / (to - from) as f64) as f32;
        let mouse = ui.ctx().pointer_hover_pos().filter(|m| clip.contains(*m));
        let mut tip = None;
        let p = ui.painter().clone();
        let (body, bold) = (theme::body_font(ui.ctx()), theme::semibold_font(ui.ctx(), d.body_size()));
        for (i, t) in tasks.iter().enumerate().take(last).skip(first) {
            let r = Rect::from_min_size(all.min + vec2(0.0, i as f32 * row_h), vec2(width, row_h));
            if i % 2 == 1 {
                p.rect_filled(r, 0.0, c.hover.gamma_multiply(0.5));
            }
            let x = r.left() + 12.0 * f32::from(t.level.min(8));
            let font = if t.summary { bold.clone() } else { body.clone() };
            fit(ui, pos2(x + 2.0, r.center().y), &t.name, names - (x - r.left()), font, c.text);
            let ink = if t.critical { c.danger } else { c.accent };
            let (a, b) = (x_of(t.start), x_of(t.finish));
            let y = r.center().y;
            if t.milestone {
                let s = 5.0;
                let ends = [pos2(a, y - s), pos2(a + s, y), pos2(a, y + s), pos2(a - s, y)];
                p.add(egui::Shape::convex_polygon(ends.to_vec(), c.text, Stroke::NONE));
            } else if t.summary {
                p.rect_filled(Rect::from_min_max(pos2(a, y - 3.0), pos2(b.max(a + 2.0), y + 1.0)), 0.0, c.text_muted);
            } else {
                let bar = Rect::from_min_max(pos2(a, y - 5.0), pos2(b.max(a + 3.0), y + 5.0));
                p.rect_filled(bar, 3.0, ink.gamma_multiply(0.45));
                let done = bar.with_max_x(bar.left() + bar.width() * f32::from(t.done.min(100)) / 100.0);
                p.rect_filled(done, 3.0, ink);
            }
            if mouse.is_some_and(|m| r.contains(m)) {
                tip = Some((i, r, t));
            }
        }
        if let Some((i, r, t)) = tip {
            let what = format!("{}\n{} – {} · {} %", t.name, day(t.start), day(t.finish), t.done);
            ui.interact(r, ui.scope_id().with(("tarea", i)), Sense::hover()).on_hover_text_at_pointer(what);
        }
    }
}

/// Un texto en un renglón. Devuelve si hubo que cortarlo.
fn fit(ui: &Ui, left: egui::Pos2, s: &str, room: f32, font: egui::FontId, ink: Color32) -> bool {
    let mut job = egui::text::LayoutJob::simple_singleline(s.into(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(0.0));
    let g = ui.painter().layout_job(job);
    let cut = g.elided;
    ui.painter().galley(pos2(left.x, left.y - g.size().y / 2.0), g, ink);
    cut
}

fn title(ui: &mut Ui, name: &str, more: &str, c: &Palette) {
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).font(theme::semibold_font(ui.ctx(), 13.0)));
        ui.label(RichText::new(more).font(theme::small_font(ui.ctx())).color(c.text_muted));
    });
    ui.add_space(4.0);
}

fn picture(ui: &mut Ui, card: &Card, format: &str, image: Option<&TextureHandle>, c: &Palette) {
    ui.vertical_centered(|ui| {
        if let Some(t) = image.filter(|_| !card.icon) {
            let s = t.size_vec2();
            // Una miniatura guardada en el archivo es chica: agrandarla un poco ayuda más de lo que estorba.
            let k = (ui.available_width() / s.x).min(MAX_IMAGE / s.y).min(2.0);
            let r = ui.add(egui::Image::new(egui::load::SizedTexture::new(t.id(), s * k)));
            ui.painter().rect_stroke(r.rect, 0.0, Stroke::new(1.0, c.separator), egui::StrokeKind::Inside);
        } else {
            ui.add_space(10.0);
            let (r, _) = ui.allocate_exact_size(vec2(ICON, ICON), Sense::hover());
            match image {
                Some(t) => {
                    let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter().image(t.id(), r, all, Color32::WHITE);
                }
                None => icon(ui.painter(), r, format, c),
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new(label(format)).font(theme::semibold_font(ui.ctx(), 14.0)));
    });
    ui.add_space(6.0);
}

fn icon(p: &egui::Painter, r: Rect, format: &str, c: &Palette) {
    let kind = match format {
        "iso" | "dmg" | "disco-virtual" => return kinds::disc(p, r, c.text_muted, c.accent),
        "iurp" | "mpp" => return icons::paint(p, r, Icon::Gantt, c.text_muted, c.accent),
        "midi" => Kind::Audio,
        "3d" | "blend" => Kind::Modelo,
        "zip" | "jar" | "7z" | "rar" | "tar" | "comprimido" | "squashfs" => Kind::Comprimido,
        "deb" | "rpm" | "apk" | "ipa" | "msix" | "msi" | "appimage" | "exe" | "snap" | "flatpak" => Kind::Instalador,
        f => Kind::of_ext(f),
    };
    kinds::paint(p, r, kind, c.text_muted, c.accent);
}

fn facts(ui: &mut Ui, card: &Card, c: &Palette) {
    let known: Vec<_> = card.facts.iter().filter_map(|(k, v)| Some((fact(k)?, value(k, v)))).collect();
    if known.is_empty() {
        return;
    }
    let small = theme::small_font(ui.ctx());
    let left = known.iter().map(|(k, _)| ui.painter().layout_no_wrap((*k).into(), small.clone(), c.text).size().x);
    let left = left.fold(0.0f32, f32::max) + 12.0;
    for (k, v) in known {
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(left, 16.0), Sense::hover());
            ui.painter().text(r.left_top() + vec2(0.0, 2.0), Align2::LEFT_TOP, k, small.clone(), c.text_muted);
            ui.add(egui::Label::new(v).wrap().selectable(true));
        });
    }
}

/// Cómo se llama un dato. Los que no se conocen no se muestran.
fn fact(key: &str) -> Option<&'static str> {
    Some(match key {
        "nombre" => pick("Name", "Nombre"),
        "version" => pick("Version", "Versión"),
        "arquitectura" => pick("Architecture", "Arquitectura"),
        "autor" => pick("Author", "Autor"),
        "licencia" => pick("License", "Licencia"),
        "sitio" => pick("Website", "Sitio"),
        "descripcion" => pick("Description", "Descripción"),
        "requiere" => pick("Requires", "Requiere"),
        "programa" => pick("Made with", "Hecho con"),
        "instalador" => pick("Installer", "Instalador"),
        "protegido" => pick("Protected", "Protegido"),
        "nota" => pick("Note", "Nota"),
        "volumen" => pick("Volume", "Volumen"),
        "creado" => pick("Created", "Creado"),
        "arranca" => pick("Bootable", "Arranca un equipo"),
        "duracion" => pick("Length", "Duración"),
        "tempo" => "Tempo",
        "compas" => pick("Time signature", "Compás"),
        "notas" => pick("Notes", "Notas"),
        "pistas" => pick("Tracks", "Pistas"),
        "comienzo" => pick("Start", "Comienzo"),
        "fin" => pick("Finish", "Fin"),
        "tareas" => pick("Tasks", "Tareas"),
        "recursos" => pick("Resources", "Recursos"),
        "escenas" => pick("Scenes", "Escenas"),
        "objetos" => pick("Objects", "Objetos"),
        "mallas" => pick("Meshes", "Mallas"),
        "materiales" => pick("Materials", "Materiales"),
        "imagenes" => pick("Images", "Imágenes"),
        "camaras" => pick("Cameras", "Cámaras"),
        "animaciones" => pick("Animations", "Animaciones"),
        "triangulos" => pick("Triangles", "Triángulos"),
        "medidas" => pick("Size", "Medidas"),
        "paginas" => pick("Pages", "Páginas"),
        "editorial" => pick("Publisher", "Editorial"),
        "idioma" => pick("Language", "Idioma"),
        _ => return None,
    })
}

fn value(key: &str, v: &str) -> String {
    match (key, v) {
        ("protegido", "nombres") => pick("Needs a password to be opened", "Pide contraseña para abrirse").into(),
        ("protegido", _) => pick("Its files need a password", "Sus archivos piden contraseña").into(),
        ("arranca", _) => pick("Yes", "Sí").into(),
        ("notas" | "tareas" | "recursos" | "objetos" | "mallas" | "materiales" | "imagenes" | "triangulos", v) => {
            v.parse().map_or_else(|_| v.into(), text::count)
        }
        (_, v) => v.into(),
    }
}

/// Qué es un archivo, según lo que se encontró en él.
pub fn label(f: &str) -> &'static str {
    match f {
        "iurp" => pick("IureProject plan", "Plan de IureProject"),
        "mpp" => pick("Microsoft Project plan", "Plan de Microsoft Project"),
        "midi" => pick("MIDI music", "Música MIDI"),
        "3d" => pick("3D model", "Modelo 3D"),
        "blend" => pick("Blender scene", "Escena de Blender"),
        "epub" => pick("Electronic book", "Libro electrónico"),
        "cbz" | "cbr" | "cb7" => pick("Comic", "Cómic"),
        "odg" | "vsdx" => pick("Diagram", "Diagrama"),
        "kra" => pick("Krita painting", "Pintura de Krita"),
        "ora" => pick("Layered image", "Imagen por capas"),
        "sketch" => pick("Sketch design", "Diseño de Sketch"),
        "pages" => pick("Pages document", "Documento de Pages"),
        "numbers" => pick("Numbers spreadsheet", "Hoja de Numbers"),
        "key" => pick("Keynote presentation", "Presentación de Keynote"),
        "fcstd" => pick("FreeCAD model", "Modelo de FreeCAD"),
        "3mf" => pick("3D model", "Modelo 3D"),
        "zip" => pick("ZIP archive", "Comprimido ZIP"),
        "7z" => pick("7-Zip archive", "Comprimido 7-Zip"),
        "rar" => pick("RAR archive", "Comprimido RAR"),
        "tar" => pick("TAR archive", "Archivo TAR"),
        "comprimido" => pick("Compressed file", "Archivo comprimido"),
        "squashfs" => pick("SquashFS image", "Imagen SquashFS"),
        "jar" => pick("Java program", "Programa de Java"),
        "apk" => pick("Android app", "Aplicación de Android"),
        "ipa" => pick("iPhone app", "Aplicación de iPhone"),
        "msix" | "msi" => pick("Windows installer", "Instalador de Windows"),
        "exe" => pick("Windows program", "Programa de Windows"),
        "deb" => pick("Debian or Ubuntu package", "Paquete de Debian o Ubuntu"),
        "rpm" => pick("Fedora or openSUSE package", "Paquete de Fedora u openSUSE"),
        "appimage" => pick("Linux program (AppImage)", "Programa de Linux (AppImage)"),
        "snap" => pick("Snap package", "Paquete Snap"),
        "flatpak" => pick("Flatpak package", "Paquete Flatpak"),
        "dmg" => pick("macOS disk image", "Imagen de disco de macOS"),
        "disco-virtual" => pick("Virtual disk", "Disco virtual"),
        "iso" => pick("Disc image", "Imagen de disco"),
        _ => pick("File", "Archivo"),
    }
}

/// El contenido como árbol: las carpetas que el archivo no menciona se agregan.
fn lines(card: &Card) -> Vec<Line> {
    let mut all: Vec<(Vec<String>, &iurefiles_extract::card::Entry)> = card
        .entries
        .iter()
        .map(|e| {
            let parts = e.path.split(['/', '\\']).filter(|p| !p.is_empty()).map(str::to_string);
            (parts.collect(), e)
        })
        .collect();
    all.sort_by_cached_key(|(p, _)| p.iter().map(|s| s.to_lowercase()).collect::<Vec<_>>());
    let mut out = Vec::with_capacity(all.len());
    let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();
    for (parts, e) in all {
        let Some((name, dirs)) = parts.split_last() else { continue };
        for n in 1..=dirs.len() {
            let Some(up) = dirs.get(..n) else { break };
            if seen.insert(up.to_vec()) {
                let name = up.last().cloned().unwrap_or_default();
                out.push(Line { depth: n - 1, name, size: 0, dir: true });
            }
        }
        if !e.dir || seen.insert(parts.clone()) {
            out.push(Line { depth: dirs.len(), name: name.clone(), size: e.size, dir: e.dir });
        }
    }
    out
}

fn day(t: i64) -> String {
    DateTime::from_timestamp(t, 0).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use iurefiles_extract::card::Entry;

    use super::*;

    #[test]
    fn contenido_como_arbol() {
        let e = |p: &str, dir| Entry { path: p.into(), size: 1, dir };
        let entries = vec![e("a.txt", false), e("docs.txt", false), e("docs/B/c.txt", false), e("docs/B", true)];
        let l = lines(&Card { entries, ..Card::default() });
        let seen: Vec<_> = l.iter().map(|l| (l.depth, l.name.as_str(), l.dir)).collect();
        assert_eq!(
            seen,
            [(0, "a.txt", false), (0, "docs", true), (1, "B", true), (2, "c.txt", false), (0, "docs.txt", false)]
        );
    }
}

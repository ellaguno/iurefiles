//! Con qué aplicación se abre cada tipo de archivo, y su icono.
//!
//! Se averigua en otro hilo: hay que leer la configuración del sistema y a veces dibujar un SVG.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{Color32, ColorImage, Context, Rect, TextureHandle, TextureOptions, pos2};

#[derive(Clone)]
pub struct App {
    pub name: String,
    pub icon: Option<TextureHandle>,
}

impl App {
    pub fn paint(&self, p: &egui::Painter, r: Rect) -> bool {
        if let Some(t) = &self.icon {
            p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        self.icon.is_some()
    }
}

/// Lo que encontró el sistema: nombre e icono RGBA.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
pub(crate) struct Found {
    pub name: String,
    pub icon: Option<ColorImage>,
}

/// Nombre o extensión, y si se sabe que es texto.
type Key = (String, bool);
type Link = (Sender<Key>, Receiver<(Key, Option<Found>)>);

#[derive(Default)]
pub struct Apps {
    known: HashMap<Key, Option<App>>,
    asked: HashSet<Key>,
    link: Option<Link>,
}

impl Apps {
    /// `None` mientras se averigua; `Some(None)` si nada lo abre.
    pub fn of(&mut self, ctx: &Context, name: &str, ext: &str, text: bool) -> Option<Option<App>> {
        while let Some((key, found)) = self.link.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
            let app = found.map(|f| {
                let icon = f.icon.map(|i| ctx.load_texture(format!("app-{}", f.name), i, TextureOptions::LINEAR));
                App { name: f.name, icon }
            });
            self.known.insert(key, app);
        }
        // Los iguales por extensión comparten respuesta.
        let key = (if ext.is_empty() { name.to_string() } else { format!("*.{ext}") }, text);
        if let Some(a) = self.known.get(&key) {
            return Some(a.clone());
        }
        let (tx, _) = self.link.get_or_insert_with(|| start(ctx.clone()));
        if self.asked.insert(key.clone()) {
            let _ = tx.send(key);
        }
        None
    }
}

fn start(ctx: Context) -> Link {
    let (tx, asked) = channel::<Key>();
    let (found, rx) = channel();
    std::thread::spawn(move || {
        let system = system::System::load();
        for key in asked {
            let f = system.find(&key.0, key.1);
            if found.send((key, f)).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    (tx, rx)
}

#[cfg(target_os = "linux")]
mod system {
    //! Las reglas de freedesktop: tipo MIME por nombre, aplicación por tipo, icono por tema.

    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use egui::ColorImage;

    use super::Found;

    /// Lado de los iconos, en pixeles.
    const SIDE: u32 = 64;
    const MAX_ICON: u64 = 4 * 1024 * 1024;

    pub struct System {
        /// Carpetas `share`, de la más importante a la menos.
        data: Vec<PathBuf>,
        config: Vec<PathBuf>,
        /// «*.rs» o un nombre completo, en minúsculas → tipo.
        globs: HashMap<String, String>,
        parents: HashMap<String, String>,
        /// Tipo → aplicaciones, en orden de preferencia.
        apps: HashMap<String, Vec<String>>,
    }

    fn dirs(var: &str, default: &[&str]) -> Vec<PathBuf> {
        let v: Vec<PathBuf> = std::env::var_os(var)
            .map(|v| std::env::split_paths(&v).filter(|p| p.is_absolute()).collect())
            .unwrap_or_default();
        if v.is_empty() { default.iter().map(PathBuf::from).collect() } else { v }
    }

    impl System {
        pub fn load() -> Self {
            let base = directories::BaseDirs::new();
            let mut data: Vec<PathBuf> = base.iter().map(|b| b.data_dir().to_path_buf()).collect();
            data.extend(dirs("XDG_DATA_DIRS", &["/usr/local/share", "/usr/share"]));
            for extra in ["/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"] {
                data.push(extra.into());
            }
            data.extend(base.iter().map(|b| b.data_dir().join("flatpak/exports/share")));
            let mut config: Vec<PathBuf> = base.iter().map(|b| b.config_dir().to_path_buf()).collect();
            config.extend(dirs("XDG_CONFIG_DIRS", &["/etc/xdg"]));
            Self::with(data, config, &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase())
        }

        pub fn with(data: Vec<PathBuf>, config: Vec<PathBuf>, desktops: &str) -> Self {
            let mut s = Self { data, config, globs: HashMap::new(), parents: HashMap::new(), apps: HashMap::new() };
            for d in &s.data {
                for l in lines(&d.join("mime/globs2")) {
                    // peso:tipo:patrón[:opciones], por peso.
                    let mut f = l.splitn(4, ':').skip(1);
                    if let (Some(mime), Some(glob)) = (f.next(), f.next()) {
                        s.globs.entry(glob.to_lowercase()).or_insert_with(|| mime.into());
                    }
                }
                for l in lines(&d.join("mime/subclasses")) {
                    if let Some((child, parent)) = l.split_once(' ') {
                        s.parents.entry(child.into()).or_insert_with(|| parent.into());
                    }
                }
            }
            let mut lists = Vec::new();
            for d in s.config.iter().cloned().chain(s.data.iter().map(|d| d.join("applications"))) {
                let own = desktops.split(':').filter(|x| !x.is_empty() && !x.contains('/'));
                lists.extend(own.map(|x| d.join(format!("{x}-mimeapps.list"))));
                lists.push(d.join("mimeapps.list"));
            }
            // Lo que eligió el usuario, lo agregado, y al final lo que cada aplicación dice abrir.
            for section in ["[Default Applications]", "[Added Associations]"] {
                for l in &lists {
                    s.associations(l, section);
                }
            }
            for d in s.data.clone() {
                let cache = d.join("applications/mimeinfo.cache");
                if cache.is_file() {
                    s.associations(&cache, "[MIME Cache]");
                } else {
                    s.declared(&d.join("applications"));
                }
            }
            s
        }

        fn associations(&mut self, file: &Path, section: &str) {
            let mut on = false;
            for l in lines(file) {
                if l.starts_with('[') {
                    on = l.trim() == section;
                } else if let Some((mime, apps)) = l.split_once('=').filter(|_| on) {
                    let list = self.apps.entry(mime.trim().into()).or_default();
                    list.extend(apps.split(';').map(str::trim).filter(|a| !a.is_empty()).map(String::from));
                }
            }
        }

        /// Sin el resumen del sistema, lo que dice cada aplicación.
        fn declared(&mut self, dir: &Path) {
            let Ok(files) = std::fs::read_dir(dir) else { return };
            let mut names: Vec<String> = files.flatten().filter_map(|f| f.file_name().into_string().ok()).collect();
            names.retain(|n| n.ends_with(".desktop"));
            names.sort();
            for n in names {
                let lines = lines(&dir.join(&n));
                if lines.iter().any(|l| l == "NoDisplay=true") {
                    continue;
                }
                let types = lines.iter().find_map(|l| l.strip_prefix("MimeType=")).unwrap_or_default();
                for t in types.split(';').map(str::trim).filter(|t| !t.is_empty()) {
                    self.apps.entry(t.into()).or_default().push(n.clone());
                }
            }
        }

        fn mime(&self, name: &str, text: bool) -> Option<String> {
            let low = name.to_lowercase();
            if let Some(m) = self.globs.get(&low) {
                return Some(m.clone());
            }
            text.then(|| "text/plain".into())
        }

        pub fn find(&self, name: &str, text: bool) -> Option<Found> {
            let mut mime = self.mime(name, text)?;
            // De lo particular a lo general: text/x-rust, text/plain. Con tope por si hay un ciclo.
            for _ in 0..8 {
                let ids = self.apps.get(&mime).into_iter().flatten();
                if let Some(f) = ids.filter_map(|id| self.app(id)).next() {
                    return Some(f);
                }
                mime = match self.parents.get(&mime) {
                    Some(p) => p.clone(),
                    None if (mime.starts_with("text/") || text) && mime != "text/plain" => "text/plain".into(),
                    None => return None,
                };
            }
            None
        }

        fn app(&self, id: &str) -> Option<Found> {
            if id.contains("..") {
                return None;
            }
            // «kde4-okular.desktop» puede estar en «kde4/okular.desktop».
            let names = [id.to_string(), id.replacen('-', "/", 1)];
            let mut files = self.data.iter().flat_map(|d| names.iter().map(move |n| d.join("applications").join(n)));
            let file = files.find(|f| f.is_file())?;
            let es = iurefficient_ui::lang::lang() == iurefficient_ui::Lang::Es;
            let (mut on, mut name, mut local, mut icon, mut run) = (false, None, None, None, false);
            for l in lines(&file) {
                if l.starts_with('[') {
                    on = l.trim() == "[Desktop Entry]";
                    continue;
                }
                let Some((k, v)) = l.split_once('=').filter(|_| on) else { continue };
                let v = v.trim();
                match k.trim() {
                    "Name" => name = Some(v.to_string()),
                    "Name[es]" if es => local = Some(v.to_string()),
                    "Icon" => icon = Some(v.to_string()),
                    "Exec" => run = !v.is_empty(),
                    "Hidden" if v == "true" => return None,
                    _ => {}
                }
            }
            let name = local.or(name).filter(|n| run && !n.is_empty())?;
            Some(Found { name, icon: icon.and_then(|i| self.icon(&i)) })
        }

        fn icon(&self, name: &str) -> Option<ColorImage> {
            let p = Path::new(name);
            if p.is_absolute() {
                return image(p);
            }
            if name.contains('/') {
                return None;
            }
            const THEMES: [&str; 8] =
                ["hicolor", "Yaru", "Adwaita", "breeze", "Papirus", "Mint-Y", "elementary", "gnome"];
            const SIZES: [&str; 8] = ["64x64", "128x128", "256x256", "scalable", "48x48", "96x96", "512x512", "32x32"];
            for d in &self.data {
                for t in THEMES {
                    let t = d.join("icons").join(t);
                    if !t.is_dir() {
                        continue;
                    }
                    // Breeze y Mint-Y ponen la categoría antes del tamaño.
                    let normal = SIZES.iter().map(|s| t.join(s).join("apps"));
                    let turned = ["64", "48", "32"].iter().map(|s| t.join("apps").join(s));
                    for dir in normal.chain(turned) {
                        for e in ["png", "svg"] {
                            if let Some(i) = image(&dir.join(format!("{name}.{e}"))) {
                                return Some(i);
                            }
                        }
                    }
                }
            }
            let pix = self.data.iter().map(|d| d.join("pixmaps"));
            pix.flat_map(|d| [d.join(format!("{name}.png")), d.join(format!("{name}.svg")), d.join(name)])
                .find_map(|p| image(&p))
        }
    }

    fn lines(p: &Path) -> Vec<String> {
        let Ok(t) = std::fs::read(p) else { return Vec::new() };
        let t = String::from_utf8_lossy(&t);
        t.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
    }

    fn image(p: &Path) -> Option<ColorImage> {
        if std::fs::metadata(p).ok().filter(|m| m.is_file())?.len() > MAX_ICON {
            return None;
        }
        let data = std::fs::read(p).ok()?;
        let side = SIDE as usize;
        if p.extension().is_some_and(|e| e == "svg") {
            use resvg::{tiny_skia, usvg};
            let tree = usvg::Tree::from_data(&data, &usvg::Options::default()).ok()?;
            let k = SIDE as f32 / tree.size().width().max(tree.size().height()).max(1.0);
            let mut pix = tiny_skia::Pixmap::new(SIDE, SIDE)?;
            resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pix.as_mut());
            return Some(ColorImage::from_rgba_premultiplied([side, side], pix.data()));
        }
        let i = ::image::load_from_memory(&data).ok()?;
        let i = i.resize_exact(SIDE, SIDE, ::image::imageops::FilterType::CatmullRom).into_rgba8();
        Some(ColorImage::from_rgba_unmultiplied([side, side], i.as_raw()))
    }

    #[cfg(test)]
    mod tests {
        #![allow(clippy::unwrap_used)]
        use super::*;

        #[test]
        fn aplicacion_por_tipo() {
            let d = tempfile::tempdir().unwrap();
            let put = |p: &str, t: &str| {
                let p = d.path().join(p);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, t).unwrap();
            };
            put(
                "share/mime/globs2",
                "# x\n50:text/x-rust:*.rs\n50:application/toml:*.toml\n50:image/x-foo:*.foo\n50:text/x-make:makefile\n",
            );
            put("share/mime/subclasses", "application/toml text/plain\nimage/a image/b\nimage/b image/a\n");
            put(
                "share/applications/mimeinfo.cache",
                "[MIME Cache]\ntext/plain=roto.desktop;ed.desktop;\ntext/x-rust=ed.desktop;\n",
            );
            put("share/applications/ed.desktop", "[Desktop Entry]\nName=Ed\nExec=ed %f\nIcon=ed\n[Otra]\nName=No\n");
            put("share/applications/ide.desktop", "[Desktop Entry]\nName=IDE\nExec=ide\n");
            put(
                "share/icons/hicolor/scalable/apps/ed.svg",
                "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='red'/></svg>",
            );
            put("config/mimeapps.list", "[Default Applications]\ntext/x-rust=ide.desktop\n");
            let s = System::with(vec![d.path().join("share")], vec![d.path().join("config")], "gnome");
            let name = |n: &str, t| s.find(n, t).map(|f| f.name);
            assert_eq!(name("*.rs", false).as_deref(), Some("IDE"), "manda lo que eligió el usuario");
            assert_eq!(name("*.toml", false).as_deref(), Some("Ed"), "por el tipo del que deriva");
            assert_eq!(name("Makefile", false).as_deref(), Some("Ed"));
            assert_eq!(name("*.raro", false), None);
            assert_eq!(name("*.raro", true).as_deref(), Some("Ed"), "es texto");
            assert_eq!(name("*.foo", false), None);
            // Sin el resumen del sistema se lee cada aplicación.
            std::fs::remove_file(d.path().join("share/applications/mimeinfo.cache")).unwrap();
            put("share/applications/ver.desktop", "[Desktop Entry]\nName=Ver\nExec=ver\nMimeType=image/x-foo;\n");
            let s2 = System::with(vec![d.path().join("share")], Vec::new(), "");
            assert_eq!(s2.find("*.foo", false).map(|f| f.name).as_deref(), Some("Ver"));
            let icon = s.find("*.toml", false).unwrap().icon.unwrap();
            assert_eq!((icon.size, icon.pixels[0]), ([64, 64], egui::Color32::RED));
        }
    }
}

#[cfg(windows)]
mod system {
    use windows_registry::{CLASSES_ROOT, CURRENT_USER};

    use super::Found;

    /// En Windows, solo el nombre: el icono pide funciones que no hay sin código `unsafe`.
    pub struct System;

    impl System {
        pub fn load() -> Self {
            Self
        }

        pub fn find(&self, name: &str, _text: bool) -> Option<Found> {
            let ext = name.strip_prefix('*')?;
            let choice = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{ext}\\UserChoice");
            let id = CURRENT_USER
                .open(choice)
                .and_then(|k| k.get_string("ProgId"))
                .or_else(|_| CLASSES_ROOT.open(ext).and_then(|k| k.get_string("")))
                .ok()
                .filter(|i| !i.is_empty())?;
            let app = CLASSES_ROOT.open(format!("{id}\\Application")).and_then(|k| k.get_string("ApplicationName"));
            // Los nombres que empiezan con «@» son referencias a un recurso.
            let name = app.ok().filter(|n| !n.is_empty() && !n.starts_with('@')).or_else(|| {
                let run = CLASSES_ROOT.open(format!("{id}\\shell\\open\\command")).ok()?.get_string("").ok()?;
                let exe = run.strip_prefix('"').and_then(|r| r.split('"').next()).or(run.split(' ').next())?;
                let file = exe.rsplit('\\').next()?;
                Some(file.trim_end_matches(".exe").to_string()).filter(|n| !n.is_empty() && !n.starts_with('%'))
            })?;
            Some(Found { name, icon: None })
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    use super::Found;

    pub struct System;

    impl System {
        pub fn load() -> Self {
            Self
        }

        pub fn find(&self, _name: &str, _text: bool) -> Option<Found> {
            None
        }
    }
}

/// ¿Se puede averiguar en este sistema? Si no, callar es mejor que decir que nada lo abre.
pub const KNOWS: bool = cfg!(any(windows, target_os = "linux"));

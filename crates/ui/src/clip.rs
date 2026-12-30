//! Copiar, cortar y pegar archivos, también con otras aplicaciones.
//!
//! egui solo entiende de texto: los archivos van con `arboard`. En GNOME sobre Wayland las ventanas no
//! pueden poner archivos en el portapapeles de esa forma; ahí se usan sus rutas como texto, que es lo que
//! también deja Nautilus.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Context, Event, Key};

pub struct Clip {
    /// Lo último que se copió o cortó aquí.
    paths: Vec<PathBuf>,
    cut: bool,
    sys: Option<arboard::Clipboard>,
    tried: bool,
    as_text: bool,
    keys: Keys,
}

/// egui no avisa de Ctrl+V si lo copiado no es texto ni imagen. Se nota en que la tecla V se suelta
/// sin que haya avisado de que se oprimió.
#[derive(Default)]
struct Keys {
    seen: bool,
    ctrl: Option<Instant>,
}

/// Lo que se pidió con el teclado.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Copy,
    Cut,
    /// Con el texto que había, si había.
    Paste(Option<String>),
}

pub struct Pasted {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

impl Clip {
    pub fn new() -> Self {
        let var = |v: &str| std::env::var(v).unwrap_or_default();
        let gnome = var("XDG_CURRENT_DESKTOP").to_uppercase().contains("GNOME");
        Self {
            paths: Vec::new(),
            cut: false,
            sys: None,
            tried: false,
            as_text: cfg!(target_os = "linux") && !var("WAYLAND_DISPLAY").is_empty() && gnome,
            keys: Keys::default(),
        }
    }

    /// Se conecta hasta que hace falta.
    fn system(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.as_text {
            return None;
        }
        if !self.tried {
            self.tried = true;
            self.sys = arboard::Clipboard::new().ok();
        }
        self.sys.as_mut()
    }

    pub fn put(&mut self, ctx: &Context, paths: Vec<PathBuf>, cut: bool) {
        if self.as_text {
            ctx.copy_text(as_text(&paths));
        } else if let Some(s) = self.system() {
            // Si no se puede, todavía sirve dentro de la ventana.
            if s.set().file_list(&paths).is_err() {
                self.sys = None;
            }
        }
        (self.paths, self.cut) = (paths, cut);
    }

    pub fn is_cut(&self, path: &str) -> bool {
        self.cut && self.paths.iter().any(|p| p == Path::new(path))
    }

    /// Lo cortado se pega una vez.
    pub fn clear_cut(&mut self) {
        if self.cut {
            (self.paths, self.cut) = (Vec::new(), false);
        }
    }

    /// Lo que hay para pegar. `text`: el texto que el sistema dio con Ctrl+V.
    pub fn get(&mut self, text: Option<&str>) -> Option<Pasted> {
        let theirs = if self.as_text {
            match text {
                Some(t) if t == as_text(&self.paths) => None,
                Some(t) => Some(from_text(t)),
                None => Some(Vec::new()),
            }
        } else {
            match self.system().map(|s| s.get().file_list()) {
                Some(Ok(v)) if v != self.paths => Some(v),
                Some(Err(arboard::Error::ContentNotAvailable)) => Some(Vec::new()),
                _ => None,
            }
        };
        // Lo de otra aplicación siempre se copia: no se sabe si lo cortó.
        let p = match theirs {
            Some(paths) => Pasted { paths, cut: false },
            None => Pasted { paths: self.paths.clone(), cut: self.cut },
        };
        (!p.paths.is_empty()).then_some(p)
    }

    /// ¿Hay que pedirle el texto a la ventana? Desde el menú no llega solo.
    pub fn needs_text(&self) -> bool {
        self.as_text
    }

    /// Lo que pidió el teclado en este cuadro.
    pub fn asked(&mut self, ctx: &Context) -> Option<Asked> {
        ctx.input(|i| self.keys.read(&i.events, i.modifiers.command, Instant::now()))
    }
}

impl Keys {
    fn read(&mut self, events: &[Event], ctrl: bool, now: Instant) -> Option<Asked> {
        let mut out = None;
        if ctrl {
            self.ctrl = Some(now);
        }
        for e in events {
            match e {
                Event::Copy => out = Some(Asked::Copy),
                Event::Cut => out = Some(Asked::Cut),
                Event::Paste(t) => {
                    self.seen = true;
                    out = Some(Asked::Paste(Some(t.clone())));
                }
                Event::PasteImage(_) => self.seen = true,
                Event::Key { key: Key::V, pressed: true, .. } => self.seen = true,
                Event::Key { key: Key::V, pressed: false, .. } => {
                    let held = self.ctrl.is_some_and(|t| now.duration_since(t) < Duration::from_millis(600));
                    if !std::mem::take(&mut self.seen) && held {
                        out = Some(Asked::Paste(None));
                    }
                }
                _ => {}
            }
        }
        out
    }
}

fn as_text(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n")
}

/// Rutas completas o `file://`, una por renglón. Si algún renglón es otra cosa, no son archivos.
fn from_text(t: &str) -> Vec<PathBuf> {
    let lines = t.lines().map(str::trim_end).filter(|l| !l.is_empty());
    let path = |l: &str| {
        let p = match l.strip_prefix("file://") {
            Some(u) => PathBuf::from(decode(u)?),
            None => PathBuf::from(l),
        };
        p.is_absolute().then_some(p)
    };
    lines.map(path).collect::<Option<Vec<_>>>().unwrap_or_default()
}

fn decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        if c != b'%' {
            out.push(c);
            continue;
        }
        let hex = |c: u8| char::from(c).to_digit(16).and_then(|d| u8::try_from(d).ok());
        out.push(hex(b.next()?)? << 4 | hex(b.next()?)?);
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(pressed: bool) -> Event {
        Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND }
    }

    #[test]
    fn pegar_archivos_se_nota_al_soltar_la_tecla() {
        let mut k = Keys::default();
        let now = Instant::now();
        assert_eq!(k.read(&[], true, now), None);
        assert_eq!(k.read(&[v(false)], false, now), Some(Asked::Paste(None)));
        // Escribir una uve no pega.
        assert_eq!(k.read(&[v(true)], false, now), None);
        assert_eq!(k.read(&[v(false)], true, now), None);
        // Con texto, una sola vez.
        assert_eq!(k.read(&[Event::Paste("a".into())], true, now), Some(Asked::Paste(Some("a".into()))));
        assert_eq!(k.read(&[v(false)], true, now), None);
        // Una uve que se oprimió en otra ventana tampoco.
        assert_eq!(k.read(&[v(false)], false, now + Duration::from_secs(5)), None);
    }

    #[cfg(unix)]
    #[test]
    fn rutas_como_texto() {
        let two = [PathBuf::from("/a b/ñ.txt"), PathBuf::from("/c")];
        assert_eq!(from_text(&as_text(&two)), two);
        assert_eq!(from_text("file:///a%20b/%C3%B1.txt\r\n/c\r\n"), two);
        assert!(from_text("hola\n/c").is_empty() && from_text("").is_empty() && from_text("file:///%G1").is_empty());
    }
}

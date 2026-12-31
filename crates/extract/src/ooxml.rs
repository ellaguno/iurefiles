//! Lo común de Word, Excel y PowerPoint cuando se van a mirar: el paquete, su XML como árbol y los
//! colores del tema. Para el índice basta recorrer el texto (`office`); aquí importa la estructura.
//!
//! Todo está acotado: nodos, profundidad y bytes de cada parte.

use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::office::{self, Zip};
use crate::{ExtractError, plain};

pub const MAX_NODES: usize = 400_000;
const MAX_DEPTH: usize = 120;
const MAX_ATTRS: usize = 64;
const MAX_IMAGE: u64 = 64 * 1024 * 1024;

pub type Rgb = [u8; 3];

/// Un elemento, sin el prefijo de su nombre. Los atributos sí lo conservan: `id` y `r:id` conviven.
#[derive(Debug, Default)]
pub struct Node {
    pub name: String,
    attrs: Vec<(String, String)>,
    pub kids: Vec<Node>,
    pub text: String,
}

impl Node {
    fn new(e: &BytesStart<'_>) -> Self {
        let attrs = e.attributes().flatten().take(MAX_ATTRS);
        let attrs = attrs.map(|a| (a.key.as_ref().to_string(), plain::html(&a.value).s)).collect();
        Self { name: e.local_name().as_ref().to_string(), attrs, ..Self::default() }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        let same = |k: &str| k == name || !name.contains(':') && k.rsplit(':').next() == Some(name);
        let exact = self.attrs.iter().find(|(k, _)| k == name);
        exact.or_else(|| self.attrs.iter().find(|(k, _)| same(k))).map(|(_, v)| v.as_str())
    }

    pub fn num(&self, name: &str) -> Option<f32> {
        self.attr(name)?.parse().ok().filter(|v: &f32| v.is_finite())
    }

    /// `<w:b/>` o `<w:b w:val="1"/>`.
    pub fn on(&self) -> bool {
        !matches!(self.attr("val"), Some("0" | "false" | "off" | "none"))
    }

    pub fn kid(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find(|k| k.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.kids.iter().filter(move |k| k.name == name)
    }

    pub fn path(&self, names: &[&str]) -> Option<&Node> {
        names.iter().try_fold(self, |n, name| n.kid(name))
    }

    /// El primero con ese nombre, a cualquier profundidad.
    pub fn find(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find_map(|k| if k.name == name { Some(k) } else { k.find(name) })
    }
}

/// Lee un árbol. Lo cortado o de más se queda fuera y se avisa con `true`.
pub fn tree(src: impl BufRead, max: usize) -> Result<(Node, bool), ExtractError> {
    let mut xml = Reader::from_reader(src);
    xml.config_mut().check_end_names = false;
    let mut buf = Vec::new();
    let mut stack = vec![Node::default()];
    let (mut n, mut skip, mut cut) = (0usize, 0usize, false);
    loop {
        let ev = match xml.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(e) if n == 0 => return Err(e.into()),
            Err(_) => {
                cut = true;
                break;
            }
        };
        match ev {
            Event::Eof => break,
            Event::Start(e) => {
                n += 1;
                // `Fallback` repite lo de `Choice`.
                if skip > 0 || stack.len() >= MAX_DEPTH || e.local_name().as_ref() == "Fallback" {
                    cut |= stack.len() >= MAX_DEPTH;
                    skip += 1;
                } else if n >= max {
                    cut = true;
                    break;
                } else {
                    stack.push(Node::new(&e));
                }
            }
            Event::Empty(e) if skip == 0 => {
                n += 1;
                if n >= max {
                    cut = true;
                    break;
                }
                if let Some(top) = stack.last_mut() {
                    top.kids.push(Node::new(&e));
                }
            }
            Event::End(_) if skip > 0 => skip -= 1,
            Event::End(_) => close(&mut stack),
            Event::Text(t) if skip == 0 => add_text(&mut stack, &t),
            Event::CData(t) if skip == 0 => add_text(&mut stack, &t),
            Event::GeneralRef(r) if skip == 0 => {
                if let Some(c) = plain::entity(&r) {
                    add_text(&mut stack, c.encode_utf8(&mut [0; 4]));
                }
            }
            _ => {}
        }
        buf.clear();
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    let mut root = stack.pop().unwrap_or_default();
    // Sin el nodo inventado que lo contiene todo.
    Ok((if root.kids.is_empty() { root } else { root.kids.swap_remove(0) }, cut))
}

/// Solo interesa el texto de estos; lo demás son espacios entre elementos.
/// El texto de un documento, y los datos de un libro.
fn has_text(name: &str) -> bool {
    matches!(name, "t" | "v" | "title" | "creator" | "publisher" | "language" | "description")
}

fn add_text(stack: &mut [Node], t: &str) {
    if let Some(top) = stack.last_mut().filter(|n| has_text(&n.name)) {
        top.text.push_str(t);
    }
}

fn close(stack: &mut Vec<Node>) {
    if stack.len() > 1
        && let Some(done) = stack.pop()
        && let Some(top) = stack.last_mut()
    {
        top.kids.push(done);
    }
}

/// Identificador → parte a la que apunta.
pub type Rels = HashMap<String, String>;

pub struct Package {
    pub zip: Zip,
}

impl Package {
    pub fn open(path: &Path) -> Result<Self, ExtractError> {
        Ok(Self { zip: office::open(std::fs::File::open(path)?)? })
    }

    /// El nombre real de una parte: la norma no distingue mayúsculas.
    pub fn part(&self, name: &str) -> Option<String> {
        if self.zip.index_for_name(name).is_some() {
            return Some(name.to_string());
        }
        let want = name.to_ascii_lowercase();
        office::parts(&self.zip, |n| n == want).into_iter().next()
    }

    pub fn tree(&mut self, name: &str, max: usize) -> Result<(Node, bool), ExtractError> {
        let real = self.part(name).ok_or_else(|| ExtractError::Other(format!("falta {name}")))?;
        tree(office::entry(&mut self.zip, &real)?, max)
    }

    /// Vacío si no está o no se entiende.
    pub fn maybe(&mut self, name: &str) -> Node {
        self.tree(name, MAX_NODES).map(|(n, _)| n).unwrap_or_default()
    }

    /// A qué apunta cada identificador de `part`.
    pub fn rels(&mut self, part: &str) -> Rels {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let n = self.maybe(&format!("{dir}/_rels/{file}.rels"));
        let of = |r: &Node| {
            let inside = r.attr("TargetMode") != Some("External");
            Some((r.attr("Id")?.to_string(), resolve(dir, r.attr("Target").filter(|_| inside)?)))
        };
        n.all("Relationship").filter_map(of).collect()
    }

    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let real = self.part(name)?;
        let mut v = Vec::new();
        office::entry(&mut self.zip, &real).ok()?.take(MAX_IMAGE).read_to_end(&mut v).ok()?;
        Some(v)
    }
}

/// `../media/a.png` desde `ppt/slides` es `ppt/media/a.png`.
fn resolve(dir: &str, target: &str) -> String {
    let base = if target.starts_with('/') { "" } else { dir };
    let mut out: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

/// Los doce colores del tema: `dk1`, `lt1`, `accent1`…
#[derive(Clone, Debug, Default)]
pub struct Theme(HashMap<String, Rgb>);

impl Theme {
    pub fn new(theme: &Node) -> Self {
        let scheme = theme.path(&["themeElements", "clrScheme"]);
        let of = |n: &Node| {
            let v = n.kids.first()?;
            Some((n.name.clone(), hex(v.attr("lastClr").or(v.attr("val"))?)?))
        };
        Self(scheme.map(|s| s.kids.iter().filter_map(of).collect()).unwrap_or_default())
    }

    pub fn get(&self, name: &str) -> Rgb {
        let name = match name {
            "bg1" => "lt1",
            "tx1" => "dk1",
            "bg2" => "lt2",
            "tx2" => "dk2",
            n => n,
        };
        self.0.get(name).copied().unwrap_or(match name {
            "lt1" => [255; 3],
            "lt2" => [0xe7, 0xe6, 0xe6],
            "dk1" => [0; 3],
            "dk2" => [0x44, 0x54, 0x6a],
            "accent2" => [0xed, 0x7d, 0x31],
            _ => [0x44, 0x72, 0xc4],
        })
    }

    /// El color por su número en Excel, que cambia de lugar claros y oscuros.
    pub fn index(&self, i: usize) -> Rgb {
        const ORDER: [&str; 12] = [
            "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6", "hlink",
            "folHlink",
        ];
        self.get(ORDER.get(i).copied().unwrap_or("dk1"))
    }
}

pub fn hex(s: &str) -> Option<Rgb> {
    // Excel antepone la transparencia.
    let s = s.get(s.len().checked_sub(6)?..)?;
    let v = u32::from_str_radix(s, 16).ok()?.to_be_bytes();
    Some([v[1], v[2], v[3]])
}

/// Aclara u oscurece: la luminosidad por `mul`, más `add`.
pub fn luminance(c: Rgb, mul: f32, add: f32) -> Rgb {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-4) };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let l = (l * mul + add).clamp(0.0, 1.0);
    let k = (1.0 - (2.0 * l - 1.0).abs()) * s.min(1.0);
    let x = k * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u8 {
        0 => (k, x, 0.0),
        1 => (x, k, 0.0),
        2 => (0.0, k, x),
        3 => (0.0, x, k),
        4 => (x, 0.0, k),
        _ => (k, 0.0, x),
    };
    [r, g, b].map(|v| ((v + l - k / 2.0) * 255.0).round().clamp(0.0, 255.0) as u8)
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let of = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round().clamp(0.0, 255.0) as u8;
    [of(a[0], b[0]), of(a[1], b[1]), of(a[2], b[2])]
}

/// ¿Pide letra clara encima?
pub fn is_dark(c: Rgb) -> bool {
    0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2]) < 140.0
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn arbol() {
        let src = "<w:a x='1' r:id='r9' id='7'><w:t>uno &amp; dos</w:t> <b w:val='0'/><mc:Fallback><w:t>no</w:t></mc:Fallback></w:a>";
        let (n, cut) = tree(src.as_bytes(), 100).unwrap();
        assert!(!cut && n.name == "a");
        assert_eq!((n.attr("r:id"), n.attr("id")), (Some("r9"), Some("7")));
        assert_eq!(n.kid("t").unwrap().text, "uno & dos");
        assert!(!n.kid("b").unwrap().on() && n.find("Fallback").is_none());
        // Cortado, demasiado grande o demasiado hondo.
        assert!(tree("<a><t>hola".as_bytes(), 100).is_ok());
        assert!(tree("<a>".repeat(50_000).as_bytes(), 1000).unwrap().1);
        tree("<a>".repeat(50_000).as_bytes(), usize::MAX).unwrap();
    }

    #[test]
    fn rutas_y_colores() {
        assert_eq!(resolve("ppt/slides", "../media/a.png"), "ppt/media/a.png");
        assert_eq!(resolve("ppt/slides", "/ppt/x.xml"), "ppt/x.xml");
        assert_eq!(resolve("", "../../x"), "x");
        assert_eq!(hex("FF102030"), Some([0x10, 0x20, 0x30]));
        assert!(hex("ñ2").is_none() && hex("zzzzzz").is_none());
        assert_eq!(luminance([200, 30, 30], 1.0, 0.0), [200, 30, 30]);
        assert_eq!(luminance([0, 0, 0], 0.5, 0.5), [128; 3]);
    }
}

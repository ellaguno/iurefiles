//! Un documento de Word como bloques con formato: títulos, listas numeradas, tablas e imágenes. No es el
//! acomodo de página de Word; es para leerlo sin abrirlo.

use std::collections::HashMap;

use crate::ooxml::{MAX_NODES, Node, Package};
use crate::view::{Block, BlockKind, MAX_BLOCKS, MAX_DEPTH, style};
use crate::{ExtractError, MAX_TEXT};

/// Un punto mide 12 700 EMU.
const EMU: f32 = 12_700.0;

pub struct Word {
    pub blocks: Vec<Block>,
    /// Partes de las imágenes, en el orden de [`BlockKind::Imagen`].
    pub images: Vec<String>,
    pub cut: bool,
}

#[derive(Clone, Default)]
struct Style {
    base: Option<String>,
    heading: Option<u8>,
    bold: Option<bool>,
    italic: Option<bool>,
    align: Option<u8>,
    list: Option<(String, usize)>,
}

struct Level {
    format: String,
    text: String,
    start: u32,
}

struct Reader {
    styles: HashMap<String, Style>,
    /// Lista → la que define sus niveles.
    lists: HashMap<String, String>,
    levels: HashMap<String, Vec<Level>>,
    counts: HashMap<String, [u32; 9]>,
    rels: crate::ooxml::Rels,
    images: Vec<String>,
    out: Vec<Block>,
    /// Letras que faltan para el máximo.
    left: usize,
}

pub fn read(pack: &mut Package) -> Result<Word, ExtractError> {
    let main = ["word/document.xml", "word/document2.xml"].into_iter().find_map(|n| pack.part(n));
    let main = main.ok_or_else(|| ExtractError::Other("no contiene un documento de Word".into()))?;
    let (doc, cut) = pack.tree(&main, MAX_NODES)?;
    let numbering = pack.maybe("word/numbering.xml");
    let mut r = Reader {
        styles: styles(&pack.maybe("word/styles.xml")),
        lists: numbering
            .all("num")
            .filter_map(|n| Some((n.attr("numId")?.into(), n.kid("abstractNumId")?.attr("val")?.into())))
            .collect(),
        levels: numbering
            .all("abstractNum")
            .filter_map(|n| Some((n.attr("abstractNumId")?.to_string(), n.all("lvl").map(level).collect())))
            .collect(),
        counts: HashMap::new(),
        rels: pack.rels(&main),
        images: Vec::new(),
        out: Vec::new(),
        left: MAX_TEXT,
    };
    if let Some(b) = doc.kid("body") {
        r.body(b, 0);
    }
    let cut = cut || r.full();
    Ok(Word { blocks: r.out, images: r.images, cut })
}

fn val<'a>(n: &'a Node, name: &str) -> Option<&'a str> {
    n.kid(name)?.attr("val")
}

fn align(n: &Node) -> Option<u8> {
    Some(match val(n, "jc")? {
        "center" => 1,
        "right" | "end" => 2,
        _ => 0,
    })
}

fn list_of(ppr: &Node) -> Option<(String, usize)> {
    let n = ppr.kid("numPr")?;
    Some((val(n, "numId")?.to_string(), val(n, "ilvl").and_then(|v| v.parse().ok()).unwrap_or(0).min(8)))
}

fn styles(n: &Node) -> HashMap<String, Style> {
    let of = |s: &Node| {
        let name = val(s, "name").unwrap_or_default().to_lowercase();
        let none = Node::default();
        let (p, r) = (s.kid("pPr").unwrap_or(&none), s.kid("rPr").unwrap_or(&none));
        let heading = match name.as_str() {
            "title" => Some(1),
            "subtitle" => Some(3),
            n => n.strip_prefix("heading ").and_then(|n| n.parse::<u8>().ok()).map(|n| n.clamp(1, 6)),
        };
        let style = Style {
            base: val(s, "basedOn").map(str::to_string),
            heading,
            bold: r.kid("b").map(Node::on),
            italic: r.kid("i").map(Node::on),
            align: align(p),
            list: list_of(p),
        };
        Some((s.attr("styleId")?.to_string(), style))
    };
    n.all("style").filter_map(of).collect()
}

fn level(n: &Node) -> Level {
    Level {
        format: val(n, "numFmt").unwrap_or("decimal").to_string(),
        text: val(n, "lvlText").unwrap_or_default().to_string(),
        start: val(n, "start").and_then(|v| v.parse().ok()).unwrap_or(1),
    }
}

/// El número con su forma: `3`, `c`, `III`…
fn numeral(n: u32, format: &str) -> String {
    let letter = |n: u32| {
        let c = char::from(b'a' + u8::try_from((n.max(1) - 1) % 26).unwrap_or(0));
        c.to_string().repeat(((n.max(1) - 1) / 26 + 1).min(4) as usize)
    };
    match format {
        "lowerLetter" => letter(n),
        "upperLetter" => letter(n).to_uppercase(),
        "lowerRoman" => roman(n).to_lowercase(),
        "upperRoman" => roman(n),
        "none" => String::new(),
        _ => n.to_string(),
    }
}

fn roman(mut n: u32) -> String {
    const T: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    n = n.min(3999);
    for (v, r) in T {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// Lo que se va juntando de un párrafo.
#[derive(Default)]
struct Para<'a> {
    text: String,
    spans: Vec<(u32, u32, u8)>,
    images: Vec<(u16, u16)>,
    /// Cuadros de texto anclados aquí: van después.
    boxes: Vec<&'a Node>,
}

impl Para<'_> {
    fn push(&mut self, t: &str, style: u8) {
        let from = self.text.len();
        self.text.push_str(t);
        let (Ok(a), Ok(b)) = (u32::try_from(from), u32::try_from(self.text.len())) else { return };
        match self.spans.last_mut() {
            Some((_, end, s)) if *s == style && *end == a => *end = b,
            _ if style != 0 && a < b => self.spans.push((a, b, style)),
            _ => {}
        }
    }
}

impl Reader {
    fn style(&self, id: Option<&str>) -> Style {
        let mut out = Style::default();
        let mut next = id.map(str::to_string);
        // La cadena de estilos puede morderse la cola.
        for _ in 0..12 {
            let Some(s) = next.take().and_then(|id| self.styles.get(&id)) else { break };
            out.heading = out.heading.or(s.heading);
            out.bold = out.bold.or(s.bold);
            out.italic = out.italic.or(s.italic);
            out.align = out.align.or(s.align);
            out.list = out.list.or_else(|| s.list.clone());
            next.clone_from(&s.base);
        }
        out
    }

    fn full(&self) -> bool {
        self.out.len() >= MAX_BLOCKS || self.left == 0
    }

    fn add(&mut self, b: Block) {
        // Con su formato, cada trozo pesa bastante más que sus letras.
        let cells = b.cells.iter().map(|c| c.0.len() + 40 * (c.1.len() + 1)).sum::<usize>();
        self.left = self.left.saturating_sub(b.text.len() + 40 * (b.spans.len() + 1) + cells);
        self.out.push(b);
    }

    fn body(&mut self, n: &Node, deep: usize) {
        for k in &n.kids {
            if self.full() {
                return;
            }
            match k.name.as_str() {
                "p" => self.para(k, deep),
                "tbl" => self.table(k),
                "sectPr" | "del" | "moveFrom" => {}
                _ => self.body(k, deep),
            }
        }
    }

    fn para(&mut self, p: &Node, deep: usize) {
        let none = Node::default();
        let ppr = p.kid("pPr").unwrap_or(&none);
        let st = self.style(val(ppr, "pStyle"));
        let base = if st.bold == Some(true) { style::BOLD } else { 0 }
            | if st.italic == Some(true) { style::ITALIC } else { 0 };
        let mut para = Para::default();
        self.runs(p, base, 0, &mut para);
        let outline = val(ppr, "outlineLvl").and_then(|v| v.parse::<u8>().ok()).filter(|n| *n < 9);
        let heading = st.heading.or(outline.map(|n| (n + 1).min(6)));
        let mut b = Block::new(heading.map_or(BlockKind::Parrafo, BlockKind::Titulo));
        b.align = align(ppr).or(st.align).unwrap_or(0);
        let (text, spans) = (std::mem::take(&mut para.text), std::mem::take(&mut para.spans));
        if !text.trim().is_empty() {
            (b.text, b.spans) = (text, spans);
            if let Some((mark, lvl)) = list_of(ppr).or(st.list).and_then(|(id, lvl)| Some((self.mark(&id, lvl)?, lvl)))
            {
                // Un número largo («10.2.») o de un título va con el texto; no cabe en la sangría.
                if heading.is_some() || mark.chars().count() > 3 {
                    let add = u32::try_from(mark.len() + 1).unwrap_or(0);
                    b.text = format!("{mark} {}", b.text);
                    b.spans.iter_mut().for_each(|s| (s.0, s.1) = (s.0 + add, s.1 + add));
                    b.depth = if heading.is_some() { 0 } else { u8::try_from(lvl).unwrap_or(0).min(MAX_DEPTH) };
                } else {
                    b.mark = mark;
                    b.depth = u8::try_from(lvl + 1).unwrap_or(1).min(MAX_DEPTH);
                }
            }
            self.add(b);
        }
        for (i, w) in para.images {
            let mut b = Block::new(BlockKind::Imagen(i, w));
            b.align = align(ppr).or(self.style(val(ppr, "pStyle")).align).unwrap_or(0);
            self.add(b);
        }
        for x in para.boxes.into_iter().filter(|_| deep < 3) {
            self.body(x, deep + 1);
        }
    }

    /// La viñeta o el número que toca; `None` si la lista no lleva.
    fn mark(&mut self, id: &str, lvl: usize) -> Option<String> {
        let def = self.lists.get(id)?;
        let levels = self.levels.get(def)?;
        let l = levels.get(lvl)?;
        if l.format == "bullet" {
            return Some("•".into());
        }
        let starts = |i: usize| levels.get(i).map_or(1, |l| l.start);
        let counts = self.counts.entry(def.clone()).or_default();
        if let Some(c) = counts.get_mut(lvl) {
            *c = if *c == 0 { l.start } else { c.saturating_add(1) };
        }
        counts.iter_mut().skip(lvl + 1).for_each(|c| *c = 0);
        let mut out = String::new();
        let mut it = l.text.chars().peekable();
        while let Some(c) = it.next() {
            match it.peek().and_then(|d| d.to_digit(10)).filter(|d| c == '%' && *d > 0) {
                Some(d) => {
                    it.next();
                    let i = d as usize - 1;
                    let n = counts.get(i).copied().filter(|n| *n > 0).unwrap_or_else(|| starts(i));
                    out.push_str(&numeral(n, levels.get(i).map_or("decimal", |l| &l.format)));
                }
                None => out.push(c),
            }
        }
        let out = out.trim().to_string();
        (!out.is_empty()).then_some(out)
    }

    fn runs<'a>(&mut self, n: &'a Node, base: u8, extra: u8, out: &mut Para<'a>) {
        for k in &n.kids {
            match k.name.as_str() {
                "r" => {
                    let style = k.kid("rPr").map_or(Some(base), |p| run_style(p, base));
                    if let Some(s) = style {
                        self.run(k, s | extra, out);
                    }
                }
                "hyperlink" => self.runs(k, base, extra | style::LINK, out),
                "pPr" | "del" | "moveFrom" | "p" | "tbl" => {}
                _ => self.runs(k, base, extra, out),
            }
        }
    }

    fn run<'a>(&mut self, r: &'a Node, style: u8, out: &mut Para<'a>) {
        for k in &r.kids {
            match k.name.as_str() {
                "t" => out.push(&k.text, style),
                "tab" => out.push("\t", style),
                "br" | "cr" if k.attr("type").is_none_or(|t| t == "textWrapping") => out.push("\n", style),
                "noBreakHyphen" => out.push("-", style),
                "sym" => out.push("•", style),
                "drawing" | "pict" | "object" => self.drawing(k, out),
                "AlternateContent" | "Choice" => self.run(k, style, out),
                _ => {}
            }
        }
    }

    fn drawing<'a>(&mut self, n: &'a Node, out: &mut Para<'a>) {
        if let Some(t) = n.find("txbxContent") {
            out.boxes.push(t);
        }
        let blip = n.find("blip").and_then(|b| b.attr("embed"));
        let id = blip.or_else(|| n.find("imagedata").and_then(|b| b.attr("r:id")));
        let Some(part) = id.and_then(|id| self.rels.get(id)) else { return };
        let width = n.find("extent").and_then(|e| e.num("cx")).unwrap_or(0.0) / EMU;
        if let Ok(i) = u16::try_from(self.images.len()) {
            self.images.push(part.clone());
            out.images.push((i, width.clamp(0.0, 2000.0) as u16));
        }
    }

    fn table(&mut self, t: &Node) {
        let rows: Vec<&Node> = t.all("tr").take(2_000).collect();
        let span = |c: &Node| {
            let n = c.path(&["tcPr", "gridSpan"]).and_then(|g| g.num("val")).unwrap_or(1.0);
            n.clamp(1.0, 60.0) as usize
        };
        let cols = rows.iter().map(|r| r.all("tc").map(span).sum::<usize>()).max().unwrap_or(0).min(60);
        if cols == 0 {
            return;
        }
        let mut b = Block::new(BlockKind::Tabla(cols as u16));
        for r in rows {
            let from = b.cells.len();
            for c in r.all("tc") {
                let mut cell = Para::default();
                let mut inner = Vec::new();
                paragraphs(c, &mut inner);
                for p in inner {
                    if !cell.text.is_empty() {
                        cell.push("\n", 0);
                    }
                    let st = self.style(p.path(&["pPr", "pStyle"]).and_then(|s| s.attr("val")));
                    self.runs(p, if st.bold == Some(true) { style::BOLD } else { 0 }, 0, &mut cell);
                }
                b.cells.push((cell.text, cell.spans));
                b.cells.extend((1..span(c)).map(|_| Default::default()));
            }
            b.cells.resize(from + cols, Default::default());
        }
        // Una tabla de un solo cuadro es un recuadro, no una tabla.
        if cols == 1 && b.cells.len() == 1 {
            let (text, spans) = b.cells.swap_remove(0);
            b = Block { text, spans, quote: true, ..Block::new(BlockKind::Parrafo) };
        }
        self.add(b);
    }
}

/// Los párrafos de una celda, también los de sus tablas interiores.
fn paragraphs<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
    for k in &n.kids {
        if k.name == "p" { out.push(k) } else { paragraphs(k, out) }
    }
}

/// `None` si está oculto.
fn run_style(p: &Node, base: u8) -> Option<u8> {
    if p.kid("vanish").is_some_and(Node::on) {
        return None;
    }
    let mut s = base;
    for (name, bit) in [
        ("b", style::BOLD),
        ("i", style::ITALIC),
        ("strike", style::STRIKE),
        ("dstrike", style::STRIKE),
        ("u", style::UNDER),
    ] {
        match p.kid(name).map(Node::on) {
            Some(true) => s |= bit,
            Some(false) => s &= !bit,
            None => {}
        }
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeros_de_lista() {
        assert_eq!(["decimal", "lowerLetter", "upperRoman"].map(|f| numeral(4, f)), ["4", "d", "IV"]);
        assert_eq!((numeral(28, "upperLetter"), numeral(0, "lowerLetter")), ("BB".into(), "a".into()));
        assert_eq!(roman(1994), "MCMXCIV");
    }
}

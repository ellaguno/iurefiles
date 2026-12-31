//! Un archivo de texto listo para mirarse: código con colores, Markdown con formato, o el aviso de que
//! es binario. Se decide por su contenido: el nombre solo ayuda a elegir el lenguaje.
//!
//! Corre en el proceso lector. Las gramáticas usan expresiones regulares que un archivo malicioso puede
//! volver lentas; aquí eso no detiene la ventana.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::card::Card;
use crate::ooxml::Package;
use crate::{ExtractError, card, picture, plain, sheets, word};

/// Lo que se muestra de un archivo, en bytes.
const MAX_VIEW: usize = 512 * 1024;
const MAX_LINES: usize = 8_000;
/// Una línea más larga ya no se colorea.
const MAX_LINE: usize = 2_000;
const MAX_TIME: Duration = Duration::from_secs(2);
pub(crate) const MAX_BLOCKS: usize = 20_000;
/// Listas y citas anidadas.
pub(crate) const MAX_DEPTH: u8 = 8;
/// Imágenes de un documento que se incluyen, su lado mayor y lo que pesan juntas.
const MAX_IMAGES: usize = 30;
const IMAGE_PX: u32 = 900;
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// Clases de un trozo de código. 0: sin color.
pub mod class {
    pub const COMMENT: u8 = 1;
    pub const STRING: u8 = 2;
    pub const NUMBER: u8 = 3;
    pub const KEYWORD: u8 = 4;
    pub const FUNCTION: u8 = 5;
    pub const TYPE: u8 = 6;
}

/// Estilos de un trozo de Markdown o de Word; se combinan.
pub mod style {
    pub const BOLD: u8 = 1;
    pub const ITALIC: u8 = 2;
    pub const CODE: u8 = 4;
    pub const LINK: u8 = 8;
    pub const STRIKE: u8 = 16;
    pub const UNDER: u8 = 32;
}

/// Estilos de una celda. Los de alineación se excluyen.
pub mod cell {
    pub const RIGHT: u8 = 1;
    pub const CENTER: u8 = 2;
    pub const BOLD: u8 = 4;
}

/// De, hasta (en bytes) y clase o estilo.
pub type Span = (u32, u32, u8);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewKind {
    /// Texto corrido.
    #[default]
    Texto,
    /// Código, configuración, datos: con letra fija y números de línea.
    Codigo,
    Markdown,
    Binario,
    /// Word: bloques con formato, como Markdown.
    Documento,
    /// Excel o CSV: una o varias cuadrículas.
    Hoja,
    /// Ni texto ni imagen: sus datos y lo que lleva dentro, en `card`.
    Ficha,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub kind: ViewKind,
    /// El texto tal como está en el archivo.
    pub text: String,
    /// Colores de `text`, si es código.
    pub spans: Vec<Span>,
    /// El contenido con formato, si es Markdown.
    pub blocks: Vec<Block>,
    /// Lenguaje reconocido.
    pub language: Option<String>,
    pub encoding: String,
    /// De un binario, el formato que delatan sus primeros bytes.
    pub format: Option<String>,
    /// Solo se incluye la primera parte.
    pub cut: bool,
    /// Las imágenes de un documento, en JPEG. Vacías las que no se pudieron leer.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Photo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sheets: Vec<Sheet>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<Box<Card>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Photo(#[serde(with = "crate::picture::b64")] pub Vec<u8>);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sheet {
    pub name: String,
    /// Ancho de cada columna, en letras; 0 si está oculta.
    pub widths: Vec<f32>,
    /// Cada renglón llega hasta su última celda con algo.
    pub rows: Vec<Vec<Cell>>,
    pub cut: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    #[serde(rename = "t", default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Uno o varios de [`cell`].
    #[serde(rename = "s", default, skip_serializing_if = "is_zero")]
    pub style: u8,
    #[serde(rename = "f", default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<[u8; 3]>,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockKind {
    /// Nivel, de 1 a 6.
    Titulo(u8),
    Parrafo,
    /// Con colores: sus trozos llevan [`class`], no [`style`].
    Codigo,
    Regla,
    /// Columnas; las celdas van en `cells`, por renglones y con el encabezado primero.
    Tabla(u16),
    /// Cuál de las imágenes, y su ancho en puntos (0 si no se sabe).
    Imagen(u16, u16),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub kind: BlockKind,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub spans: Vec<Span>,
    /// Sangría por listas.
    #[serde(default)]
    pub depth: u8,
    #[serde(default)]
    pub quote: bool,
    /// La viñeta o el número, en el primer párrafo de un punto.
    #[serde(default)]
    pub mark: String,
    #[serde(default)]
    pub cells: Vec<(String, Vec<Span>)>,
    /// 0, a la izquierda; 1, al centro; 2, a la derecha.
    #[serde(default)]
    pub align: u8,
}

impl Block {
    pub(crate) fn new(kind: BlockKind) -> Self {
        Self {
            kind,
            text: String::new(),
            spans: Vec::new(),
            depth: 0,
            quote: false,
            mark: String::new(),
            cells: Vec::new(),
            align: 0,
        }
    }
}

/// 0 → `A`, 27 → `AB`.
pub fn letters(mut i: usize) -> String {
    let mut out = String::new();
    loop {
        out.insert(0, char::from(b'A' + u8::try_from(i % 26).unwrap_or(0)));
        i /= 26;
        if i == 0 {
            return out;
        }
        i -= 1;
    }
}

/// ¿Es un documento de Office que se muestra por dentro?
pub(crate) fn is_word(ext: &str) -> bool {
    matches!(ext, "docx" | "docm" | "dotx")
}

pub(crate) fn is_excel(ext: &str) -> bool {
    matches!(ext, "xlsx" | "xlsm" | "xltx")
}

pub(crate) fn view(path: &Path, ext: &str) -> Result<View, ExtractError> {
    if is_word(ext) {
        let mut pack = Package::open(path)?;
        let w = word::read(&mut pack)?;
        let images = photos(&mut pack, &w.images);
        return Ok(View { kind: ViewKind::Documento, blocks: w.blocks, cut: w.cut, images, ..View::default() });
    }
    if is_excel(ext) {
        let sheets = sheets::xlsx(&mut Package::open(path)?, false)?;
        let cut = sheets.iter().any(|s| s.cut);
        return Ok(View { kind: ViewKind::Hoja, sheets, cut, ..View::default() });
    }
    // Si por dentro está dañado, al menos se dice qué es.
    match card::view(path, ext) {
        Ok(Some(v)) => Ok(v),
        Err(ExtractError::Protected) => Err(ExtractError::Protected),
        _ => text(path, ext),
    }
}

fn photos(pack: &mut Package, parts: &[String]) -> Vec<Photo> {
    let until = Instant::now() + Duration::from_secs(6);
    let mut left = MAX_IMAGE_BYTES;
    let mut one = |part: &String| {
        if left == 0 || Instant::now() > until {
            return Photo::default();
        }
        let jpeg = pack.bytes(part).and_then(|b| picture::small_jpeg(b, IMAGE_PX).ok()).unwrap_or_default();
        left = left.saturating_sub(jpeg.len());
        Photo(jpeg)
    };
    parts.iter().take(MAX_IMAGES).map(&mut one).collect()
}

/// Lo que se decide por su contenido.
pub(crate) fn text(path: &Path, ext: &str) -> Result<View, ExtractError> {
    let mut bytes = Vec::new();
    File::open(path)?.take(MAX_VIEW as u64 + 1).read_to_end(&mut bytes)?;
    let cut = bytes.len() > MAX_VIEW;
    bytes.truncate(MAX_VIEW);
    if cut {
        // Sin dejar una letra a medias.
        let end = bytes.iter().rposition(|b| *b == b'\n').filter(|i| *i > MAX_VIEW / 2);
        bytes.truncate(end.map_or(MAX_VIEW & !1, |i| i + 1));
    }
    if is_binary(&bytes) {
        let format = magic(&bytes).map(str::to_string);
        return Ok(View { kind: ViewKind::Binario, format, ..View::default() });
    }
    let encoding = encoding(&bytes).to_string();
    let text = plain::decode(&bytes).replace("\r\n", "\n");
    let mut v = View { text, encoding, cut, ..View::default() };
    if matches!(ext, "md" | "markdown" | "mdown" | "mkd") {
        v.kind = ViewKind::Markdown;
        v.blocks = markdown(&v.text);
        return Ok(v);
    }
    if matches!(ext, "csv" | "tsv") {
        let sheet = sheets::csv(&v.text, ext);
        // De una sola columna no es una tabla: se lee como texto.
        if sheet.widths.len() > 1 {
            v.kind = ViewKind::Hoja;
            v.cut |= sheet.cut;
            v.sheets = vec![sheet];
        }
        return Ok(v);
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if is_prose(&name, ext) {
        return Ok(v);
    }
    v.kind = ViewKind::Codigo;
    if let Some(s) = find_syntax(&name, ext, &v.text) {
        v.language = Some(s.name.clone());
        v.spans = color(s, &v.text, Instant::now() + MAX_TIME);
    } else if let Some(s) = guess(&v.text).and_then(|g| syntaxes().find_syntax_by_extension(g)) {
        // Se parece, pero no se afirma que lo sea.
        v.spans = color(s, &v.text, Instant::now() + MAX_TIME);
    }
    Ok(v)
}

/// Lo que se lee de corrido y no por renglones.
fn is_prose(name: &str, ext: &str) -> bool {
    const NAMES: [&str; 9] =
        ["readme", "license", "licence", "copying", "notice", "authors", "changelog", "leeme", "licencia"];
    matches!(ext, "txt" | "text" | "org" | "rst")
        || !name.contains('.') && NAMES.contains(&name.to_lowercase().as_str())
}

/// Con ceros (salvo UTF-16 con su marca) o demasiados caracteres de control no es texto.
fn is_binary(bytes: &[u8]) -> bool {
    if encoding_rs::Encoding::for_bom(bytes).is_some() {
        return false;
    }
    let head = bytes.get(..bytes.len().min(16 * 1024)).unwrap_or_default();
    if head.contains(&0) || head.starts_with(b"%PDF-") {
        return true;
    }
    if magic(head).is_some() && matches!(std::str::from_utf8(head), Err(e) if e.error_len().is_some()) {
        return true;
    }
    // Los colores de terminal (27) sí aparecen en registros.
    let odd = head.iter().filter(|b| **b < 32 && !matches!(**b, 8..=13 | 27)).count();
    odd * 50 > head.len()
}

fn encoding(bytes: &[u8]) -> &'static str {
    if let Some((e, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return e.name();
    }
    match std::str::from_utf8(bytes) {
        Err(e) if e.error_len().is_some() => "Windows-1252",
        _ => "UTF-8",
    }
}

/// Formatos que se reconocen por su principio.
fn magic(b: &[u8]) -> Option<&'static str> {
    const TABLE: [(&[u8], &str); 24] = [
        (b"\x7fELF", "elf"),
        (b"MZ\x90", "exe"),
        (b"\xcf\xfa\xed\xfe", "macho"),
        (b"\xca\xfe\xba\xbe", "macho"),
        (b"SQLite format 3\0", "sqlite"),
        (b"PK\x03\x04", "zip"),
        (b"\x1f\x8b", "comprimido"),
        (b"BZh", "comprimido"),
        (b"\xfd7zXZ\0", "comprimido"),
        (b"\x28\xb5\x2f\xfd", "comprimido"),
        (b"7z\xbc\xaf\x27\x1c", "comprimido"),
        (b"Rar!\x1a\x07", "comprimido"),
        (b"%PDF-", "pdf"),
        (b"\x89PNG\r\n", "imagen"),
        (b"\xff\xd8\xff", "imagen"),
        (b"GIF8", "imagen"),
        (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", "office"),
        (b"\0asm", "wasm"),
        (b"\0\x01\0\0\0", "letra"),
        (b"OTTO", "letra"),
        (b"wOF", "letra"),
        (b"ID3", "audio"),
        (b"OggS", "audio"),
        (b"fLaC", "audio"),
    ];
    TABLE.iter().find(|(m, _)| b.starts_with(m)).map(|(_, n)| *n)
}

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

fn find_syntax(name: &str, ext: &str, text: &str) -> Option<&'static SyntaxReference> {
    let ss = syntaxes();
    // Los que no traen gramática propia usan la de uno parecido.
    let like = match ext {
        "service" | "desktop" | "timer" | "socket" | "mount" | "conf" | "cfg" | "cnf" | "inf" | "editorconfig" => "ini",
        "jsonc" | "json5" | "geojson" | "webmanifest" | "ipynb" => "json",
        "mjs" | "cjs" => "js",
        "zsh" | "ksh" => "sh",
        "xsd" | "xsl" | "xslt" | "plist" | "svg" | "rss" | "kml" | "gpx" | "csproj" | "xaml" => "xml",
        e => e,
    };
    let known = |t: &str| ss.find_syntax_by_extension(t).filter(|s| s.name != "Plain Text");
    // Algunas gramáticas se registran con el nombre completo: Makefile, Dockerfile, .bashrc.
    known(name)
        .or_else(|| known(ext))
        .or_else(|| known(like))
        .or_else(|| ss.find_syntax_by_first_line(text.lines().next().unwrap_or_default()))
}

/// La gramática que le queda a una configuración de tipo desconocido, por la forma de sus renglones.
fn guess(text: &str) -> Option<&'static str> {
    let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', ';'])).take(50);
    let first = lines().next()?;
    if first.starts_with("<?xml") || first.starts_with('<') && first.ends_with('>') {
        return Some("xml");
    }
    if matches!(first, "{" | "[") || first.starts_with("{\"") {
        return Some("json");
    }
    let key = |l: &str, sep: &str| {
        let k = l.split_once(sep).map(|(k, _)| k.trim_end());
        k.is_some_and(|k| !k.is_empty() && !k.contains(char::is_whitespace))
    };
    let (mut all, mut ini, mut yaml) = (0, 0, 0);
    for l in lines() {
        all += 1;
        ini += usize::from(l.starts_with('[') && l.ends_with(']') || key(l, "="));
        yaml += usize::from(l.starts_with("- ") || l.ends_with(':') || key(l, ": "));
    }
    // Casi todos: un registro también tiene renglones con «:».
    if ini * 5 >= all * 4 { Some("ini") } else { (yaml * 5 >= all * 4).then_some("yaml") }
}

/// La clase de cada ámbito de las gramáticas; gana el más interno.
fn class_of(stack: &ScopeStack) -> u8 {
    static TABLE: OnceLock<Vec<(Scope, u8)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        [
            ("comment", class::COMMENT),
            ("string", class::STRING),
            ("constant.numeric", class::NUMBER),
            ("constant.language", class::NUMBER),
            ("constant.character", class::STRING),
            ("keyword", class::KEYWORD),
            ("storage", class::KEYWORD),
            ("entity.name.tag", class::KEYWORD),
            ("entity.name.section", class::TYPE),
            ("entity.name.function", class::FUNCTION),
            ("support.function", class::FUNCTION),
            ("entity.other.attribute-name", class::FUNCTION),
            ("variable.other.key", class::FUNCTION),
            ("entity.name.type", class::TYPE),
            ("entity.name.class", class::TYPE),
            ("entity.name.struct", class::TYPE),
            ("support.type", class::TYPE),
            ("support.class", class::TYPE),
        ]
        .iter()
        .filter_map(|(s, c)| Scope::new(s).ok().map(|s| (s, *c)))
        .collect()
    });
    let hit = |s: &Scope| table.iter().find(|(p, _)| p.is_prefix_of(*s)).map(|(_, c)| *c);
    stack.as_slice().iter().rev().find_map(hit).unwrap_or(0)
}

/// Los colores de `code`. Se queda con lo que alcance a hacer antes de `until`.
fn color(syntax: &SyntaxReference, code: &str, until: Instant) -> Vec<Span> {
    let ss = syntaxes();
    let (mut state, mut stack) = (ParseState::new(syntax), ScopeStack::new());
    let mut out: Vec<Span> = Vec::new();
    let mut push = |from: usize, to: usize, c: u8| {
        let (Ok(from), Ok(to)) = (u32::try_from(from), u32::try_from(to)) else { return };
        if c == 0 || from >= to {
            return;
        }
        match out.last_mut() {
            Some((_, end, last)) if *last == c && *end == from => *end = to,
            _ => out.push((from, to, c)),
        }
    };
    let mut off = 0;
    for line in LinesWithEndings::from(code).take(MAX_LINES) {
        if line.len() > MAX_LINE || Instant::now() > until {
            break;
        }
        let Ok(ops) = state.parse_line(line, ss) else { break };
        let mut last = 0;
        for (i, op) in ops {
            let i = i.min(line.len());
            if i > last {
                push(off + last, off + i, class_of(&stack));
                last = i;
            }
            if stack.apply(&op).is_err() {
                return out;
            }
        }
        push(off + last, off + line.len(), class_of(&stack));
        off += line.len();
    }
    out
}

/// Va juntando los bloques de un Markdown.
#[derive(Default)]
struct Md {
    out: Vec<Block>,
    now: Option<Block>,
    style: u8,
    /// Una entrada por lista abierta: el número que sigue, si es numerada.
    lists: Vec<Option<u64>>,
    quotes: usize,
    mark: String,
    lang: String,
    table: Option<Block>,
}

impl Md {
    fn open(&mut self, kind: BlockKind) {
        self.close();
        let mut b = Block::new(kind);
        b.depth = u8::try_from(self.lists.len()).unwrap_or(MAX_DEPTH).min(MAX_DEPTH);
        b.quote = self.quotes > 0;
        b.mark = std::mem::take(&mut self.mark);
        self.now = Some(b);
    }

    fn close(&mut self) {
        if let Some(b) = self.now.take()
            && (!b.text.trim().is_empty() || !b.mark.is_empty() || b.kind == BlockKind::Regla)
        {
            self.out.push(b);
        }
    }

    fn push(&mut self, t: &str, extra: u8) {
        let style = self.style | extra;
        let (text, spans) = match &mut self.table {
            Some(tb) => match tb.cells.last_mut() {
                Some(c) => (&mut c.0, &mut c.1),
                None => return,
            },
            None => {
                if self.now.is_none() {
                    self.open(BlockKind::Parrafo);
                }
                match &mut self.now {
                    Some(b) => (&mut b.text, &mut b.spans),
                    None => return,
                }
            }
        };
        let from = text.len();
        text.push_str(t);
        if style != 0
            && let (Ok(a), Ok(b)) = (u32::try_from(from), u32::try_from(text.len()))
        {
            spans.push((a, b, style));
        }
    }
}

fn markdown(src: &str) -> Vec<Block> {
    let until = Instant::now() + MAX_TIME;
    let mut m = Md::default();
    let on = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    for e in Parser::new_ext(src, on) {
        if m.out.len() >= MAX_BLOCKS {
            break;
        }
        match e {
            Event::Start(Tag::Heading { level, .. }) => m.open(BlockKind::Titulo(level_of(level))),
            Event::Start(Tag::Paragraph) => m.open(BlockKind::Parrafo),
            Event::Start(Tag::CodeBlock(k)) => {
                m.open(BlockKind::Codigo);
                m.lang = match k {
                    CodeBlockKind::Fenced(l) => l.split([' ', ',']).next().unwrap_or_default().to_lowercase(),
                    CodeBlockKind::Indented => String::new(),
                };
            }
            Event::Start(Tag::MetadataBlock(_)) => {
                m.open(BlockKind::Codigo);
                m.lang = "yaml".into();
            }
            Event::End(TagEnd::CodeBlock | TagEnd::MetadataBlock(_)) => {
                if let Some(b) = &mut m.now {
                    b.text.truncate(b.text.trim_end().len());
                    let ss = syntaxes();
                    if let Some(s) = ss.find_syntax_by_token(&m.lang).filter(|_| !m.lang.is_empty()) {
                        b.spans = color(s, &b.text, until);
                    }
                }
                m.close();
            }
            Event::End(TagEnd::Heading(_) | TagEnd::Paragraph | TagEnd::Item) => m.close(),
            Event::Start(Tag::List(n)) => {
                m.close();
                m.lists.push(n);
            }
            Event::End(TagEnd::List(_)) => {
                m.close();
                m.lists.pop();
            }
            Event::Start(Tag::Item) => {
                m.close();
                m.mark = match m.lists.last_mut() {
                    Some(Some(n)) => {
                        *n = n.saturating_add(1);
                        format!("{}.", n.saturating_sub(1))
                    }
                    _ => "•".into(),
                };
            }
            Event::TaskListMarker(done) => {
                let box_ = if done { "☑" } else { "☐" };
                match &mut m.now {
                    Some(b) if b.text.is_empty() => b.mark = box_.into(),
                    _ => m.mark = box_.into(),
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                m.close();
                m.quotes += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                m.close();
                m.quotes = m.quotes.saturating_sub(1);
            }
            Event::Start(Tag::Table(cols)) => {
                m.close();
                m.table = Some(Block::new(BlockKind::Tabla(u16::try_from(cols.len()).unwrap_or(u16::MAX).max(1))));
            }
            Event::Start(Tag::TableCell) => {
                if let Some(t) = &mut m.table {
                    t.cells.push(Default::default());
                }
            }
            Event::End(TagEnd::Table) => m.out.extend(m.table.take()),
            Event::Rule => {
                m.open(BlockKind::Regla);
                m.close();
            }
            Event::Start(Tag::Strong) => m.style |= style::BOLD,
            Event::End(TagEnd::Strong) => m.style &= !style::BOLD,
            Event::Start(Tag::Emphasis) => m.style |= style::ITALIC,
            Event::End(TagEnd::Emphasis) => m.style &= !style::ITALIC,
            Event::Start(Tag::Strikethrough) => m.style |= style::STRIKE,
            Event::End(TagEnd::Strikethrough) => m.style &= !style::STRIKE,
            Event::Start(Tag::Link { .. }) => m.style |= style::LINK,
            Event::End(TagEnd::Link) => m.style &= !style::LINK,
            Event::Text(t) => {
                if m.now.as_ref().is_some_and(|b| b.kind == BlockKind::Codigo) {
                    if let Some(b) = &mut m.now {
                        b.text.push_str(&t);
                    }
                } else {
                    m.push(&t, 0);
                }
            }
            Event::Code(t) => m.push(&t, style::CODE),
            Event::SoftBreak => m.push(" ", 0),
            Event::HardBreak => m.push("\n", 0),
            // Del HTML incrustado se muestra solo su texto.
            Event::InlineHtml(t) if t.starts_with("<br") => m.push("\n", 0),
            Event::Html(t) => {
                let h = plain::html(&t).s;
                if !h.trim().is_empty() {
                    m.push(h.trim(), 0);
                }
            }
            _ => {}
        }
    }
    m.close();
    m.out.extend(m.table.take());
    m.out
}

fn level_of(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn of(name: &str, data: &[u8]) -> View {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(name);
        std::fs::write(&p, data).unwrap();
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        view(&p, &ext).unwrap()
    }

    fn class_at(v: &View, needle: &str) -> u8 {
        let at = v.text.find(needle).unwrap() as u32;
        v.spans.iter().find(|(a, b, _)| (*a..*b).contains(&at)).map_or(0, |s| s.2)
    }

    #[test]
    fn codigo_y_configuracion() {
        let v = of("a.rs", "// nota\nfn main() { let x = \"ñ\"; 42 }\n".as_bytes());
        assert_eq!((v.kind, v.language.as_deref()), (ViewKind::Codigo, Some("Rust")));
        assert_eq!(class_at(&v, "nota"), class::COMMENT);
        assert_eq!(class_at(&v, "fn"), class::KEYWORD);
        assert_eq!(class_at(&v, "ñ"), class::STRING);
        assert_eq!(class_at(&v, "42"), class::NUMBER);
        for (name, data, lang) in [
            ("Dockerfile", "FROM debian\n", "Dockerfile"),
            ("Makefile", "all:\n\techo\n", "Makefile"),
            ("c.toml", "[a]\nb = 1\n", "TOML"),
            ("x.ts", "const a: number = 1;\n", "TypeScript"),
            ("x.service", "[Unit]\nDescription=a\n", "INI"),
            ("x.yml", "a: 1\n", "YAML"),
            ("programa", "#!/bin/bash\necho hola\n", "Bourne Again Shell (bash)"),
        ] {
            let v = of(name, data.as_bytes());
            assert_eq!((v.kind, v.language.as_deref()), (ViewKind::Codigo, Some(lang)), "{name}");
            assert!(!v.spans.is_empty(), "{name}");
        }
    }

    #[test]
    fn por_contenido_y_no_por_nombre() {
        let v = of("ajustes.loquesea", b"clave: valor\n");
        assert_eq!((v.kind, v.language, v.encoding.as_str()), (ViewKind::Codigo, None, "UTF-8"));
        assert!(!v.spans.is_empty(), "se colorea como lo que parece");
        assert!(of("a.registro", b"12:30:01 inicio\n12:30:02 fin del proceso\n").spans.is_empty());
        assert_eq!(guess("[a]\nb=1\nc = 2\n"), Some("ini"));
        assert_eq!(of("nota.txt", b"hola").kind, ViewKind::Texto);
        let v = of("vieja.txt", b"a\xf1o\r\nuno");
        assert_eq!((v.text.as_str(), v.encoding.as_str()), ("año\nuno", "Windows-1252"));
        let v = of("u16.txt", b"\xff\xfeh\0i\0");
        assert_eq!((v.text.as_str(), v.encoding.as_str()), ("hi", "UTF-16LE"));
        // Un binario disfrazado de texto sigue siendo binario.
        let v = of("falso.txt", b"\x7fELF\x02\x01\x01\0\0\0");
        assert_eq!((v.kind, v.format.as_deref()), (ViewKind::Binario, Some("elf")));
        let v = of("datos.bin", &[1, 2, 3, 4, 5, 6, 7, 200]);
        assert_eq!((v.kind, v.format, v.text.as_str()), (ViewKind::Binario, None, ""));
    }

    #[test]
    fn con_formato() {
        let src = "---\ntitulo: x\n---\n# Uno **dos**\n\nHola *mundo* y `cod`.\nsigue\n\n- a\n  - b\n\n1. c\n2. d\n\n\
                   - [x] hecho\n\n> cita\n\n```rust\nfn f() {}\n```\n\n| A | B |\n|---|---|\n| 1 | **2** |\n\n---\n";
        let b = of("a.md", src.as_bytes()).blocks;
        let kinds: Vec<_> = b.iter().map(|b| b.kind).collect();
        use BlockKind::*;
        assert_eq!(
            kinds,
            [Codigo, Titulo(1), Parrafo, Parrafo, Parrafo, Parrafo, Parrafo, Parrafo, Parrafo, Codigo, Tabla(2), Regla]
        );
        assert_eq!((b[1].text.as_str(), b[1].spans.as_slice()), ("Uno dos", &[(4, 7, style::BOLD)][..]));
        assert_eq!(b[2].text, "Hola mundo y cod. sigue");
        assert_eq!(b[2].spans, [(5, 10, style::ITALIC), (13, 16, style::CODE)]);
        let items: Vec<_> = b[3..8].iter().map(|b| (b.mark.as_str(), b.text.as_str(), b.depth)).collect();
        assert_eq!(items, [("•", "a", 1), ("•", "b", 2), ("1.", "c", 1), ("2.", "d", 1), ("☑", "hecho", 1)]);
        assert!(b[8].quote);
        assert!(b[9].spans.iter().any(|s| s.2 == class::KEYWORD));
        assert_eq!(b[10].cells.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["A", "B", "1", "2"]);
    }

    #[test]
    fn hostil() {
        let v = of("a.js", "a".repeat(MAX_VIEW * 2).as_bytes());
        assert!(v.cut && v.text.len() <= MAX_VIEW && v.spans.is_empty());
        let deep = format!("{}x", "> - ".repeat(5_000));
        assert!(of("a.md", deep.as_bytes()).blocks.iter().all(|b| b.depth <= MAX_DEPTH));
        let t = Instant::now();
        of("b.md", "```rust\nfn f(){}\n```\n".repeat(10_000).as_bytes());
        assert!(t.elapsed() < Duration::from_secs(15), "{:?}", t.elapsed());
    }
}

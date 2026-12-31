//! Lenguaje de consulta: `contrato "por escrito" tipo:pdf carpeta:acme despues:2026-01 -borrador`.
//!
//! Cada palabra debe aparecer en el nombre, la carpeta o el contenido. Las de cuatro letras o más
//! también valen como principio de palabra: «factura» encuentra «facturas», y en el nombre, en
//! cualquier parte: «flow» encuentra «OrinocoFlow».
//!
//! También se entiende lo que se diría en voz alta: `todos los archivos midi`, `fotos de ayer`.
//! Entre comillas, las palabras son solo palabras.

use std::ops::Bound;

use iurefiles_model::{Kind, LabelKind};

use chrono::{Datelike, Local, NaiveDate, NaiveTime, TimeZone};
use tantivy::Term;
use tantivy::query::{
    AllQuery, BooleanQuery, BoostQuery, ConstScoreQuery, Occur, PhraseQuery, Query, RangeQuery, RegexQuery, TermQuery,
    TermSetQuery,
};
use tantivy::schema::{Field, IndexRecordOption};
use tantivy::tokenizer::{TextAnalyzer, TokenStream};

use crate::Fields;
use crate::org::State;

const MAX_WORDS: usize = 32;
const PREFIX_MIN: usize = 4;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum QueryError {
    #[error("escribe algo que buscar")]
    Empty,
    #[error("fecha no válida: «{0}» (usa 2026, 2026-03 o 2026-03-15)")]
    Date(String),
    #[error("tamaño no válido: «{0}» (usa >100mb o <2gb)")]
    Size(String),
    #[error("la consulta tiene demasiadas palabras")]
    TooLong,
    #[error("no se entendió «{0}»")]
    Word(String),
}

#[derive(Debug, PartialEq)]
struct Token {
    not: bool,
    key: Option<Key>,
    value: String,
    quoted: bool,
}

/// Operadores en español e inglés.
const KEYS: &[(&str, Key)] = &[
    ("tipo", Key::Kind),
    ("type", Key::Kind),
    ("nombre", Key::Name),
    ("name", Key::Name),
    ("carpeta", Key::Folder),
    ("folder", Key::Folder),
    ("contenido", Key::Body),
    ("content", Key::Body),
    ("antes", Key::Before),
    ("before", Key::Before),
    ("despues", Key::After),
    ("después", Key::After),
    ("after", Key::After),
    ("estado", Key::Status),
    ("etiqueta", Key::Label(LabelKind::Etiqueta)),
    ("tag", Key::Label(LabelKind::Etiqueta)),
    ("cliente", Key::Label(LabelKind::Cliente)),
    ("client", Key::Label(LabelKind::Cliente)),
    ("proyecto", Key::Label(LabelKind::Proyecto)),
    ("project", Key::Label(LabelKind::Proyecto)),
    ("contacto", Key::Label(LabelKind::Contacto)),
    ("contact", Key::Label(LabelKind::Contacto)),
    ("sin", Key::Without),
    ("without", Key::Without),
    ("tamaño", Key::Size),
    ("tamano", Key::Size),
    ("size", Key::Size),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Kind,
    Name,
    Folder,
    Body,
    Before,
    After,
    Status,
    Label(LabelKind),
    /// `sin:vinculo`, `sin:cliente`…
    Without,
    Size,
}

fn key(word: &str) -> Option<Key> {
    let w = word.to_lowercase();
    KEYS.iter().find(|(k, _)| *k == w).map(|(_, k)| *k)
}

fn tokens(s: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut it = s.chars().peekable();
    loop {
        while it.next_if(|c| c.is_whitespace()).is_some() {}
        if it.peek().is_none() {
            return out;
        }
        let mut t = Token { not: it.next_if_eq(&'-').is_some(), key: None, value: String::new(), quoted: false };
        while let Some(c) = it.next_if(|c| !c.is_whitespace()) {
            if c == '"' {
                t.quoted = true;
                for q in it.by_ref() {
                    if q == '"' {
                        break;
                    }
                    t.value.push(q);
                }
            } else if c == ':'
                && t.key.is_none()
                && let Some(k) = key(&t.value)
            {
                t.key = Some(k);
                t.value.clear();
            } else {
                t.value.push(c);
            }
        }
        if !t.value.is_empty() {
            out.push(t);
        }
    }
}

/// Lo que se entendió de cada palabra.
#[derive(Debug, PartialEq)]
enum Part {
    /// Tal cual se escribió.
    Token(Token),
    /// «todos los», «archivos», «de»: no se exige, solo ayuda a ordenar.
    Filler(String),
    /// Un tipo dicho con palabras. Si no es seguro, la palabra también vale como texto.
    Type { word: String, exts: Vec<String>, kinds: Vec<Kind>, sure: bool },
    /// Modificado entre estos dos días, sin incluir el segundo.
    Days { word: String, from: NaiveDate, to: NaiveDate, sure: bool },
}

/// Lo que se pidió por su tipo, dicho con palabras.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Understood {
    pub exts: Vec<String>,
    pub kinds: Vec<Kind>,
}

const FILES: &[&str] =
    &["archivo", "archivos", "fichero", "ficheros", "file", "files", "formato", "extension", "tipo", "type"];
const ALL: &[&str] = &["todo", "todos", "todas", "all", "every", "cualquier"];
const ASK: &[&str] = &["busca", "buscar", "encuentra", "encontrar", "muestra", "muestrame", "dame", "find", "show"];
const SMALL: &[&str] = &[
    "de", "del", "la", "las", "el", "los", "un", "una", "en", "con", "y", "o", "a", "mi", "mis", "que", "son", "the",
    "of", "in", "my", "with", "and", "or", "an", "me", "that", "are", "from",
];
/// Tipos que también son palabras comunes: solo cuentan si se dijo «archivos» o «todos».
const COMMON: &[&str] = &[
    "texto",
    "textos",
    "text",
    "codigo",
    "code",
    "documento",
    "documentos",
    "document",
    "documents",
    "word",
    "hoja",
    "hojas",
    "sheet",
    "sheets",
    "modelo",
    "modelos",
    "otro",
    "otros",
    "other",
    "project",
    "proyecto",
    "proyectos",
    "raw",
    "key",
    "pages",
    "numbers",
    "ai",
    "max",
    "ma",
    "mb",
    "ps",
    "img",
    "step",
    "archive",
    "archives",
    "dem",
    "cab",
    "au",
    "msg",
    "igs",
    "abc",
    "hdr",
    "caf",
    "pkg",
    "exe",
    "word",
    "imagen",
    "image",
    "cancion",
    "song",
];

/// El tipo que nombra una palabra: sus extensiones o su familia. `sure`: se está hablando de archivos.
fn type_of(w: &str, sure: bool) -> Option<(Vec<String>, Vec<Kind>)> {
    if !sure && COMMON.contains(&w) {
        return None;
    }
    let exts = Kind::exts_of_word(w);
    if !exts.is_empty() {
        return Some((exts.iter().map(|e| (*e).to_string()).collect(), Vec::new()));
    }
    if let Some(k) = Kind::from_word(w) {
        return Some((Vec::new(), vec![k]));
    }
    let one = |w: &str| match Kind::of_ext(w) {
        Kind::Otro => None,
        Kind::Codigo | Kind::Texto if !sure => None,
        _ => Some((vec![w.to_string()], Vec::new())),
    };
    // «los mp3s».
    one(w).or_else(|| w.strip_suffix('s').filter(|w| w.len() > 2).and_then(one))
}

fn understand(toks: Vec<Token>, an: &mut TextAnalyzer) -> Vec<Part> {
    let plain = |t: &Token| t.key.is_none() && !t.not && !t.quoted;
    let folded: Vec<String> = toks.iter().map(|t| if plain(t) { fold(&t.value, an) } else { String::new() }).collect();
    let is = |list: &[&str], w: &str| list.contains(&w);
    let glob = |t: &Token| {
        let e = t.value.strip_prefix("*.").filter(|_| plain(t))?;
        (!e.is_empty() && e.chars().all(char::is_alphanumeric)).then(|| e.to_lowercase())
    };
    let files = folded.iter().any(|w| is(FILES, w));
    let all = folded.iter().any(|w| is(ALL, w));
    let first = folded.first().is_some_and(|w| is(ALL, w) || is(ASK, w));
    let sure = files || all;
    let named = |w: &str| !is(FILES, w) && !is(SMALL, w) && !w.is_empty() && type_of(w, sure).is_some();
    let typed = toks.iter().zip(&folded).any(|(t, w)| glob(t).is_some() || named(w));
    let noise = |w: &str| is(FILES, w) || is(ALL, w) || is(ASK, w) || is(SMALL, w);
    let rest = toks.iter().zip(&folded).any(|(t, w)| !plain(t) || !noise(w));
    // Sin un tipo de por medio, solo una petición completa se lee así: «todos los contratos».
    if !typed && !(first && rest) && !(files && all && !rest) {
        return toks.into_iter().map(Part::Token).collect();
    }
    let today = Local::now().date_naive();
    let mut out: Vec<Part> = Vec::new();
    let mut skip = false;
    for (i, t) in toks.into_iter().enumerate() {
        if std::mem::take(&mut skip) {
            continue;
        }
        let w = folded.get(i).map(String::as_str).unwrap_or_default();
        let next = folded.get(i + 1).map(String::as_str).unwrap_or_default();
        out.push(if let Some(e) = glob(&t) {
            Part::Type { word: e.clone(), exts: vec![e], kinds: Vec::new(), sure: true }
        } else if w.is_empty() {
            Part::Token(t)
        } else if let Some((from, to, two)) = days(w, next, today) {
            skip = two;
            // Un año también puede estar en el nombre.
            let year = w.starts_with(|c: char| c.is_ascii_digit());
            Part::Days { word: t.value, from, to, sure: !year }
        } else if noise(w) && !(is(ASK, w) && !first) {
            Part::Filler(t.value)
        } else if let Some((exts, kinds)) = type_of(w, sure) {
            Part::Type { word: t.value, exts, kinds, sure }
        } else {
            Part::Token(t)
        });
    }
    out
}

/// «hoy», «ayer», «esta semana», «2025». Lo último: si se usaron dos palabras.
fn days(w: &str, next: &str, today: NaiveDate) -> Option<(NaiveDate, NaiveDate, bool)> {
    let day = chrono::Duration::days(1);
    let end = today + day;
    let this = matches!(w, "esta" | "este" | "this");
    Some(match (w, next) {
        ("hoy" | "today", _) => (today, end, false),
        ("ayer" | "yesterday", _) => (today - day, today, false),
        (_, "semana" | "week") if this => (today.week(chrono::Weekday::Mon).first_day(), end, true),
        (_, "mes" | "month") if this => (today.with_day(1)?, end, true),
        (_, "ano" | "year") if this => (today.with_ordinal(1)?, end, true),
        _ => {
            let y = w.parse::<i32>().ok().filter(|y| w.len() == 4 && (1990..=today.year()).contains(y))?;
            (NaiveDate::from_ymd_opt(y, 1, 1)?, NaiveDate::from_ymd_opt(y + 1, 1, 1)?, false)
        }
    })
}

/// Los tipos que se dieron por seguros. «fotos jpg» son solo las JPG.
fn types(parts: &[Part]) -> Understood {
    let mut u = Understood::default();
    for p in parts {
        if let Part::Type { exts, kinds, sure: true, .. } = p {
            u.exts.extend(exts.iter().cloned());
            u.kinds.extend(kinds);
        }
    }
    let narrow: Vec<Kind> = u.exts.iter().map(|e| Kind::of_ext(e)).collect();
    u.kinds.retain(|k| !narrow.contains(k));
    u
}

/// Qué tipo se entendió en una búsqueda, para decirlo.
pub fn understood(text: &str) -> Understood {
    let mut an = crate::analyzer();
    types(&understand(tokens(text), &mut an))
}

/// Lo mismo que se entiende al buscar en el índice, para una carpeta que no está en él: solo por nombre,
/// tipo y fecha.
pub struct NameFilter {
    an: TextAnalyzer,
    parts: Vec<Part>,
}

impl NameFilter {
    pub fn new(text: &str) -> Self {
        let mut an = crate::analyzer();
        let parts = understand(tokens(text), &mut an);
        Self { an, parts }
    }

    /// `mtime`: en milisegundos.
    pub fn fits(&mut self, name: &str, ext: &str, mtime: i64) -> bool {
        let (low, plain) = (name.to_lowercase(), fold(name, &mut self.an));
        let an = &mut self.an;
        let mut named = |w: &str| {
            let f = fold(w, an);
            low.contains(&w.to_lowercase()) || !f.is_empty() && plain.contains(&f)
        };
        self.parts.iter().all(|p| match p {
            Part::Filler(_) => true,
            Part::Token(t) => named(&t.value) != t.not,
            Part::Type { word, exts, kinds, sure } => {
                exts.iter().any(|e| e == ext) || kinds.contains(&Kind::of_ext(ext)) || !sure && named(word)
            }
            Part::Days { word, from, to, sure } => {
                let day = chrono::DateTime::from_timestamp_millis(mtime).map(|d| d.with_timezone(&Local).date_naive());
                day.is_some_and(|d| *from <= d && d < *to) || !sure && named(word)
            }
        })
    }
}

pub(crate) fn parse(text: &str, f: &Fields, an: &mut TextAnalyzer, org: &State) -> Result<Box<dyn Query>, QueryError> {
    let toks = tokens(text);
    if toks.is_empty() {
        return Err(QueryError::Empty);
    }
    if toks.len() > MAX_WORDS {
        return Err(QueryError::TooLong);
    }
    let everywhere = [(f.name, 4.0), (f.folder, 1.5), (f.body, 1.0)];
    let mut all: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    let mut positive = false;
    let parts = understand(toks, an);
    let kinds = types(&parts);
    if kinds != Understood::default() {
        let exts = kinds.exts.iter().map(|e| exact(f.ext, e));
        let any = exts.chain(kinds.kinds.iter().map(|k| exact(f.kind, k.id()))).map(|q| (Occur::Should, q)).collect();
        all.push((Occur::Must, Box::new(ConstScoreQuery::new(Box::new(BooleanQuery::new(any)), 0.0))));
        positive = true;
    }
    for p in &parts {
        // Lo dudoso vale de las dos maneras: como texto o por lo que significa.
        let either = |word: &str, q: Box<dyn Query>, an: &mut TextAnalyzer| -> Box<dyn Query> {
            let mut any = vec![(Occur::Should, Box::new(ConstScoreQuery::new(q, 2.0)) as Box<dyn Query>)];
            any.extend(words(word, false, f, &everywhere, an).map(|q| (Occur::Should, q)));
            // Un cliente puede llamarse como un tipo o un año.
            let ids = org.ids(&org.matching(None, word, true));
            if !ids.is_empty() {
                any.push((Occur::Should, with_ids(f.id, ids, 2.0)));
            }
            Box::new(BooleanQuery::new(any))
        };
        let t = match p {
            Part::Token(t) => t,
            Part::Filler(w) => {
                all.extend(words(w, true, f, &everywhere, an).map(|q| (Occur::Should, q)));
                continue;
            }
            Part::Type { word, sure: true, .. } => {
                all.extend(words(word, true, f, &everywhere, an).map(|q| (Occur::Should, q)));
                continue;
            }
            Part::Type { word, exts, kinds, .. } => {
                let any = exts.iter().map(|e| exact(f.ext, e)).chain(kinds.iter().map(|k| exact(f.kind, k.id())));
                let q = Box::new(BooleanQuery::new(any.map(|q| (Occur::Should, q)).collect()));
                all.push((Occur::Must, either(word, q, an)));
                positive = true;
                continue;
            }
            Part::Days { word, from, to, sure } => {
                let at = |d: &NaiveDate| Term::from_field_i64(f.mtime, midnight(*d));
                let q = range(Bound::Included(at(from)), Bound::Excluded(at(to)));
                all.push((Occur::Must, if *sure { q } else { either(word, q, an) }));
                positive = true;
                continue;
            }
        };
        let one = |fields: &[(Field, f32)], an: &mut TextAnalyzer| {
            words(&t.value, t.quoted, f, fields, an).ok_or_else(|| QueryError::Word(t.value.clone()))
        };
        let q = match t.key {
            None => {
                let words = one(&everywhere, an)?;
                // También lo que está ligado a algo que se llama así.
                let whole = t.quoted || t.value.chars().count() < PREFIX_MIN;
                let ids = org.ids(&org.matching(None, &t.value, whole));
                if ids.is_empty() {
                    words
                } else {
                    let any = vec![(Occur::Should, words), (Occur::Should, with_ids(f.id, ids, 2.0))];
                    Box::new(BooleanQuery::new(any))
                }
            }
            Some(Key::Label(k)) => {
                let any = t.value.split(',').flat_map(|v| org.matching(Some(k), v, false)).collect();
                with_ids(f.id, org.ids(&any), 0.0)
            }
            Some(Key::Without) => {
                let what = fold(&t.value, an);
                let kind = match KEYS.iter().find(|(w, _)| *w == what) {
                    Some((_, Key::Label(k))) => Some(*k),
                    _ if matches!(what.as_str(), "vinculo" | "vinculos" | "link" | "links") => None,
                    _ => return Err(QueryError::Word(format!("sin:{}", t.value))),
                };
                let with = with_ids(f.id, org.ids_with(kind), 0.0);
                Box::new(ConstScoreQuery::new(
                    Box::new(BooleanQuery::new(vec![(Occur::Must, Box::new(AllQuery)), (Occur::MustNot, with)])),
                    0.0,
                ))
            }
            Some(Key::Name) => one(&[(f.name, 4.0)], an)?,
            Some(Key::Folder) => one(&[(f.folder, 1.5)], an)?,
            Some(Key::Body) => one(&[(f.body, 1.0)], an)?,
            Some(Key::Kind) => any_of(&t.value, |v| {
                let v = v.trim_start_matches(['*', '.']);
                let word = fold(v, an);
                let mut any = vec![exact(f.ext, v)];
                any.extend(Kind::exts_of_word(&word).iter().map(|e| exact(f.ext, e)));
                any.extend(Kind::from_word(&word).map(|k| exact(f.kind, k.id())));
                any
            }),
            Some(Key::Status) => any_of(&t.value, |v| vec![exact(f.status, v)]),
            Some(Key::Before) => {
                range(Bound::Unbounded, Bound::Excluded(Term::from_field_i64(f.mtime, date(&t.value)?)))
            }
            Some(Key::After) => {
                range(Bound::Included(Term::from_field_i64(f.mtime, date(&t.value)?)), Bound::Unbounded)
            }
            Some(Key::Size) => {
                let (from, to) = size(&t.value).ok_or_else(|| QueryError::Size(t.value.clone()))?;
                let term = |v: u64| Term::from_field_u64(f.size, v);
                range(from.map(term), to.map(term))
            }
        };
        positive |= !t.not;
        all.push((if t.not { Occur::MustNot } else { Occur::Must }, q));
    }
    if !positive {
        all.push((Occur::Must, Box::new(AllQuery)));
    }
    Ok(Box::new(BooleanQuery::new(all)))
}

/// `>100mb`, `<2gb` o `10mb..1gb`. Sin signo: de ese tamaño en adelante.
fn size(s: &str) -> Option<(Bound<u64>, Bound<u64>)> {
    let bytes = |s: &str| {
        let s = s.trim().to_lowercase();
        let end = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
        let (n, unit) = s.split_at_checked(end)?;
        let k = match unit {
            "" | "b" => 1.0,
            "k" | "kb" => 1e3,
            "m" | "mb" => 1e6,
            "g" | "gb" => 1e9,
            "t" | "tb" => 1e12,
            _ => return None,
        };
        let n: f64 = n.trim().parse().ok().filter(|n| (0.0..1e15).contains(n))?;
        Some((n * k) as u64)
    };
    if let Some((a, b)) = s.split_once("..") {
        return Some((Bound::Included(bytes(a)?), Bound::Included(bytes(b)?)));
    }
    if let Some(r) = s.strip_prefix('<') {
        return Some((Bound::Unbounded, Bound::Excluded(bytes(r.trim_start_matches('='))?)));
    }
    Some((Bound::Included(bytes(s.trim_start_matches(['>', '=']))?), Bound::Unbounded))
}

/// Lo que se busca en el contenido: cada palabra o frase, y si vale también como principio de otra.
pub(crate) fn plain_words(text: &str, an: &mut TextAnalyzer) -> Vec<(Vec<String>, bool)> {
    let parts = understand(tokens(text), an);
    let wanted = parts.iter().filter_map(|p| match p {
        Part::Token(t) if !t.not && matches!(t.key, None | Some(Key::Body)) => Some((t.value.as_str(), t.quoted)),
        Part::Type { word, sure: false, .. } | Part::Days { word, sure: false, .. } => Some((word.as_str(), false)),
        _ => None,
    });
    wanted
        .take(MAX_WORDS)
        .filter_map(|(value, quoted)| {
            let words: Vec<String> = fold(value, an).split_whitespace().map(str::to_string).collect();
            let prefix = !quoted && words.len() == 1 && words.first()?.chars().count() >= PREFIX_MIN;
            (!words.is_empty()).then_some((words, prefix))
        })
        .collect()
}

/// `value` en cualquiera de `fields`: exacta, como frase si son varias palabras, o como principio. En el
/// nombre, también en medio: «OrinocoFlow» es una sola palabra.
fn words(
    value: &str,
    quoted: bool,
    f: &Fields,
    fields: &[(Field, f32)],
    an: &mut TextAnalyzer,
) -> Option<Box<dyn Query>> {
    let mut toks = Vec::new();
    let mut s = an.token_stream(value);
    while s.advance() {
        toks.push(s.token().text.clone());
    }
    let mut any: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    for (field, boost) in fields {
        let terms: Vec<Term> = toks.iter().map(|t| Term::from_field_text(*field, t)).collect();
        let whole: Box<dyn Query> = match terms.as_slice() {
            [] => return None,
            [t] => Box::new(TermQuery::new(t.clone(), IndexRecordOption::WithFreqs)),
            _ => Box::new(PhraseQuery::new(terms)),
        };
        any.push((Occur::Should, Box::new(BoostQuery::new(whole, *boost))));
        if let [t] = toks.as_slice() {
            // El analizador solo deja letras y números, así que no hay nada que escapar.
            if quoted || t.chars().count() < PREFIX_MIN {
                continue;
            }
            if let Ok(q) = RegexQuery::from_pattern(&format!("{t}.*"), *field) {
                any.push((Occur::Should, Box::new(ConstScoreQuery::new(Box::new(q), 0.3 * boost))));
            }
            // «contratos» también es «contrato».
            if let Some(one) = t.strip_suffix('s').filter(|o| o.chars().count() >= PREFIX_MIN) {
                any.push((Occur::Should, Box::new(ConstScoreQuery::new(exact(*field, one), 0.2 * boost))));
            }
            if *field == f.name
                && let Ok(q) = RegexQuery::from_pattern(&format!(".+{t}.*"), *field)
            {
                any.push((Occur::Should, Box::new(ConstScoreQuery::new(Box::new(q), 0.05 * boost))));
            }
        }
    }
    Some(Box::new(BooleanQuery::new(any)))
}

/// Sin mayúsculas ni acentos.
pub(crate) fn fold(s: &str, an: &mut TextAnalyzer) -> String {
    let mut out = String::new();
    let mut t = an.token_stream(s);
    while t.advance() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&t.token().text);
    }
    out
}

pub(crate) fn exact(field: Field, v: &str) -> Box<dyn Query> {
    Box::new(TermQuery::new(Term::from_field_text(field, v), IndexRecordOption::Basic))
}

/// Estos archivos, todos con el mismo peso.
pub(crate) fn with_ids(field: Field, ids: Vec<u64>, score: f32) -> Box<dyn Query> {
    let terms = ids.into_iter().map(|id| Term::from_field_u64(field, id));
    Box::new(ConstScoreQuery::new(Box::new(TermSetQuery::new(terms)), score))
}

/// `tipo:pdf,docx`: cualquiera de la lista. No influye en el orden de los resultados.
fn any_of(value: &str, f: impl FnMut(&str) -> Vec<Box<dyn Query>>) -> Box<dyn Query> {
    let any =
        value.to_lowercase().split(',').filter(|v| !v.is_empty()).flat_map(f).map(|q| (Occur::Should, q)).collect();
    Box::new(ConstScoreQuery::new(Box::new(BooleanQuery::new(any)), 0.0))
}

fn range(from: Bound<Term>, to: Bound<Term>) -> Box<dyn Query> {
    Box::new(ConstScoreQuery::new(Box::new(RangeQuery::new(from, to)), 0.0))
}

/// Medianoche local en que empieza un año, mes o día, en milisegundos UTC.
fn date(s: &str) -> Result<i64, QueryError> {
    let bad = || QueryError::Date(s.to_string());
    let today = Local::now().date_naive();
    match s.to_lowercase().as_str() {
        "hoy" | "today" => return Ok(midnight(today)),
        "ayer" | "yesterday" => return Ok(midnight(today - chrono::Duration::days(1))),
        _ => {}
    }
    let mut p = s.split('-').map(str::parse::<u32>);
    let y = i32::try_from(p.next().ok_or_else(bad)?.map_err(|_| bad())?).map_err(|_| bad())?;
    let m = p.next().transpose().map_err(|_| bad())?;
    let d = p.next().transpose().map_err(|_| bad())?;
    if p.next().is_some() || !(1900..=9999).contains(&y) {
        return Err(bad());
    }
    let start = NaiveDate::from_ymd_opt(y, m.unwrap_or(1), d.unwrap_or(1)).ok_or_else(bad)?;
    Ok(midnight(start))
}

fn midnight(d: NaiveDate) -> i64 {
    let at = d.and_time(NaiveTime::MIN);
    let local = Local.from_local_datetime(&at).earliest();
    local.map_or_else(|| at.and_utc().timestamp_millis(), |t| t.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separa_palabras() {
        let t = tokens("contrato \"por escrito\" tipo:pdf carpeta:\"Mi casa\" -borrador 10:30 \"sin cerrar");
        let v: Vec<_> = t.iter().map(|t| (t.key, t.value.as_str(), t.not, t.quoted)).collect();
        assert_eq!(
            v,
            [
                (None, "contrato", false, false),
                (None, "por escrito", false, true),
                (Some(Key::Kind), "pdf", false, false),
                (Some(Key::Folder), "Mi casa", false, true),
                (None, "borrador", true, false),
                (None, "10:30", false, false),
                (None, "sin cerrar", false, true),
            ]
        );
    }

    #[test]
    fn fechas() {
        assert!(date("2026").unwrap() < date("2026-02").unwrap());
        assert_eq!(date("2026"), date("2026-01-01"));
        for mal in ["", "x", "2026-13", "2026-02-30", "2026-1-1-1", "99999999999"] {
            assert!(date(mal).is_err(), "{mal}");
        }
    }
}

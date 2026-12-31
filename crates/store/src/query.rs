//! Lenguaje de consulta: `contrato "por escrito" tipo:pdf carpeta:acme despues:2026-01 -borrador`.
//!
//! Cada palabra debe aparecer en el nombre, la carpeta o el contenido. Las de cuatro letras o más
//! también valen como principio de palabra: «factura» encuentra «facturas».

use std::ops::Bound;

use iurefiles_model::{Kind, LabelKind};

use chrono::{Local, NaiveDate, NaiveTime, TimeZone};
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

pub(crate) fn parse(text: &str, f: &Fields, an: &mut TextAnalyzer, org: &State) -> Result<Box<dyn Query>, QueryError> {
    let toks = tokens(text);
    if toks.is_empty() {
        return Err(QueryError::Empty);
    }
    if toks.len() > MAX_WORDS {
        return Err(QueryError::TooLong);
    }
    let mut all: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    let mut positive = false;
    for t in &toks {
        let one = |fields: &[(Field, f32)], an: &mut TextAnalyzer| {
            words(&t.value, t.quoted, fields, an).ok_or_else(|| QueryError::Word(t.value.clone()))
        };
        let q = match t.key {
            None => {
                let words = one(&[(f.name, 4.0), (f.folder, 1.5), (f.body, 1.0)], an)?;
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
                let v = v.trim_start_matches('.');
                let mut any = vec![exact(f.ext, v)];
                any.extend(Kind::from_word(&fold(v, an)).map(|k| exact(f.kind, k.id())));
                any
            }),
            Some(Key::Status) => any_of(&t.value, |v| vec![exact(f.status, v)]),
            Some(Key::Before) => {
                range(Bound::Unbounded, Bound::Excluded(Term::from_field_i64(f.mtime, date(&t.value)?)))
            }
            Some(Key::After) => {
                range(Bound::Included(Term::from_field_i64(f.mtime, date(&t.value)?)), Bound::Unbounded)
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

/// Lo que se busca en el contenido: cada palabra o frase, y si vale también como principio de otra.
pub(crate) fn plain_words(text: &str, an: &mut TextAnalyzer) -> Vec<(Vec<String>, bool)> {
    tokens(text)
        .iter()
        .filter(|t| !t.not && matches!(t.key, None | Some(Key::Body)))
        .take(MAX_WORDS)
        .filter_map(|t| {
            let words: Vec<String> = fold(&t.value, an).split_whitespace().map(str::to_string).collect();
            let prefix = !t.quoted && words.len() == 1 && words.first()?.chars().count() >= PREFIX_MIN;
            (!words.is_empty()).then_some((words, prefix))
        })
        .collect()
}

/// `value` en cualquiera de `fields`: exacta, como frase si son varias palabras, o como principio.
fn words(value: &str, quoted: bool, fields: &[(Field, f32)], an: &mut TextAnalyzer) -> Option<Box<dyn Query>> {
    let mut toks = Vec::new();
    let mut s = an.token_stream(value);
    while s.advance() {
        toks.push(s.token().text.clone());
    }
    let mut any: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    for (field, boost) in fields {
        let terms: Vec<Term> = toks.iter().map(|t| Term::from_field_text(*field, t)).collect();
        let exact: Box<dyn Query> = match terms.as_slice() {
            [] => return None,
            [t] => Box::new(TermQuery::new(t.clone(), IndexRecordOption::WithFreqs)),
            _ => Box::new(PhraseQuery::new(terms)),
        };
        any.push((Occur::Should, Box::new(BoostQuery::new(exact, *boost))));
        if let [t] = toks.as_slice() {
            // El analizador solo deja letras y números, así que no hay nada que escapar.
            if !quoted
                && t.chars().count() >= PREFIX_MIN
                && let Ok(q) = RegexQuery::from_pattern(&format!("{t}.*"), *field)
            {
                any.push((Occur::Should, Box::new(ConstScoreQuery::new(Box::new(q), 0.3 * boost))));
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
    let mut p = s.split('-').map(str::parse::<u32>);
    let y = i32::try_from(p.next().ok_or_else(bad)?.map_err(|_| bad())?).map_err(|_| bad())?;
    let m = p.next().transpose().map_err(|_| bad())?;
    let d = p.next().transpose().map_err(|_| bad())?;
    if p.next().is_some() || !(1900..=9999).contains(&y) {
        return Err(bad());
    }
    let start = NaiveDate::from_ymd_opt(y, m.unwrap_or(1), d.unwrap_or(1)).ok_or_else(bad)?;
    let at = start.and_time(NaiveTime::MIN);
    Ok(Local
        .from_local_datetime(&at)
        .earliest()
        .map_or_else(|| at.and_utc().timestamp_millis(), |t| t.timestamp_millis()))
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

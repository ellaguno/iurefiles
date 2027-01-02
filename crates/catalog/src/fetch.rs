//! Lo que se le pide a la instancia, y cómo queda aquí. Solo lecturas.

use std::collections::HashSet;

use anyhow::{Result, bail};
use iurefficient_connect::lang;
use iurefficient_connect::rest::{ApiError, Session};
use iurefiles_model::{LabelKind, Remote};
use serde_json::Value;

const PAGE: u32 = 200;
const MAX_PAGES: u32 = 100;

#[derive(Default)]
pub struct Got {
    pub items: Vec<Remote>,
    /// Los tipos que llegaron completos.
    pub whole: Vec<LabelKind>,
    /// Los que esta cuenta no puede ver.
    pub denied: Vec<LabelKind>,
}

pub async fn all(s: &Session) -> Result<Got> {
    let mut got = Got::default();
    let r = list(s, "/api/clients?include_counts=false", "clients", client).await;
    got.add(LabelKind::Cliente, r)?;
    let r = list(s, "/api/contacts?include_counts=false", "contacts", contact).await;
    got.add(LabelKind::Contacto, r)?;
    let r = list(s, "/api/cases?exclude_archived=true", "cases", case).await;
    got.add(LabelKind::Proyecto, r)?;
    Ok(got)
}

impl Got {
    fn add(&mut self, kind: LabelKind, r: Result<(Vec<Remote>, bool)>) -> Result<()> {
        match r {
            Ok((items, whole)) => {
                self.items.extend(items);
                self.whole.extend(whole.then_some(kind));
            }
            // Sin permiso para una parte, las demás sirven.
            Err(e) if e.downcast_ref::<ApiError>().is_some_and(|a| a.status == 403 && !a.is_terms_required()) => {
                self.denied.push(kind);
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }
}

/// Todas las páginas de una lista. `false` si eran demasiadas.
async fn list(s: &Session, path: &str, key: &str, one: fn(&Value) -> Option<Remote>) -> Result<(Vec<Remote>, bool)> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    for page in 1..=MAX_PAGES {
        let v = s.get_json(&format!("{path}&paginate=true&page={page}&limit={PAGE}")).await?;
        // Sin la lista no es «no hay nada»: eso borraría lo que ya se tiene.
        let Some(all) = v[key].as_array() else {
            bail!("{}", lang::pick("The server sent something unexpected", "El servidor mandó algo inesperado"))
        };
        let before = seen.len();
        out.extend(all.iter().filter(|c| seen.insert(text(c, "id"))).filter_map(one));
        // Una instancia que no pagina repetiría lo mismo sin fin.
        if v["pagination"]["has_next"].as_bool() != Some(true) || seen.len() == before {
            return Ok((out, true));
        }
    }
    Ok((out, false))
}

/// Un texto, o un número como texto.
fn text(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn person(v: &Value) -> String {
    format!("{} {}", text(v, "first_name"), text(v, "last_name")).trim().to_string()
}

fn keys(v: &Value, names: &[&str]) -> Vec<String> {
    names.iter().filter_map(|n| key(&text(v, n))).collect()
}

fn client_of(v: &Value, name: &str) -> Option<String> {
    Some(text(v, name)).filter(|c| !c.is_empty())
}

/// El primero con algo es el nombre; los demás, otras formas de llamarle.
fn named(all: [String; 3]) -> Option<(String, Vec<String>)> {
    let mut all: Vec<String> = all.into_iter().filter(|s| !s.is_empty()).collect();
    for short in all.iter().filter_map(|n| without_suffix(n)).collect::<Vec<_>>() {
        all.push(short);
    }
    let mut out: Vec<String> = Vec::new();
    for n in all {
        if !out.iter().any(|o| o.to_lowercase() == n.to_lowercase()) {
            out.push(n);
        }
    }
    let mut out = out.into_iter();
    Some((out.next()?, out.collect()))
}

pub(crate) fn client(v: &Value) -> Option<Remote> {
    let company = text(v, "company_name");
    // De una empresa, la persona es a quien se le habla: no es otro nombre suyo.
    let person = if company.is_empty() { person(v) } else { String::new() };
    let (name, aliases) = named([text(v, "display_name"), company, person])?;
    let keys = keys(v, &["tax_id", "email"]);
    Some(Remote { kind: LabelKind::Cliente, id: text(v, "id"), name, aliases, keys, ..Remote::default() })
}

pub(crate) fn contact(v: &Value) -> Option<Remote> {
    let person = person(v);
    let alone = if person.is_empty() { text(v, "company") } else { String::new() };
    let (name, aliases) = named([text(v, "display_name"), person, alone])?;
    let (keys, client) = (keys(v, &["email"]), client_of(v, "parent_client_id"));
    Some(Remote { kind: LabelKind::Contacto, id: text(v, "id"), name, aliases, keys, client, ..Remote::default() })
}

fn case(v: &Value) -> Option<Remote> {
    let (name, _) = named([text(v, "title"), text(v, "case_number"), String::new()])?;
    let (keys, client) = (keys(v, &["case_number"]), client_of(v, "client_id"));
    Some(Remote { kind: LabelKind::Proyecto, id: text(v, "id"), name, keys, client, ..Remote::default() })
}

/// Un dato que de verdad distingue. Los RFC genéricos son de todos.
fn key(k: &str) -> Option<String> {
    let k = k.trim();
    let bare: String = k.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase();
    (!k.is_empty() && !["XAXX010101000", "XEXX010101000"].contains(&bare.as_str())).then(|| k.into())
}

/// «Acme, S.A. de C.V.» también es «Acme».
pub(crate) fn without_suffix(name: &str) -> Option<String> {
    const ENDS: [&str; 22] = [
        "sapi de cv",
        "sa de cv",
        "sab de cv",
        "s de rl de cv",
        "srl de cv",
        "s de rl",
        "sofom enr",
        "sc",
        "ac",
        "sa",
        "srl",
        "sl",
        "sas",
        "spa",
        "inc",
        "llc",
        "ltd",
        "corp",
        "gmbh",
        "ltda",
        "sapi",
        "rl de cv",
    ];
    let words: Vec<&str> = name.split_whitespace().collect();
    // Las siglas se escriben con puntos, con espacios o sin ellos.
    let plain = |w: &[&str]| w.join(" ").replace(['.', ','], "").to_lowercase();
    let tight = |s: &str| s.replace(' ', "");
    let cut = (1..words.len()).find(|i| {
        let end = plain(words.get(*i..).unwrap_or_default());
        ENDS.iter().any(|e| tight(e) == tight(&end))
    })?;
    let short = words.get(..cut)?.join(" ").trim_end_matches([',', '.', ' ']).to_string();
    (short.chars().filter(|c| c.is_alphanumeric()).count() >= 3).then_some(short)
}

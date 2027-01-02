//! Sugerencias: de qué cliente, proyecto o contacto parece ser un archivo, y por qué. Se calculan en el
//! equipo con lo que ya está en el índice; nada se liga solo.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use iurefiles_model::{FileRecord, Label, LabelKind};
use iurefiles_store::org::{State, fold};
use iurefiles_store::{Part, Result, Search, Store};

use crate::{Config, Row, Wake};

/// Archivos que se proponen de una vez.
const MAX_FILES: usize = 10_000;
/// Textos que se leen para comprobar un dato. Lo ya contestado no cuenta: el resto sale después.
const MAX_CHECK: usize = 2_000;
/// Lo que está en más de la mitad de los archivos no distingue a nadie: los datos del propio despacho.
const FEW: u64 = 20;
/// Ligados que hacen falta en una carpeta para decir que es de alguien.
const MIN_SIBLINGS: usize = 3;
const MAX_FOLDER: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Trust {
    /// Solo suma a otra: no se enseña sola.
    Low,
    Medium,
    High,
}

/// Por qué se sugiere.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// Un dato suyo: RFC, correo o número.
    Key { key: String, at: Part },
    /// Su nombre. En una carpeta, `name` es la carpeta.
    Name { name: String, at: Part },
    /// En su carpeta, `n` de `all` ya son suyos.
    Siblings { n: usize, all: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub label: u64,
    pub trust: Trust,
    /// La razón de más peso, primero.
    pub why: Vec<Why>,
}

/// Un archivo con lo que se le sugiere, lo más seguro primero.
#[derive(Clone, Debug)]
pub struct Suggested {
    pub row: Row,
    pub hints: Vec<Hint>,
}

/// Calcula en su propio hilo.
pub struct Suggester {
    tx: Sender<()>,
    pub found: Receiver<std::result::Result<Vec<Suggested>, String>>,
}

impl Suggester {
    pub fn start(store: Arc<Store>, wake: Wake) -> std::io::Result<Self> {
        let (tx, rx) = channel::<()>();
        let (out, found) = channel();
        std::thread::Builder::new().name("sugerencias".into()).spawn(move || {
            while rx.recv().is_ok() {
                // Varias peticiones juntas son una.
                while rx.try_recv().is_ok() {}
                if out.send(suggest(&store).map_err(|e| e.to_string())).is_err() {
                    return;
                }
                wake();
            }
        })?;
        Ok(Self { tx, found })
    }

    pub fn ask(&self) {
        let _ = self.tx.send(());
    }
}

/// Razones de cada archivo para cada etiqueta.
type Found = HashMap<u64, BTreeMap<u64, Vec<(Trust, Why)>>>;

pub fn suggest(store: &Store) -> Result<Vec<Suggested>> {
    let now = store.org().now();
    let sources = Config::load(store).sources;
    let all = store.len();
    // Ya contestado, o ligado a algo suyo: no se busca.
    let mut done: HashMap<u64, HashSet<u64>> = HashMap::new();
    for f in now.files.values() {
        if let Some(id) = f.here() {
            let client = |l: &u64| now.labels.get(l).and_then(|l| l.client);
            let known = f.labels.iter().copied().chain(f.labels.iter().filter_map(client));
            done.entry(id).or_default().extend(known.chain(f.refused.iter().copied()));
        }
    }
    let mut s = Look { store, sources: &sources, all, done: &done, seen: HashMap::new(), out: Found::new() };
    for l in now.labels.values().filter(|l| l.kind != LabelKind::Etiqueta) {
        s.keys(l)?;
        s.names(l)?;
    }
    s.siblings(&now)?;
    let Look { out, .. } = s;
    sort(store, &now, out)
}

struct Look<'a> {
    store: &'a Store,
    sources: &'a [PathBuf],
    all: u64,
    done: &'a HashMap<u64, HashSet<u64>>,
    seen: HashMap<u64, Option<(String, FileRecord)>>,
    out: Found,
}

impl Look<'_> {
    /// Los archivos donde aparece, sin los ya contestados. Vacío si está en casi todos.
    fn hits(&self, label: u64, part: Part, text: &str) -> Result<Vec<u64>> {
        let mut v = self.store.with_phrase(part, text)?;
        // Una carpeta con su nombre puede ser todo el índice.
        if part != Part::Folder && self.all >= FEW && v.len() as u64 * 2 > self.all {
            return Ok(Vec::new());
        }
        v.retain(|id| !self.done.get(id).is_some_and(|d| d.contains(&label)));
        // Lo más nuevo primero, por si son demasiados.
        v.sort_unstable_by(|a, b| b.cmp(a));
        Ok(v)
    }

    fn add(&mut self, file: u64, label: u64, trust: Trust, why: Why) {
        let all = self.out.entry(file).or_default().entry(label).or_default();
        if !all.iter().any(|(_, w)| *w == why) {
            all.push((trust, why));
        }
    }

    fn path(&mut self, id: u64) -> Result<Option<String>> {
        if !self.seen.contains_key(&id) {
            self.seen.insert(id, self.store.records(&[id])?.pop());
        }
        Ok(self.seen.get(&id).and_then(Option::as_ref).map(|(p, _)| p.clone()))
    }

    /// Las carpetas donde está, desde la que se indexa.
    fn folders(&self, path: &str) -> Vec<String> {
        let p = Path::new(path);
        let Some(root) = self.sources.iter().find(|s| p.starts_with(s)) else { return Vec::new() };
        let base = root.parent().unwrap_or(root);
        let dir = p.parent().and_then(|d| d.strip_prefix(base).ok());
        dir.into_iter().flat_map(Path::iter).map(|c| c.to_string_lossy().into_owned()).collect()
    }

    fn keys(&mut self, l: &Label) -> Result<()> {
        for key in l.keys.iter().filter_map(|k| Key::new(k)) {
            let why = |at| Why::Key { key: key.text.clone(), at };
            for part in [Part::Name, Part::Folder, Part::Body] {
                let mut ids: Vec<u64> = Vec::new();
                for p in &key.phrases {
                    ids.extend(self.hits(l.id, part, p)?);
                }
                ids.sort_unstable_by(|a, b| b.cmp(a));
                ids.dedup();
                for id in ids.into_iter().take(MAX_CHECK) {
                    let there = match part {
                        Part::Body => self.store.body(id)?.is_some_and(|b| key.is_in(&b)),
                        Part::Name => self.path(id)?.is_some_and(|p| key.is_in(&file_name(&p))),
                        Part::Folder => {
                            let p = self.path(id)?.unwrap_or_default();
                            self.folders(&p).iter().any(|f| key.is_in(f))
                        }
                    };
                    if there {
                        self.add(id, l.id, key.trust, why(part));
                    }
                }
            }
        }
        Ok(())
    }

    fn names(&mut self, l: &Label) -> Result<()> {
        for name in std::iter::once(&l.name).chain(&l.aliases) {
            let plain = fold(name);
            let (words, letters) = (plain.split(' ').count(), plain.chars().filter(|c| *c != ' ').count());
            if letters < 3 {
                continue;
            }
            for id in self.hits(l.id, Part::Folder, name)? {
                let path = self.path(id)?.unwrap_or_default();
                // La más cercana al archivo es la que manda.
                let mut dirs = self.folders(&path);
                dirs.reverse();
                let exact = dirs.iter().position(|d| fold(d) == plain);
                let inside = || dirs.iter().position(|d| format!(" {} ", fold(d)).contains(&format!(" {plain} ")));
                // «Contratos» puede ser un asunto, y también una carpeta cualquiera.
                let plain_word = l.kind == LabelKind::Proyecto && words < 2;
                let (at, trust) = match exact {
                    Some(i) => (Some(i), if plain_word { Trust::Medium } else { Trust::High }),
                    None if letters > 3 => (inside(), Trust::Medium),
                    None => (None, Trust::Low),
                };
                if let Some(d) = at.and_then(|i| dirs.get(i)) {
                    self.add(id, l.id, trust, Why::Name { name: d.clone(), at: Part::Folder });
                }
            }
            if letters < 4 {
                continue;
            }
            // Un nombre de persona, o una sola palabra dentro de un texto, puede ser de cualquiera.
            let person = l.kind == LabelKind::Contacto;
            let named = if person && words < 2 { Trust::Low } else { Trust::Medium };
            let told = if person || words < 2 { Trust::Low } else { Trust::Medium };
            for (part, trust) in [(Part::Name, named), (Part::Body, told)] {
                for id in self.hits(l.id, part, name)? {
                    self.add(id, l.id, trust, Why::Name { name: name.clone(), at: part });
                }
            }
        }
        Ok(())
    }

    /// Las carpetas donde la mayoría ya es de alguien.
    fn siblings(&mut self, now: &State) -> Result<()> {
        let mut dirs: HashMap<&Path, HashMap<u64, usize>> = HashMap::new();
        for f in now.files.values().filter(|f| f.here().is_some()) {
            let Some(dir) = Path::new(&f.path).parent() else { continue };
            let own = f.labels.iter().filter_map(|l| now.labels.get(l)).filter(|l| l.kind != LabelKind::Etiqueta);
            let ids: HashSet<u64> = own.flat_map(|l| [Some(l.id), l.client]).flatten().collect();
            for l in ids {
                *dirs.entry(dir).or_default().entry(l).or_default() += 1;
            }
        }
        for (dir, labels) in dirs {
            let most: Vec<(u64, usize)> = labels.into_iter().filter(|(_, n)| *n >= MIN_SIBLINGS).collect();
            if most.is_empty() {
                continue;
            }
            let under = Some(dir.to_string_lossy().into_owned());
            let ids = self.store.find(&Search { under, limit: MAX_FOLDER, ..Search::default() })?.ids;
            let mut here = self.store.records(&ids)?;
            here.retain(|(p, _)| Path::new(p).parent() == Some(dir));
            for (label, n) in most.into_iter().filter(|(_, n)| n * 2 > here.len()) {
                for (_, r) in &here {
                    if !self.done.get(&r.id).is_some_and(|d| d.contains(&label)) {
                        self.add(r.id, label, Trust::High, Why::Siblings { n, all: here.len() });
                    }
                }
            }
        }
        Ok(())
    }
}

/// Junta las razones, quita lo que sobra y ordena.
fn sort(store: &Store, now: &State, found: Found) -> Result<Vec<Suggested>> {
    let mut out: Vec<(u64, Vec<Hint>)> = Vec::new();
    for (file, labels) in found {
        let hints: Vec<Hint> = labels
            .into_iter()
            .map(|(label, mut why)| {
                why.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
                // Un correo ya trae el nombre: decirlo dos veces no agrega nada.
                let said: Vec<Part> = why
                    .iter()
                    .filter_map(|(_, w)| if let Why::Key { at, .. } = w { Some(*at) } else { None })
                    .collect();
                why.retain(|(_, w)| !matches!(w, Why::Name { at, .. } if said.contains(at)));
                let trust = why.first().map_or(Trust::Low, |(t, _)| *t);
                Hint { label, trust, why: why.into_iter().map(|(_, w)| w).collect() }
            })
            .filter(|h| h.trust > Trust::Low)
            .collect();
        out.push((file, hints));
    }
    let linked: HashMap<u64, _> = now.files.values().filter_map(|f| Some((f.here()?, f))).collect();
    let client = |l: u64| now.labels.get(&l).and_then(|l| l.client);
    let kind = |l: u64| now.labels.get(&l).map(|l| l.kind);
    for (file, hints) in &mut out {
        let f = linked.get(file);
        // De quien ya se dijo que no es, tampoco son sus proyectos.
        hints.retain(|h| !f.is_some_and(|f| client(h.label).is_some_and(|c| f.refused.contains(&c))));
        // Con un cliente puesto, otro solo si es seguro.
        let has = |k| {
            f.is_some_and(|f| {
                f.labels.iter().any(|l| kind(*l) == k || client(*l).is_some() && k == Some(LabelKind::Cliente))
            })
        };
        hints.retain(|h| h.trust == Trust::High || !has(kind(h.label)));
        // Un proyecto ya dice de qué cliente es.
        let implied: Vec<(u64, Trust)> = hints.iter().filter_map(|h| Some((client(h.label)?, h.trust))).collect();
        hints.retain(|h| !implied.iter().any(|(c, t)| *c == h.label && *t >= h.trust));
        hints.sort_by_key(|h| (std::cmp::Reverse(h.trust), h.label));
    }
    out.retain(|(_, h)| !h.is_empty());
    let name: HashMap<u64, String> = now.labels.values().map(|l| (l.id, fold(&l.name))).collect();
    let mut hints: HashMap<u64, Vec<Hint>> = out.into_iter().collect();
    let ids: Vec<u64> = hints.keys().copied().collect();
    let mut all: Vec<Suggested> = store
        .records(&ids)?
        .into_iter()
        .filter_map(|(path, rec)| Some(Suggested { hints: hints.remove(&rec.id)?, row: Row { path, rec, dir: false } }))
        .collect();
    all.sort_by_cached_key(|s| {
        let first = s.hints.first().map(|h| (std::cmp::Reverse(h.trust), name.get(&h.label).cloned()));
        (first, s.row.path.clone())
    });
    all.truncate(MAX_FILES);
    Ok(all)
}

fn file_name(p: &str) -> String {
    Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Un dato que identifica a alguien.
struct Key {
    /// Como lo escribió el usuario.
    text: String,
    trust: Trust,
    email: bool,
    /// RFC o parecido: nada más se escribe así, y lo que lo rodea da igual.
    solid: bool,
    /// Cómo puede estar escrito, en minúsculas.
    forms: Vec<String>,
    /// Lo que se le pide al índice.
    phrases: Vec<String>,
}

impl Key {
    /// `None` si con eso no se reconoce a nadie.
    fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let low = text.to_lowercase();
        let n = low.chars().filter(|c| c.is_alphanumeric()).count();
        let digits = low.chars().filter(char::is_ascii_digit).count();
        let email = low.contains('@');
        if n < 4 || digits == 0 && !email {
            return None;
        }
        let bare: String = low.chars().filter(|c| c.is_alphanumeric() || *c == '&').collect();
        let rfc = rfc(&bare);
        let mut forms = vec![low.clone()];
        if let Some(parts) = &rfc {
            forms.extend(["", "-", " "].map(|s| parts.join(s)));
        } else if !email {
            // «12/2024» no puede ser el nombre de un archivo: se escribe «12-2024».
            forms
                .extend(['-', '_', ' ', '/', '.'].map(|s| low.replace(|c: char| !c.is_alphanumeric(), &s.to_string())));
        }
        forms.sort();
        forms.dedup();
        let mut phrases: Vec<String> = forms.iter().map(|f| fold(f)).collect();
        phrases.sort();
        phrases.dedup();
        // Un número corto también puede ser un año, un folio o un importe.
        let vague = digits == n && n < 6 && bare == low;
        let trust = if vague { Trust::Medium } else { Trust::High };
        Some(Self { text: text.into(), trust, email, solid: rfc.is_some(), forms, phrases })
    }

    /// ¿Está en el texto, y no como parte de otro? `ana@x.com` no es `mariana@x.com` ni `ana@x.com.mx`.
    fn is_in(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        let joins = |mut near: Box<dyn Iterator<Item = char> + '_>| {
            let Some(a) = near.next() else { return false };
            if a.is_alphanumeric() {
                return true;
            }
            if self.solid || !matches!(a, '.' | '-' | '_' | '/' | '+' | '@') {
                return false;
            }
            near.next().is_some_and(|b| if self.email { b.is_alphanumeric() } else { b.is_ascii_digit() })
        };
        self.forms.iter().any(|f| {
            text.match_indices(f.as_str()).any(|(i, _)| {
                let (before, after) = (text.get(..i).unwrap_or_default(), text.get(i + f.len()..).unwrap_or_default());
                !joins(Box::new(before.chars().rev())) && !joins(Box::new(after.chars()))
            })
        })
    }
}

/// Las tres partes de un RFC: letras, fecha y homoclave.
fn rfc(s: &str) -> Option<[&str; 3]> {
    let at = s.len().checked_sub(9)?;
    let (name, rest) = s.split_at_checked(at)?;
    let (date, code) = rest.split_at_checked(6)?;
    let n = name.chars().count();
    let good = (3..=4).contains(&n) && name.chars().all(|c| c.is_alphabetic() || c == '&');
    (good && date.chars().all(|c| c.is_ascii_digit()) && code.is_ascii()).then_some([name, date, code])
}

#[cfg(test)]
#[path = "suggest_tests.rs"]
mod tests;

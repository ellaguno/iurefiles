//! Etiquetas, clientes, proyectos, contactos, vínculos y búsquedas guardadas.
//!
//! Van en su propio archivo, aparte del índice: el índice se rehace leyendo los archivos y esto no.
//! Todo vive en memoria; quien lee toma una copia que nadie le cambia ([`Org::now`]) y no espera a
//! quien escribe.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use iurefiles_model::{FileId, Label, LabelKind, Linked, Place, Remote, Rule, Saved};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{Result, analyzer, query, write};

#[path = "catalog.rs"]
mod catalog;
pub use catalog::Synced;
#[path = "rules.rs"]
mod rules;

const LABELS: TableDefinition<u64, &[u8]> = TableDefinition::new("labels");
const LINKED: TableDefinition<u64, &[u8]> = TableDefinition::new("linked");
const RULES: TableDefinition<u64, &[u8]> = TableDefinition::new("rules");
const SAVED: TableDefinition<u64, &[u8]> = TableDefinition::new("saved");
/// Lo que el usuario borró de un catálogo: no vuelve.
const SKIPPED: TableDefinition<u64, &[u8]> = TableDefinition::new("skipped");
const NEXT: TableDefinition<&str, u64> = TableDefinition::new("next");
const LOG: TableDefinition<u64, &[u8]> = TableDefinition::new("log");
/// Consultas de asistentes que se recuerdan.
const MAX_LOG: u64 = 500;

/// Un archivo al que se le pone un vínculo.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// Su número en el índice.
    pub at: u64,
    pub path: String,
    pub size: u64,
    pub mtime: i64,
    pub node: Option<FileId>,
}

impl Target {
    /// Todavía sin nada.
    fn linked(&self) -> Linked {
        Linked {
            id: 0,
            path: self.path.clone(),
            size: self.size,
            mtime: self.mtime,
            node: self.node,
            print: None,
            place: Place::Here(self.at),
            labels: BTreeSet::new(),
            refused: BTreeSet::new(),
            ruled: BTreeSet::new(),
        }
    }
}

/// Lo que consultó un asistente.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Milisegundos desde 1970.
    pub at: i64,
    pub tool: String,
    /// Lo que buscó, o el archivo que leyó.
    pub what: String,
    /// Resultados, o letras entregadas.
    pub n: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Dirty {
    Label(u64),
    File(u64),
    Saved(u64),
    Skipped(u64),
    Rule(u64),
}

/// Todo lo organizado, en un momento dado.
#[derive(Clone, Default)]
pub struct State {
    pub labels: BTreeMap<u64, Label>,
    pub files: BTreeMap<u64, Linked>,
    pub saved: BTreeMap<u64, Saved>,
    pub rules: BTreeMap<u64, Rule>,
    skipped: BTreeMap<u64, Remote>,
    /// Archivos de cada etiqueta que están en el índice; los de un cliente incluyen los de sus
    /// proyectos y contactos.
    pub counts: HashMap<u64, u64>,
    pub lost: u64,
    /// Ruta → vínculo, de lo que está en su lugar.
    by_path: HashMap<String, u64>,
    next: u64,
    dirty: BTreeSet<Dirty>,
}

impl State {
    fn new_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Guarda una etiqueta, nueva si su `id` es cero. Si ya hay otra igual, devuelve esa.
    pub fn put_label(&mut self, mut l: Label) -> u64 {
        l.name = l.name.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = fold(&l.name);
        let twin = |o: &Label| matches!((&o.remote, &l.remote), (Some(a), Some(b)) if a.is(b));
        let same = |o: &&Label| o.id != l.id && (o.kind == l.kind && fold(&o.name) == name || twin(o));
        if l.name.is_empty() {
            return 0;
        }
        if let Some(o) = self.labels.values().find(same) {
            return o.id;
        }
        l.client = l
            .client
            .filter(|c| l.kind.has_client() && self.labels.get(c).is_some_and(|c| c.kind == LabelKind::Cliente));
        if l.id == 0 {
            l.id = self.new_id();
        }
        // Si dejó de ser cliente, nada puede seguir siendo suyo.
        if l.kind != LabelKind::Cliente {
            self.orphan(l.id);
        }
        let id = l.id;
        self.dirty.insert(Dirty::Label(id));
        self.labels.insert(id, l);
        id
    }

    fn orphan(&mut self, client: u64) {
        for o in self.labels.values_mut().filter(|o| o.client == Some(client)) {
            o.client = None;
            self.dirty.insert(Dirty::Label(o.id));
        }
    }

    /// La borra el usuario: si es de un catálogo, no vuelve a salir.
    pub fn remove_label(&mut self, id: u64) {
        if let Some(r) = self.labels.get(&id).and_then(|l| l.remote.clone()) {
            let n = self.new_id();
            self.skipped.insert(n, r);
            self.dirty.insert(Dirty::Skipped(n));
        }
        self.drop_label(id);
    }

    fn drop_label(&mut self, id: u64) {
        self.labels.remove(&id);
        self.dirty.insert(Dirty::Label(id));
        self.orphan(id);
        let rules: Vec<u64> = self.rules.values().filter(|r| r.label == id).map(|r| r.id).collect();
        rules.into_iter().for_each(|r| self.remove_rule(r, true));
        let has = |f: &&Linked| f.labels.contains(&id) || f.refused.contains(&id);
        let with: Vec<u64> = self.files.values().filter(has).map(|f| f.id).collect();
        for f in with {
            self.edit(f, |f| {
                f.labels.remove(&id);
                f.refused.remove(&id);
            });
        }
        let saved: Vec<u64> = self.saved.values().filter(|s| s.label == Some(id)).map(|s| s.id).collect();
        saved.into_iter().for_each(|s| self.remove_saved(s));
    }

    pub fn put_saved(&mut self, mut s: Saved) -> u64 {
        if s.id == 0 {
            s.id = self.new_id();
        }
        let id = s.id;
        self.dirty.insert(Dirty::Saved(id));
        self.saved.insert(id, s);
        id
    }

    pub fn remove_saved(&mut self, id: u64) {
        self.saved.remove(&id);
        self.dirty.insert(Dirty::Saved(id));
    }

    /// Pone o quita una etiqueta a un archivo del índice. Lo que se quita no se vuelve a sugerir.
    pub fn link(&mut self, t: &Target, label: u64, on: bool) {
        if on {
            self.mark(t, label, Some(true));
        } else if self.at_path(&t.path).is_some_and(|f| f.labels.contains(&label)) {
            self.mark(t, label, Some(false));
        }
    }

    /// Lo liga, o recuerda que no es suyo. `None`: como si nunca se hubiera dicho.
    pub fn mark(&mut self, t: &Target, label: u64, yes: Option<bool>) {
        if !self.labels.contains_key(&label) {
            return;
        }
        let one = |on: bool| if on { [label].into() } else { BTreeSet::new() };
        match self.by_path.get(&t.path).copied() {
            Some(f) => self.edit(f, |f| {
                f.labels.remove(&label);
                f.refused.remove(&label);
                f.ruled.remove(&label);
                match yes {
                    Some(true) => f.labels.insert(label),
                    Some(false) => f.refused.insert(label),
                    None => false,
                };
            }),
            None if yes.is_some() => {
                let (labels, refused) = (one(yes == Some(true)), one(yes == Some(false)));
                self.add_file(Linked { labels, refused, ..t.linked() });
            }
            None => {}
        }
    }

    /// Agrega un archivo con sus vínculos.
    pub fn add_file(&mut self, mut f: Linked) {
        f.id = self.new_id();
        self.dirty.insert(Dirty::File(f.id));
        if f.here().is_some() {
            self.by_path.insert(f.path.clone(), f.id);
        }
        self.files.insert(f.id, f);
    }

    /// Cambia un archivo ligado. Sin etiquetas deja de recordarse, salvo que haya algo que no es suyo y
    /// siga en su lugar.
    pub fn edit(&mut self, id: u64, change: impl FnOnce(&mut Linked)) {
        let Some(f) = self.files.get_mut(&id) else { return };
        let old = f.clone();
        change(f);
        f.ruled.retain(|l| f.labels.contains(l));
        if *f == old {
            return;
        }
        self.dirty.insert(Dirty::File(id));
        if self.by_path.get(&old.path) == Some(&id) {
            self.by_path.remove(&old.path);
        }
        let gone = matches!(f.place, Place::Lost { .. } | Place::Trashed);
        if f.labels.is_empty() && (f.refused.is_empty() || gone) {
            self.files.remove(&id);
        } else if f.here().is_some() {
            self.by_path.insert(f.path.clone(), id);
        }
    }

    pub fn at_path(&self, path: &str) -> Option<&Linked> {
        self.files.get(self.by_path.get(path)?)
    }

    /// Las etiquetas de un archivo, primero su cliente.
    pub fn labels_of(&self, path: &str) -> Vec<&Label> {
        let Some(f) = self.at_path(path) else { return Vec::new() };
        let mut v: Vec<&Label> = f.labels.iter().filter_map(|l| self.labels.get(l)).collect();
        v.sort_by_cached_key(|l| (order(l.kind), fold(&l.name)));
        v
    }

    /// Las de un tipo, por nombre.
    pub fn of_kind(&self, k: LabelKind) -> Vec<&Label> {
        let mut an = analyzer();
        let mut v: Vec<&Label> = self.labels.values().filter(|l| l.kind == k).collect();
        v.sort_by_cached_key(|l| query::fold(&l.name, &mut an));
        v
    }

    /// Una etiqueta y, si es un cliente, lo que es suyo.
    fn family(&self, id: u64) -> impl Iterator<Item = u64> + '_ {
        std::iter::once(id).chain(self.labels.values().filter(move |l| l.client == Some(id)).map(|l| l.id))
    }

    /// Las que responden a `text`: por su nombre o como también se les conoce, desde el principio de
    /// una palabra; `whole`, completo.
    pub(crate) fn matching(&self, kind: Option<LabelKind>, text: &str, whole: bool) -> BTreeSet<u64> {
        let want = fold(text);
        if want.is_empty() {
            return BTreeSet::new();
        }
        let mut an = analyzer();
        let mut hit = |name: &String| {
            let name = query::fold(name, &mut an);
            if whole { name == want } else { format!(" {name}").contains(&format!(" {want}")) }
        };
        let all = self.labels.values().filter(|l| kind.is_none_or(|k| k == l.kind));
        all.filter(|l| hit(&l.name) || l.aliases.iter().any(&mut hit)).flat_map(|l| self.family(l.id)).collect()
    }

    /// Los números en el índice de lo que tenga alguna de estas etiquetas.
    pub(crate) fn ids(&self, labels: &BTreeSet<u64>) -> Vec<u64> {
        let with = self.files.values().filter(|f| !f.labels.is_disjoint(labels));
        with.filter_map(Linked::here).collect()
    }

    pub(crate) fn ids_of(&self, label: u64) -> Vec<u64> {
        self.ids(&self.family(label).collect())
    }

    /// Los mismos, del más nuevo al más viejo.
    pub fn newest_of(&self, label: u64) -> Vec<u64> {
        let family: BTreeSet<u64> = self.family(label).collect();
        let with = self.files.values().filter(|f| !f.labels.is_disjoint(&family));
        let mut all: Vec<(i64, u64)> = with.filter_map(|f| Some((f.mtime, f.here()?))).collect();
        all.sort_unstable_by(|a, b| b.cmp(a));
        all.into_iter().map(|(_, id)| id).collect()
    }

    /// Los que tienen algo de este tipo, o de cualquiera.
    pub(crate) fn ids_with(&self, kind: Option<LabelKind>) -> Vec<u64> {
        let of = |l: &&Label| kind.is_none_or(|k| l.kind == k);
        self.ids(&self.labels.values().filter(of).map(|l| l.id).collect())
    }

    fn count(&mut self) {
        self.counts.clear();
        for f in self.files.values().filter(|f| f.here().is_some()) {
            let own = f.labels.iter().filter_map(|l| self.labels.get(l));
            let all: BTreeSet<u64> = own.flat_map(|l| [Some(l.id), l.client]).flatten().collect();
            for l in all {
                *self.counts.entry(l).or_default() += 1;
            }
        }
        self.lost = self.files.values().filter(|f| f.is_lost()).count() as u64;
    }
}

fn order(k: LabelKind) -> usize {
    LabelKind::ALL.iter().position(|x| *x == k).unwrap_or(0)
}

/// Sin mayúsculas, acentos ni signos.
pub fn fold(s: &str) -> String {
    query::fold(s, &mut analyzer())
}

pub struct Org {
    db: Database,
    state: RwLock<Arc<State>>,
    /// Quien escribe, uno a la vez.
    writing: Mutex<()>,
    rev: AtomicU64,
}

impl Org {
    pub(crate) fn open(db: Database) -> Result<Self> {
        let all = [LABELS, LINKED, SAVED, SKIPPED, RULES, LOG];
        let tx = db.begin_read()?;
        if tx.open_table(NEXT).is_err() || all.iter().any(|t| tx.open_table(*t).is_err()) {
            let tx = write(&db)?;
            for t in all {
                tx.open_table(t)?;
            }
            tx.open_table(NEXT)?;
            tx.commit()?;
        }
        let next = db.begin_read()?.open_table(NEXT)?.get("id")?.map_or(0, |v| v.value());
        let mut s = State {
            labels: load(&db, LABELS)?,
            files: load(&db, LINKED)?,
            saved: load(&db, SAVED)?,
            skipped: load(&db, SKIPPED)?,
            rules: load(&db, RULES)?,
            next,
            ..State::default()
        };
        s.by_path = s.files.values().filter(|f| f.here().is_some()).map(|f| (f.path.clone(), f.id)).collect();
        s.count();
        Ok(Self { db, state: RwLock::new(Arc::new(s)), writing: Mutex::new(()), rev: AtomicU64::new(0) })
    }

    pub fn now(&self) -> Arc<State> {
        Arc::clone(&self.state.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Cambia cuando los resultados de una búsqueda pueden ser otros.
    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::Acquire)
    }

    /// Hace unos cambios, todos o ninguno. Espera al disco: nunca desde la ventana.
    pub fn change<R>(&self, f: impl FnOnce(&mut State) -> R) -> Result<R> {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut s = State::clone(&self.now());
        let r = f(&mut s);
        let dirty = std::mem::take(&mut s.dirty);
        if dirty.is_empty() {
            return Ok(r);
        }
        let tx = write(&self.db)?;
        {
            let (mut l, mut f, mut v) = (tx.open_table(LABELS)?, tx.open_table(LINKED)?, tx.open_table(SAVED)?);
            let (mut k, mut r) = (tx.open_table(SKIPPED)?, tx.open_table(RULES)?);
            for d in dirty {
                match d {
                    Dirty::Label(id) => save(&mut l, id, s.labels.get(&id))?,
                    Dirty::File(id) => save(&mut f, id, s.files.get(&id))?,
                    Dirty::Saved(id) => save(&mut v, id, s.saved.get(&id))?,
                    Dirty::Skipped(id) => save(&mut k, id, s.skipped.get(&id))?,
                    Dirty::Rule(id) => save(&mut r, id, s.rules.get(&id))?,
                }
            }
            tx.open_table(NEXT)?.insert("id", s.next)?;
        }
        tx.commit()?;
        s.count();
        *self.state.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(s);
        self.rev.fetch_add(1, Ordering::Release);
        Ok(r)
    }

    pub fn log(&self, e: &LogEntry) -> Result<()> {
        let tx = write(&self.db)?;
        {
            let mut t = tx.open_table(LOG)?;
            let id = t.last()?.map_or(0, |(k, _)| k.value()) + 1;
            t.insert(id, serde_json::to_vec(e)?.as_slice())?;
            t.retain(|k, _| k + MAX_LOG > id)?;
        }
        Ok(tx.commit()?)
    }

    /// Lo último, primero.
    pub fn log_entries(&self) -> Result<Vec<LogEntry>> {
        Ok(load(&self.db, LOG)?.into_values().rev().collect())
    }

    pub fn clear_log(&self) -> Result<()> {
        let tx = write(&self.db)?;
        tx.open_table(LOG)?.retain(|_, _| false)?;
        Ok(tx.commit()?)
    }
}

fn load<T: DeserializeOwned>(db: &Database, t: TableDefinition<u64, &[u8]>) -> Result<BTreeMap<u64, T>> {
    let tx = db.begin_read()?;
    let mut out = BTreeMap::new();
    for r in tx.open_table(t)?.iter()? {
        let (k, v) = r?;
        out.insert(k.value(), serde_json::from_slice(v.value())?);
    }
    Ok(out)
}

fn save<T: Serialize>(t: &mut redb::Table<'_, u64, &[u8]>, id: u64, v: Option<&T>) -> Result<()> {
    match v {
        Some(v) => t.insert(id, serde_json::to_vec(v)?.as_slice())?,
        None => t.remove(id)?,
    };
    Ok(())
}

/// ¿Está `path` dentro de alguna de estas carpetas?
pub fn inside(path: &str, folders: &[String]) -> bool {
    folders.iter().any(|f| Path::new(path).starts_with(f))
}

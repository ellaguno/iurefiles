//! Lo que el usuario organiza: poner y quitar vínculos, guardar búsquedas, exportar e importar. En su
//! propio hilo, para que la ventana no espere al disco.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use iurefiles_model::{Label, LabelKind, Linked, Place, Saved};
use iurefiles_store::org::{Target, fold};
use iurefiles_store::{Search, Store};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::{Wake, rules};

/// Archivos que se ligan de una vez al elegir una carpeta.
const MAX_FOLDER: usize = 100_000;
/// Un archivo para importar más grande que esto no salió de aquí.
const MAX_IMPORT: u64 = 256 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// Pone o quita una etiqueta. Si es nueva (`id` cero), la crea. De una carpeta, todo lo que
    /// contiene.
    Link {
        paths: Vec<PathBuf>,
        label: Label,
        on: bool,
    },
    /// Contesta sugerencias: qué archivo, qué etiqueta. `yes`: si es suyo; `None` quita la respuesta.
    Answer {
        pairs: Vec<(PathBuf, u64)>,
        yes: Option<bool>,
    },
    /// Todo lo de una carpeta, también lo que llegue después. Si la etiqueta es nueva, la crea.
    Rule {
        folder: PathBuf,
        label: Label,
    },
    /// Con `links`, también los vínculos que puso.
    RemoveRule {
        id: u64,
        links: bool,
    },
    Label(Label),
    RemoveLabel(u64),
    Save(Saved),
    RemoveSaved(u64),
    /// El archivo perdido es este otro.
    Found {
        file: u64,
        path: String,
    },
    /// Olvida los vínculos de unos archivos perdidos.
    Drop(Vec<u64>),
    Export(PathBuf),
    Import(PathBuf),
}

/// Cómo salió. `n`: archivos tocados; `skipped`: los que no están en el índice.
#[derive(Debug)]
pub struct Outcome {
    pub order: Order,
    pub n: u64,
    pub skipped: u64,
    pub error: Option<String>,
}

pub struct Organizer {
    tx: Sender<Order>,
    pub done: Receiver<Outcome>,
}

impl Organizer {
    pub fn start(store: Arc<Store>, wake: Wake) -> std::io::Result<Self> {
        let (tx, rx) = channel::<Order>();
        let (out, done) = channel();
        std::thread::Builder::new().name("organizador".into()).spawn(move || {
            for order in rx {
                let r = run(&store, &order);
                let (n, skipped, error) = match r {
                    Ok((n, s)) => (n, s, None),
                    Err(e) => (0, 0, Some(e.to_string())),
                };
                if out.send(Outcome { order, n, skipped, error }).is_err() {
                    return;
                }
                wake();
            }
        })?;
        Ok(Self { tx, done })
    }

    pub fn send(&self, o: Order) {
        let _ = self.tx.send(o);
    }
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Archivos tocados y omitidos.
pub fn run(store: &Store, o: &Order) -> Res<(u64, u64)> {
    let org = store.org();
    Ok(match o {
        Order::Link { paths, label, on } => {
            if !on {
                // Si no, la regla los volvería a ligar.
                org.change(|s| {
                    let here = |r: &&iurefiles_model::Rule| {
                        r.label == label.id && paths.iter().any(|p| p.to_string_lossy() == r.folder)
                    };
                    let ids: Vec<u64> = s.rules.values().filter(here).map(|r| r.id).collect();
                    ids.into_iter().for_each(|id| s.remove_rule(id, true));
                })?;
            }
            let (found, skipped) = targets(store, paths)?;
            if found.is_empty() {
                return Ok((0, skipped));
            }
            org.change(|s| {
                let id = if label.id == 0 { s.put_label(label.clone()) } else { label.id };
                found.iter().for_each(|t| s.link(t, id, *on));
            })?;
            (found.len() as u64, skipped)
        }
        Order::Answer { pairs, yes } => {
            let paths: Vec<PathBuf> = pairs.iter().map(|(p, _)| p.clone()).collect();
            let (found, skipped) = targets(store, &paths)?;
            let of: HashMap<&str, &Target> = found.iter().map(|t| (t.path.as_str(), t)).collect();
            org.change(|s| {
                for (p, label) in pairs {
                    if let Some(t) = of.get(p.to_string_lossy().as_ref()) {
                        s.mark(t, *label, *yes);
                    }
                }
            })?;
            (found.len() as u64, skipped)
        }
        Order::Rule { folder, label } => {
            if !Config::load(store).sources.iter().any(|s| folder.starts_with(s)) {
                return Ok((0, 1));
            }
            let at = folder.to_string_lossy().into_owned();
            org.change(|s| {
                let id = if label.id == 0 { s.put_label(label.clone()) } else { label.id };
                s.put_rule(&at, id)
            })?;
            (apply_at(store, &at)?, 0)
        }
        Order::RemoveRule { id, links } => {
            let at = org.now().rules.get(id).map(|r| r.folder.clone());
            org.change(|s| s.remove_rule(*id, *links))?;
            // Una regla de más arriba puede alcanzar lo que esta dejó.
            if let Some(at) = at {
                apply_at(store, &at)?;
            }
            (0, 0)
        }
        Order::Label(l) => {
            org.change(|s| s.put_label(l.clone()))?;
            (0, 0)
        }
        Order::RemoveLabel(id) => {
            org.change(|s| s.remove_label(*id))?;
            (0, 0)
        }
        Order::Save(s) => {
            org.change(|o| o.put_saved(s.clone()))?;
            (0, 0)
        }
        Order::RemoveSaved(id) => {
            org.change(|s| s.remove_saved(*id))?;
            (0, 0)
        }
        Order::Found { file, path } => found(store, *file, path)?,
        Order::Drop(ids) => {
            org.change(|s| {
                ids.iter().for_each(|id| {
                    s.edit(*id, |f| {
                        f.labels.clear();
                        f.refused.clear();
                    })
                })
            })?;
            (ids.len() as u64, 0)
        }
        Order::Export(to) => {
            let csv = to.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
            let now = org.now();
            let text = if csv { to_csv(&now) } else { serde_json::to_string_pretty(&to_backup(&now))? };
            std::fs::write(to, text)?;
            (now.files.values().filter(|f| !f.labels.is_empty()).count() as u64, 0)
        }
        Order::Import(from) => {
            if std::fs::metadata(from)?.len() > MAX_IMPORT {
                return Err("es demasiado grande".into());
            }
            import(store, serde_json::from_slice(&std::fs::read(from)?)?)?
        }
    })
}

/// Lo que no quepa aquí lo liga el siguiente repaso.
fn apply_at(store: &Store, folder: &str) -> Res<u64> {
    let s = Search { under: Some(folder.into()), limit: MAX_FOLDER, ..Search::default() };
    let all = store.records(&store.find(&s)?.ids)?;
    Ok(rules::apply(store, all.iter().map(|(p, r)| (p, r)))?)
}

/// Los archivos del índice que hay en `paths`.
fn targets(store: &Store, paths: &[PathBuf]) -> Res<(Vec<Target>, u64)> {
    let (mut out, mut skipped) = (Vec::new(), 0);
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    let mut add = |path: String, r: iurefiles_model::FileRecord| {
        let node = if r.remote { None } else { iurefiles_scan::file_id(Path::new(&path)) };
        out.push(Target { at: r.id, path, size: r.size, mtime: r.mtime, node });
    };
    for p in paths {
        let text = p.to_string_lossy().into_owned();
        if p.is_dir() {
            let s = Search { under: Some(text), limit: MAX_FOLDER, ..Search::default() };
            let all = store.records(&store.find(&s)?.ids)?;
            skipped += u64::from(all.is_empty());
            all.into_iter().for_each(|(p, r)| add(p, r));
        } else {
            let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            names.entry(dir).or_default().push(text);
        }
    }
    for (dir, wanted) in names {
        let mut all: HashMap<_, _> =
            store.children(&dir, &[], crate::browse::MAX_ENTRIES.max(MAX_FOLDER))?.into_iter().collect();
        for w in wanted {
            match all.remove(&w) {
                Some(r) => add(w, r),
                None => skipped += 1,
            }
        }
    }
    Ok((out, skipped))
}

fn found(store: &Store, file: u64, path: &str) -> Res<(u64, u64)> {
    let (t, _) = targets(store, &[PathBuf::from(path)])?;
    let Some(t) = t.into_iter().next() else { return Ok((0, 1)) };
    store.org().change(|s| {
        let Some(old) = s.files.get(&file).cloned() else { return };
        if s.at_path(&t.path).is_some() {
            // Ya tenía vínculos propios: se le suman los del perdido.
            old.labels.iter().for_each(|l| s.link(&t, *l, true));
            s.edit(file, |f| {
                f.labels.clear();
                f.refused.clear();
            });
        } else {
            s.edit(file, |f| {
                let (labels, refused, ruled) = (f.labels.clone(), f.refused.clone(), f.ruled.clone());
                let place = Place::Here(t.at);
                *f = Linked {
                    id: file,
                    path: t.path,
                    size: t.size,
                    mtime: t.mtime,
                    node: t.node,
                    print: None,
                    place,
                    labels,
                    refused,
                    ruled,
                };
            });
        }
    })?;
    Ok((1, 0))
}

// ------------------------------------------------------------------ exportar e importar

const FORMAT: &str = "iurefiles-vinculos";

#[derive(Serialize, Deserialize)]
struct Backup {
    formato: String,
    version: u32,
    etiquetas: Vec<Label>,
    archivos: Vec<BackupFile>,
    #[serde(default)]
    busquedas: Vec<Saved>,
    #[serde(default)]
    reglas: Vec<BackupRule>,
}

#[derive(Serialize, Deserialize)]
struct BackupRule {
    carpeta: String,
    etiqueta: u64,
}

#[derive(Serialize, Deserialize)]
struct BackupFile {
    ruta: String,
    bytes: u64,
    modificado: i64,
    #[serde(default)]
    sha256: Option<String>,
    etiquetas: BTreeSet<u64>,
    /// Lo que no es suyo.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    rechazadas: BTreeSet<u64>,
    /// De sus etiquetas, las que puso una regla.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    por_regla: BTreeSet<u64>,
}

fn to_backup(s: &iurefiles_store::org::State) -> Backup {
    let file = |f: &Linked| BackupFile {
        ruta: f.path.clone(),
        bytes: f.size,
        modificado: f.mtime,
        sha256: f.print.clone().filter(|p| !p.is_empty()),
        etiquetas: f.labels.clone(),
        rechazadas: f.refused.clone(),
        por_regla: f.ruled.clone(),
    };
    Backup {
        formato: FORMAT.into(),
        version: 1,
        etiquetas: s.labels.values().cloned().collect(),
        archivos: s.files.values().map(file).collect(),
        busquedas: s.saved.values().cloned().collect(),
        reglas: s.rules.values().map(|r| BackupRule { carpeta: r.folder.clone(), etiqueta: r.label }).collect(),
    }
}

/// Un renglón por vínculo, para una hoja de cálculo.
fn to_csv(s: &iurefiles_store::org::State) -> String {
    let quoted = |t: &str| format!("\"{}\"", t.replace('"', "\"\""));
    // Una hoja de cálculo ejecutaría un nombre que empiece así.
    let safe = |t: &str| if t.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{t}") } else { t.into() };
    // La marca del principio hace que Excel lea bien los acentos.
    let mut out = String::from("\u{feff}archivo,tipo,nombre,cliente,encontrado\r\n");
    for f in s.files.values() {
        for l in f.labels.iter().filter_map(|l| s.labels.get(l)) {
            let client = l.client.and_then(|c| s.labels.get(&c)).map_or("", |c| c.name.as_str());
            let there = if f.here().is_some() { "sí" } else { "no" };
            let row = [&f.path, l.kind.id(), &l.name, client, there].map(|t| quoted(&safe(t)));
            out.push_str(&row.join(","));
            out.push_str("\r\n");
        }
    }
    out
}

/// Suma lo de un respaldo a lo que haya. Lo que no esté en su lugar se busca por su contenido en el
/// siguiente repaso.
fn import(store: &Store, b: Backup) -> Res<(u64, u64)> {
    if b.formato != FORMAT || b.version != 1 {
        return Err("no es un respaldo de vínculos de IureFiles".into());
    }
    let paths: Vec<PathBuf> = b.archivos.iter().map(|f| PathBuf::from(&f.ruta)).collect();
    let (here, _) = targets(store, &paths)?;
    let here: HashMap<&str, &Target> = here.iter().map(|t| (t.path.as_str(), t)).collect();
    let (mut n, mut away) = (0, 0);
    store.org().change(|s| {
        // Los clientes primero: los demás los mencionan.
        let mut ids: BTreeMap<u64, u64> = BTreeMap::new();
        let mut labels = b.etiquetas;
        labels.sort_by_key(|l| l.kind != LabelKind::Cliente);
        for l in labels {
            let old = l.id;
            let client = l.client.and_then(|c| ids.get(&c).copied());
            ids.insert(old, s.put_label(Label { id: 0, client, ..l }));
        }
        // Antes que los archivos: crear una regla olvida lo que se dijo que no.
        for r in &b.reglas {
            let Some(label) = ids.get(&r.etiqueta) else { continue };
            let kind = |l: &u64| s.labels.get(l).map(|l| l.kind);
            let taken = s.rules_at(&r.carpeta).any(|o| kind(&o.label) == kind(label));
            if !taken {
                s.put_rule(&r.carpeta, *label);
            }
        }
        for f in b.archivos {
            let by_rule: BTreeSet<u64> = f.por_regla.iter().filter_map(|l| ids.get(l).copied()).collect();
            let labels: BTreeSet<u64> = f.etiquetas.iter().filter_map(|l| ids.get(l).copied()).collect();
            // Con el mismo tamaño y fecha es el mismo; si cambió, lo dirá su contenido.
            match here.get(f.ruta.as_str()).filter(|t| (t.size, t.mtime) == (f.bytes, f.modificado)) {
                Some(t) => {
                    for l in f.rechazadas.iter().filter_map(|l| ids.get(l)) {
                        if !s.at_path(&t.path).is_some_and(|f| f.labels.contains(l)) {
                            s.mark(t, *l, Some(false));
                        }
                    }
                    let had = s.at_path(&t.path).map(|f| f.labels.clone()).unwrap_or_default();
                    labels.iter().filter(|l| !had.contains(l)).for_each(|l| s.link(t, *l, true));
                    if let Some(id) = s.at_path(&t.path).map(|f| f.id) {
                        s.edit(id, |f| f.ruled.extend(by_rule.difference(&had)));
                    }
                    n += u64::from(!labels.is_empty());
                }
                // Lo que solo puso una regla, ella lo vuelve a poner.
                None if labels != by_rule => {
                    let print = f.sha256.as_deref().filter(|p| !p.is_empty());
                    let twice = |o: &&Linked| match o.here() {
                        None => o.path == f.ruta,
                        Some(_) => print.is_some() && o.print.as_deref() == print,
                    };
                    let known = s.files.values().find(twice).map(|o| o.id);
                    match known {
                        Some(id) => s.edit(id, |o| o.labels.extend(&labels)),
                        None => s.add_file(Linked {
                            id: 0,
                            path: f.ruta,
                            size: f.bytes,
                            mtime: f.modificado,
                            node: None,
                            print: f.sha256,
                            // Cualquiera con su contenido es él.
                            place: Place::Lost { mark: 0, maybe: Vec::new() },
                            labels,
                            refused: BTreeSet::new(),
                            ruled: by_rule,
                        }),
                    }
                    away += 1;
                }
                None => {}
            }
        }
        for q in b.busquedas {
            let label = q.label.and_then(|l| ids.get(&l).copied());
            let have = s.saved.values().any(|o| fold(&o.name) == fold(&q.name) && o.text == q.text);
            if !have && (q.label.is_none() || label.is_some()) {
                s.put_saved(Saved { id: 0, label, ..q });
            }
        }
    })?;
    for r in b.reglas {
        apply_at(store, &r.carpeta)?;
    }
    Ok((n, away))
}

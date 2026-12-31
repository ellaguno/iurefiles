//! Búsquedas en su propio hilo. Solo importa la última: escribir rápido no las encola.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iurefiles_model::FileRecord;
use iurefiles_store::{Marks, Search, Store};

use crate::Wake;

/// Texto que se muestra en la vista previa, en bytes, a partir de la primera coincidencia.
const MAX_BODY: usize = 100_000;
/// Cuánto se enseña antes de la primera coincidencia.
const LEAD: usize = 600;

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Find(Search),
    /// Fragmento de un resultado.
    Snippet {
        text: String,
        id: u64,
    },
    /// Texto de un archivo, con lo buscado marcado.
    Body {
        text: String,
        id: u64,
    },
}

/// Un archivo o carpeta de la lista.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub path: String,
    pub rec: FileRecord,
    pub dir: bool,
}

impl Row {
    pub fn name(&self) -> &str {
        self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path)
    }
}

#[derive(Debug)]
pub enum Answer {
    Found {
        search: Search,
        total: usize,
        /// Cuántos habría en todo el índice y de cualquier tipo.
        wide: usize,
        rows: Vec<Row>,
        took: Duration,
    },
    /// La consulta no se entendió, o el índice falló.
    Failed {
        search: Search,
        error: String,
    },
    Snippet {
        text: String,
        id: u64,
        found: Option<(String, Marks)>,
    },
    /// `cut`: no empieza en el principio, o no llega al final.
    Body {
        text: String,
        id: u64,
        body: String,
        marks: Marks,
        cut: bool,
    },
}

#[derive(Default)]
struct Queue {
    find: Option<Search>,
    body: Option<(String, u64)>,
    snippets: VecDeque<(String, u64)>,
    quit: bool,
}

pub struct Finder {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    pub answers: Receiver<Answer>,
}

/// Fragmentos en espera; los más viejos ya no están a la vista.
const MAX_SNIPPETS: usize = 100;

impl Finder {
    pub fn start(store: Arc<Store>, wake: Wake) -> std::io::Result<Self> {
        let queue: Arc<(Mutex<Queue>, Condvar)> = Arc::default();
        let (tx, answers) = channel();
        let q = Arc::clone(&queue);
        std::thread::Builder::new().name("buscador".into()).spawn(move || serve(&store, &q, &tx, &wake))?;
        Ok(Self { queue, answers })
    }

    pub fn ask(&self, a: Ask) {
        let mut q = self.queue.0.lock().unwrap_or_else(PoisonError::into_inner);
        match a {
            Ask::Find(s) => {
                q.find = Some(s);
                q.snippets.clear();
            }
            Ask::Body { text, id } => q.body = Some((text, id)),
            Ask::Snippet { text, id } => {
                q.snippets.push_back((text, id));
                if q.snippets.len() > MAX_SNIPPETS {
                    q.snippets.pop_front();
                }
            }
        }
        self.queue.1.notify_one();
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap_or_else(PoisonError::into_inner).quit = true;
        self.queue.1.notify_one();
    }
}

fn next(q: &(Mutex<Queue>, Condvar)) -> Option<Ask> {
    let mut g = q.0.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if g.quit {
            return None;
        }
        if let Some(s) = g.find.take() {
            return Some(Ask::Find(s));
        }
        if let Some((text, id)) = g.body.take() {
            return Some(Ask::Body { text, id });
        }
        if let Some((text, id)) = g.snippets.pop_front() {
            return Some(Ask::Snippet { text, id });
        }
        g = q.1.wait(g).unwrap_or_else(PoisonError::into_inner);
    }
}

fn serve(store: &Store, q: &(Mutex<Queue>, Condvar), tx: &Sender<Answer>, wake: &Wake) {
    while let Some(a) = next(q) {
        let answer = match a {
            Ask::Find(search) => find(store, search),
            Ask::Snippet { text, id } => {
                let found = store.snippet(&text, id, 200).ok().flatten();
                Answer::Snippet { text, id, found }
            }
            Ask::Body { text, id } => body(store, text, id),
        };
        if tx.send(answer).is_err() {
            return;
        }
        wake();
    }
}

fn find(store: &Store, search: Search) -> Answer {
    let start = Instant::now();
    let r = store.find(&search).and_then(|r| Ok((r.total, store.records(&r.ids)?)));
    match r {
        Ok((total, rows)) => Answer::Found {
            wide: wide(store, &search).unwrap_or(total),
            search,
            total,
            rows: rows.into_iter().map(|(path, rec)| Row { path, rec, dir: false }).collect(),
            took: start.elapsed(),
        },
        Err(e) => Answer::Failed { search, error: e.to_string() },
    }
}

/// Los que se quedan fuera por un filtro que se olvidó puesto.
fn wide(store: &Store, s: &Search) -> Option<usize> {
    let filtered = !s.kinds.is_empty() || s.under.is_some() || s.label.is_some();
    if s.text.trim().is_empty() || !filtered {
        return None;
    }
    let all = Search { text: s.text.clone(), limit: 1, ..Search::default() };
    store.find(&all).ok().map(|r| r.total)
}

fn body(store: &Store, text: String, id: u64) -> Answer {
    let full = store.body(id).ok().flatten().unwrap_or_default();
    let first = store.marks(&text, &full).first().map_or(0, |m| m.start);
    // Desde el principio si la coincidencia está cerca; si no, desde un poco antes de ella.
    let from = if first < MAX_BODY / 2 { 0 } else { floor(&full, first - LEAD) };
    let to = floor(&full, from.saturating_add(MAX_BODY));
    let body = full.get(from..to).unwrap_or_default().to_string();
    let marks = store.marks(&text, &body);
    let cut = from > 0 || to < full.len();
    Answer::Body { text, id, body, marks, cut }
}

/// El límite de letra más cercano hacia atrás.
fn floor(s: &str, at: usize) -> usize {
    (0..=at.min(s.len())).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0)
}

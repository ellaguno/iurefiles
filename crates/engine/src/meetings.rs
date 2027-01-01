//! Las reuniones de IureTranscribe: cada una con su grabación, su transcripción, su resumen y su minuta.
//!
//! De IureTranscribe solo se leen sus archivos, que están en este equipo; nunca se escribe en ellos. Lo
//! que se lee se trata como ajeno: con tope de tamaño, y lo que no se entiende se salta.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iurefiles_model::Kind;
use iurefiles_store::org::fold;
use iurefiles_store::{Marks, Store};
use serde::Deserialize;
use serde::de::IgnoredAny;

use crate::{Row, Wake, browse};

const APP: &str = "com.iurefficient.iuretranscribe";
const MAX_SETTINGS: u64 = 1 << 20;
/// Trae las transcripciones completas.
const MAX_JOBS: u64 = 64 << 20;
const MAX_PENDING: usize = 500;
const MAX_TEXT: u64 = 32 << 20;
const MAX_SEGMENTS: usize = 50_000;
const MAX_ENTRIES: usize = 10_000;
/// Texto que se conserva en memoria para buscar.
const MAX_KEPT: usize = 64 << 20;
/// Cuánto vale la lista sin volver a leerla.
const FRESH: Duration = Duration::from_secs(4);
/// Letras de un fragmento, y cuántas van antes de lo buscado.
const PIECE: usize = 160;
const LEAD: usize = 40;

const TRANSCRIPTS: [&str; 4] = ["json", "srt", "vtt", "txt"];
const SUMMARY: [&str; 2] = ["_resumen.md", "_summary.md"];
const MINUTES: [&str; 2] = ["_minuta.md", "_minutes.md"];
/// Lo que IureTranscribe acepta. `ts` queda fuera: casi siempre es código.
const MEDIA: [&str; 21] = [
    "wav", "mp3", "m4a", "aac", "flac", "ogg", "oga", "opus", "wma", "aiff", "aif", "mp4", "m4v", "mov", "mkv", "webm",
    "avi", "mpg", "mpeg", "3gp", "wmv",
];

/// Dónde deja sus cosas IureTranscribe.
#[derive(Clone, Debug, Default)]
pub struct Homes {
    pub config: PathBuf,
    pub data: PathBuf,
    /// Donde graba, si no se eligió otra carpeta.
    pub recordings: PathBuf,
}

impl Homes {
    pub fn new(config: &Path, data: &Path, music: &Path) -> Self {
        Self { config: config.join(APP), data: data.join(APP), recordings: music.join("IureTranscribe") }
    }
}

/// Los archivos de una reunión.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    pub media: Option<PathBuf>,
    /// En todos los formatos que haya; el primero es el que se lee.
    pub transcripts: Vec<PathBuf>,
    pub summary: Option<PathBuf>,
    pub minutes: Option<PathBuf>,
}

impl Parts {
    pub fn all(&self) -> impl Iterator<Item = &PathBuf> {
        self.media.iter().chain(&self.transcripts).chain(&self.summary).chain(&self.minutes)
    }

    /// ¿Hay algo más que la grabación?
    pub fn is_talk(&self) -> bool {
        !self.transcripts.is_empty() || self.summary.is_some() || self.minutes.is_some()
    }
}

/// En qué milisegundo, si se sabe; el fragmento, y qué resaltar en él.
pub type Hit = (Option<i64>, String, Marks);

/// Una reunión de la lista.
#[derive(Clone, Debug)]
pub struct Meeting {
    pub title: String,
    pub people: Vec<String>,
    pub place: String,
    pub secs: Option<f64>,
    pub parts: Parts,
    /// La grabación o, si ya no está, lo que quede.
    pub row: Row,
    /// Dónde aparece lo buscado.
    pub hit: Option<Hit>,
}

#[derive(Clone, Debug, Default)]
pub struct List {
    pub text: String,
    /// De la más nueva a la más antigua.
    pub meetings: Vec<Meeting>,
    /// Cuántas hay sin buscar nada.
    pub total: usize,
    pub installed: bool,
    /// Carpetas donde deja sus archivos, si existen.
    pub folders: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Segment {
    pub start: i64,
    pub end: i64,
    pub who: Option<String>,
    pub text: String,
}

/// Una reunión abierta.
#[derive(Clone, Debug, Default)]
pub struct Talk {
    pub title: Option<String>,
    pub people: Vec<String>,
    pub place: String,
    pub media: Option<Row>,
    pub summary: Option<Row>,
    pub minutes: Option<Row>,
    pub segments: Vec<Segment>,
    /// La transcripción trae la hora de cada frase.
    pub timed: bool,
    /// Había más frases que [`MAX_SEGMENTS`].
    pub cut: bool,
}

#[derive(Debug)]
pub enum Said {
    List(List),
    /// `None`: ese archivo no es parte de una reunión.
    Open(PathBuf, Option<Box<Talk>>),
}

#[derive(Default)]
struct Queue {
    list: Option<(String, bool)>,
    open: Option<PathBuf>,
    quit: bool,
}

type Shared = Arc<(Mutex<Queue>, Condvar)>;

/// Lee las reuniones en su propio hilo. De cada pregunta solo importa la última.
pub struct Meetings {
    queue: Shared,
    pub said: Receiver<Said>,
}

impl Meetings {
    pub fn start(homes: Option<Homes>, store: Arc<Store>, wake: Wake) -> std::io::Result<Self> {
        let queue = Shared::default();
        let (tx, said) = channel();
        let q = Arc::clone(&queue);
        std::thread::Builder::new().name("reuniones".into()).spawn(move || {
            serve(&q, &tx, &wake, &mut Reader::new(homes, store));
        })?;
        Ok(Self { queue, said })
    }

    /// `again`: sin usar la lista que ya se tenía.
    pub fn list(&self, text: &str, again: bool) {
        self.ask(|q| q.list = Some((text.into(), again)));
    }

    /// ¿Qué hay junto a este archivo?
    pub fn open(&self, path: &Path) {
        self.ask(|q| q.open = Some(path.into()));
    }

    fn ask(&self, f: impl FnOnce(&mut Queue)) {
        f(&mut self.queue.0.lock().unwrap_or_else(PoisonError::into_inner));
        self.queue.1.notify_one();
    }
}

impl Drop for Meetings {
    fn drop(&mut self) {
        self.ask(|q| q.quit = true);
    }
}

enum Question {
    List(String, bool),
    Open(PathBuf),
}

fn next(q: &(Mutex<Queue>, Condvar)) -> Option<Question> {
    let mut g = q.0.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if g.quit {
            return None;
        }
        // Lo abierto es lo que se está mirando.
        if let Some(p) = g.open.take() {
            return Some(Question::Open(p));
        }
        if let Some((t, again)) = g.list.take() {
            return Some(Question::List(t, again));
        }
        g = q.1.wait(g).unwrap_or_else(PoisonError::into_inner);
    }
}

fn serve(q: &Shared, tx: &Sender<Said>, wake: &Wake, r: &mut Reader) {
    while let Some(a) = next(q) {
        let said = match a {
            Question::Open(p) => {
                let t = r.open(&p).map(Box::new);
                Said::Open(p, t)
            }
            Question::List(text, again) => {
                // Buscar en muchas transcripciones se abandona si ya se escribió otra cosa.
                let halt = || {
                    let g = q.0.lock().unwrap_or_else(PoisonError::into_inner);
                    g.quit || g.list.is_some()
                };
                match r.list(&text, again, &halt) {
                    Some(l) => Said::List(l),
                    None => continue,
                }
            }
        };
        if tx.send(said).is_err() {
            return;
        }
        wake();
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    output_mode: String,
    output_dir: Option<String>,
    recordings_dir: Option<String>,
}

impl Settings {
    fn output(&self) -> Option<PathBuf> {
        folder(&self.output_dir).filter(|_| self.output_mode == "custom")
    }
}

fn folder(s: &Option<String>) -> Option<PathBuf> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Un trabajo de `jobs.json`, o un aviso de `jobs-inbox`, que todavía no ha pasado a esa lista.
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Job {
    path: String,
    duration_secs: Option<f64>,
    status: Option<String>,
    external: Option<String>,
    meta: Option<Meta>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Meta {
    title: Option<String>,
    place: Option<String>,
    /// Uno por renglón.
    participants: Option<String>,
}

/// Uno que no se entiende no estorba a los demás.
#[derive(Deserialize)]
#[serde(untagged)]
enum Maybe {
    Job(Job),
    Other(IgnoredAny),
}

/// Lo que se sabe de una reunión antes de buscar en ella.
#[derive(Clone, Default)]
struct Known {
    title: Option<String>,
    people: Vec<String>,
    place: String,
    secs: Option<f64>,
}

struct Reader {
    homes: Option<Homes>,
    store: Arc<Store>,
    settings: Settings,
    known: HashMap<PathBuf, Known>,
    meetings: Vec<Meeting>,
    folders: Vec<PathBuf>,
    installed: bool,
    read: Option<Instant>,
    /// El texto de cada archivo, con su fecha.
    texts: HashMap<PathBuf, (i64, Arc<Vec<Segment>>)>,
    kept: usize,
}

impl Reader {
    fn new(homes: Option<Homes>, store: Arc<Store>) -> Self {
        Self {
            homes,
            store,
            settings: Settings::default(),
            known: HashMap::new(),
            meetings: Vec::new(),
            folders: Vec::new(),
            installed: false,
            read: None,
            texts: HashMap::new(),
            kept: 0,
        }
    }

    /// Vuelve a leer qué reuniones hay.
    fn refresh(&mut self) {
        self.read = Some(Instant::now());
        let Some(h) = self.homes.clone() else { return };
        let settings = h.config.join("settings.json");
        self.installed = settings.is_file() || h.data.join("jobs.json").is_file();
        self.settings =
            bounded(&settings, MAX_SETTINGS).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let recordings = folder(&self.settings.recordings_dir).unwrap_or_else(|| h.recordings.clone());
        let mut dirs = vec![recordings, h.data.join("recordings")];
        dirs.retain(|d| d.is_dir());

        let mut media = Vec::new();
        self.known.clear();
        for j in jobs(&h.data) {
            let path = PathBuf::from(&j.path);
            // Una que se está grabando todavía no se puede oír.
            let recording = [&j.status, &j.external].into_iter().flatten().any(|s| s == "recording");
            if !path.is_absolute() || recording {
                continue;
            }
            let k = self.known.entry(path.clone()).or_default();
            k.secs = j.duration_secs.filter(|s| s.is_finite() && *s > 0.0).or(k.secs);
            if let Some(m) = j.meta {
                k.title = text(m.title).or(k.title.take());
                k.place = text(m.place).unwrap_or(std::mem::take(&mut k.place));
                let people = people(&m.participants.unwrap_or_default());
                k.people = if people.is_empty() { std::mem::take(&mut k.people) } else { people };
            }
            media.push(path);
        }
        for d in &dirs {
            let all = std::fs::read_dir(d).into_iter().flatten().flatten().take(MAX_ENTRIES);
            media.extend(all.map(|e| e.path()).filter(|p| is_media(p)));
        }
        let mut seen = HashSet::new();
        media.retain(|p| seen.insert(p.clone()));

        let output = self.settings.output();
        dirs.truncate(1);
        dirs.extend(output.clone().filter(|o| o.is_dir() && !dirs.contains(o)));
        self.folders = dirs;
        let mut found: Vec<(PathBuf, Parts, PathBuf)> = Vec::new();
        for m in media {
            let parts = parts_of(&m, output.as_deref());
            let main = parts.all().next().cloned();
            if let Some(main) = main {
                found.push((m, parts, main));
            }
        }
        let mains: Vec<PathBuf> = found.iter().map(|(_, _, m)| m.clone()).collect();
        let mut rows = browse::rows(&self.store, &mains);
        self.meetings = found
            .into_iter()
            .filter_map(|(media, parts, main)| {
                let row = rows.remove(&main)?;
                let k = self.known.get(&media).cloned().unwrap_or_default();
                let title = k.title.unwrap_or_else(|| stem(&media));
                Some(Meeting { title, people: k.people, place: k.place, secs: k.secs, parts, row, hit: None })
            })
            .collect();
        self.meetings.sort_by(|a, b| b.row.rec.mtime.cmp(&a.row.rec.mtime).then_with(|| a.title.cmp(&b.title)));
    }

    /// `None`: se abandonó.
    fn list(&mut self, text: &str, again: bool, halt: &dyn Fn() -> bool) -> Option<List> {
        if again || self.read.is_none_or(|t| t.elapsed() >= FRESH) {
            self.refresh();
        }
        let folded = fold(text);
        let words: Vec<&str> = folded.split_whitespace().collect();
        let mut meetings = Vec::new();
        for m in self.meetings.clone() {
            if halt() {
                return None;
            }
            if words.is_empty() {
                meetings.push(m);
            } else if let Some(hit) = self.look(&m, text, &words) {
                meetings.push(Meeting { hit, ..m });
            }
        }
        let (total, installed, folders) = (self.meetings.len(), self.installed, self.folders.clone());
        Some(List { text: text.into(), meetings, total, installed, folders })
    }

    /// ¿Están todas las palabras, entre su título, sus datos y lo que se dijo? Y dónde.
    fn look(&mut self, m: &Meeting, text: &str, words: &[&str]) -> Option<Option<Hit>> {
        let facts = format!(" {}", fold(&format!("{} {} {}", m.title, m.people.join(" "), m.place)));
        let mut left: Vec<&str> = words.to_vec();
        left.retain(|w| !has(&facts, w));
        let mut best: Option<(usize, Option<i64>, String)> = None;
        let written = m.parts.transcripts.first().into_iter().chain(&m.parts.minutes).chain(&m.parts.summary);
        for p in written {
            let timed = m.parts.transcripts.first() == Some(p);
            for s in self.text(p).iter() {
                let line = format!(" {}", fold(&s.text));
                let n = words.iter().filter(|w| has(&line, w)).count();
                if n > 0 {
                    left.retain(|w| !has(&line, w));
                    // Lo que se dijo va primero; con más palabras juntas, mejor.
                    if best.as_ref().is_none_or(|b| n > b.0) {
                        best = Some((n, (timed && s.end > 0).then_some(s.start), s.text.clone()));
                    }
                }
            }
        }
        left.is_empty().then(|| {
            best.map(|(_, at, line)| {
                let marks = self.store.marks(text, &line);
                let (line, marks) = piece(line, marks);
                (at, line, marks)
            })
        })
    }

    /// El contenido de una transcripción, un resumen o una minuta, por frases. De uno ilegible, nada.
    fn text(&mut self, p: &Path) -> Arc<Vec<Segment>> {
        let mtime = std::fs::metadata(p).map_or(0, |m| iurefiles_scan::mtime(&m));
        if let Some((at, t)) = self.texts.get(p)
            && *at == mtime
        {
            return Arc::clone(t);
        }
        let (segments, _) = read_transcript(p);
        let t = Arc::new(segments);
        let size: usize = t.iter().map(|s| s.text.len() + 64).sum();
        if self.kept + size > MAX_KEPT {
            self.texts.clear();
            self.kept = 0;
        }
        self.kept += size;
        self.texts.insert(p.into(), (mtime, Arc::clone(&t)));
        t
    }

    fn open(&mut self, path: &Path) -> Option<Talk> {
        if self.read.is_none() {
            self.refresh();
        }
        let output = self.settings.output();
        let same = |m: &&Meeting| m.parts.all().any(|p| p == path);
        let parts = match self.meetings.iter().find(same) {
            // Puede haber algo nuevo desde que se leyó la lista.
            Some(m) => m.parts.media.as_deref().map_or_else(|| m.parts.clone(), |p| parts_of(p, output.as_deref())),
            None => around(path, output.as_deref())?,
        };
        if !parts.is_talk() {
            return None;
        }
        let k = parts.media.as_ref().and_then(|m| self.known.get(m)).cloned().unwrap_or_default();
        let (segments, cut) = parts.transcripts.first().map(|t| read_transcript(t)).unwrap_or_default();
        let all: Vec<PathBuf> = [&parts.media, &parts.summary, &parts.minutes].into_iter().flatten().cloned().collect();
        let mut rows = browse::rows(&self.store, &all);
        let mut row = |p: &Option<PathBuf>| p.as_ref().and_then(|p| rows.remove(p));
        Some(Talk {
            title: k.title,
            people: k.people,
            place: k.place,
            media: row(&parts.media),
            summary: row(&parts.summary),
            minutes: row(&parts.minutes),
            timed: segments.iter().any(|s| s.end > 0),
            segments,
            cut,
        })
    }
}

/// Palabras que empiezan así.
fn has(folded: &str, word: &str) -> bool {
    folded.match_indices(word).any(|(i, _)| i.checked_sub(1).is_some_and(|i| folded.as_bytes().get(i) == Some(&b' ')))
}

/// Un trozo de un renglón largo, con lo primero que coincide a la vista.
fn piece(line: String, marks: Marks) -> (String, Marks) {
    if line.len() <= PIECE {
        return (line, marks);
    }
    let edge = |mut i: usize| {
        while !line.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let first = marks.first().map_or(0, |m| m.start);
    let from = if first <= PIECE / 2 { 0 } else { edge(first - LEAD) };
    let to = edge((from + PIECE).min(line.len()));
    let lead = if from > 0 { "…" } else { "" };
    let tail = if to < line.len() { "…" } else { "" };
    let shift = |i: usize| i - from + lead.len();
    let marks = marks.iter().filter(|m| m.start >= from && m.end <= to).map(|m| shift(m.start)..shift(m.end)).collect();
    (format!("{lead}{}{tail}", line.get(from..to).unwrap_or_default()), marks)
}

fn jobs(data: &Path) -> Vec<Job> {
    let list = bounded(&data.join("jobs.json"), MAX_JOBS);
    let list: Vec<Maybe> = list.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut out: Vec<Job> =
        list.into_iter().filter_map(|m| if let Maybe::Job(j) = m { Some(j) } else { None }).collect();
    // Lo grabado con la ventana cerrada espera aquí. Sus nombres empiezan con la hora: en orden, lo último gana.
    let all = std::fs::read_dir(data.join("jobs-inbox")).into_iter().flatten().flatten();
    let mut pending: Vec<PathBuf> =
        all.map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).take(MAX_PENDING).collect();
    pending.sort();
    out.extend(pending.iter().filter_map(|p| serde_json::from_slice(&bounded(p, MAX_TEXT)?).ok()));
    out
}

/// El archivo entero, o nada si pasa de `max`.
fn bounded(p: &Path, max: u64) -> Option<Vec<u8>> {
    let f = std::fs::File::open(p).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut out = Vec::new();
    f.take(max + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= max).then_some(out)
}

fn text(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().chars().take(300).collect::<String>()).filter(|s| !s.is_empty())
}

fn people(s: &str) -> Vec<String> {
    s.split(['\n', ',', ';']).filter_map(|p| text(Some(p.into()))).take(200).collect()
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn is_media(p: &Path) -> bool {
    MEDIA.contains(&iurefiles_scan::ext_of(p).as_str())
}

/// Lo que hay de una grabación: junto a ella o en la carpeta de salida, como lo busca IureTranscribe.
fn parts_of(media: &Path, output: Option<&Path>) -> Parts {
    let base = stem(media);
    let dirs: Vec<&Path> = output.into_iter().chain(media.parent()).collect();
    let find = |end: &str| dirs.iter().map(|d| d.join(format!("{base}{end}"))).find(|p| p.is_file());
    Parts {
        media: media.is_file().then(|| media.into()),
        transcripts: TRANSCRIPTS.iter().filter_map(|e| find(&format!(".{e}"))).collect(),
        summary: SUMMARY.iter().find_map(|e| find(e)),
        minutes: MINUTES.iter().find_map(|e| find(e)),
    }
}

/// La reunión de la que es parte un archivo cualquiera.
fn around(path: &Path, output: Option<&Path>) -> Option<Parts> {
    if is_media(path) {
        return Some(parts_of(path, output));
    }
    let name = path.file_name()?.to_str()?;
    let ends =
        TRANSCRIPTS.iter().map(|e| format!(".{e}")).chain(SUMMARY.iter().chain(&MINUTES).map(ToString::to_string));
    let base =
        ends.into_iter().find_map(|e| name.strip_suffix(e.as_str()).filter(|b| !b.is_empty()).map(String::from))?;
    let media = MEDIA.iter().map(|e| path.with_file_name(format!("{base}.{e}"))).find(|p| p.is_file())?;
    Some(parts_of(&media, output))
}

/// Las frases de una transcripción, y si había más de las que se enseñan. De otro archivo, sus renglones.
fn read_transcript(p: &Path) -> (Vec<Segment>, bool) {
    let Some(raw) = bounded(p, MAX_TEXT) else { return Default::default() };
    let raw = String::from_utf8_lossy(&raw);
    let raw = raw.trim_start_matches('\u{feff}');
    let mut out = match iurefiles_scan::ext_of(p).as_str() {
        "json" => from_json(raw),
        "srt" | "vtt" => from_timed(raw),
        _ => {
            let lines = raw.lines().map(str::trim).filter(|l| !l.is_empty()).take(MAX_SEGMENTS + 1);
            lines.map(|l| Segment { text: l.into(), ..Segment::default() }).collect()
        }
    };
    let cut = out.len() > MAX_SEGMENTS;
    out.truncate(MAX_SEGMENTS);
    if TRANSCRIPTS.contains(&iurefiles_scan::ext_of(p).as_str()) {
        name_speakers(&mut out);
    }
    (out, cut)
}

fn from_json(raw: &str) -> Vec<Segment> {
    #[derive(Default, Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct One {
        start_ms: i64,
        end_ms: i64,
        text: String,
        speaker: Option<String>,
    }
    let all: Vec<One> = serde_json::from_str(raw).unwrap_or_default();
    all.into_iter()
        .map(|o| Segment {
            start: o.start_ms.max(0),
            end: o.end_ms.max(0),
            who: text(o.speaker),
            text: o.text.trim().into(),
        })
        .filter(|s| !s.text.is_empty())
        .collect()
}

/// SRT y VTT: un renglón `inicio --> fin`, y el texto hasta el siguiente renglón vacío.
fn from_timed(raw: &str) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut lines = raw.lines().map(str::trim);
    while let Some(l) = lines.next() {
        let Some((a, b)) = l.split_once("-->") else { continue };
        let (Some(start), Some(end)) = (stamp(a), stamp(b)) else { continue };
        let text = lines.by_ref().take_while(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            out.push(Segment { start, end, who: None, text });
        }
        if out.len() > MAX_SEGMENTS {
            break;
        }
    }
    out
}

/// `01:02:03,456`, `02:03.456` → milisegundos. VTT puede poner más cosas después.
fn stamp(s: &str) -> Option<i64> {
    let s = s.split_whitespace().next()?;
    let (hms, ms) = s.split_once([',', '.']).unwrap_or((s, "0"));
    let mut total = 0i64;
    for p in hms.split(':') {
        total = total.checked_mul(60)?.checked_add(i64::from(p.parse::<u32>().ok()?))?;
    }
    total.checked_mul(1000)?.checked_add(i64::from(ms.parse::<u16>().ok()?.min(999)))
}

/// Fuera del JSON, quien habla va al principio: «Ana: …». Solo cuenta si se repite, para no tomar por
/// nombre cualquier frase con dos puntos.
fn name_speakers(all: &mut [Segment]) {
    fn split(s: &str) -> Option<(&str, &str)> {
        s.split_once(": ").filter(|(n, t)| !n.is_empty() && n.chars().count() <= 40 && !t.trim().is_empty())
    }
    let mut times: HashMap<String, usize> = HashMap::new();
    for s in all.iter().filter(|s| s.who.is_none()) {
        if let Some((n, _)) = split(&s.text) {
            *times.entry(n.into()).or_default() += 1;
        }
    }
    for s in all.iter_mut().filter(|s| s.who.is_none()) {
        if let Some((n, t)) = split(&s.text)
            && times.get(n).is_some_and(|n| *n > 1)
        {
            (s.who, s.text) = (Some(n.into()), t.trim().into());
        }
    }
}

/// ¿Puede ser parte de una reunión? Para no preguntar por cada archivo.
pub fn may_be_talk(row: &Row) -> bool {
    let name = row.name();
    let ends = |all: &[&str]| all.iter().any(|e| name.ends_with(e));
    !row.dir
        && !row.rec.remote
        && (matches!(row.rec.kind, Kind::Audio | Kind::Video)
            || matches!(row.rec.ext.as_str(), "srt" | "vtt")
            || ends(&SUMMARY)
            || ends(&MINUTES))
}

#[cfg(test)]
#[path = "meetings_tests.rs"]
mod tests;

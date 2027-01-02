//! Índice local: redb (qué archivos hay y en qué estado) + tantivy (texto).
//!
//! Con llave, todo lo que se escribe va cifrado (`iurefiles-crypt`). Sin ella es el índice de prueba
//! de la línea de comandos.
//!
//! Orden de escritura: primero tantivy, luego redb. Si el proceso muere entre los dos, redb todavía
//! dice «pendiente» y el archivo se vuelve a leer; nunca queda un archivo dado por leído sin su texto.

pub mod org;
mod query;

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iurefiles_crypt::{EncBackend, EncDirectory, Keys, MARKER_FILE, Xts};
use iurefiles_model::{FileRecord, Kind, Status};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction};
use serde::{Deserialize, Serialize};
use tantivy::collector::{Count, DocSetCollector, TopDocs};
use tantivy::directory::MmapDirectory;
use tantivy::query::{AllQuery, BooleanQuery, ConstScoreQuery, Occur, PhraseQuery, Query, TermQuery};
use tantivy::schema::{
    FAST, Field, INDEXED, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions, Value,
};
use tantivy::tokenizer::{
    AsciiFoldingFilter, LowerCaser, RemoveLongFilter, SimpleTokenizer, TextAnalyzer, TokenStream,
};
use tantivy::{DocAddress, Index, IndexReader, IndexWriter, Order, ReloadPolicy, Searcher, TantivyDocument, Term};

pub use iurefiles_crypt::StoreKey;
pub use org::Org;
pub use query::{NameFilter, QueryError, Understood, understood};

const FILES: TableDefinition<u64, &[u8]> = TableDefinition::new("files");
const META: TableDefinition<&str, &str> = TableDefinition::new("meta");
/// id → (mtime del archivo, imagen).
const THUMBS: TableDefinition<u64, (i64, &[u8])> = TableDefinition::new("thumbs3");
/// Las de antes no conocían todos los formatos de ahora: se rehacen.
const OLD_THUMBS: [TableDefinition<u64, (i64, &[u8])>; 2] =
    [TableDefinition::new("thumbs"), TableDefinition::new("thumbs2")];
const FILES_FILE: &str = "archivos.redb";
/// id → (fecha, tamaño, SHA-256 del contenido). Se puede rehacer, como las miniaturas.
const PRINTS: TableDefinition<u64, (i64, u64, &str)> = TableDefinition::new("prints");
const THUMBS_FILE: &str = "miniaturas.redb";
const ORG_FILE: &str = "vinculos.redb";
const CACHE_TAG: &str = "CACHEDIR.TAG";
const CACHE_TAG_BODY: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# Índice de IureFiles: se puede rehacer.\n";
/// Si cambia, el índice anterior se rechaza y hay que rehacerlo.
const VERSION: &str = "2";
const MARK: &str = "indice-iurefiles";
const TOKENIZER: &str = "iure";
const WRITER_HEAP: usize = 200_000_000;
const MAX_ORDER: usize = 64;
const MAX_MARKS: usize = 5000;
/// Coincidencias desde las que se prueba un fragmento.
const MAX_WINDOWS: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("índice: {0}")]
    Tantivy(#[from] tantivy::TantivyError),
    #[error("índice: {0}")]
    Directory(#[from] tantivy::directory::error::OpenDirectoryError),
    #[error("base de datos: {0}")]
    Redb(#[from] redb::Error),
    #[error("registro dañado: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Query(#[from] QueryError),
    #[error("{0} no está vacía y no es un índice de IureFiles")]
    NotAnIndex(PathBuf),
    #[error("no hay índice en {0}")]
    Missing(PathBuf),
    #[error("el índice está cifrado y falta su llave")]
    NeedsKey,
    #[error("el índice no está cifrado")]
    Plain,
    #[error("{0}")]
    Crypt(#[from] iurefiles_crypt::CryptError),
    #[error("el índice es de otra versión; bórralo y vuelve a indexar")]
    Version,
}

macro_rules! via_redb {
    ($($t:ty),*) => { $(impl From<$t> for StoreError { fn from(e: $t) -> Self { StoreError::Redb(e.into()) } })* };
}
via_redb!(redb::DatabaseError, redb::TransactionError, redb::TableError, redb::StorageError, redb::CommitError);

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone, Copy)]
pub(crate) struct Fields {
    id: Field,
    name: Field,
    folder: Field,
    under: Field,
    ext: Field,
    kind: Field,
    status: Field,
    mtime: Field,
    size: Field,
    order: Field,
    body: Field,
}

/// Un archivo encontrado por una consulta.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hit {
    pub path: String,
    pub kind: String,
    pub mtime: i64,
    /// Trozo del contenido donde aparece lo buscado, con las coincidencias entre `«»`.
    pub snippet: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sort {
    /// Lo que mejor coincide; sin texto que buscar, lo más reciente.
    #[default]
    Best,
    Newest,
    Oldest,
    Largest,
    Smallest,
    Name,
    NameDesc,
}

/// Una búsqueda con sus filtros.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Search {
    /// Vacío: todos los archivos que pasen los filtros.
    pub text: String,
    /// Vacío: de cualquier tipo.
    pub kinds: Vec<Kind>,
    /// Solo lo que cuelga de esta carpeta.
    pub under: Option<String>,
    /// Solo lo que cuelga de alguna de estas: lo que un asistente tiene permiso de ver.
    pub within: Option<Vec<String>>,
    /// Solo lo que tiene esta etiqueta, cliente, proyecto o contacto.
    pub label: Option<u64>,
    pub sort: Sort,
    pub limit: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Results {
    pub total: usize,
    pub ids: Vec<u64>,
}

/// Una parte de lo que se guarda de un archivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Name,
    /// La ruta de su carpeta.
    Folder,
    Body,
}

/// Dónde está cada cosa buscada dentro de un texto, para resaltarla.
pub type Marks = Vec<std::ops::Range<usize>>;

pub struct Store {
    dir: PathBuf,
    db: Database,
    /// Miniaturas, aparte: se pueden tirar y rehacer.
    thumbs: Database,
    index: Index,
    reader: IndexReader,
    f: Fields,
    org: Org,
}

#[derive(Serialize, Deserialize)]
struct Row {
    path: String,
    #[serde(flatten)]
    rec: FileRecord,
}

/// Una escritura. Tarda un poco más en confirmarse, pero si el equipo se apaga a la mitad, la
/// próxima vez el índice abre igual de rápido: sin esto habría que recorrerlo entero.
fn write(db: &Database) -> Result<WriteTransaction> {
    let mut tx = db.begin_write()?;
    tx.set_quick_repair(true);
    Ok(tx)
}

impl Store {
    /// Abre el índice de `dir` o lo crea, cifrado si hay `key`. No toca una carpeta con otras cosas.
    pub fn create(dir: &Path, key: Option<&StoreKey>) -> Result<Self> {
        if !dir.join(MARK).exists() {
            // La marca de cifrado sola es de un intento que se quedó a la mitad.
            let foreign = |e: std::io::Result<fs::DirEntry>| e.is_ok_and(|e| e.file_name() != MARKER_FILE);
            if dir.exists() && fs::read_dir(dir)?.any(foreign) {
                return Err(StoreError::NotAnIndex(dir.to_path_buf()));
            }
            fs::create_dir_all(dir)?;
            private(dir)?;
            if let Some(k) = key {
                iurefiles_crypt::write_marker(dir, k)?;
            }
            // Marca estándar para que los programas de respaldo se la salten.
            fs::write(dir.join(CACHE_TAG), CACHE_TAG_BODY)?;
            fs::write(dir.join(MARK), VERSION)?;
        }
        Self::open(dir, key)
    }

    pub fn open(dir: &Path, key: Option<&StoreKey>) -> Result<Self> {
        let Ok(v) = fs::read_to_string(dir.join(MARK)) else {
            return Err(StoreError::Missing(dir.to_path_buf()));
        };
        if v.trim() != VERSION {
            return Err(StoreError::Version);
        }
        let keys = match (key, iurefiles_crypt::is_encrypted(dir)) {
            (Some(k), true) => {
                iurefiles_crypt::verify_marker(dir, k)?;
                Some(Keys::new(k))
            }
            (None, false) => None,
            (None, true) => return Err(StoreError::NeedsKey),
            (Some(_), false) => return Err(StoreError::Plain),
        };
        let db = |name: &str, x: Option<&Arc<Xts>>| -> Result<Database> {
            let p = dir.join(name);
            Ok(match x {
                Some(x) => Database::builder().create_with_backend(EncBackend::open(&p, Arc::clone(x))?)?,
                None => Database::create(p)?,
            })
        };
        let org = Org::open(db(ORG_FILE, keys.as_ref().map(|k| &k.links))?)?;
        let thumbs = db(THUMBS_FILE, keys.as_ref().map(|k| &k.thumbs))?;
        let db = db(FILES_FILE, keys.as_ref().map(|k| &k.records))?;
        // Escribir espera al disco: solo la primera vez.
        let tx = db.begin_read()?;
        if tx.open_table(FILES).is_err() || tx.open_table(META).is_err() {
            let tx = write(&db)?;
            tx.open_table(FILES)?;
            tx.open_table(META)?;
            tx.commit()?;
        }
        let tx = thumbs.begin_read()?;
        if tx.open_table(THUMBS).is_err() || tx.open_table(PRINTS).is_err() {
            let tx = write(&thumbs)?;
            tx.open_table(THUMBS)?;
            tx.open_table(PRINTS)?;
            tx.commit()?;
        }
        let (schema, f) = schema();
        let text = dir.join("texto");
        fs::create_dir_all(&text)?;
        let index = match keys {
            Some(k) => Index::open_or_create(EncDirectory::open(&text, k.text)?, schema)?,
            None => Index::open_or_create(MmapDirectory::open(&text)?, schema)?,
        };
        index.tokenizers().register(TOKENIZER, analyzer());
        let reader = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into()?;
        Ok(Self { dir: dir.to_path_buf(), db, thumbs, index, reader, f, org })
    }

    /// Borra lo que dejaron versiones anteriores. Puede tardar: nunca al abrir.
    pub fn tidy(&self) -> Result<()> {
        for old in OLD_THUMBS {
            if self.thumbs.begin_read()?.open_table(old).is_ok() {
                let tx = write(&self.thumbs)?;
                tx.delete_table(old)?;
                tx.commit()?;
            }
        }
        Ok(())
    }

    /// Etiquetas, vínculos y búsquedas guardadas.
    pub fn org(&self) -> &Org {
        &self.org
    }

    /// Huella guardada de un archivo, si no ha cambiado.
    pub fn print(&self, id: u64, rec: &FileRecord) -> Result<Option<String>> {
        let tx = self.thumbs.begin_read()?;
        let t = tx.open_table(PRINTS)?;
        Ok(t.get(id)?.and_then(|v| {
            let (at, size, print) = v.value();
            (at == rec.mtime && size == rec.size).then(|| print.to_string())
        }))
    }

    pub fn set_prints(&self, all: &[(u64, i64, u64, String)]) -> Result<()> {
        let tx = write(&self.thumbs)?;
        {
            let mut t = tx.open_table(PRINTS)?;
            for (id, mtime, size, print) in all {
                t.insert(id, (*mtime, *size, print.as_str()))?;
            }
        }
        Ok(tx.commit()?)
    }

    /// ¿Hay un índice en `dir`, aunque no se pueda abrir?
    pub fn exists(dir: &Path) -> bool {
        dir.join(MARK).exists()
    }

    /// Borra el índice de `dir`, solo si de verdad es uno.
    pub fn destroy(dir: &Path) -> Result<()> {
        if !dir.join(MARK).exists() {
            return Err(StoreError::Missing(dir.to_path_buf()));
        }
        // La marca va al final: si algo falla a la mitad, se puede repetir.
        fs::remove_dir_all(dir.join("texto")).or_else(ignore_missing)?;
        for f in [FILES_FILE, THUMBS_FILE, ORG_FILE, MARKER_FILE, CACHE_TAG, MARK] {
            fs::remove_file(dir.join(f)).or_else(ignore_missing)?;
        }
        for f in ["puente.json", "puente.sock", "apariencia.json"] {
            let _ = fs::remove_file(dir.join(f));
        }
        // Si el usuario guardó algo más ahí, la carpeta se queda.
        let _ = fs::remove_dir(dir);
        Ok(())
    }

    /// Bytes en disco.
    pub fn disk_size(&self) -> u64 {
        fn size(p: &Path) -> u64 {
            fs::read_dir(p).map_or(0, |d| {
                d.flatten()
                    .map(|e| match e.metadata() {
                        Ok(m) if m.is_dir() => size(&e.path()),
                        Ok(m) => m.len(),
                        Err(_) => 0,
                    })
                    .sum()
            })
        }
        size(&self.dir)
    }

    pub fn files(&self) -> Result<HashMap<String, FileRecord>> {
        let tx = self.db.begin_read()?;
        let t = tx.open_table(FILES)?;
        let mut out = HashMap::new();
        for r in t.iter()? {
            let row: Row = serde_json::from_slice(r?.1.value())?;
            out.insert(row.path, row.rec);
        }
        Ok(out)
    }

    /// Ruta y datos de unos archivos. Los que ya no están se omiten.
    pub fn records(&self, ids: &[u64]) -> Result<Vec<(String, FileRecord)>> {
        let tx = self.db.begin_read()?;
        let t = tx.open_table(FILES)?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(v) = t.get(id)? {
                let row: Row = serde_json::from_slice(v.value())?;
                out.push((row.path, row.rec));
            }
        }
        Ok(out)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        let tx = self.db.begin_read()?;
        Ok(tx.open_table(META)?.get(key)?.map(|v| v.value().to_string()))
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let tx = write(&self.db)?;
        tx.open_table(META)?.insert(key, value)?;
        Ok(tx.commit()?)
    }

    /// Miniatura guardada, si es de esta versión del archivo (`mtime`). Vacía: no se pudo hacer.
    pub fn thumb(&self, id: u64, mtime: i64) -> Result<Option<Vec<u8>>> {
        let tx = self.thumbs.begin_read()?;
        let t = tx.open_table(THUMBS)?;
        Ok(t.get(id)?.and_then(|v| {
            let (at, data) = v.value();
            (at == mtime).then(|| data.to_vec())
        }))
    }

    pub fn set_thumb(&self, id: u64, mtime: i64, data: &[u8]) -> Result<()> {
        let tx = write(&self.thumbs)?;
        tx.open_table(THUMBS)?.insert(id, (mtime, data))?;
        Ok(tx.commit()?)
    }

    pub fn writer(&self) -> Result<Writer<'_>> {
        Ok(Writer { store: self, w: self.index.writer(WRITER_HEAP)?, puts: HashMap::new(), removes: Vec::new() })
    }

    /// Busca. Devuelve cuántos archivos hay en total y los `limit` mejores.
    pub fn find(&self, s: &Search) -> Result<Results> {
        let (mut an, org) = (analyzer(), self.org.now());
        let mut all: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        let bare = s.text.trim().is_empty();
        all.push((Occur::Must, if bare { Box::new(AllQuery) } else { query::parse(&s.text, &self.f, &mut an, &org)? }));
        if !s.kinds.is_empty() {
            let any = s.kinds.iter().map(|k| (Occur::Should, query::exact(self.f.kind, k.id()))).collect();
            all.push((Occur::Must, Box::new(ConstScoreQuery::new(Box::new(BooleanQuery::new(any)), 0.0))));
        }
        if let Some(u) = &s.under {
            all.push((Occur::Must, Box::new(ConstScoreQuery::new(query::exact(self.f.under, u), 0.0))));
        }
        if let Some(w) = &s.within {
            // Sin ninguna carpeta permitida, esto no encuentra nada.
            let any = w.iter().map(|u| (Occur::Should, query::exact(self.f.under, u))).collect();
            all.push((Occur::Must, Box::new(ConstScoreQuery::new(Box::new(BooleanQuery::new(any)), 0.0))));
        }
        if let Some(l) = s.label {
            all.push((Occur::Must, query::with_ids(self.f.id, org.ids_of(l), 0.0)));
        }
        let q = BooleanQuery::new(all);
        let searcher = self.reader.searcher();
        let top = TopDocs::with_limit(s.limit.max(1));
        let at = |v: Vec<DocAddress>, total| self.ids(&searcher, total, v);
        macro_rules! by {
            ($c:expr) => {{
                let (n, v) = searcher.search(&q, &(Count, $c))?;
                at(v.into_iter().map(|(_, d)| d).collect(), n)
            }};
        }
        let sort = if bare && s.sort == Sort::Best { Sort::Newest } else { s.sort };
        match sort {
            Sort::Best => by!(top.order_by_score()),
            Sort::Newest => by!(top.order_by_fast_field::<i64>("mtime", Order::Desc)),
            Sort::Oldest => by!(top.order_by_fast_field::<i64>("mtime", Order::Asc)),
            Sort::Largest => by!(top.order_by_u64_field("size", Order::Desc)),
            Sort::Smallest => by!(top.order_by_u64_field("size", Order::Asc)),
            Sort::Name => by!(top.order_by_string_fast_field("order", Order::Asc)),
            Sort::NameDesc => by!(top.order_by_string_fast_field("order", Order::Desc)),
        }
    }

    /// Todos los archivos donde estas palabras aparecen completas y seguidas.
    pub fn with_phrase(&self, part: Part, text: &str) -> Result<Vec<u64>> {
        let field = match part {
            Part::Name => self.f.name,
            Part::Folder => self.f.folder,
            Part::Body => self.f.body,
        };
        let words = query::fold(text, &mut analyzer());
        let terms: Vec<Term> = words.split(' ').map(|w| Term::from_field_text(field, w)).collect();
        let q: Box<dyn Query> = match words.split(' ').collect::<Vec<_>>().as_slice() {
            [""] => return Ok(Vec::new()),
            [w] => query::exact(field, w),
            _ => Box::new(PhraseQuery::new(terms)),
        };
        let searcher = self.reader.searcher();
        let docs = searcher.search(&q, &DocSetCollector)?;
        Ok(self.ids(&searcher, 0, docs.into_iter().collect())?.ids)
    }

    /// Cuántos archivos hay.
    pub fn len(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Los archivos que están directamente en `dir`; `dirs` son las carpetas que hay dentro.
    pub fn children(&self, dir: &str, dirs: &[&str], limit: usize) -> Result<Vec<(String, FileRecord)>> {
        let mut all: Vec<(Occur, Box<dyn Query>)> = vec![(Occur::Must, query::exact(self.f.under, dir))];
        all.extend(dirs.iter().map(|d| (Occur::MustNot, query::exact(self.f.under, d))));
        let searcher = self.reader.searcher();
        let docs = searcher.search(&BooleanQuery::new(all), &TopDocs::with_limit(limit.max(1)).order_by_score())?;
        let ids = self.ids(&searcher, 0, docs.into_iter().map(|(_, d)| d).collect())?;
        self.records(&ids.ids)
    }

    fn ids(&self, searcher: &Searcher, total: usize, docs: Vec<DocAddress>) -> Result<Results> {
        let mut cols = HashMap::new();
        let mut ids = Vec::with_capacity(docs.len());
        for d in docs {
            let col = match cols.entry(d.segment_ord) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(searcher.segment_reader(d.segment_ord).fast_fields().u64("id")?),
            };
            ids.extend(col.first(d.doc_id));
        }
        Ok(Results { total, ids })
    }

    /// Texto guardado de un archivo.
    pub fn body(&self, id: u64) -> Result<Option<String>> {
        Ok(self.doc(id)?.and_then(|d| d.get_first(self.f.body).and_then(|v| v.as_str()).map(str::to_string)))
    }

    fn doc(&self, id: u64) -> Result<Option<TantivyDocument>> {
        let searcher = self.reader.searcher();
        let q = TermQuery::new(Term::from_field_u64(self.f.id, id), IndexRecordOption::Basic);
        let top = searcher.search(&q, &TopDocs::with_limit(1).order_by_score())?;
        Ok(match top.first() {
            Some((_, at)) => Some(searcher.doc(*at)?),
            None => None,
        })
    }

    /// Trozo del contenido, en un renglón, donde aparece más de lo buscado; y qué resaltar en él.
    pub fn snippet(&self, text: &str, id: u64, max: usize) -> Result<Option<(String, Marks)>> {
        let Some(body) = self.body(id)? else { return Ok(None) };
        let marks = self.marks(text, &body);
        Ok(window(&body, &marks, max).map(|w| tidy(&body, w, &marks)))
    }

    /// Dónde aparece lo buscado en `body`: palabras, principios de palabra y frases.
    pub fn marks(&self, text: &str, body: &str) -> Marks {
        let mut an = analyzer();
        let wanted = query::plain_words(text, &mut an);
        let mut out = Marks::new();
        let Some(longest) = wanted.iter().map(|(w, _)| w.len()).max() else { return out };
        // Las últimas palabras leídas, para reconocer frases.
        let mut recent: VecDeque<(String, std::ops::Range<usize>)> = VecDeque::new();
        let mut t = an.token_stream(body);
        while t.advance() && out.len() < MAX_MARKS {
            let k = t.token();
            if recent.len() == longest {
                recent.pop_front();
            }
            recent.push_back((k.text.clone(), k.offset_from..k.offset_to));
            let hit = wanted.iter().filter_map(|(words, prefix)| {
                let tail = recent.range(recent.len().checked_sub(words.len())?..);
                let same = tail
                    .clone()
                    .zip(words)
                    .all(|((have, _), want)| have == want || (*prefix && have.starts_with(want.as_str())));
                same.then(|| tail.clone().next().map(|(_, r)| r.start)).flatten()
            });
            if let Some(start) = hit.min() {
                // Una frase puede contener palabras ya marcadas.
                while out.last().is_some_and(|m| m.start >= start) {
                    out.pop();
                }
                let start = out.last().map_or(start, |m| start.max(m.end));
                out.push(start..k.offset_to);
            }
        }
        out
    }

    /// Lo de siempre para la línea de comandos: total y los `limit` mejores, con fragmento.
    pub fn search(&self, text: &str, limit: usize) -> Result<(usize, Vec<Hit>)> {
        if text.trim().is_empty() {
            return Err(QueryError::Empty.into());
        }
        let r = self.find(&Search { text: text.into(), limit, ..Search::default() })?;
        let mut hits = Vec::with_capacity(r.ids.len());
        for (path, rec) in self.records(&r.ids)? {
            let snippet = self.snippet(text, rec.id, 160)?.map(|(s, m)| mark(&s, &m));
            hits.push(Hit { path, kind: rec.kind.id().into(), mtime: rec.mtime, snippet });
        }
        Ok((r.total, hits))
    }
}

/// Cambios al índice. Nada es definitivo hasta [`Writer::commit`].
pub struct Writer<'a> {
    store: &'a Store,
    w: IndexWriter,
    puts: HashMap<u64, Row>,
    removes: Vec<u64>,
}

impl Writer<'_> {
    /// Guarda un archivo y su texto, en lugar de lo que hubiera con ese id.
    pub fn put(&mut self, path: &str, rec: &FileRecord, body: &str) -> Result<()> {
        let f = &self.store.f;
        self.w.delete_term(Term::from_field_u64(f.id, rec.id));
        let p = Path::new(path);
        let name = p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        let mut d = TantivyDocument::default();
        d.add_u64(f.id, rec.id);
        d.add_text(f.order, query::fold(&name, &mut analyzer()).chars().take(MAX_ORDER).collect::<String>());
        d.add_text(f.name, name);
        d.add_text(f.folder, p.parent().map(|n| n.to_string_lossy()).unwrap_or_default());
        for a in p.ancestors().skip(1) {
            d.add_text(f.under, a.to_string_lossy());
        }
        d.add_text(f.ext, &rec.ext);
        d.add_text(f.kind, rec.kind.id());
        d.add_text(f.status, rec.status.id());
        d.add_i64(f.mtime, rec.mtime);
        d.add_u64(f.size, rec.size);
        if !body.is_empty() {
            d.add_text(f.body, body);
        }
        self.w.add_document(d)?;
        self.put_record(path, rec);
        Ok(())
    }

    /// Guarda solo los datos de un archivo; su texto en el índice se queda como estaba.
    pub fn put_record(&mut self, path: &str, rec: &FileRecord) {
        self.puts.insert(rec.id, Row { path: path.to_string(), rec: rec.clone() });
    }

    pub fn remove(&mut self, id: u64) {
        self.w.delete_term(Term::from_field_u64(self.store.f.id, id));
        self.puts.remove(&id);
        self.removes.push(id);
    }

    pub fn commit(&mut self) -> Result<()> {
        self.w.commit()?;
        let tx = write(&self.store.db)?;
        {
            let mut t = tx.open_table(FILES)?;
            for id in &self.removes {
                t.remove(id)?;
            }
            for (id, row) in self.puts.drain() {
                t.insert(id, serde_json::to_vec(&row)?.as_slice())?;
            }
        }
        tx.commit()?;
        if !self.removes.is_empty() {
            let tx = write(&self.store.thumbs)?;
            {
                let (mut t, mut p) = (tx.open_table(THUMBS)?, tx.open_table(PRINTS)?);
                for id in self.removes.drain(..) {
                    t.remove(id)?;
                    p.remove(id)?;
                }
            }
            tx.commit()?;
        }
        Ok(self.store.reader.reload()?)
    }

    /// Confirma y rehace los segmentos, para que de lo borrado no quede texto en disco.
    pub fn purge(mut self) -> Result<()> {
        self.commit()?;
        let ids = self.store.index.searchable_segment_ids()?;
        if !ids.is_empty() {
            self.w.merge(&ids).wait()?;
        }
        self.w.garbage_collect_files().wait()?;
        self.finish()
    }

    /// Confirma y espera a que tantivy termine de juntar segmentos.
    pub fn finish(mut self) -> Result<()> {
        self.commit()?;
        self.w.wait_merging_threads()?;
        Ok(self.store.reader.reload()?)
    }
}

/// Cuenta de archivos por extensión y estado: `(ext, estado) → (archivos, bytes)`.
pub fn summary<'a>(files: impl Iterator<Item = &'a FileRecord>) -> HashMap<(String, Status), (u64, u64)> {
    let mut m = HashMap::new();
    for r in files {
        let e: &mut (u64, u64) = m.entry((r.ext.clone(), r.status)).or_default();
        e.0 += 1;
        e.1 += r.size;
    }
    m
}

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let ix = |rec| TextFieldIndexing::default().set_tokenizer(TOKENIZER).set_index_option(rec);
    let text = TextOptions::default().set_indexing_options(ix(IndexRecordOption::WithFreqsAndPositions));
    let f = Fields {
        id: b.add_u64_field("id", INDEXED | FAST),
        name: b.add_text_field("name", text.clone()),
        folder: b.add_text_field("folder", text.clone()),
        under: b.add_text_field("under", STRING),
        ext: b.add_text_field("ext", STRING),
        kind: b.add_text_field("kind", STRING),
        status: b.add_text_field("status", STRING),
        mtime: b.add_i64_field("mtime", INDEXED | FAST),
        size: b.add_u64_field("size", FAST),
        order: b.add_text_field("order", TextOptions::default().set_fast("raw")),
        body: b.add_text_field("body", text | STORED),
    };
    (b.build(), f)
}

/// Sin mayúsculas ni acentos: «José» y «jose» son lo mismo.
fn analyzer() -> TextAnalyzer {
    TextAnalyzer::builder(SimpleTokenizer::default())
        .filter(RemoveLongFilter::limit(64))
        .filter(LowerCaser)
        .filter(AsciiFoldingFilter)
        .build()
}

/// Los `max` bytes de `body` con más coincidencias distintas.
fn window(body: &str, marks: &Marks, max: usize) -> Option<std::ops::Range<usize>> {
    let word = |r: &std::ops::Range<usize>| body.get(r.clone()).unwrap_or_default().to_lowercase();
    let mut best: Option<(usize, usize)> = None;
    for (i, m) in marks.iter().enumerate().take(MAX_WINDOWS) {
        let near = marks.iter().skip(i).take_while(|n| n.end <= m.start.saturating_add(max));
        let n = near.map(word).collect::<HashSet<_>>().len();
        if best.is_none_or(|(b, _)| n > b) {
            best = Some((n, m.start));
        }
    }
    let first = best?.1;
    // Un poco de contexto antes, desde el principio de una palabra.
    let from = floor(body, first.saturating_sub(max / 4));
    let from = match body.get(from..first)?.find(char::is_whitespace) {
        Some(i) if from > 0 => from + i,
        _ => from,
    };
    Some(from..floor(body, from.saturating_add(max)))
}

/// El límite de letra más cercano hacia atrás.
fn floor(s: &str, at: usize) -> usize {
    (0..=at.min(s.len())).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0)
}

/// El trozo `w` de `body` en un solo renglón, con sus marcas corridas a su nuevo lugar.
fn tidy(body: &str, w: std::ops::Range<usize>, marks: &Marks) -> (String, Marks) {
    let mut out = String::from(if w.start > 0 { "…" } else { "" });
    let mut moved = Marks::new();
    let mut inside = marks.iter().filter(|m| m.start >= w.start && m.end <= w.end).peekable();
    let mut start = None;
    for (i, c) in body.get(w.clone()).unwrap_or_default().char_indices() {
        let at = w.start + i;
        if let (Some(from), Some(m)) = (start, inside.peek())
            && at >= m.end
        {
            moved.push(from..out.len());
            start = None;
            inside.next();
        }
        if start.is_none() && inside.peek().is_some_and(|m| at >= m.start) {
            start = Some(out.len());
        }
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with([' ', '…']) {
            out.push(' ');
        }
    }
    if let Some(from) = start {
        moved.push(from..out.len());
    }
    if w.end < body.len() {
        out.push('…');
    }
    (out, moved)
}

/// Las coincidencias entre `«»`, para la línea de comandos.
fn mark(s: &str, marks: &Marks) -> String {
    let (mut out, mut at) = (String::new(), 0);
    for r in marks {
        out.push_str(s.get(at..r.start).unwrap_or_default());
        out.push('«');
        out.push_str(s.get(r.clone()).unwrap_or_default());
        out.push('»');
        at = r.end;
    }
    out.push_str(s.get(at..).unwrap_or_default());
    out.trim().to_string()
}

fn ignore_missing(e: std::io::Error) -> std::io::Result<()> {
    if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }
}

/// El índice tiene el texto de todo: solo su dueño puede entrar.
#[cfg(unix)]
fn private(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private(_: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests;

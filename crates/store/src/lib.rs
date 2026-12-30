//! Índice local: redb (qué archivos hay y en qué estado) + tantivy (texto).
//!
//! **Sin cifrar**: es el prototipo de la fase 0. La versión con ventana usará el cifrado de
//! IureDesk (`docs/plan.md`).
//!
//! Orden de escritura: primero tantivy, luego redb. Si el proceso muere entre los dos, redb todavía
//! dice «pendiente» y el archivo se vuelve a leer; nunca queda un archivo dado por leído sin su texto.

mod query;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use iurefiles_model::{FileRecord, Status};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use tantivy::collector::{Count, TopDocs};
use tantivy::directory::MmapDirectory;
use tantivy::schema::{
    FAST, Field, INDEXED, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions, Value,
};
use tantivy::snippet::SnippetGenerator;
use tantivy::tokenizer::{AsciiFoldingFilter, LowerCaser, RemoveLongFilter, SimpleTokenizer, TextAnalyzer};
use tantivy::{Index, IndexWriter, TantivyDocument, Term};

pub use query::QueryError;

const FILES: TableDefinition<&str, &[u8]> = TableDefinition::new("files");
const META: TableDefinition<&str, &str> = TableDefinition::new("meta");
/// Si cambia, el índice anterior se rechaza y hay que rehacerlo.
const VERSION: &str = "1";
const MARK: &str = "indice-iurefiles";
const TOKENIZER: &str = "iure";
const WRITER_HEAP: usize = 200_000_000;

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
    ext: Field,
    kind: Field,
    status: Field,
    mtime: Field,
    path: Field,
    body: Field,
}

/// Un archivo encontrado por una consulta.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hit {
    pub path: String,
    pub score: f32,
    pub kind: String,
    pub mtime: i64,
    /// Trozo del contenido donde aparece lo buscado, con las coincidencias entre `«»`.
    pub snippet: Option<String>,
}

pub struct Store {
    dir: PathBuf,
    db: Database,
    index: Index,
    f: Fields,
}

impl Store {
    /// Abre el índice de `dir` o lo crea. No toca una carpeta con otras cosas.
    pub fn create(dir: &Path) -> Result<Self> {
        if !dir.join(MARK).exists() {
            if dir.exists() && fs::read_dir(dir)?.next().is_some() {
                return Err(StoreError::NotAnIndex(dir.to_path_buf()));
            }
            fs::create_dir_all(dir.join("texto"))?;
            private(dir)?;
            fs::write(dir.join(MARK), VERSION)?;
        }
        Self::open(dir)
    }

    pub fn open(dir: &Path) -> Result<Self> {
        let Ok(v) = fs::read_to_string(dir.join(MARK)) else {
            return Err(StoreError::Missing(dir.to_path_buf()));
        };
        if v.trim() != VERSION {
            return Err(StoreError::Version);
        }
        let db = Database::create(dir.join("archivos.redb"))?;
        let tx = db.begin_write()?;
        tx.open_table(FILES)?;
        tx.open_table(META)?;
        tx.commit()?;
        let (schema, f) = schema();
        let text = dir.join("texto");
        fs::create_dir_all(&text)?;
        let index = Index::open_or_create(MmapDirectory::open(&text)?, schema)?;
        index.tokenizers().register(TOKENIZER, analyzer());
        Ok(Self { dir: dir.to_path_buf(), db, index, f })
    }

    /// Borra el índice de `dir`, solo si de verdad es uno.
    pub fn destroy(dir: &Path) -> Result<()> {
        if !dir.join(MARK).exists() {
            return Err(StoreError::Missing(dir.to_path_buf()));
        }
        // La marca va al final: si algo falla a la mitad, se puede repetir.
        fs::remove_dir_all(dir.join("texto")).or_else(ignore_missing)?;
        fs::remove_file(dir.join("archivos.redb")).or_else(ignore_missing)?;
        fs::remove_file(dir.join(MARK))?;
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
            let (k, v) = r?;
            out.insert(k.value().to_string(), serde_json::from_slice(v.value())?);
        }
        Ok(out)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        let tx = self.db.begin_read()?;
        Ok(tx.open_table(META)?.get(key)?.map(|v| v.value().to_string()))
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let tx = self.db.begin_write()?;
        tx.open_table(META)?.insert(key, value)?;
        Ok(tx.commit()?)
    }

    pub fn writer(&self) -> Result<Writer<'_>> {
        Ok(Writer { store: self, w: self.index.writer(WRITER_HEAP)?, puts: HashMap::new(), removes: Vec::new() })
    }

    /// Busca. Devuelve cuántos archivos hay en total y los `limit` mejores.
    pub fn search(&self, text: &str, limit: usize) -> Result<(usize, Vec<Hit>)> {
        let mut an = analyzer();
        let parsed = query::parse(text, &self.f, &mut an)?;
        let searcher = self.index.reader()?.searcher();
        let (total, top) =
            searcher.search(&parsed.query, &(Count, TopDocs::with_limit(limit.max(1)).order_by_score()))?;
        let snippets = match &parsed.body {
            Some(q) => {
                let mut g = SnippetGenerator::create(&searcher, q, self.f.body)?;
                g.set_max_num_chars(160);
                Some(g)
            }
            None => None,
        };
        let mut hits = Vec::with_capacity(top.len());
        for (score, at) in top {
            let d: TantivyDocument = searcher.doc(at)?;
            let s = |f: Field| d.get_first(f).and_then(|v| v.as_str()).unwrap_or_default().to_string();
            hits.push(Hit {
                path: s(self.f.path),
                score,
                kind: s(self.f.kind),
                mtime: d.get_first(self.f.mtime).and_then(|v| v.as_i64()).unwrap_or(0),
                snippet: snippets.as_ref().and_then(|g| mark(&g.snippet_from_doc(&d))),
            });
        }
        Ok((total, hits))
    }
}

/// Cambios al índice. Nada es definitivo hasta [`Writer::commit`].
pub struct Writer<'a> {
    store: &'a Store,
    w: IndexWriter,
    puts: HashMap<String, FileRecord>,
    removes: Vec<String>,
}

impl Writer<'_> {
    /// Guarda un archivo y su texto, en lugar de lo que hubiera con ese id.
    pub fn put(&mut self, path: &str, rec: &FileRecord, body: &str) -> Result<()> {
        let f = &self.store.f;
        self.w.delete_term(Term::from_field_u64(f.id, rec.id));
        let p = Path::new(path);
        let mut d = TantivyDocument::default();
        d.add_u64(f.id, rec.id);
        d.add_text(f.name, p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
        d.add_text(f.folder, p.parent().map(|n| n.to_string_lossy()).unwrap_or_default());
        d.add_text(f.ext, &rec.ext);
        d.add_text(f.kind, rec.kind.id());
        d.add_text(f.status, rec.status.id());
        d.add_i64(f.mtime, rec.mtime);
        d.add_text(f.path, path);
        if !body.is_empty() {
            d.add_text(f.body, body);
        }
        self.w.add_document(d)?;
        self.puts.insert(path.to_string(), rec.clone());
        Ok(())
    }

    /// Guarda solo los datos de un archivo; su texto en el índice se queda como estaba.
    pub fn put_record(&mut self, path: &str, rec: &FileRecord) {
        self.puts.insert(path.to_string(), rec.clone());
    }

    pub fn remove(&mut self, path: &str, id: u64) {
        self.w.delete_term(Term::from_field_u64(self.store.f.id, id));
        self.removes.push(path.to_string());
    }

    pub fn commit(&mut self) -> Result<()> {
        self.w.commit()?;
        let tx = self.store.db.begin_write()?;
        {
            let mut t = tx.open_table(FILES)?;
            for p in self.removes.drain(..) {
                t.remove(p.as_str())?;
            }
            for (p, r) in self.puts.drain() {
                t.insert(p.as_str(), serde_json::to_vec(&r)?.as_slice())?;
            }
        }
        Ok(tx.commit()?)
    }

    /// Confirma y espera a que tantivy termine de juntar segmentos.
    pub fn finish(mut self) -> Result<()> {
        self.commit()?;
        Ok(self.w.wait_merging_threads()?)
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
        id: b.add_u64_field("id", INDEXED),
        name: b.add_text_field("name", text.clone()),
        folder: b.add_text_field("folder", text.clone()),
        ext: b.add_text_field("ext", STRING),
        kind: b.add_text_field("kind", STRING | STORED),
        status: b.add_text_field("status", STRING),
        mtime: b.add_i64_field("mtime", INDEXED | FAST | STORED),
        path: b.add_text_field("path", STORED),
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

fn mark(s: &tantivy::snippet::Snippet) -> Option<String> {
    let t = s.fragment();
    if t.is_empty() || s.highlighted().is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut at = 0;
    for r in s.highlighted() {
        if r.start < at {
            continue;
        }
        out.push_str(t.get(at..r.start)?);
        out.push('«');
        out.push_str(t.get(r.clone())?);
        out.push('»');
        at = r.end;
    }
    out.push_str(t.get(at..)?);
    Some(out.split_whitespace().collect::<Vec<_>>().join(" "))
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

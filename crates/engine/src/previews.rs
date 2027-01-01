//! Miniaturas y vistas previas. Se hacen cuando se van a ver, no al indexar: así no ocupan disco las
//! de archivos que nadie mira.
//!
//! Dos hilos, cada uno con su proceso lector: las miniaturas de una carpeta grande no retrasan la
//! página que el usuario acaba de abrir.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use iurefiles_extract::pool::{Pictures, WorkerCommand};
use iurefiles_extract::view::View;
use iurefiles_extract::{MAX_FILE, PictureRequest, can_picture, can_read, can_view};
use iurefiles_model::{FileRecord, Kind};
use iurefiles_store::Store;

use crate::{Wake, is_indexed, outside};

/// Letras de un archivo fuera del índice.
const MAX_BODY: usize = 100_000;
/// Lado de las miniaturas guardadas.
const THUMB_PX: u32 = 320;
/// Miniaturas en espera. Si se pasa rápido por la lista, las primeras ya no interesan.
const MAX_THUMBS: usize = 150;
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Want {
    Thumb,
    /// Página (desde 0) y lado mayor en pixeles.
    Page {
        page: usize,
        px: u32,
    },
    /// El texto de un archivo que no está en el índice.
    Text,
    /// El archivo listo para mirarse, si se muestra por su contenido.
    View,
    /// La escena dibujada por Blender. Solo si el usuario lo pide: puede tardar.
    Blender,
}

/// Imagen lista para dibujar: RGBA de 8 bits.
#[derive(Clone, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    /// Páginas del documento.
    pub pages: usize,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}×{}, {} págs.)", self.width, self.height, self.pages)
    }
}

#[derive(Debug)]
pub struct Ready {
    pub id: u64,
    pub mtime: i64,
    pub want: Want,
    /// `Ok(None)`: se descartó antes de hacerla; hay que volver a pedirla si aún se ve.
    pub image: Result<Option<Image>, String>,
    /// Lo que se pidió con [`Want::Text`].
    pub text: String,
    /// Lo que se pidió con [`Want::View`].
    pub view: Option<Box<View>>,
    /// Sus imágenes, listas para dibujar.
    pub photos: Vec<Option<Image>>,
}

/// ¿Se puede enseñar el texto de este archivo sin indexarlo?
pub fn can_read_now(rec: &FileRecord) -> bool {
    !is_indexed(rec) && !rec.remote && rec.size > 0 && rec.size <= MAX_FILE && can_read(&rec.ext)
}

/// ¿Se muestra por su contenido (texto, código, configuración o lo que resulte ser)?
pub fn can_view_now(rec: &FileRecord) -> bool {
    !rec.remote && rec.size > 0 && can_view(&rec.ext) && !can_picture(&rec.ext)
}

/// ¿Tiene miniatura? También lo que se lee: el principio de su texto, dibujado.
pub fn can_thumb(rec: &FileRecord) -> bool {
    // De un modelo se lee solo lo necesario, mida lo que mida.
    let fits = rec.size <= MAX_FILE || rec.kind == Kind::Modelo;
    can_preview(rec) || !rec.remote && rec.size > 0 && fits && iurefiles_extract::can_thumb(&rec.ext)
}

/// ¿Vale la pena pedir la imagen de este archivo?
pub fn can_preview(rec: &FileRecord) -> bool {
    !rec.remote && rec.size > 0 && (rec.size <= MAX_FILE || rec.kind == Kind::Video) && can_picture(&rec.ext)
}

struct Job {
    id: u64,
    mtime: i64,
    ext: String,
    path: PathBuf,
    want: Want,
    indexed: bool,
}

#[derive(Default)]
struct Queue {
    thumbs: VecDeque<Job>,
    page: Option<Job>,
    quit: bool,
}

type Shared = Arc<(Mutex<Queue>, Condvar)>;

/// Consigue el archivo de algo que no está en el disco con esa ruta. Recibe la ruta y su fecha.
pub type Fetch = Arc<dyn Fn(&str, i64) -> Result<PathBuf, String> + Send + Sync>;

pub struct Previews {
    queue: Shared,
    tx: Sender<Ready>,
    pub ready: Receiver<Ready>,
}

impl Previews {
    pub fn start(store: Arc<Store>, worker: WorkerCommand, wake: Wake) -> std::io::Result<Self> {
        Self::with(store, worker, None, wake)
    }

    /// Con `fetch`, las miniaturas son de archivos que primero hay que conseguir.
    pub fn with(store: Arc<Store>, worker: WorkerCommand, fetch: Option<Fetch>, wake: Wake) -> std::io::Result<Self> {
        let queue = Shared::default();
        let (tx, ready) = channel();
        for (name, pages) in [("miniaturas", false), ("vista", true)] {
            let (q, tx, wake, store) = (Arc::clone(&queue), tx.clone(), Arc::clone(&wake), Arc::clone(&store));
            let (pictures, fetch) = (Pictures::new(worker.clone(), TIMEOUT), fetch.clone());
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || serve((&store, fetch.as_ref()), &q, pages, pictures, &tx, &wake))?;
        }
        Ok(Self { queue, tx, ready })
    }

    pub fn ask(&self, path: &str, rec: &FileRecord, want: Want) {
        let (id, mtime, ext) = (rec.id, rec.mtime, rec.ext.clone());
        let job = Job { id, mtime, ext, path: PathBuf::from(path), want, indexed: is_indexed(rec) };
        let mut q = self.queue.0.lock().unwrap_or_else(PoisonError::into_inner);
        let dropped = match want {
            Want::Page { .. } | Want::Text | Want::View | Want::Blender => q.page.replace(job),
            Want::Thumb => {
                q.thumbs.push_back(job);
                if q.thumbs.len() > MAX_THUMBS { q.thumbs.pop_front() } else { None }
            }
        };
        if let Some(j) = dropped {
            let (text, view) = (String::new(), None);
            let _ = self.tx.send(Ready {
                id: j.id,
                mtime: j.mtime,
                want: j.want,
                image: Ok(None),
                text,
                view,
                photos: Vec::new(),
            });
        }
        self.queue.1.notify_all();
    }
}

impl Drop for Previews {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap_or_else(PoisonError::into_inner).quit = true;
        self.queue.1.notify_all();
    }
}

fn next(q: &(Mutex<Queue>, Condvar), pages: bool) -> Option<Job> {
    let mut g = q.0.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if g.quit {
            return None;
        }
        // La última pedida es la que se está viendo.
        if let Some(j) = if pages { g.page.take() } else { g.thumbs.pop_back() } {
            return Some(j);
        }
        g = q.1.wait(g).unwrap_or_else(PoisonError::into_inner);
    }
}

fn serve(
    from: (&Store, Option<&Fetch>),
    q: &(Mutex<Queue>, Condvar),
    pages: bool,
    mut pictures: Pictures,
    tx: &Sender<Ready>,
    wake: &Wake,
) {
    while let Some(j) = next(q, pages) {
        // Una página se abandona si ya se pidió otra.
        let halt = || {
            let g = q.0.lock().unwrap_or_else(PoisonError::into_inner);
            g.quit || (pages && g.page.is_some())
        };
        let (mut text, mut view) = (String::new(), None);
        let mut photos = Vec::new();
        let image = match j.want {
            Want::Blender => outside::draw(&j.path, &halt).and_then(|d| d.map(|d| decode(&d, 1)).transpose()),
            Want::View if outside::is_plan(&j.ext) => outside::plan(&mut pictures, &j.path, &halt).map(|v| {
                view = v.map(Box::new);
                None
            }),
            Want::View => pictures.view(&j.path, &j.ext, &halt).map(|v| {
                view = v.map(|mut v| {
                    photos = std::mem::take(&mut v.images).iter().map(|p| decode(&p.0, 1).ok()).collect();
                    Box::new(v)
                });
                None
            }),
            Want::Text => pictures.text(&j.path, &j.ext, &halt).map(|t| {
                text = t.map(|t| t.chars().take(MAX_BODY).collect()).unwrap_or_default();
                None
            }),
            Want::Thumb => thumb(from, &mut pictures, &j, &halt),
            Want::Page { page, px } => pictures
                .get(&j.path, &j.ext, PictureRequest { page, px, jpeg: false }, &halt)
                .and_then(|p| p.map(|p| decode(&p.data, p.pages)).transpose()),
        };
        if tx.send(Ready { id: j.id, mtime: j.mtime, want: j.want, image, text, view, photos }).is_err() {
            return;
        }
        wake();
    }
}

fn thumb(
    (store, fetch): (&Store, Option<&Fetch>),
    pictures: &mut Pictures,
    j: &Job,
    halt: &dyn Fn() -> bool,
) -> Result<Option<Image>, String> {
    // Las miniaturas se guardan con el índice; las de lo que no está en él no dejan rastro.
    if j.indexed
        && let Ok(Some(data)) = store.thumb(j.id, j.mtime)
    {
        // Vacía: ya se intentó y no se pudo.
        return if data.is_empty() { Err(String::new()) } else { decode(&data, 1).map(Some) };
    }
    let got = fetch.map(|f| f(&j.path.to_string_lossy(), j.mtime)).transpose()?;
    let path = got.as_deref().unwrap_or(&j.path);
    let r = pictures.get(path, &j.ext, PictureRequest { page: 0, px: THUMB_PX, jpeg: true }, halt);
    // Si el archivo cambió después de indexarlo, no se guarda con la fecha vieja.
    let same = j.indexed && (got.is_some() || mtime(&j.path) == Some(j.mtime));
    match r {
        Ok(None) => Ok(None),
        Ok(Some(p)) => {
            if same {
                let _ = store.set_thumb(j.id, j.mtime, &p.data);
            }
            decode(&p.data, p.pages).map(Some)
        }
        Err(e) => {
            if same {
                let _ = store.set_thumb(j.id, j.mtime, &[]);
            }
            Err(e)
        }
    }
}

fn mtime(p: &Path) -> Option<i64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    i64::try_from(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis()).ok()
}

/// Los datos los hizo el lector, que pudo quedar en manos de un archivo malicioso: se acotan igual.
fn decode(data: &[u8], pages: usize) -> Result<Image, String> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(data));
    r.set_format(if data.starts_with(b"\x89PNG") { image::ImageFormat::Png } else { image::ImageFormat::Jpeg });
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(iurefiles_extract::MAX_PX * 2);
    limits.max_image_height = Some(iurefiles_extract::MAX_PX * 2);
    r.limits(limits);
    let img = r.decode().map_err(|e| e.to_string())?.into_rgba8();
    Ok(Image { width: img.width() as usize, height: img.height() as usize, rgba: img.into_raw(), pages })
}

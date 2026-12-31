//! Tipos comunes de IureFiles. Sin E/S.

mod org;

pub use org::{FileId, Label, LabelKind, Linked, Place, Saved};
use serde::{Deserialize, Serialize};

/// Familia de un archivo, por su extensión.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Pdf,
    Documento,
    Hoja,
    Presentacion,
    Texto,
    Codigo,
    Imagen,
    Audio,
    Video,
    Comprimido,
    Otro,
}

impl Kind {
    pub fn of_ext(ext: &str) -> Kind {
        match ext {
            "pdf" => Kind::Pdf,
            "docx" | "docm" | "dotx" | "doc" | "odt" | "ott" | "rtf" | "pages" => Kind::Documento,
            "xlsx" | "xlsm" | "xltx" | "xlsb" | "xls" | "ods" | "csv" | "tsv" | "numbers" => Kind::Hoja,
            "pptx" | "pptm" | "ppsx" | "potx" | "ppt" | "odp" | "key" => Kind::Presentacion,
            "txt" | "md" | "markdown" | "text" | "log" | "html" | "htm" | "xhtml" | "srt" | "vtt" | "tex" | "rst"
            | "org" => Kind::Texto,
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "java" | "go" | "rb" | "php" | "sh"
            | "sql" | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "conf" | "cfg" | "cnf"
            | "properties" | "service" | "desktop" | "bat" | "cmd" | "ps1" | "bash" | "zsh" | "fish" | "hpp" | "cc"
            | "cxx" | "hh" | "cs" | "kt" | "kts" | "swift" | "dart" | "lua" | "pl" | "pm" | "r" | "scala"
            | "groovy" | "gradle" | "ex" | "exs" | "erl" | "hs" | "clj" | "vue" | "svelte" | "scss" | "sass"
            | "less" | "mjs" | "cjs" | "jsonc" | "json5" | "jsonl" | "ndjson" | "graphql" | "proto" | "cmake"
            | "mk" | "nix" | "tf" | "hcl" | "awk" | "vb" | "vbs" | "asm" | "diff" | "patch" | "plist" | "xsd"
            | "xsl" | "geojson" => Kind::Codigo,
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif" | "avif" | "svg"
            | "psd" | "ai" | "dng" | "cr2" | "cr3" | "nef" | "arw" => Kind::Imagen,
            "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" => Kind::Audio,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" => Kind::Video,
            "zip" | "7z" | "rar" | "gz" | "tar" | "xz" | "zst" | "bz2" | "tgz" => Kind::Comprimido,
            _ => Kind::Otro,
        }
    }

    pub const ALL: [Kind; 11] = [
        Kind::Pdf,
        Kind::Documento,
        Kind::Hoja,
        Kind::Presentacion,
        Kind::Imagen,
        Kind::Texto,
        Kind::Codigo,
        Kind::Audio,
        Kind::Video,
        Kind::Comprimido,
        Kind::Otro,
    ];

    /// Lo que se escribe en `tipo:`, en español o inglés, singular o plural, sin acentos.
    pub fn from_word(w: &str) -> Option<Kind> {
        Some(match w {
            "pdf" | "pdfs" => Kind::Pdf,
            "documento" | "documentos" | "document" | "documents" | "word" => Kind::Documento,
            "hoja" | "hojas" | "sheet" | "sheets" | "excel" => Kind::Hoja,
            "presentacion" | "presentaciones" | "presentation" | "presentations" | "powerpoint" => Kind::Presentacion,
            "texto" | "textos" | "text" => Kind::Texto,
            "codigo" | "code" => Kind::Codigo,
            "imagen" | "imagenes" | "image" | "images" | "foto" | "fotos" => Kind::Imagen,
            "audio" | "audios" => Kind::Audio,
            "video" | "videos" => Kind::Video,
            "comprimido" | "comprimidos" | "archive" | "archives" => Kind::Comprimido,
            "otro" | "otros" | "other" => Kind::Otro,
            _ => return None,
        })
    }

    /// Nombre que se guarda en el índice y se escribe en `tipo:`.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Pdf => "pdf",
            Kind::Documento => "documento",
            Kind::Hoja => "hoja",
            Kind::Presentacion => "presentacion",
            Kind::Texto => "texto",
            Kind::Codigo => "codigo",
            Kind::Imagen => "imagen",
            Kind::Audio => "audio",
            Kind::Video => "video",
            Kind::Comprimido => "comprimido",
            Kind::Otro => "otro",
        }
    }
}

/// Qué pasó al leer el contenido de un archivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Falta leerlo.
    Pendiente,
    /// Con texto en el índice.
    Leido,
    /// Se abrió bien, pero no tiene texto (un PDF escaneado, un documento vacío).
    SinTexto,
    /// Pide contraseña.
    Protegido,
    /// Solo se indexa el nombre: el prototipo no sabe leer este formato.
    SoloNombre,
    /// Leerlo lo descargaría de la red o de la nube.
    Remoto,
    /// Pasa del tamaño máximo.
    MuyGrande,
    /// El extractor dio un error.
    Error,
    /// El extractor se colgó y se detuvo.
    Tiempo,
    /// El proceso del extractor murió con este archivo.
    Caido,
}

impl Status {
    pub fn id(self) -> &'static str {
        match self {
            Status::Pendiente => "pendiente",
            Status::Leido => "leido",
            Status::SinTexto => "sin_texto",
            Status::Protegido => "protegido",
            Status::SoloNombre => "solo_nombre",
            Status::Remoto => "remoto",
            Status::MuyGrande => "muy_grande",
            Status::Error => "error",
            Status::Tiempo => "tiempo",
            Status::Caido => "caido",
        }
    }
}

/// Lo que se recuerda de cada archivo, aparte del texto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileRecord {
    pub id: u64,
    pub size: u64,
    /// Última modificación, en milisegundos desde 1970 (UTC).
    pub mtime: i64,
    pub ext: String,
    pub kind: Kind,
    pub status: Status,
    /// Letras indexadas.
    pub chars: u64,
    /// El texto se cortó por largo.
    pub truncated: bool,
    /// Milisegundos que tardó la lectura.
    pub ms: u64,
    pub error: Option<String>,
    /// Parece un escaneo: casi ninguna página trae texto.
    #[serde(default)]
    pub scan: bool,
    /// Ya se intentó con OCR; no se repite mientras el archivo no cambie.
    #[serde(default)]
    pub ocr: bool,
    /// Abrirlo lo descargaría: ni texto ni miniatura.
    #[serde(default)]
    pub remote: bool,
}

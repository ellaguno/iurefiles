//! Tipos comunes de IureFiles. Sin E/S.

mod org;

pub use org::{FileId, Label, LabelKind, Linked, Place, Remote, Rule, Saved};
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
    /// Paquetes, instaladores e imágenes de disco.
    Instalador,
    /// Modelos y escenas en 3D.
    Modelo,
    Otro,
}

impl Kind {
    pub fn of_ext(ext: &str) -> Kind {
        match ext {
            "pdf" => Kind::Pdf,
            "docx" | "docm" | "dotx" | "doc" | "odt" | "ott" | "rtf" | "pages" | "wpd" | "epub" | "mobi" | "azw3"
            | "fb2" | "djvu" | "xps" | "mpp" | "mpt" | "mpx" | "iurp" | "vsd" | "vsdx" | "odg" | "eml" | "msg"
            | "ps" | "eps" => Kind::Documento,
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
            | "svgz" | "ico" | "icns" | "tga" | "qoi" | "ppm" | "pgm" | "pbm" | "pnm" | "hdr" | "exr" | "jxl"
            | "jp2" | "jfif" | "psd" | "psb" | "ai" | "xcf" | "kra" | "ora" | "cdr" | "dng" | "cr2" | "cr3" | "nef"
            | "arw" | "orf" | "rw2" | "raf" | "srw" | "pef" => Kind::Imagen,
            "mp3" | "wav" | "flac" | "ogg" | "oga" | "opus" | "m4a" | "m4b" | "aac" | "mid" | "midi" | "kar"
            | "wma" | "aif" | "aiff" | "aifc" | "amr" | "ape" | "wv" | "mka" | "caf" | "ac3" | "au" => Kind::Audio,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" | "mpg" | "mpeg" | "wmv" | "flv" | "3gp" | "3g2" | "ogv"
            | "mts" | "m2ts" | "vob" | "divx" => Kind::Video,
            "zip" | "7z" | "rar" | "gz" | "tar" | "xz" | "zst" | "bz2" | "tgz" | "txz" | "tbz" | "tbz2" | "tzst"
            | "lz" | "lzma" | "lz4" | "cab" | "arj" | "lha" | "lzh" | "jar" | "war" | "cbz" | "cbr" => Kind::Comprimido,
            "deb" | "rpm" | "appimage" | "flatpak" | "flatpakref" | "snap" | "iso" | "img" | "dmg" | "pkg" | "msi"
            | "msix" | "msixbundle" | "appx" | "appxbundle" | "apk" | "apks" | "xapk" | "aab" | "ipa" | "exe"
            | "vhd" | "vhdx" | "vmdk" | "vdi" | "qcow2" | "ova" | "nrg" => Kind::Instalador,
            "blend" | "stl" | "obj" | "glb" | "gltf" | "3mf" | "ply" | "fbx" | "dae" | "3ds" | "usdz" | "usd"
            | "usdc" | "step" | "stp" | "iges" | "igs" | "fcstd" | "skp" | "dwg" | "dxf" | "max" | "ma" | "mb"
            | "c4d" | "abc" | "gcode" => Kind::Modelo,
            _ => Kind::Otro,
        }
    }

    pub const ALL: [Kind; 13] = [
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
        Kind::Instalador,
        Kind::Modelo,
        Kind::Otro,
    ];

    /// Lo que se escribe en `tipo:`, en español o inglés, singular o plural, sin acentos.
    pub fn from_word(w: &str) -> Option<Kind> {
        Some(match w {
            "pdf" | "pdfs" => Kind::Pdf,
            "documento" | "documentos" | "document" | "documents" | "word" => Kind::Documento,
            "hoja" | "hojas" | "sheet" | "sheets" | "excel" | "spreadsheet" | "spreadsheets" => Kind::Hoja,
            "presentacion" | "presentaciones" | "presentation" | "presentations" | "powerpoint" | "diapositivas"
            | "slides" => Kind::Presentacion,
            "texto" | "textos" | "text" => Kind::Texto,
            "codigo" | "code" => Kind::Codigo,
            "imagen" | "imagenes" | "image" | "images" | "foto" | "fotos" | "photo" | "photos" | "picture"
            | "pictures" => Kind::Imagen,
            "audio" | "audios" | "musica" | "music" | "cancion" | "canciones" | "song" | "songs" => Kind::Audio,
            "video" | "videos" | "pelicula" | "peliculas" | "movie" | "movies" => Kind::Video,
            "comprimido" | "comprimidos" | "archive" | "archives" => Kind::Comprimido,
            "instalador" | "instaladores" | "installer" | "installers" => Kind::Instalador,
            "modelo" | "modelos" | "3d" => Kind::Modelo,
            "otro" | "otros" | "other" => Kind::Otro,
            _ => return None,
        })
    }

    /// Las extensiones de un formato que se conoce por otro nombre: `midi` no es la de casi ningún MIDI.
    pub fn exts_of_word(w: &str) -> &'static [&'static str] {
        match w {
            "midi" | "midis" | "mid" => &["mid", "midi", "kar"],
            "jpg" | "jpeg" | "jpgs" => &["jpg", "jpeg", "jfif"],
            "tif" | "tiff" => &["tif", "tiff"],
            "blender" | "blend" => &["blend"],
            "autocad" | "dwg" => &["dwg", "dxf"],
            "photoshop" | "psd" => &["psd", "psb"],
            "illustrator" => &["ai"],
            "html" | "htm" => &["html", "htm", "xhtml"],
            "markdown" => &["md", "markdown"],
            "iso" | "isos" => &["iso"],
            "project" | "proyecto" | "proyectos" => &["mpp", "mpt", "mpx", "iurp"],
            "iureproject" => &["iurp"],
            "raw" => &["dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "srw", "pef"],
            "epub" | "epubs" | "ebook" | "ebooks" => &["epub", "mobi", "azw3", "fb2"],
            _ => &[],
        }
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
            Kind::Instalador => "instalador",
            Kind::Modelo => "modelo",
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

/// OneDrive y compañía marcan así los archivos que solo están en la nube.
#[cfg(windows)]
pub fn only_online(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    meta.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

/// OneDrive y compañía marcan así los archivos que solo están en la nube.
#[cfg(not(windows))]
pub fn only_online(_: &std::fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tipos() {
        for (ext, kind) in [
            ("mid", Kind::Audio),
            ("deb", Kind::Instalador),
            ("iso", Kind::Instalador),
            ("blend", Kind::Modelo),
            ("mpp", Kind::Documento),
            ("svg", Kind::Imagen),
            // Un `go.mod` no es música, ni una llave pública un documento.
            ("mod", Kind::Otro),
            ("pub", Kind::Otro),
        ] {
            assert_eq!(Kind::of_ext(ext), kind, "{ext}");
        }
        for k in Kind::ALL {
            assert_eq!(Kind::from_word(k.id()), Some(k));
        }
        assert!(Kind::exts_of_word("midi").contains(&"mid"));
    }
}

//! Word, Excel, PowerPoint y OpenDocument: todos son un ZIP con XML dentro.
//!
//! Solo interesa el texto, así que se recorre el XML sin construir el documento: la memoria no
//! depende del tamaño del archivo. Todo está acotado porque un ZIP pequeño puede inflarse a gigas.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;
use zip::result::ZipError;

use crate::{ExtractError, TextBuf, plain};

const MAX_ENTRIES: usize = 20_000;
const MAX_PART: u64 = 256 * 1024 * 1024;
/// Firma de los archivos OLE: un `.docx` con contraseña es uno de estos.
const OLE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

pub(crate) type Zip = ZipArchive<BufReader<File>>;

pub(crate) fn open(mut f: File) -> Result<Zip, ExtractError> {
    let mut magic = [0u8; 8];
    let n = f.read(&mut magic)?;
    f.seek(SeekFrom::Start(0))?;
    if n == 8 && magic == OLE {
        return Err(ExtractError::Protected);
    }
    let zip = ZipArchive::new(BufReader::new(f))?;
    if zip.len() > MAX_ENTRIES {
        return Err(ExtractError::Other("demasiadas partes dentro del archivo".into()));
    }
    Ok(zip)
}

/// Partes cuyo nombre cumple `want`, en orden natural (`slide2` antes que `slide10`).
///
/// `want` recibe el nombre en minúsculas y con `/`: la norma no distingue mayúsculas y hay programas que
/// escriben `XL\Workbook.xml`.
pub(crate) fn parts(zip: &Zip, want: impl Fn(&str) -> bool) -> Vec<String> {
    let mut v: Vec<String> =
        zip.file_names().filter(|n| want(&n.to_ascii_lowercase().replace('\\', "/"))).map(str::to_string).collect();
    v.sort_by_key(|n| (n.len(), n.clone()));
    v
}

fn is_xml_in(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|r| !r.contains('/') && r.ends_with(".xml"))
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// Texto en `<t>`; párrafos en `<p>` (Word, PowerPoint) o `<si>` (Excel).
    Ooxml,
    /// Números de las celdas de una hoja de Excel.
    Cells,
    /// Texto en `<text:p>` y `<text:h>`.
    Odf,
}

pub(crate) fn docx(f: File) -> Result<TextBuf, ExtractError> {
    let mut zip = open(f)?;
    let mut out = TextBuf::default();
    let main = parts(&zip, |n| n == "word/document.xml" || n == "word/document2.xml");
    if main.is_empty() {
        return Err(ExtractError::Other("no contiene un documento de Word".into()));
    }
    let extra = parts(&zip, |n| {
        ["word/header", "word/footer", "word/footnotes", "word/endnotes", "word/comments"]
            .iter()
            .any(|p| is_xml_in(n, p))
    });
    for p in main.iter().chain(&extra) {
        part(&mut zip, p, Style::Ooxml, &mut out)?;
    }
    Ok(out)
}

pub(crate) fn pptx(f: File) -> Result<TextBuf, ExtractError> {
    let mut zip = open(f)?;
    let mut out = TextBuf::default();
    let slides = parts(&zip, |n| is_xml_in(n, "ppt/slides/"));
    let notes = parts(&zip, |n| is_xml_in(n, "ppt/notesslides/"));
    if parts(&zip, |n| n == "ppt/presentation.xml").is_empty() {
        return Err(ExtractError::Other("no contiene una presentación".into()));
    }
    for p in slides.iter().chain(&notes) {
        part(&mut zip, p, Style::Ooxml, &mut out)?;
    }
    Ok(out)
}

pub(crate) fn xlsx(f: File) -> Result<TextBuf, ExtractError> {
    let mut zip = open(f)?;
    let mut out = TextBuf::default();
    let book = parts(&zip, |n| n == "xl/workbook.xml");
    let Some(book) = book.first() else {
        return Err(ExtractError::Other("no contiene un libro de Excel".into()));
    };
    sheet_names(&mut zip, book, &mut out)?;
    for p in parts(&zip, |n| n == "xl/sharedstrings.xml" || is_xml_in(n, "xl/comments")) {
        part(&mut zip, &p, Style::Ooxml, &mut out)?;
    }
    for p in parts(&zip, |n| is_xml_in(n, "xl/worksheets/")) {
        part(&mut zip, &p, Style::Cells, &mut out)?;
    }
    Ok(out)
}

pub(crate) fn odf(f: File) -> Result<TextBuf, ExtractError> {
    let mut zip = open(f)?;
    let mut manifest = String::new();
    if let Ok(m) = zip.by_name("META-INF/manifest.xml") {
        m.take(4 * 1024 * 1024).read_to_string(&mut manifest)?;
    }
    if manifest.contains("encryption-data") {
        return Err(ExtractError::Protected);
    }
    let mut out = TextBuf::default();
    part(&mut zip, "content.xml", Style::Odf, &mut out)?;
    if !parts(&zip, |n| n == "styles.xml").is_empty() {
        // Encabezados y pies de página.
        part(&mut zip, "styles.xml", Style::Odf, &mut out)?;
    }
    Ok(out)
}

pub(crate) fn entry<'a>(zip: &'a mut Zip, name: &str) -> Result<impl std::io::BufRead + use<'a>, ExtractError> {
    match zip.by_name(name) {
        Ok(f) if f.encrypted() => Err(ExtractError::Protected),
        Ok(f) => Ok(BufReader::new(f.take(MAX_PART))),
        Err(ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED)) => Err(ExtractError::Protected),
        Err(e) => Err(e.into()),
    }
}

fn sheet_names(zip: &mut Zip, name: &str, out: &mut TextBuf) -> Result<(), ExtractError> {
    let mut xml = Reader::from_reader(entry(zip, name)?);
    let mut buf = Vec::new();
    loop {
        match xml.read_event_into(&mut buf)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "sheet" => {
                for a in e.attributes().flatten().filter(|a| a.key.as_ref() == "name") {
                    out.push(&plain::html(&a.value).s);
                    out.line();
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
        buf.clear();
    }
}

/// Agrega a `out` el texto de una parte. Un XML cortado conserva lo que se alcanzó a leer.
fn part(zip: &mut Zip, name: &str, style: Style, out: &mut TextBuf) -> Result<(), ExtractError> {
    let mut xml = Reader::from_reader(entry(zip, name)?);
    xml.config_mut().check_end_names = false;
    let mut buf = Vec::new();
    // Profundidad dentro de un elemento con texto, y dentro de uno que se omite.
    let (mut text, mut skip) = (0usize, 0usize);
    let mut number_cell = false;
    let start_len = out.s.len();
    while !out.full {
        let ev = match xml.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(_) if out.s.len() > start_len => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        match ev {
            Event::Eof => return Ok(()),
            Event::Start(e) => {
                let n = e.local_name();
                let n = n.as_ref();
                if skip > 0 || skipped(n) {
                    skip += 1;
                } else if is_text(style, n) && (style != Style::Cells || n != "v" || number_cell) {
                    text += 1;
                } else if n == "c" && style == Style::Cells {
                    number_cell = is_number(&e);
                } else {
                    gap(style, n, text > 0, out);
                }
            }
            Event::Empty(e) if skip == 0 => gap(style, e.local_name().as_ref(), text > 0, out),
            Event::End(e) => {
                let n = e.local_name();
                let n = n.as_ref();
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                if is_text(style, n) {
                    text = text.saturating_sub(1);
                }
                match (style, n) {
                    (Style::Ooxml, "p" | "si" | "comment") | (Style::Odf, "p" | "h") | (Style::Cells, "row") => {
                        out.line()
                    }
                    (Style::Cells, "c") => out.push(" "),
                    _ => {}
                }
            }
            Event::Text(t) if text > 0 && skip == 0 => out.push(&t),
            Event::CData(t) if text > 0 && skip == 0 => out.push(&t),
            Event::GeneralRef(r) if text > 0 && skip == 0 => {
                if let Some(c) = plain::entity(&r) {
                    out.push(c.encode_utf8(&mut [0; 4]));
                }
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(())
}

fn is_text(style: Style, n: &str) -> bool {
    match style {
        Style::Ooxml => n == "t",
        Style::Cells => n == "v" || n == "t",
        Style::Odf => n == "p" || n == "h",
    }
}

/// `Fallback` repite lo de `Choice`; `rPh` es la guía de lectura del japonés; lo demás son
/// cambios ya borrados del documento.
fn skipped(n: &str) -> bool {
    matches!(n, "Fallback" | "rPh" | "tracked-changes" | "script")
}

/// Una celda con `t="s"` apunta a `sharedStrings`, que se lee aparte; las demás traen su valor.
fn is_number(e: &quick_xml::events::BytesStart<'_>) -> bool {
    !e.attributes().flatten().any(|a| a.key.as_ref() == "t" && matches!(a.value.as_ref(), "s" | "" | "e"))
}

fn gap(style: Style, n: &str, in_text: bool, out: &mut TextBuf) {
    match (style, n) {
        (Style::Ooxml, "tab") => out.push("\t"),
        (Style::Ooxml, "br" | "cr") => out.line(),
        (Style::Ooxml, "noBreakHyphen") => out.push("-"),
        (Style::Odf, "s" | "tab") if in_text => out.push(" "),
        (Style::Odf, "line-break") if in_text => out.line(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn pack(parts: &[(&str, &str)]) -> File {
        let mut z = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        for (n, c) in parts {
            z.start_file(*n, SimpleFileOptions::default()).unwrap();
            z.write_all(c.as_bytes()).unwrap();
        }
        let mut f = z.finish().unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        f
    }

    fn ok(r: Result<TextBuf, ExtractError>) -> String {
        match r {
            Ok(b) => b.s,
            Err(ExtractError::Protected) => panic!("protegido"),
            Err(ExtractError::Other(e)) => panic!("{e}"),
        }
    }

    #[test]
    fn word_une_palabras_partidas_y_no_repite() {
        let d = "<w:document><w:body><w:p><w:r><w:t>Con</w:t></w:r><w:r><w:t>trato &amp; anexo</w:t></w:r></w:p>\
                 <mc:AlternateContent><mc:Choice><w:p><w:t>caja</w:t></w:p></mc:Choice><mc:Fallback><w:p><w:t>caja</w:t></w:p></mc:Fallback></mc:AlternateContent>\
                 <w:p><w:del><w:delText>borrado</w:delText></w:del><w:t>uno</w:t><w:tab/><w:t>dos</w:t></w:p></w:body></w:document>";
        let f = pack(&[("word/document.xml", d), ("word/header1.xml", "<w:p><w:t>Membrete</w:t></w:p>")]);
        assert_eq!(ok(docx(f)), "Contrato & anexo\ncaja\nuno\tdos\nMembrete\n");
    }

    #[test]
    fn excel_textos_numeros_y_hojas() {
        let f = pack(&[
            ("xl/workbook.xml", "<workbook><sheets><sheet name=\"Gastos &amp; más\"/></sheets></workbook>"),
            ("xl/sharedStrings.xml", "<sst><si><t>Renta</t></si></sst>"),
            (
                "xl/worksheets/sheet1.xml",
                "<worksheet><row><c t=\"s\"><v>0</v></c><c><v>12500.5</v></c><c t=\"inlineStr\"><is><t>nota</t></is></c></row></worksheet>",
            ),
        ]);
        assert_eq!(
            ok(xlsx(f)).split_whitespace().collect::<Vec<_>>(),
            ["Gastos", "&", "más", "Renta", "12500.5", "nota"]
        );
    }

    #[test]
    fn nombres_internos_raros() {
        let f = pack(&[
            ("xl\\Workbook.xml", "<workbook><sheets><sheet name=\"Pagos\"/></sheets></workbook>"),
            ("xl\\sharedstrings.xml", "<sst><si><t>finiquito</t></si></sst>"),
        ]);
        let t = ok(xlsx(f));
        assert!(t.contains("Pagos") && t.contains("finiquito"), "{t}");
    }

    #[test]
    fn powerpoint_en_orden() {
        let s = |t: &str| format!("<p:sld><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sld>");
        let f = pack(&[
            ("ppt/presentation.xml", "<p/>"),
            ("ppt/slides/slide10.xml", &s("diez")),
            ("ppt/slides/slide2.xml", &s("dos")),
        ]);
        assert_eq!(ok(pptx(f)), "dos\ndiez\n");
    }

    #[test]
    fn opendocument() {
        let f = pack(&[(
            "content.xml",
            "<office:document-content><text:h>Título</text:h><text:p>a<text:s/>b <text:span>c</text:span></text:p></office:document-content>",
        )]);
        assert_eq!(ok(odf(f)), "Título\na b c\n");
    }

    #[test]
    fn con_contrasena_o_roto() {
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(&OLE).unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        assert!(matches!(docx(f), Err(ExtractError::Protected)));
        assert!(matches!(docx(tempfile::tempfile().unwrap()), Err(ExtractError::Other(_))));
        assert!(matches!(xlsx(pack(&[("otro.xml", "<a/>")])), Err(ExtractError::Other(_))));
        let cortado = pack(&[("word/document.xml", "<w:p><w:t>hola</w:t></w:p><w:p><w:t")]);
        assert_eq!(ok(docx(cortado)), "hola\n");
    }
}

//! PDF con el lector de PdfCraft (Rust puro).

use std::sync::Arc;

use pdfcraft_render::text::TextFilter;
use pdfcraft_render::{PageRenderer, RenderConfig};

use crate::{ExtractError, TextBuf, hyphens};

/// Una página con menos letras que estas no «tiene texto»: a lo mucho un sello o un folio. Es el
/// umbral de IureOCR, que reconoce justo las páginas que no llegan.
const PAGE_MIN_CHARS: usize = 100;

pub(crate) fn text(bytes: Vec<u8>) -> Result<TextBuf, ExtractError> {
    let encrypted = contains(&bytes, b"/Encrypt");
    let mut pdf = PageRenderer::new(Arc::new(bytes), RenderConfig::default());
    let pages = pdf.page_count();
    if pages == 0 {
        return Err(if encrypted {
            ExtractError::Protected
        } else {
            ExtractError::Other("PDF dañado o sin páginas".into())
        });
    }
    let mut out = TextBuf::default();
    let mut failed = None;
    let (mut read, mut bare) = (0usize, 0usize);
    for page in 0..pages {
        match pdf.filtered_text(page, TextFilter::default()) {
            Ok(t) => {
                let t = t.plain_text();
                read += 1;
                bare += usize::from(t.chars().filter(|c| !c.is_whitespace()).count() < PAGE_MIN_CHARS);
                out.push(&t);
            }
            Err(e) => failed = Some(format!("página {}: {e}", page + 1)),
        }
        out.line();
        if out.full {
            break;
        }
    }
    out.s = hyphens::resolve(&out.s);
    out.scan = bare * 2 > read;
    match failed {
        // Unas páginas malas no quitan el texto de las demás.
        Some(e) if out.s.trim().is_empty() => Err(ExtractError::Other(e)),
        _ => Ok(out),
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basura_no_tumba() {
        for b in [&b""[..], b"%PDF-1.7", b"hola", b"%PDF-1.4\n/Encrypt trailer<<>>"] {
            assert!(text(b.to_vec()).is_err());
        }
    }
}

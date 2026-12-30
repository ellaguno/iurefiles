//! PDF con el lector de PdfCraft (Rust puro).

use std::sync::Arc;

use pdfcraft_render::text::TextFilter;
use pdfcraft_render::{PageRenderer, RenderConfig};

use crate::{ExtractError, TextBuf};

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
    for page in 0..pages {
        match pdf.filtered_text(page, TextFilter::default()) {
            Ok(t) => out.push(&join_hyphens(&t.plain_text())),
            Err(e) => failed = Some(format!("página {}: {e}", page + 1)),
        }
        out.line();
        if out.full {
            break;
        }
    }
    match failed {
        // Unas páginas malas no quitan el texto de las demás.
        Some(e) if out.s.trim().is_empty() => Err(ExtractError::Other(e)),
        _ => Ok(out),
    }
}

/// Une las palabras cortadas al final de una línea («arrenda-» + «miento»), que si no nadie
/// encontraría. Un compuesto cortado justo en su guion también se une: es mucho más raro.
fn join_hyphens(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("-\n") {
        let (before, after) = (rest.get(..i).unwrap_or_default(), rest.get(i + 2..).unwrap_or_default());
        out.push_str(before);
        let split = before.chars().next_back().is_some_and(char::is_lowercase)
            && after.chars().next().is_some_and(char::is_lowercase);
        if !split {
            out.push_str("-\n");
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_palabras_cortadas() {
        assert_eq!(
            join_hyphens("arrenda-\nmiento de 2020-\n2021 A-\nB fin-\n"),
            "arrendamiento de 2020-\n2021 A-\nB fin-\n"
        );
    }

    #[test]
    fn basura_no_tumba() {
        for b in [&b""[..], b"%PDF-1.7", b"hola", b"%PDF-1.4\n/Encrypt trailer<<>>"] {
            assert!(text(b.to_vec()).is_err());
        }
    }
}

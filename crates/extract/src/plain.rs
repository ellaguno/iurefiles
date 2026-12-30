//! Texto plano y HTML.

use encoding_rs::{UTF_8, WINDOWS_1252};

use crate::{ExtractError, TextBuf};

pub(crate) fn text(bytes: &[u8]) -> Result<TextBuf, ExtractError> {
    // UTF-16 tiene ceros y siempre trae su marca; lo demás con ceros no es texto.
    if encoding_rs::Encoding::for_bom(bytes).is_none() && bytes.iter().take(8192).any(|b| *b == 0) {
        return Err(ExtractError::Other("no es un archivo de texto".into()));
    }
    let mut out = TextBuf::default();
    out.push(&decode(bytes));
    Ok(out)
}

/// UTF-8 o UTF-16 con marca; si no es UTF-8 válido, Windows-1252, como los archivos viejos en español.
pub(crate) fn decode(bytes: &[u8]) -> String {
    if encoding_rs::Encoding::for_bom(bytes).is_some() {
        return UTF_8.decode(bytes).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        // Cortado a mitad de una letra por el tope de lectura.
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(bytes).into_owned(),
        Err(_) => WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// Texto visible de un HTML: sin marcas, `<script>` ni `<style>`.
pub(crate) fn html(src: &str) -> TextBuf {
    let mut out = TextBuf::default();
    let mut rest = src;
    while let Some(i) = rest.find('<') {
        out.push(&entities(rest.get(..i).unwrap_or_default()));
        rest = rest.get(i..).unwrap_or_default();
        if rest.starts_with("<!--") {
            rest = rest.find("-->").and_then(|e| rest.get(e + 3..)).unwrap_or_default();
            continue;
        }
        let Some(end) = rest.find('>') else { return out };
        let tag = rest.get(1..end).unwrap_or_default();
        rest = rest.get(end + 1..).unwrap_or_default();
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        match name.as_str() {
            "script" | "style" if !closing => rest = after_close(rest, &name),
            "b" | "i" | "em" | "strong" | "span" | "a" | "u" | "font" | "sub" | "sup" | "small" => {}
            _ => out.line(),
        }
    }
    out.push(&entities(rest));
    out
}

fn after_close<'a>(s: &'a str, name: &str) -> &'a str {
    let mut from = 0;
    while let Some(i) = s.get(from..).and_then(|t| t.find("</")) {
        let at = from + i + 2;
        let tail = s.get(at..).unwrap_or_default();
        if tail.get(..name.len()).is_some_and(|t| t.eq_ignore_ascii_case(name)) {
            return tail.find('>').and_then(|e| tail.get(e + 1..)).unwrap_or_default();
        }
        from = at;
    }
    ""
}

fn entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(rest.get(..i).unwrap_or_default());
        rest = rest.get(i + 1..).unwrap_or_default();
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(e, _)| e);
        match end.and_then(|e| Some((entity(rest.get(..e)?)?, e))) {
            Some((c, e)) => {
                out.push(c);
                rest = rest.get(e + 1..).unwrap_or_default();
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let code = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "aacute" => 'á',
        "eacute" => 'é',
        "iacute" => 'í',
        "oacute" => 'ó',
        "uacute" => 'ú',
        "uuml" => 'ü',
        "ntilde" => 'ñ',
        "Aacute" => 'Á',
        "Eacute" => 'É',
        "Iacute" => 'Í',
        "Oacute" => 'Ó',
        "Uacute" => 'Ú',
        "Ntilde" => 'Ñ',
        "iquest" => '¿',
        "iexcl" => '¡',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codificaciones() {
        assert_eq!(decode("año".as_bytes()), "año");
        assert_eq!(decode(b"a\xf1o"), "año");
        assert_eq!(decode(b"\xff\xfea\0\xf1\0o\0"), "año");
        assert!(text(b"PK\0\0").is_err());
    }

    #[test]
    fn html_visible() {
        let t = html(
            "<style>p{}</style><p>Se&ntilde;or <b>Ju</b>&aacute;rez</p><SCRIPT>var x='</p>'</SCRIPT><!-- no --><p>A &amp; B & C&#241;",
        );
        assert_eq!(t.s.split_whitespace().collect::<Vec<_>>(), ["Señor", "Juárez", "A", "&", "B", "&", "Cñ"]);
        for roto in ["<", "<p", "&", "<!--", "<script>", "&#xFFFFFFFF;", "<é>", "</"] {
            html(roto);
        }
    }
}

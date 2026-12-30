//! Palabras cortadas al final de un renglón.

use std::collections::HashSet;

const CUT: &str = "-\n";

/// Resuelve los guiones de fin de renglón. Uno puede partir una palabra («arrenda-miento») o ser
/// suyo («casas-habitación»), y lo dice el propio documento: si la palabra unida aparece en otra
/// parte, se une; si aparecen las dos mitades sueltas, el guion se queda; sin pistas, se une.
/// Es el mismo criterio que usa IureOCR.
pub(crate) fn resolve(s: &str) -> String {
    if !s.contains(CUT) {
        return s.to_string();
    }
    let words = words(s);
    let mut out = String::with_capacity(s.len());
    let mut parts = s.split(CUT);
    out.push_str(parts.next().unwrap_or_default());
    for right in parts {
        let (l, r) = (last_word(&out), first_word(right));
        if !out.ends_with(char::is_lowercase) || !right.starts_with(char::is_lowercase) {
            out.push_str(CUT);
        } else {
            let (l, r) = (l.to_lowercase(), r.to_lowercase());
            if !words.contains(&format!("{l}{r}")) && words.contains(&l) && words.contains(&r) {
                out.push('-');
            }
        }
        out.push_str(right);
    }
    out
}

/// Las palabras enteras del texto, sin las mitades que quedaron junto a un corte.
fn words(s: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    let mut parts = s.split(CUT).peekable();
    let mut first = true;
    while let Some(p) = parts.next() {
        let start = if first { 0 } else { first_word(p).len() };
        let end = if parts.peek().is_some() { p.len() - last_word(p).len() } else { p.len() };
        first = false;
        let whole = p.get(start..end).unwrap_or_default();
        set.extend(whole.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase));
    }
    set
}

fn first_word(s: &str) -> &str {
    s.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default()
}

fn last_word(s: &str) -> &str {
    s.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn une_o_conserva_segun_el_documento() {
        assert_eq!(
            resolve("arrenda-\nmiento de 2020-\n2021 A-\nB fin-\n"),
            "arrendamiento de 2020-\n2021 A-\nB fin-\n"
        );
        assert_eq!(
            resolve("casas-\nhabitación; dos casas y una habitación"),
            "casas-habitación; dos casas y una habitación"
        );
        assert_eq!(resolve("compra-\nventa: compra, venta y Compraventa"), "compraventa: compra, venta y Compraventa");
        // Las mitades de un corte no son pista de que existan por su cuenta.
        assert_eq!(resolve("transfor-\nmación, transfor-\nmación"), "transformación, transformación");
        assert_eq!(resolve("a-\nb-\nc"), "abc");
    }
}

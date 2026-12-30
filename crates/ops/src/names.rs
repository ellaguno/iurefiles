//! Nombres: cuáles valen y cómo se llama una segunda copia.

use std::path::{Path, PathBuf};

use crate::error::{BadName, Error, Result};
use crate::files::exists;

const MAX: usize = 255;

/// ¿Sirve de nombre en este sistema?
pub fn check(name: &str) -> std::result::Result<(), BadName> {
    check_for(name, cfg!(windows))
}

fn check_for(name: &str, windows: bool) -> std::result::Result<(), BadName> {
    if name.trim().is_empty() {
        return Err(BadName::Empty);
    }
    if name == "." || name == ".." {
        return Err(BadName::Reserved);
    }
    let bad = |c: char| c == '/' || c.is_control() || windows && r#"<>:"\|?*"#.contains(c);
    if let Some(c) = name.chars().find(|c| bad(*c)) {
        return Err(BadName::Sign(c));
    }
    if windows {
        if name.ends_with(['.', ' ']) {
            return Err(BadName::Ending);
        }
        let stem = name.split('.').next().unwrap_or(name).trim_end().to_uppercase();
        let numbered = |p: &str| {
            stem.strip_prefix(p).is_some_and(|n| matches!(n.chars().next(), Some('1'..='9')) && n.chars().count() == 1)
        };
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT") {
            return Err(BadName::Reserved);
        }
    }
    let len = if windows { name.encode_utf16().count() } else { name.len() };
    if len > MAX { Err(BadName::TooLong) } else { Ok(()) }
}

/// Dónde termina el nombre y empieza la extensión. `.config` no tiene; `a.tar.gz` tiene `.tar.gz`.
pub fn stem_len(name: &str) -> usize {
    match name.rfind('.') {
        Some(0) | None => name.len(),
        Some(dot) => {
            let stem = name.get(..dot).unwrap_or(name);
            if stem.to_lowercase().ends_with(".tar") && dot > 4 { dot - 4 } else { dot }
        }
    }
}

/// Un nombre que no esté tomado en `dir`: `nota.txt`, `nota (2).txt`, `nota (3).txt`…
pub fn free(dir: &Path, name: &str, is_dir: bool) -> Result<PathBuf> {
    let first = dir.join(name);
    if !exists(&first)? {
        return Ok(first);
    }
    let (stem, ext) = name.split_at(if is_dir { name.len() } else { stem_len(name) });
    let (stem, from) = numbered(stem);
    for n in from..from.saturating_add(10_000) {
        let tail = format!(" ({n}){ext}");
        let mut end = stem.len().min(MAX.saturating_sub(tail.len()));
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        let p = dir.join(format!("{}{tail}", stem.get(..end).unwrap_or(stem)));
        if !exists(&p)? {
            return Ok(p);
        }
    }
    Err(Error::Exists)
}

/// `nota (2)` → `nota` y 3.
fn numbered(stem: &str) -> (&str, u32) {
    let n = stem.strip_suffix(')').and_then(|s| s.rsplit_once(" (")).and_then(|(s, n)| Some((s, n.parse().ok()?)));
    match n {
        Some((s, n @ 1..=99_999)) if !s.is_empty() => (s, n + 1),
        _ => (stem, 2),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn validos() {
        for n in ["a", "ñandú.txt", ".oculto", "a.b.c"] {
            assert_eq!(check_for(n, true), Ok(()), "{n}");
        }
        assert_eq!(check_for("a:b?", false), Ok(()));
        assert_eq!(check_for("  ", false), Err(BadName::Empty));
        assert_eq!(check_for("..", false), Err(BadName::Reserved));
        assert_eq!(check_for("a/b", false), Err(BadName::Sign('/')));
        assert_eq!(check_for("a\nb", false), Err(BadName::Sign('\n')));
        assert_eq!(check_for("a:b", true), Err(BadName::Sign(':')));
        assert_eq!(check_for("nota.", true), Err(BadName::Ending));
        assert_eq!(check_for("con.txt", true), Err(BadName::Reserved));
        assert_eq!(check_for("LPT1", true), Err(BadName::Reserved));
        assert_eq!(check_for("COM10", true), Ok(()));
        assert_eq!(check_for(&"ñ".repeat(128), false), Err(BadName::TooLong));
    }

    #[test]
    fn libres() {
        let d = tempfile::tempdir().unwrap();
        let mk = |n: &str| std::fs::write(d.path().join(n), "").unwrap();
        let get = |n: &str, dir| free(d.path(), n, dir).unwrap().file_name().unwrap().to_str().unwrap().to_string();
        assert_eq!(get("nota.txt", false), "nota.txt");
        mk("nota.txt");
        assert_eq!(get("nota.txt", false), "nota (2).txt");
        mk("nota (2).txt");
        assert_eq!(get("nota.txt", false), "nota (3).txt");
        assert_eq!(get("nota (2).txt", false), "nota (3).txt");
        mk("a.tar.gz");
        assert_eq!(get("a.tar.gz", false), "a (2).tar.gz");
        mk("v1.2");
        assert_eq!(get("v1.2", true), "v1.2 (2)");
        mk(".perfil");
        assert_eq!(get(".perfil", false), ".perfil (2)");
        let long = format!("{}.txt", "ñ".repeat(125));
        mk(&long);
        assert!(get(&long, false).ends_with(" (2).txt"));
        assert!(get(&long, false).len() <= MAX);
    }
}

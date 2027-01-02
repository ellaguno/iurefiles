//! Preferencias del índice. Se guardan dentro de él, cifradas: los nombres de las carpetas también
//! dicen cosas.

use std::path::{Path, PathBuf};

use iurefiles_store::Store;
use serde::{Deserialize, Serialize};

const KEY: &str = "config";

/// Lo que puede consultar un asistente de IA. Apagado mientras el usuario no diga otra cosa.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Assistants {
    pub on: bool,
    /// Carpetas del índice que puede ver, de una en una. Una carpeta nueva entra apagada.
    pub folders: Vec<PathBuf>,
}

impl Assistants {
    /// Lo que de verdad se le deja ver.
    pub fn allowed(&self) -> Vec<String> {
        let all = self.folders.iter().filter(|_| self.on);
        all.map(|f| f.to_string_lossy().into_owned()).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub sources: Vec<PathBuf>,
    /// Exclusiones, con la sintaxis de `.gitignore`.
    pub exclude: Vec<String>,
    pub paused: bool,
    /// No leer contenido con batería.
    pub spare_battery: bool,
    pub assistants: Assistants,
    /// Que IureDesk muestre, junto a un correo, los archivos ligados a esa persona.
    pub desk: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            exclude: Vec::new(),
            paused: false,
            spare_battery: true,
            assistants: Assistants::default(),
            desk: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SourceError {
    NotAFolder,
    /// Ya está, o está dentro de esta otra.
    Inside(PathBuf),
    /// Es la carpeta del propio índice.
    OwnIndex,
}

impl Config {
    pub fn load(store: &Store) -> Self {
        store.meta(KEY).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// Un permiso es de una carpeta del índice: se va con ella.
    pub(crate) fn tidy(&mut self) {
        let sources = &self.sources;
        self.assistants.folders.retain(|f| sources.contains(f));
    }

    pub fn save(&self, store: &Store) -> iurefiles_store::Result<()> {
        store.set_meta(KEY, &serde_json::to_string(self)?)
    }

    /// Agrega una carpeta. Si contiene a otras que ya estaban, ocupa su lugar.
    pub fn add(&mut self, dir: &Path, own: &Path) -> Result<PathBuf, SourceError> {
        let dir = clean(std::fs::canonicalize(dir).map_err(|_| SourceError::NotAFolder)?);
        if !dir.is_dir() {
            return Err(SourceError::NotAFolder);
        }
        if dir.starts_with(own) {
            return Err(SourceError::OwnIndex);
        }
        if let Some(s) = self.sources.iter().find(|s| dir.starts_with(s)) {
            return Err(SourceError::Inside(s.clone()));
        }
        self.sources.retain(|s| !s.starts_with(&dir));
        self.sources.push(dir.clone());
        Ok(dir)
    }
}

/// En Windows, `canonicalize` antepone `\\?\`, que otros programas no entienden.
pub fn clean(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(s) = p.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && s.get(1..2) == Some(":")
    {
        return PathBuf::from(s);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carpetas_anidadas() {
        let d = tempfile::tempdir().unwrap();
        let root = clean(std::fs::canonicalize(d.path()).unwrap());
        for s in ["a/b", "c", "indice"] {
            std::fs::create_dir_all(root.join(s)).unwrap();
        }
        let own = root.join("indice");
        let mut c = Config::default();
        assert_eq!(c.add(&root.join("a/b"), &own), Ok(root.join("a/b")));
        assert_eq!(c.add(&root.join("a/b"), &own), Err(SourceError::Inside(root.join("a/b"))));
        assert_eq!(c.add(&root.join("a"), &own), Ok(root.join("a")));
        assert_eq!(c.sources, [root.join("a")]);
        assert_eq!(c.add(&root.join("a/b"), &own), Err(SourceError::Inside(root.join("a"))));
        assert_eq!(c.add(&own, &own), Err(SourceError::OwnIndex));
        assert_eq!(c.add(&root.join("nada"), &own), Err(SourceError::NotAFolder));
    }
}

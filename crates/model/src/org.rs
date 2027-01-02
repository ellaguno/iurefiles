//! Lo que el usuario dice de sus archivos: etiquetas, clientes, proyectos y contactos. A diferencia
//! del índice, esto no se puede rehacer.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelKind {
    #[default]
    Etiqueta,
    Cliente,
    Proyecto,
    Contacto,
}

impl LabelKind {
    pub const ALL: [LabelKind; 4] = [LabelKind::Cliente, LabelKind::Proyecto, LabelKind::Contacto, LabelKind::Etiqueta];

    /// Nombre que se guarda y se escribe en las búsquedas.
    pub fn id(self) -> &'static str {
        match self {
            LabelKind::Etiqueta => "etiqueta",
            LabelKind::Cliente => "cliente",
            LabelKind::Proyecto => "proyecto",
            LabelKind::Contacto => "contacto",
        }
    }

    /// Un proyecto o un contacto puede ser de un cliente.
    pub fn has_client(self) -> bool {
        matches!(self, LabelKind::Proyecto | LabelKind::Contacto)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Label {
    /// Cero: todavía no se guarda.
    pub id: u64,
    pub kind: LabelKind,
    pub name: String,
    /// Otras formas de llamarle, que también lo encuentran.
    pub aliases: Vec<String>,
    /// RFC, correo, número de expediente: lo que, si aparece en un archivo, dice que es suyo.
    pub keys: Vec<String>,
    /// El cliente al que pertenece.
    pub client: Option<u64>,
    pub color: u8,
    /// De qué catálogo viene, si no se creó aquí.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<Remote>,
}

/// Un cliente, proyecto o contacto como lo dio Iurefficient la última vez. Lo que el usuario cambie
/// aquí se nota al compararlo con esto, y se respeta.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remote {
    /// `host[:puerto]`.
    pub instance: String,
    pub kind: LabelKind,
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub keys: Vec<String>,
    /// El `id` de su cliente en la misma instancia.
    pub client: Option<String>,
    /// Ya estaba aquí antes de venir en el catálogo: es del usuario.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

impl Remote {
    pub fn is(&self, o: &Remote) -> bool {
        (&self.instance, self.kind, &self.id) == (&o.instance, o.kind, &o.id)
    }
}

/// Lo que distingue a un archivo aunque cambie de nombre, según el sistema de archivos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileId {
    pub dev: u64,
    pub ino: u64,
    /// Cuándo se creó, en nanosegundos desde 1970. Los números se reciclan al borrar; con la fecha no
    /// hay confusión.
    pub born: Option<i64>,
}

/// Dónde está un archivo ligado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// En el índice, con este número.
    Here(u64),
    /// Sigue en el disco, o seguía, pero ya no en una carpeta del índice.
    Outside,
    /// Desapareció. `maybe` son los que podrían ser él. Los que entraron al índice desde `mark`
    /// llegaron después de que se perdió.
    Lost { mark: u64, maybe: Vec<String> },
    /// El usuario lo envió a la papelera desde aquí.
    Trashed,
}

/// Un archivo con vínculos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Linked {
    pub id: u64,
    pub path: String,
    pub size: u64,
    pub mtime: i64,
    pub node: Option<FileId>,
    /// SHA-256 del contenido. `None`: falta calcularla; vacía: no se puede.
    pub print: Option<String>,
    pub place: Place,
    pub labels: BTreeSet<u64>,
    /// Lo que el usuario dijo que no es: no se le vuelve a sugerir.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub refused: BTreeSet<u64>,
    /// De `labels`, las que puso una regla de su carpeta y no el usuario.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub ruled: BTreeSet<u64>,
}

impl Linked {
    pub fn is_lost(&self) -> bool {
        matches!(self.place, Place::Lost { .. }) && !self.labels.is_empty() && !self.only_ruled()
    }

    /// El usuario no ha dicho nada de él en particular.
    pub fn only_ruled(&self) -> bool {
        self.labels == self.ruled
    }

    /// Su número en el índice, si está.
    pub fn here(&self) -> Option<u64> {
        match self.place {
            Place::Here(id) => Some(id),
            _ => None,
        }
    }
}

/// Todo lo de una carpeta, y de las que tiene dentro, es de alguien.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub id: u64,
    pub folder: String,
    pub label: u64,
}

/// Una búsqueda guardada.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub id: u64,
    pub name: String,
    pub text: String,
    pub kind: Option<crate::Kind>,
    pub under: Option<String>,
    pub label: Option<u64>,
}

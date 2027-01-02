//! Lo que IureDesk pregunta para enseñar, junto a un correo, los archivos de quien lo mandó.
//!
//! Tiene su propio permiso, aparte del de los asistentes, y `iurefiles --mcp` no llega hasta aquí: un
//! asistente nunca recibe rutas.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use iurefiles_model::{Label, LabelKind};
use iurefiles_store::Store;
use iurefiles_store::org::{State, fold};
use serde_json::{Value, json};

use crate::tools::Failure;

const MAX_ASKED: usize = 20;
const MAX_TEXT: usize = 300;
const MAX_GROUPS: usize = 4;
const MAX_FILES: usize = 12;

/// Qué enseñar en la ventana, cuando lo piden desde IureDesk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// Los archivos de este cliente, proyecto o contacto.
    Label(u64),
    /// Donde se enciende el permiso.
    Permission,
}

/// El paso de IureDesk.
#[derive(Clone)]
pub struct Desk {
    pub on: Arc<dyn Fn() -> bool + Send + Sync>,
    pub show: Arc<dyn Fn(Show) + Send + Sync>,
}

impl Desk {
    /// Sin permiso y sin ventana.
    pub fn off() -> Self {
        Self { on: Arc::new(|| false), show: Arc::new(|_| {}) }
    }
}

pub(crate) fn answer(store: &Store, desk: &Desk, op: &str, args: &Value) -> Result<Value, Failure> {
    let on = (desk.on)();
    match op {
        "permiso" => (desk.show)(Show::Permission),
        _ if !on => return Ok(json!({"apagado": true})),
        "archivos" => return files(store, args),
        "mostrar" => {
            let id = args.get("id").and_then(Value::as_u64).filter(|id| store.org().now().labels.contains_key(id));
            let gone = || Failure::Tool("Ese vínculo ya no existe. / That link is gone.".into());
            (desk.show)(Show::Label(id.ok_or_else(gone)?));
        }
        _ => return Err(Failure::Params(format!("unknown op: {op}"))),
    }
    Ok(json!({}))
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str().map(str::trim).filter(|t| !t.is_empty() && t.len() <= MAX_TEXT)
}

fn list<'a>(args: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    args.get(key).and_then(Value::as_array).into_iter().flatten().take(MAX_ASKED)
}

/// Lo que se reconoce de la pregunta. Un correo tiene que estar completo entre los datos de alguien:
/// el nombre de un remitente no se usa, porque cualquiera puede ponerse el de otro.
fn known(org: &State, args: &Value) -> BTreeSet<u64> {
    let mails: Vec<&str> = list(args, "correos").filter_map(Value::as_str).map(str::trim).collect();
    let by_mail = org.labels.values().filter(|l| {
        l.kind != LabelKind::Etiqueta
            && l.keys.iter().any(|k| k.contains('@') && mails.iter().any(|m| m.eq_ignore_ascii_case(k.trim())))
    });
    let mut out: BTreeSet<u64> = by_mail.map(|l| l.id).collect();
    for r in list(args, "fichas") {
        let kind = match text(r, "tipo") {
            Some("cliente") => LabelKind::Cliente,
            Some("proyecto") => LabelKind::Proyecto,
            _ => continue,
        };
        let (host, id) = (text(r, "instancia"), text(r, "id"));
        let same = |l: &&Label| {
            let remote = l.remote.as_ref().filter(|x| x.kind == kind);
            remote
                .is_some_and(|x| Some(x.id.as_str()) == id && host.is_some_and(|h| h.eq_ignore_ascii_case(&x.instance)))
        };
        let mine = org.labels.values().filter(|l| l.kind == kind);
        if let Some(l) = mine.clone().find(same) {
            out.insert(l.id);
        } else if let Some(name) = text(r, "nombre").map(fold).filter(|n| !n.is_empty()) {
            // Sin catálogo encendido, el cliente se creó a mano.
            let named = |l: &&Label| l.remote.is_none() && fold(&l.name) == name;
            out.extend(mine.filter(named).map(|l| l.id));
        }
    }
    out
}

fn files(store: &Store, args: &Value) -> Result<Value, Failure> {
    let org = store.org().now();
    let mut found = known(&org, args);
    // Lo de un contacto se ve junto con lo de su cliente.
    let clients: Vec<(u64, u64)> = found.iter().filter_map(|l| Some((*l, org.labels.get(l)?.client?))).collect();
    for (l, client) in clients {
        found.insert(client);
        if org.labels.get(&l).is_some_and(|l| l.kind == LabelKind::Contacto) {
            found.remove(&l);
        }
    }
    let mut labels: Vec<&Label> = found.iter().filter_map(|l| org.labels.get(l)).collect();
    // Lo más preciso primero.
    labels.sort_by_key(|l| (l.kind != LabelKind::Proyecto, l.kind != LabelKind::Cliente, fold(&l.name)));
    let mut seen: BTreeSet<u64> = BTreeSet::new();
    let mut groups = Vec::new();
    for l in labels {
        let all = org.newest_of(l.id);
        let ids: Vec<u64> = all.iter().copied().filter(|id| !seen.contains(id)).take(MAX_FILES).collect();
        if ids.is_empty() {
            continue;
        }
        let mut rows = Vec::with_capacity(ids.len());
        for (path, rec) in store.records(&ids)? {
            let p = Path::new(&path);
            let name = |p: Option<&std::ffi::OsStr>| p.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            rows.push(json!({
                "ruta": path,
                "nombre": name(p.file_name()),
                "carpeta": name(p.parent().and_then(Path::file_name)),
                "tipo": rec.kind.id(),
                "modificado": rec.mtime,
                "bytes": rec.size,
            }));
        }
        seen.extend(ids);
        groups.push(json!({
            "id": l.id, "tipo": l.kind.id(), "nombre": l.name, "total": all.len(), "archivos": rows,
        }));
        if groups.len() == MAX_GROUPS {
            break;
        }
    }
    Ok(json!({"grupos": groups}))
}

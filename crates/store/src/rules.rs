//! Reglas por carpeta: «todo lo de `Clientes/Acme` es de Acme».
//!
//! Una regla pone vínculos y recuerda cuáles puso. Lo que el usuario dijo de un archivo manda: la regla
//! no lo contradice ni vuelve a poner lo que quitó.

use super::*;

/// Lo que una regla le cambiaría a un archivo.
#[derive(Default, Debug, PartialEq)]
struct Change {
    add: Vec<u64>,
    remove: Vec<u64>,
}

/// Solo cabe uno por archivo: gana el de la carpeta más cercana.
fn is_single(k: LabelKind) -> bool {
    matches!(k, LabelKind::Cliente | LabelKind::Proyecto)
}

impl State {
    /// Crea una regla, o devuelve la que ya dice lo mismo. Cero si la etiqueta no existe.
    pub fn put_rule(&mut self, folder: &str, label: u64) -> u64 {
        if !self.labels.contains_key(&label) {
            return 0;
        }
        if let Some(r) = self.rules.values().find(|r| r.label == label && r.folder == folder) {
            return r.id;
        }
        // Una carpeta es de un solo cliente, y de un solo proyecto: la regla nueva ocupa el lugar.
        let kind = self.labels.get(&label).map(|l| l.kind);
        let same = |r: &&Rule| r.folder == folder && self.labels.get(&r.label).map(|l| l.kind) == kind;
        let old: Vec<u64> = self.rules.values().filter(same).map(|r| r.id).collect();
        if kind.is_some_and(is_single) {
            old.into_iter().for_each(|id| self.remove_rule(id, true));
        }
        // Lo que antes se dijo que no, de esta carpeta, queda contestado de nuevo.
        let under = |f: &&Linked| f.refused.contains(&label) && Path::new(&f.path).starts_with(folder);
        let no: Vec<u64> = self.files.values().filter(under).map(|f| f.id).collect();
        for f in no {
            self.edit(f, |f| {
                f.refused.remove(&label);
            });
        }
        let id = self.new_id();
        self.dirty.insert(Dirty::Rule(id));
        self.rules.insert(id, Rule { id, folder: folder.into(), label });
        id
    }

    /// Quita una regla y, con `links`, también los vínculos que puso en su carpeta.
    pub fn remove_rule(&mut self, id: u64, links: bool) {
        let Some(r) = self.rules.remove(&id) else { return };
        self.dirty.insert(Dirty::Rule(id));
        let under = |f: &&Linked| f.ruled.contains(&r.label) && Path::new(&f.path).starts_with(&r.folder);
        let with: Vec<(u64, String)> = self.files.values().filter(under).map(|f| (f.id, f.path.clone())).collect();
        for (f, path) in with {
            // Otra regla puede decir lo mismo.
            if self.wanted(&path).contains(&r.label) {
                continue;
            }
            self.edit(f, |f| {
                f.ruled.remove(&r.label);
                if links {
                    f.labels.remove(&r.label);
                }
            });
        }
    }

    /// La carpeta de una regla cambió de nombre o de lugar.
    pub fn move_rule(&mut self, id: u64, folder: &str) {
        if let Some(r) = self.rules.get_mut(&id).filter(|r| r.folder != folder) {
            r.folder = folder.into();
            self.dirty.insert(Dirty::Rule(id));
        }
    }

    /// Las de una carpeta, sin las de sus superiores.
    pub fn rules_at(&self, folder: &str) -> impl Iterator<Item = &Rule> {
        self.rules.values().filter(move |r| r.folder == folder)
    }

    /// El cliente del que habla una etiqueta: ella misma, o el suyo.
    fn client_of(&self, label: u64) -> Option<u64> {
        let l = self.labels.get(&label)?;
        if l.kind == LabelKind::Cliente { Some(l.id) } else { l.client }
    }

    /// Lo que dicen las reglas de un archivo por el lugar donde está.
    fn wanted(&self, path: &str) -> Vec<u64> {
        let mut out: Vec<&Label> = Vec::new();
        for dir in Path::new(path).ancestors().skip(1) {
            let here: Vec<&Label> = self
                .rules
                .values()
                .filter(|r| dir.as_os_str() == r.folder.as_str())
                .filter_map(|r| self.labels.get(&r.label))
                .collect();
            for l in here {
                if !out.iter().any(|o| o.id == l.id || is_single(l.kind) && o.kind == l.kind) {
                    out.push(l);
                }
            }
        }
        // Un proyecto ya dice de qué cliente es.
        if out.iter().any(|l| l.client.is_some()) {
            out.retain(|l| l.kind != LabelKind::Cliente);
        }
        out.iter().map(|l| l.id).collect()
    }

    fn change_for(&self, path: &str) -> Change {
        let wanted = self.wanted(path);
        if wanted.is_empty() {
            // Salir de la carpeta no quita nada: el vínculo sigue al archivo.
            return Change::default();
        }
        let none = BTreeSet::new();
        let (labels, refused, ruled) =
            self.at_path(path).map_or((&none, &none, &none), |f| (&f.labels, &f.refused, &f.ruled));
        let kind = |l: &u64| self.labels.get(l).map(|l| l.kind);
        let clients: BTreeSet<u64> = wanted.iter().filter_map(|l| self.client_of(*l)).collect();
        let project = wanted.iter().any(|l| kind(l) == Some(LabelKind::Proyecto));
        // Lo que puso una regla cuando estaba en la carpeta de otro.
        let remove: Vec<u64> = ruled
            .iter()
            .copied()
            .filter(|l| !wanted.contains(l))
            .filter(|l| {
                let other = self.client_of(*l).is_some_and(|c| !clients.is_empty() && !clients.contains(&c));
                // Su proyecto ya lo dice.
                let other = other || !clients.is_empty() && kind(l) == Some(LabelKind::Cliente);
                other || project && kind(l) == Some(LabelKind::Proyecto)
            })
            .collect();
        let stays = |l: &&u64| !remove.contains(l);
        let has_client = labels.iter().filter(stays).any(|l| self.client_of(*l).is_some());
        let own_client = labels.difference(ruled).find_map(|l| self.client_of(*l));
        let has_project = labels.iter().filter(stays).any(|l| kind(l) == Some(LabelKind::Proyecto));
        let add = wanted.into_iter().filter(|l| {
            let client = self.client_of(*l);
            let no = refused.contains(l) || client.is_some_and(|c| refused.contains(&c));
            let taken = match kind(l) {
                Some(LabelKind::Cliente) => has_client,
                Some(LabelKind::Proyecto) => has_project,
                _ => false,
            };
            let against = own_client.is_some_and(|o| client.is_some_and(|c| c != o));
            !labels.contains(l) && !no && !taken && !against
        });
        Change { add: add.collect(), remove }
    }

    /// ¿Le falta algo a este archivo según las reglas?
    pub fn needs_rules(&self, path: &str) -> bool {
        !self.rules.is_empty() && self.change_for(path) != Change::default()
    }

    /// Aplica las reglas a un archivo. `true` si cambió algo.
    pub fn apply_rules(&mut self, t: &Target) -> bool {
        let c = self.change_for(&t.path);
        if c == Change::default() {
            return false;
        }
        match self.by_path.get(&t.path).copied() {
            Some(f) => self.edit(f, |f| {
                f.labels.retain(|l| !c.remove.contains(l));
                f.labels.extend(&c.add);
                f.ruled.extend(&c.add);
            }),
            None => {
                let labels: BTreeSet<u64> = c.add.into_iter().collect();
                self.add_file(Linked { labels: labels.clone(), ruled: labels, ..t.linked() });
            }
        }
        true
    }

    /// Olvida los que ya no están y solo tenían lo que les puso una regla: nadie los va a echar de menos.
    pub fn forget_ruled(&mut self) {
        let gone = |f: &&Linked| {
            matches!(f.place, Place::Lost { .. } | Place::Trashed) && f.only_ruled() && f.refused.is_empty()
        };
        let gone: Vec<u64> = self.files.values().filter(gone).map(|f| f.id).collect();
        for id in gone {
            self.edit(id, |f| f.labels.clear());
        }
    }
}

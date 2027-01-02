//! Mezcla el catálogo de una instancia de Iurefficient con lo que ya hay.

use tantivy::tokenizer::TextAnalyzer;

use super::*;

/// Lo que cambió al poner al día un catálogo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Synced {
    pub added: usize,
    pub removed: usize,
}

impl State {
    /// Deja lo de `instance` como dice su catálogo. Lo que el usuario cambió aquí se queda como lo
    /// dejó. Lo que ya no viene, de los tipos en `whole` (los que llegaron completos), se quita si
    /// nadie lo usa.
    pub fn sync(&mut self, instance: &str, all: Vec<Remote>, whole: &[LabelKind]) -> Synced {
        let (mut an, mut out) = (analyzer(), Synced::default());
        let mut all: Vec<Remote> = all.into_iter().filter_map(|r| clean(r, instance)).collect();
        let skip: HashSet<(LabelKind, &str)> =
            self.skipped.values().filter(|r| r.instance == instance).map(|r| (r.kind, r.id.as_str())).collect();
        all.retain(|r| !skip.contains(&(r.kind, r.id.as_str())));
        // Los clientes primero: los demás los mencionan.
        all.sort_by(|a, b| {
            (a.kind != LabelKind::Cliente, a.kind, &a.id).cmp(&(b.kind != LabelKind::Cliente, b.kind, &b.id))
        });
        all.dedup_by(|a, b| a.is(b));
        // Dos asuntos con el mismo título se distinguen por su número.
        let mut times: HashMap<(LabelKind, String), usize> = HashMap::new();
        for r in &all {
            *times.entry((r.kind, query::fold(&r.name, &mut an))).or_default() += 1;
        }
        for r in &mut all {
            if times.get(&(r.kind, query::fold(&r.name, &mut an))).is_some_and(|n| *n > 1) {
                r.name = format!("{} ({})", r.name, r.keys.first().unwrap_or(&r.id));
            }
        }

        let mut mine: HashMap<(LabelKind, String), u64> = HashMap::new();
        let mut named: HashMap<(LabelKind, String), u64> = HashMap::new();
        for l in self.labels.values() {
            if let Some(r) = l.remote.as_ref().filter(|r| r.instance == instance) {
                mine.insert((r.kind, r.id.clone()), l.id);
            }
            named.insert((l.kind, query::fold(&l.name, &mut an)), l.id);
        }
        let local = self.local(&mut an);
        let mut came: HashSet<u64> = HashSet::new();
        for mut r in all {
            let free = |id: &&u64| self.labels.get(id).is_some_and(|l| l.remote.is_none());
            let own = || {
                let all = std::iter::once(&r.name).chain(&r.aliases).chain(&r.keys);
                all.map(|t| (r.kind, query::fold(t, &mut an))).find_map(|k| local.get(&k).filter(free).copied())
            };
            let known = mine.get(&(r.kind, r.id.clone())).copied().or_else(own);
            let client = r.client.as_ref().and_then(|c| mine.get(&(LabelKind::Cliente, c.clone())).copied());
            let free = |name: &str, me: u64, an: &mut _| {
                named.get(&(r.kind, query::fold(name, an))).is_none_or(|id| *id == me)
            };
            let old = known.and_then(|id| self.labels.get(&id)).cloned();
            let mut l = old.clone().unwrap_or_else(|| Label { kind: r.kind, ..Label::default() });
            let was = l.remote.take().unwrap_or_default();
            let own = was.own || old.is_some() && was.id.is_empty();
            if own {
                // El usuario le dice de otra forma; la del catálogo también cuenta.
                r.aliases.insert(0, r.name.clone());
            }
            if old.is_none() {
                l.id = self.new_id();
                l.color = (l.id % 10) as u8;
                out.added += 1;
            }
            let rename = old.is_none() || l.name == was.name && r.name != was.name;
            if rename {
                // De otra instancia, o de otro tipo de registro, con el mismo nombre.
                let tries =
                    [r.name.clone(), format!("{} ({instance})", r.name), format!("{} ({instance} {})", r.name, r.id)];
                l.name = tries.iter().find(|n| free(n, l.id, &mut an)).unwrap_or(&tries[2]).clone();
            }
            merge(&mut l.aliases, &was.aliases, &r.aliases);
            l.aliases.retain(|a| *a != l.name);
            merge(&mut l.keys, &was.keys, &r.keys);
            if l.kind.has_client() && (l.client.is_none() || was.client != r.client) && client.is_some() {
                l.client = client;
            }
            // Con el nombre que de verdad se le puso: así se sabe si el usuario lo cambió.
            let name = if rename { l.name.clone() } else { r.name.clone() };
            named.insert((l.kind, query::fold(&l.name, &mut an)), l.id);
            mine.insert((r.kind, r.id.clone()), l.id);
            came.insert(l.id);
            l.remote = Some(Remote { name, own, ..r });
            if old.as_ref() != Some(&l) {
                self.dirty.insert(Dirty::Label(l.id));
                self.labels.insert(l.id, l);
            }
        }
        out.removed = self.prune(instance, whole, &came);
        out
    }

    /// Los creados aquí, por su nombre, como también se les conoce y sus datos. Sin lo que sea de dos.
    fn local(&self, an: &mut TextAnalyzer) -> HashMap<(LabelKind, String), u64> {
        let (mut out, mut twice) = (HashMap::new(), HashSet::new());
        for l in self.labels.values().filter(|l| l.remote.is_none()) {
            for t in std::iter::once(&l.name).chain(&l.aliases).chain(&l.keys) {
                let k = (l.kind, query::fold(t, an));
                if out.insert(k.clone(), l.id).is_some_and(|o| o != l.id) {
                    twice.insert(k);
                }
            }
        }
        out.retain(|k, _| !twice.contains(k) && !k.1.is_empty());
        out
    }

    /// Olvida el catálogo de una instancia. Lo que ya tiene archivos, o algo que puso el usuario, se
    /// queda.
    pub fn forget(&mut self, instance: &str) -> usize {
        let gone: Vec<u64> = self.skipped.iter().filter(|(_, r)| r.instance == instance).map(|(id, _)| *id).collect();
        for id in gone {
            self.skipped.remove(&id);
            self.dirty.insert(Dirty::Skipped(id));
        }
        self.prune(instance, &LabelKind::ALL, &HashSet::new())
    }

    fn prune(&mut self, instance: &str, whole: &[LabelKind], came: &HashSet<u64>) -> usize {
        let mut used: HashSet<u64> =
            self.files.values().flat_map(|f| f.labels.iter().chain(&f.refused)).copied().collect();
        used.extend(self.saved.values().filter_map(|s| s.label));
        used.extend(self.rules.values().map(|r| r.label));
        let as_it_came = |l: &Label| {
            l.remote.as_ref().is_some_and(|r| {
                r.instance == instance
                    && !r.own
                    && whole.contains(&r.kind)
                    && (&l.name, &l.aliases, &l.keys, l.kind) == (&r.name, &r.aliases, &r.keys, r.kind)
            })
        };
        let mut gone: HashSet<u64> = self
            .labels
            .values()
            .filter(|l| !came.contains(&l.id) && !used.contains(&l.id) && as_it_came(l))
            .map(|l| l.id)
            .collect();
        // El cliente de algo que se queda, también.
        for l in self.labels.values().filter(|l| !gone.contains(&l.id)).filter_map(|l| l.client).collect::<Vec<_>>() {
            gone.remove(&l);
        }
        gone.iter().for_each(|id| {
            self.labels.remove(id);
            self.dirty.insert(Dirty::Label(*id));
        });
        gone.len()
    }
}

/// Lo que llega de fuera, con topes y en una sola línea. `None` si no sirve.
fn clean(r: Remote, instance: &str) -> Option<Remote> {
    let line = |t: &str| {
        let t: String = t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        // Las marcas de dirección disfrazan un nombre.
        let hidden = |c: &char| !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
        t.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(hidden).take(MAX_NAME).collect::<String>()
    };
    let lines = |v: &[String]| {
        let mut out: Vec<String> = Vec::new();
        for t in v.iter().map(|t| line(t)).filter(|t| !t.is_empty()).take(MAX_LIST) {
            if !out.contains(&t) {
                out.push(t);
            }
        }
        out
    };
    let name = line(&r.name);
    let fits = !name.is_empty() && !r.id.is_empty() && r.id.len() <= MAX_NAME;
    let (aliases, keys) = (lines(&r.aliases), lines(&r.keys));
    fits.then(|| Remote { instance: instance.into(), name, aliases, keys, ..r })
}

const MAX_NAME: usize = 200;
const MAX_LIST: usize = 20;

/// Lleva a `mine` lo que cambió de `was` a `new`.
fn merge(mine: &mut Vec<String>, was: &[String], new: &[String]) {
    mine.retain(|k| !was.contains(k) || new.contains(k));
    for k in new.iter().filter(|k| !was.contains(k)) {
        if !mine.iter().any(|m| m.eq_ignore_ascii_case(k)) {
            mine.push(k.clone());
        }
    }
}

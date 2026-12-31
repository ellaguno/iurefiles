//! Un plan de IureProject (`.iurp`): un ZIP con el proyecto en JSON. Los de MS Project los convierte
//! antes IureProject, si está instalado.

use std::fs::File;
use std::io::{BufReader, Read};

use serde::Deserialize;

use super::{Found, Res, Task};

const MAX_JSON: u64 = 256 * 1024 * 1024;
const MAX_TASKS: usize = 3_000;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Project {
    name: String,
    tasks: Vec<Item>,
    resources: Vec<serde::de::IgnoredAny>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Item {
    name: String,
    outline_level: u8,
    start: Option<String>,
    finish: Option<String>,
    percent_complete: f64,
    critical: bool,
    milestone: bool,
}

pub fn read(mut r: BufReader<File>, out: &mut Found) -> Res<()> {
    // Con contraseña deja de ser un ZIP.
    if super::take::<2>(&mut r)? != *b"PK" {
        out.card.fact("protegido", "nombres");
        return Ok(());
    }
    let mut z = zip::ZipArchive::new(r)?;
    let p: Project = serde_json::from_reader(BufReader::new(z.by_name("project.json")?.take(MAX_JSON)))?;
    let c = &mut out.card;
    c.fact("nombre", p.name);
    let start = p.tasks.iter().filter_map(|t| t.start.as_deref()).min().unwrap_or_default();
    let finish = p.tasks.iter().filter_map(|t| t.finish.as_deref()).max().unwrap_or_default();
    c.fact("comienzo", start.get(..10).unwrap_or_default());
    c.fact("fin", finish.get(..10).unwrap_or_default());
    c.fact("tareas", p.tasks.len().to_string());
    c.fact("recursos", p.resources.len().to_string());
    out.cut = p.tasks.len() > MAX_TASKS;
    let next: Vec<u8> = p.tasks.iter().skip(1).map(|t| t.outline_level).collect();
    c.tasks = p
        .tasks
        .into_iter()
        .take(MAX_TASKS)
        .enumerate()
        .map(|(i, t)| Task {
            summary: next.get(i).is_some_and(|n| *n > t.outline_level),
            name: t.name.chars().take(300).collect(),
            level: t.outline_level.clamp(1, 20) - 1,
            start: t.start.as_deref().and_then(seconds).unwrap_or(0),
            finish: t.finish.as_deref().and_then(seconds).unwrap_or(0),
            done: t.percent_complete.clamp(0.0, 100.0) as u8,
            critical: t.critical,
            milestone: t.milestone,
        })
        .collect();
    Ok(())
}

/// `2026-11-23T08:00:00` en segundos desde 1970, sin husos: solo sirve para comparar y dibujar.
fn seconds(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    // Días de calendario civil, con el año empezando en marzo.
    let y = if m <= 2 { y - 1 } else { y };
    let year = y.rem_euclid(400);
    let day = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = y.div_euclid(400) * 146_097 + year * 365 + year / 4 - year / 100 + day - 719_468;
    Some(days * 86_400 + n(11, 13).unwrap_or(0) * 3600 + n(14, 16).unwrap_or(0) * 60)
}

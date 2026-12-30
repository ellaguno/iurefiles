//! Las cifras con que se decide si el proyecto sigue (fase 0 del plan).

use std::collections::BTreeMap;

use iurefiles_model::Status;
use iurefiles_store::{Store, summary};
use serde_json::json;

use crate::Res;
use crate::indexar::{Corrida, CorridaOcr};

/// Formatos con los que se juzga al extractor.
const META: &[&str] = &["pdf", "docx", "xlsx", "pptx", "odt", "ods", "odp"];

pub fn informe(store: &Store, fallos: bool, en_json: bool) -> Res<()> {
    let files = store.files()?;
    if fallos {
        let mut v: Vec<_> = files.iter().filter(|(_, r)| r.error.is_some() && r.status != Status::Protegido).collect();
        v.sort_by_key(|(p, _)| p.as_str());
        for (p, r) in v {
            println!("{}\t{p}\t{}", r.status.id(), r.error.as_deref().unwrap_or(""));
        }
        return Ok(());
    }
    let mut by_ext: BTreeMap<String, BTreeMap<&str, u64>> = BTreeMap::new();
    let mut by_status: BTreeMap<&str, u64> = BTreeMap::new();
    for ((ext, st), (n, _)) in summary(files.values()) {
        *by_status.entry(st.id()).or_default() += n;
        if META.contains(&ext.as_str()) {
            *by_ext.entry(ext).or_default().entry(st.id()).or_default() += n;
        }
    }
    // El índice se compara con lo que de verdad se indexó, no con fotos y videos.
    let indexed: u64 = files.values().filter(|r| r.status == Status::Leido).map(|r| r.size).sum();
    let chars: u64 = files.values().map(|r| r.chars).sum();
    let disk = store.disk_size();
    let run: Corrida = store.meta("corrida")?.map(|s| serde_json::from_str(&s)).transpose()?.unwrap_or_default();
    let ocr: Option<CorridaOcr> = store.meta("corrida_ocr")?.map(|s| serde_json::from_str(&s)).transpose()?;
    let by_ocr = files.values().filter(|r| r.ocr && r.status == Status::Leido).count();
    let mut slow: Vec<u64> = files.values().filter(|r| r.ms > 0 && !r.ocr).map(|r| r.ms).collect();
    slow.sort_unstable();
    let pct = |p: usize| slow.get((slow.len() * p / 100).min(slow.len().saturating_sub(1))).copied().unwrap_or(0);
    if en_json {
        println!(
            "{}",
            json!({"archivos": files.len(), "por_estado": by_status, "por_formato": by_ext, "bytes_indexados": indexed,
                   "letras": chars, "bytes_indice": disk, "ms_por_archivo": {"p50": pct(50), "p95": pct(95), "p99": pct(99)},
                   "corrida": run, "leidos_con_ocr": by_ocr, "corrida_ocr": ocr})
        );
        return Ok(());
    }
    println!("Archivos: {}", files.len());
    for (s, n) in &by_status {
        println!("  {s:<12} {n}");
    }
    println!("\nLeídos con texto, sin contar escaneados ni protegidos:");
    for (ext, st) in &by_ext {
        let g = |s: Status| st.get(s.id()).copied().unwrap_or(0);
        let (ok, bad) = (g(Status::Leido), g(Status::Error) + g(Status::Tiempo) + g(Status::Caido));
        if ok + bad > 0 {
            println!(
                "  {ext:<5} {:>5.1} %  ({ok} de {}; sin texto {}, protegidos {})",
                ok as f64 * 100.0 / (ok + bad) as f64,
                ok + bad,
                g(Status::SinTexto),
                g(Status::Protegido)
            );
        }
    }
    let mb = |b: u64| b as f64 / 1e6;
    println!(
        "\nÍndice: {:.1} MB para {:.1} MB leídos ({:.1} %)",
        mb(disk),
        mb(indexed),
        disk as f64 * 100.0 / indexed.max(1) as f64
    );
    println!("Texto: {:.1} millones de letras", chars as f64 / 1e6);
    println!("Por archivo: mitad en {} ms, 95 % en {} ms, 99 % en {} ms", pct(50), pct(95), pct(99));
    println!("\nÚltima indexación con lecturas (PDF: {}, {} lectores):", run.motor_pdf, run.lectores);
    println!("  nombres    {} en {:.1} s", run.vistos, run.s_primera_pasada);
    println!(
        "  contenido  {} en {:.1} s ({:.0} por segundo, {:.1} MB/s)",
        run.leidos,
        run.s_segunda_pasada,
        run.leidos as f64 / run.s_segunda_pasada.max(0.001),
        mb(run.bytes_leidos) / run.s_segunda_pasada.max(0.001)
    );
    if let Some(o) = ocr {
        println!(
            "\nOCR: {by_ocr} archivos leídos en total. Última vez: {} de {} con texto, {} fallidos, {} páginas ({:.1} s cada una)",
            o.con_texto,
            o.archivos,
            o.fallidos,
            o.paginas,
            o.segundos / o.paginas.max(1) as f64
        );
    }
    Ok(())
}

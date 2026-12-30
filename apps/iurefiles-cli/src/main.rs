//! Prototipo de IureFiles (fase 0 del plan): indexar, buscar y medir.

mod indexar;
mod informe;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use iurefiles_extract::PdfEngine;
use iurefiles_store::{Store, StoreKey};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Parser)]
#[command(
    name = "iurefiles-cli",
    version,
    about = "Prototipo de IureFiles: encuentra archivos por nombre y contenido."
)]
struct Cli {
    /// Carpeta del índice (si no, la de datos del usuario).
    #[arg(long, global = true, env = "IUREFILES_INDICE", value_name = "CARPETA")]
    indice: Option<PathBuf>,
    /// Llave en hexadecimal de un índice cifrado. Solo para pruebas: cualquiera ve los argumentos.
    #[arg(long, global = true, env = "IUREFILES_LLAVE", hide = true, hide_env_values = true)]
    llave: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Agrega o actualiza carpetas. Nunca modifica tus archivos.
    Indexar {
        #[arg(required = true)]
        carpetas: Vec<PathBuf>,
        /// Lectores a la vez (si no, la mitad de los núcleos).
        #[arg(long)]
        lectores: Option<usize>,
        /// Segundos máximos por archivo.
        #[arg(long, default_value_t = 30)]
        espera: u64,
        /// Reconoce los PDF escaneados con IureOCR; indica la ruta de su programa.
        #[arg(long, value_name = "PROGRAMA")]
        iureocr: Option<PathBuf>,
        /// OCR también de imágenes sueltas (segundos por cada una).
        #[arg(long, requires = "iureocr")]
        imagenes: bool,
        /// Páginas máximas de OCR por archivo.
        #[arg(long, default_value_t = 100)]
        paginas: u64,
        /// Lee también con IureOCR los PDF que ya tienen texto, para comparar motores.
        #[arg(long, requires = "iureocr")]
        pdf_con_iureocr: bool,
    },
    /// Busca: contrato "por escrito" tipo:pdf carpeta:acme despues:2026-01 -borrador
    Buscar {
        #[arg(required = true, allow_hyphen_values = true, trailing_var_arg = true)]
        consulta: Vec<String>,
        #[arg(long, short = 'n', default_value_t = 20)]
        maximo: usize,
        #[arg(long)]
        json: bool,
    },
    /// Cifras del índice. Sin nombres de archivos, para poder compartirlas.
    Informe {
        /// Lista los archivos que no se pudieron leer (sí muestra sus nombres).
        #[arg(long)]
        fallos: bool,
        #[arg(long)]
        json: bool,
    },
    /// Borra el índice. Tus archivos no se tocan.
    Borrar {
        /// Confirma el borrado.
        #[arg(long)]
        si: bool,
    },
    /// Uso interno: proceso que lee los archivos.
    #[command(hide = true)]
    Lector {
        #[arg(long)]
        iureocr: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Res<()> {
    let dir = match cli.indice {
        Some(d) => std::path::absolute(d)?,
        None => directories::ProjectDirs::from("com", "Iurefficient", "IureFiles")
            .ok_or("no se encontró la carpeta de datos; usa --indice")?
            .data_local_dir()
            .join("indice-prototipo"),
    };
    let llave =
        cli.llave.map(|l| StoreKey::from_hex(&l).ok_or("la llave debe tener 64 dígitos hexadecimales")).transpose()?;
    let llave = llave.as_ref();
    match cli.cmd {
        Cmd::Lector { iureocr } => {
            iurefiles_extract::worker::serve(iureocr.map_or(PdfEngine::Interno, PdfEngine::IureOcr))?;
        }
        Cmd::Indexar { carpetas, lectores, espera, iureocr, imagenes, paginas, pdf_con_iureocr } => {
            let nucleos = std::thread::available_parallelism().map_or(2, |n| n.get());
            let op = indexar::Opciones {
                lectores: lectores.unwrap_or((nucleos / 2).max(1)).clamp(1, 64),
                espera: Duration::from_secs(espera.max(1)),
                iureocr,
                pdf_con_iureocr,
                imagenes,
                paginas: paginas.max(1),
            };
            indexar::indexar(&dir, llave, &carpetas, &op)?;
        }
        Cmd::Buscar { consulta, maximo, json } => {
            let store = Store::open(&dir, llave)?;
            let t = Instant::now();
            let (total, hits) = store.search(&consulta.join(" "), maximo)?;
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if json {
                println!("{}", serde_json::json!({"total": total, "ms": ms, "resultados": hits}));
                return Ok(());
            }
            for h in &hits {
                let fecha = chrono::DateTime::from_timestamp_millis(h.mtime)
                    .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
                    .unwrap_or_default();
                println!("{}\n    {fecha} · {}", h.path, h.kind);
                if let Some(s) = &h.snippet {
                    println!("    {s}");
                }
            }
            eprintln!("{total} archivos en {ms:.0} ms");
        }
        Cmd::Informe { fallos, json } => informe::informe(&Store::open(&dir, llave)?, fallos, json)?,
        Cmd::Borrar { si } => {
            if !si {
                return Err(format!("se borraría el índice de {}; repite con --si", dir.display()).into());
            }
            Store::destroy(&dir)?;
            println!("Índice borrado.");
        }
    }
    Ok(())
}

//! `iurefiles --mcp`: lo arranca el asistente y habla con él por la entrada y la salida estándar.

use std::time::Instant;

use iurefficient_ui::pick;
use iurefiles_engine::Config;
use iurefiles_mcp::{Failure, bridge, call};
use iurefiles_store::Store;
use iurefiles_ui::Blocked;
use serde_json::Value;

use crate::{Computer, SHORT_USE, blocked};

pub fn serve(c: &Computer) -> std::io::Result<()> {
    iurefiles_mcp::serve(std::io::stdin().lock(), std::io::stdout().lock(), &|tool, args| answer(c, tool, args))
}

/// Con la ventana abierta contesta ella; si no, el índice se abre solo para esto y se suelta.
fn answer(c: &Computer, tool: &str, args: &Value) -> Result<Value, Failure> {
    let limit = Instant::now() + SHORT_USE;
    loop {
        if let Some(r) = bridge::ask(&c.dir, tool, args) {
            return r;
        }
        if !Store::exists(&c.dir) {
            return Err(no(pick("Nothing has been indexed yet.", "Todavía no se ha indexado nada.")));
        }
        let key = c.key().map_err(|b| no(&why(b)))?;
        match Store::open(&c.dir, Some(&key)).map_err(blocked) {
            Ok(store) => return call(&store, &Config::load(&store).assistants.allowed(), tool, args),
            // La ventana se está abriendo, u otro asistente pregunta a la vez.
            Err(Blocked::InUse) if Instant::now() < limit => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(b) => return Err(no(&why(b))),
        }
    }
}

fn no(text: &str) -> Failure {
    Failure::Tool(text.into())
}

fn why(b: Blocked) -> String {
    match b {
        Blocked::InUse => pick(
            "IureFiles is open and search for assistants is off. The user can turn it on in Settings › AI assistants.",
            "IureFiles está abierto y la búsqueda para asistentes está apagada. El usuario puede encenderla en Ajustes › Asistentes de IA.",
        )
        .into(),
        Blocked::NoKeyring(e) => format!("{} {e}", pick("The system keyring did not answer:", "El llavero no contestó:")),
        Blocked::LostKey => pick("The key of the index is missing.", "Falta la llave del índice.").into(),
        Blocked::OldVersion => {
            pick("The index is from another version. Open IureFiles.", "El índice es de otra versión. Abre IureFiles.")
                .into()
        }
        Blocked::Other(e) => e,
    }
}

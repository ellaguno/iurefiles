//! La llave del índice, en el llavero del sistema.

use iurefiles_store::StoreKey;
use iurefiles_ui::Blocked;
use keyring::{Entry, Error};

const SERVICE: &str = "IureFiles";
const USER: &str = "indice";

fn entry() -> Result<Entry, Blocked> {
    Entry::new(SERVICE, USER).map_err(no_keyring)
}

fn no_keyring(e: Error) -> Blocked {
    Blocked::NoKeyring(e.to_string())
}

/// La llave guardada. Si no hay ninguna, crea una, salvo que ya exista un índice (`have_index`).
pub fn get(have_index: bool) -> Result<StoreKey, Blocked> {
    let entry = entry()?;
    match entry.get_password() {
        Ok(hex) => return StoreKey::from_hex(&hex).ok_or(Blocked::LostKey),
        Err(Error::NoEntry) if have_index => return Err(Blocked::LostKey),
        Err(Error::NoEntry) => {}
        Err(e) => return Err(no_keyring(e)),
    }
    let key = StoreKey::generate().map_err(|e| Blocked::Other(e.to_string()))?;
    let hex = key.to_hex();
    entry.set_password(&hex).map_err(no_keyring)?;
    // Se vuelve a leer: con un llavero que no guarda de verdad, el índice quedaría ilegible.
    match entry.get_password() {
        Ok(back) if back == *hex => Ok(key),
        Ok(_) => Err(Blocked::NoKeyring("devolvió otra llave".into())),
        Err(e) => Err(no_keyring(e)),
    }
}

pub fn delete() -> Result<(), String> {
    match entry().and_then(|e| match e.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(no_keyring(e)),
    }) {
        Err(Blocked::NoKeyring(e) | Blocked::Other(e)) => Err(e),
        _ => Ok(()),
    }
}

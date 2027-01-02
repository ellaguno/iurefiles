//! Lo que se guarda en el llavero del sistema: la llave del índice, y la sesión de Iurefficient que comparten
//! las apps de la suite.

use std::sync::{Arc, Mutex, PoisonError};

use iurefficient_connect::Account;
use iurefiles_store::StoreKey;
use iurefiles_ui::{Blocked, SESSIONS, Suite, entry_user};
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

struct Shared;

impl Suite for Shared {
    fn read(&self, acc: &Account) -> Result<Option<String>, String> {
        match Entry::new(SESSIONS, &entry_user(acc)).and_then(|e| e.get_password()) {
            Ok(s) => Ok(Some(s)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write(&self, acc: &Account, session: &str) -> Result<(), String> {
        Entry::new(SESSIONS, &entry_user(acc)).and_then(|e| e.set_password(session)).map_err(|e| e.to_string())
    }
}

/// En las pruebas, sin tocar el llavero.
#[derive(Default)]
struct InMemory(Mutex<Option<String>>);

impl Suite for InMemory {
    fn read(&self, _: &Account) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner).clone())
    }

    fn write(&self, _: &Account, session: &str) -> Result<(), String> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(session.into());
        Ok(())
    }
}

pub fn sessions(testing: bool) -> Arc<dyn Suite> {
    if testing { Arc::new(InMemory::default()) } else { Arc::new(Shared) }
}

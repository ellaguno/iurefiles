//! El catálogo de Iurefficient: clientes, contactos y proyectos, para reconocer de quién es cada archivo.
//!
//! Es lo único de IureFiles que se conecta a internet, y solo con las instancias que el usuario
//! enciende. Pide el catálogo y nada más: ni archivos, ni nombres, ni búsquedas salen de aquí. Usa la
//! sesión que las apps de la suite comparten en el llavero.

mod fetch;

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iurefficient_connect::registry::{self, Entry};
use iurefficient_connect::rest::{ApiError, Login, Session, SessionExport};
use iurefficient_connect::{Account, lang, user_agent};
use iurefiles_model::LabelKind;
use iurefiles_store::Store;
use iurefiles_store::org::Synced;
use serde::{Deserialize, Serialize};
use tokio::runtime::Runtime;

const APP: &str = "IureFiles";
/// Qué cuentas están encendidas.
const META: &str = "iurefficient";
/// Después de abrir la ventana, para no estorbarle.
const FIRST: Duration = Duration::from_secs(5);
const EVERY: Duration = Duration::from_secs(3600);
/// Sin red.
const RETRY: Duration = Duration::from_secs(300);
const SIGN_LIMIT: Duration = Duration::from_secs(30);
const FETCH_LIMIT: Duration = Duration::from_secs(300);

/// Avisa a la ventana de que hay algo nuevo que dibujar.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Lo que se comparte con las otras apps: las cuentas, y su sesión en el llavero.
pub trait Suite: Send + Sync {
    fn read(&self, acc: &Account) -> Result<Option<String>, String>;
    fn write(&self, acc: &Account, session: &str) -> Result<(), String>;

    fn accounts(&self) -> Vec<Entry> {
        registry::accounts()
    }

    fn remember(&self, acc: &Account) -> Result<(), String> {
        registry::add(acc, APP).map(drop).map_err(|e| e.to_string())
    }
}

/// Usuario de la sesión en el llavero, con el servicio [`SERVICE`]. El mismo que usa toda la suite.
pub fn entry_user(acc: &Account) -> String {
    format!("{}:{}:session", acc.host(), acc.email)
}

pub const SERVICE: &str = "iurefficient";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Working,
    /// No hay sesión, o la instancia ya no la acepta.
    SignIn,
    /// Hay que aceptar los términos en la página.
    Terms,
    Offline,
    Failed(String),
}

/// Una cuenta de Iurefficient de este equipo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Known {
    pub domain: String,
    pub email: String,
    /// Como le puso el usuario, o su dominio.
    pub name: String,
    pub on: bool,
    pub phase: Phase,
    /// Último catálogo recibido, en milisegundos desde 1970.
    pub at: Option<i64>,
    /// Lo que la instancia no deja ver a esta cuenta.
    pub denied: Vec<LabelKind>,
}

/// En qué va el inicio de sesión.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Sign {
    #[default]
    None,
    Working,
    /// Falta el código de dos pasos. Con el motivo, si el anterior no sirvió.
    Code(Option<String>),
    Wrong(String),
    Done,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub accounts: Vec<Known>,
    pub sign: Sign,
}

pub enum Order {
    Turn {
        domain: String,
        email: String,
        on: bool,
    },
    /// Traer todo otra vez.
    Now,
    /// Quizá otra app agregó una cuenta.
    Look,
    Login {
        domain: String,
        email: String,
        password: String,
    },
    Code(String),
    /// Se cerró la ventanita de inicio de sesión.
    Leave,
}

pub struct Catalog {
    tx: Sender<Order>,
    state: Arc<Mutex<State>>,
}

impl Catalog {
    pub fn start(store: &Arc<Store>, suite: Arc<dyn Suite>, wake: Wake) -> std::io::Result<Self> {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        // Sin adueñarse del índice: borrarlo no debe esperar a la red.
        let mut w = Work {
            store: Arc::downgrade(store),
            suite,
            wake,
            state: Arc::clone(&state),
            rt,
            saved: Saved::default(),
            half: None,
        };
        std::thread::Builder::new().name("catalogo".into()).spawn(move || w.run(&rx))?;
        Ok(Self { tx, state })
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn send(&self, o: Order) {
        if matches!(o, Order::Login { .. } | Order::Code(_)) {
            // Desde ya: la respuesta puede tardar.
            self.state.lock().unwrap_or_else(PoisonError::into_inner).sign = Sign::Working;
        }
        let _ = self.tx.send(o);
    }

    /// Para los mensajes que redacta el conector.
    pub fn spanish(&self, yes: bool) {
        lang::set(if yes { lang::Lang::Es } else { lang::Lang::En });
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    on: Vec<On>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct On {
    domain: String,
    email: String,
    at: Option<i64>,
}

struct Work {
    store: Weak<Store>,
    suite: Arc<dyn Suite>,
    wake: Wake,
    state: Arc<Mutex<State>>,
    rt: Runtime,
    saved: Saved,
    /// La sesión a medias, mientras llega el código.
    half: Option<(Session, String)>,
}

impl Work {
    fn run(&mut self, rx: &Receiver<Order>) {
        let Some(store) = self.store.upgrade() else { return };
        self.saved = store.meta(META).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        drop(store);
        self.look();
        let mut due = Instant::now() + FIRST;
        loop {
            let wait = if self.saved.on.is_empty() { EVERY } else { due.saturating_duration_since(Instant::now()) };
            match rx.recv_timeout(wait) {
                Ok(Order::Turn { domain, email, on }) => {
                    self.turn(&domain, &email, on);
                    if on {
                        self.sync(&domain);
                    }
                }
                Ok(Order::Now) | Err(RecvTimeoutError::Timeout) => {
                    self.look();
                    let all: Vec<String> = self.saved.on.iter().map(|o| o.domain.clone()).collect();
                    // Todas, aunque una falle.
                    let bad = all.iter().filter(|d| !self.sync(d)).count();
                    due = Instant::now() + if bad == 0 { EVERY } else { RETRY };
                }
                Ok(Order::Look) => self.look(),
                Ok(Order::Login { domain, email, password }) => self.login(&domain, &email, &password),
                Ok(Order::Code(code)) => self.code(&code),
                Ok(Order::Leave) => {
                    self.half = None;
                    self.edit(|s| s.sign = Sign::None);
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if self.store.strong_count() == 0 {
                return;
            }
        }
    }

    fn edit(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner));
        (self.wake)();
    }

    fn phase(&self, domain: &str, phase: Phase) {
        self.edit(|s| {
            s.accounts.iter_mut().filter(|a| a.on && a.domain == domain).for_each(|a| a.phase = phase.clone())
        });
    }

    /// Las cuentas que hay, con lo que se sabía de cada una.
    fn look(&self) {
        let all = self.suite.accounts();
        let on = |d: &str, e: &str| self.saved.on.iter().find(|o| o.domain == d && o.email == e);
        self.edit(|s| {
            let old = std::mem::take(&mut s.accounts);
            let of = |domain: &str, email: &str, name: &str| {
                let was = old.iter().find(|a| a.domain == domain && a.email == email).cloned().unwrap_or_default();
                let on = on(domain, email);
                let (at, on) = (on.and_then(|o| o.at), on.is_some());
                Known { domain: domain.into(), email: email.into(), name: name.into(), on, at, ..was }
            };
            s.accounts = all.iter().map(|e| of(&e.domain, &e.email, e.label())).collect();
            // Encendida, aunque otra app la haya quitado de la lista.
            for o in &self.saved.on {
                if !s.accounts.iter().any(|a| a.on && a.domain == o.domain) {
                    s.accounts.push(of(&o.domain, &o.email, &o.domain));
                }
            }
        });
    }

    fn save(&self) {
        if let (Some(store), Ok(t)) = (self.store.upgrade(), serde_json::to_string(&self.saved)) {
            let _ = store.set_meta(META, &t);
        }
    }

    fn turn(&mut self, domain: &str, email: &str, on: bool) {
        // Dos cuentas de la misma instancia verían cosas distintas y se las quitarían una a otra.
        self.saved.on.retain(|o| o.domain != domain);
        if on {
            self.saved.on.push(On { domain: domain.into(), email: email.into(), at: None });
        }
        self.save();
        self.look();
        if !on && let Some(store) = self.store.upgrade() {
            let r = store.org().change(|s| s.forget(domain));
            let phase = r.err().map_or(Phase::Idle, |e| Phase::Failed(e.to_string()));
            self.edit(|s| s.accounts.iter_mut().filter(|a| a.domain == domain).for_each(|a| a.phase = phase.clone()));
        }
    }

    /// `false` si conviene volver a intentar pronto.
    fn sync(&mut self, domain: &str) -> bool {
        let Some(on) = self.saved.on.iter().find(|o| o.domain == domain).cloned() else { return true };
        self.phase(domain, Phase::Working);
        let r = account(&on.domain, &on.email).and_then(|acc| {
            let session = self.restore(&acc)?;
            self.rt
                .block_on(async { tokio::time::timeout(FETCH_LIMIT, fetch::all(&session)).await })
                .map_err(|_| Phase::Offline)?
                .map_err(|e| why(&e))
        });
        let got = match r {
            Ok(got) => got,
            Err(p) => {
                let good = p != Phase::Offline;
                self.phase(domain, p);
                return good;
            }
        };
        let Some(store) = self.store.upgrade() else { return true };
        let r = store.org().change(|s| s.sync(&on.domain, got.items, &got.whole));
        drop(store);
        match r {
            Ok(Synced { .. }) => {
                let at =
                    SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_millis()).ok());
                self.saved.on.iter_mut().filter(|o| o.domain == domain).for_each(|o| o.at = at);
                self.save();
                self.look();
                self.edit(|s| {
                    for a in s.accounts.iter_mut().filter(|a| a.on && a.domain == domain) {
                        (a.phase, a.denied) = (Phase::Idle, got.denied.clone());
                    }
                });
            }
            Err(e) => self.phase(domain, Phase::Failed(e.to_string())),
        }
        true
    }

    /// Retoma la sesión que dejó cualquiera de las apps, y la deja al día para las demás.
    fn restore(&self, acc: &Account) -> Result<Session, Phase> {
        let mut used = None;
        loop {
            let Some(text) = self.suite.read(acc).map_err(Phase::Failed)? else { return Err(Phase::SignIn) };
            // Otra app pudo renovarla entre que se leyó y se usó: con la nueva se intenta otra vez.
            if used.as_ref() == Some(&text) {
                return Err(Phase::SignIn);
            }
            let saved = serde_json::from_str::<SessionExport>(&text).ok().filter(|s| !s.cookies.is_empty());
            let Some(saved) = saved else { return Err(Phase::SignIn) };
            let again = used.is_some();
            used = Some(text);
            let s = Session::new(acc.clone(), &agent()).map_err(|e| Phase::Failed(e.to_string()))?;
            let r = self.rt.block_on(async { tokio::time::timeout(SIGN_LIMIT, s.import(&saved)).await });
            match r.map_err(|_| Phase::Offline)? {
                Ok(_) => {
                    self.keep(acc, &s);
                    return Ok(s);
                }
                Err(e) => match why(&e) {
                    Phase::Failed(_) | Phase::SignIn if again => return Err(Phase::SignIn),
                    Phase::Failed(_) | Phase::SignIn => {}
                    other => return Err(other),
                },
            }
        }
    }

    fn keep(&self, acc: &Account, s: &Session) {
        if let Ok(t) = serde_json::to_string(&s.export()) {
            // Si el llavero falla, la sesión sirve mientras tanto.
            let _ = self.suite.write(acc, &t);
        }
    }

    fn login(&mut self, domain: &str, email: &str, password: &str) {
        self.half = None;
        let r = account(domain, email).map_err(|p| match p {
            Phase::Failed(e) => e,
            _ => String::new(),
        });
        let r = r.and_then(|acc| {
            let s = Session::new(acc, &agent()).map_err(|e| e.to_string())?;
            let r = self.rt.block_on(async { tokio::time::timeout(SIGN_LIMIT, s.login(password)).await });
            match r.map_err(|_| slow())?.map_err(|e| e.to_string())? {
                Login::Ok(_) => Ok((s, None)),
                Login::TotpRequired { totp_token } => Ok((s, Some(totp_token))),
            }
        });
        match r {
            Ok((s, Some(token))) => {
                self.half = Some((s, token));
                self.edit(|s| s.sign = Sign::Code(None));
            }
            Ok((s, None)) => self.signed(&s),
            Err(e) => self.edit(|s| s.sign = Sign::Wrong(e)),
        }
    }

    fn code(&mut self, code: &str) {
        let Some((s, token)) = self.half.take() else { return self.edit(|s| s.sign = Sign::None) };
        let r = self.rt.block_on(async { tokio::time::timeout(SIGN_LIMIT, s.verify_totp(&token, code)).await });
        match r.map_err(|_| slow()).and_then(|r| r.map_err(|e| e.to_string())) {
            Ok(_) => self.signed(&s),
            Err(e) => {
                self.half = Some((s, token));
                self.edit(|s| s.sign = Sign::Code(Some(e)));
            }
        }
    }

    /// Con la sesión abierta, se enciende y se trae de una vez.
    fn signed(&mut self, s: &Session) {
        let acc = s.account().clone();
        self.keep(&acc, s);
        // Sin registro solo falta en las otras apps; aquí queda encendida.
        let _ = self.suite.remember(&acc);
        let domain = acc.host();
        self.turn(&domain, &acc.email, true);
        self.edit(|s| s.sign = Sign::Done);
        self.sync(&domain);
    }
}

fn agent() -> String {
    user_agent(APP, env!("CARGO_PKG_VERSION"))
}

fn slow() -> String {
    lang::pick("The server did not answer", "El servidor no contestó").into()
}

fn account(domain: &str, email: &str) -> Result<Account, Phase> {
    let new = |d: &str| Account::new(d, email).map_err(|e| Phase::Failed(e.to_string()));
    let acc = new(domain)?;
    // Sin cifrar, la contraseña y el catálogo los vería cualquiera en la red; en este equipo no hay red.
    let here = matches!(acc.base.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if here && !domain.contains("://") {
        return new(&format!("http://{domain}"));
    }
    if acc.base.scheme() == "https" || here {
        return Ok(acc);
    }
    let msg = lang::pick("The address has to be https", "La dirección tiene que ser https");
    Err(Phase::Failed(msg.into()))
}

/// Qué le falta al usuario para que funcione.
fn why(e: &anyhow::Error) -> Phase {
    for c in e.chain() {
        if let Some(a) = c.downcast_ref::<ApiError>() {
            return match a.status {
                401 => Phase::SignIn,
                _ if a.is_terms_required() => Phase::Terms,
                500.. => Phase::Offline,
                _ => Phase::Failed(e.to_string()),
            };
        }
        if let Some(r) = c.downcast_ref::<reqwest::Error>() {
            return match r.status().map(|s| s.as_u16()) {
                Some(403) => Phase::Terms,
                Some(500..) => Phase::Offline,
                Some(_) => Phase::Failed(e.to_string()),
                None if r.is_decode() => Phase::Failed(e.to_string()),
                None => Phase::Offline,
            };
        }
    }
    // Al renovar, el conector solo da el número, en el texto.
    if e.to_string().contains("(5") { Phase::Offline } else { Phase::Failed(e.to_string()) }
}

#[cfg(test)]
mod tests;

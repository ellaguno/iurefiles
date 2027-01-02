use std::io::{Read, Write};
use std::net::TcpListener;

use iurefiles_model::Label;

use super::*;

#[derive(Default)]
struct Fake {
    accounts: Mutex<Vec<Entry>>,
    session: Mutex<Option<String>>,
}

impl Suite for Fake {
    fn read(&self, _: &Account) -> Result<Option<String>, String> {
        Ok(self.session.lock().unwrap().clone())
    }
    fn write(&self, _: &Account, s: &str) -> Result<(), String> {
        *self.session.lock().unwrap() = Some(s.into());
        Ok(())
    }
    fn accounts(&self) -> Vec<Entry> {
        self.accounts.lock().unwrap().clone()
    }
    fn remember(&self, a: &Account) -> Result<(), String> {
        let (domain, email) = (a.host(), a.email.clone());
        let e = Entry { domain, email, alias: "Despacho".into(), color: None, added_by: String::new(), added_at: 0 };
        self.accounts.lock().unwrap().push(e);
        Ok(())
    }
}

/// Una instancia de mentira. Devuelve su dirección y lo que se le pidió.
fn instance(answer: impl Fn(&str, &str) -> (u16, String) + Send + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { return };
            let (mut all, mut buf) = (Vec::new(), [0u8; 4096]);
            loop {
                let n = s.read(&mut buf).unwrap_or(0);
                all.extend_from_slice(&buf[..n]);
                let t = String::from_utf8_lossy(&all).to_string();
                if let Some((head, body)) = t.split_once("\r\n\r\n") {
                    let len = head
                        .lines()
                        .find_map(|l| l.to_lowercase().strip_prefix("content-length:")?.trim().parse().ok());
                    if body.len() >= len.unwrap_or(0) {
                        let line = head.lines().next().unwrap().replace(" HTTP/1.1", "");
                        let (status, out) = answer(&line, body);
                        log.lock().unwrap().push(line);
                        let _ = write!(
                            s,
                            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nSet-Cookie: refresh_token_cookie=r2; Path=/api/auth/refresh\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                            out.len()
                        );
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
        }
    });
    (at, seen)
}

fn usual(line: &str, _: &str) -> (u16, String) {
    let page = if line.contains("page=2") { 2 } else { 1 };
    let body = match line.split(['?', ' ']).nth(1).unwrap_or_default() {
        "/api/clients" if page == 1 => {
            r#"{"clients":[{"id":1,"display_name":"Acme, S.A. de C.V.","company_name":"Acme, S.A. de C.V.","first_name":"Ana","last_name":"Ruiz","tax_id":"ACM010101AB1","email":"ana@acme.example"}],"pagination":{"total":2,"has_next":true}}"#
        }
        "/api/clients" => {
            r#"{"clients":[{"id":2,"display_name":"Luz Díaz","tax_id":"XAXX010101000"}],"pagination":{"total":2,"has_next":false}}"#
        }
        "/api/contacts" => {
            r#"{"contacts":[{"id":5,"display_name":"Juan Pérez","email":"juan@acme.example","parent_client_id":1}]}"#
        }
        "/api/cases" => {
            r#"{"cases":[{"id":9,"title":"Arrendamiento","case_number":"EXP-2026-014","client_id":1,"client":{"id":1}}],"pagination":{"has_next":false}}"#
        }
        _ => r#"{"user":{"id":7,"email":"yo@despacho.example"}}"#,
    };
    (200, body.into())
}

struct T {
    c: Catalog,
    suite: Arc<Fake>,
    store: Arc<Store>,
    _d: tempfile::TempDir,
}

fn start() -> T {
    let d = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::create(&d.path().join("i"), None).unwrap());
    let suite = Arc::new(Fake::default());
    let c = Catalog::start(&store, Arc::clone(&suite) as Arc<dyn Suite>, Arc::new(|| ())).unwrap();
    T { c, suite, store, _d: d }
}

impl T {
    fn until(&self, what: &str, good: impl Fn(&State) -> bool) -> State {
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            let s = self.c.state();
            if good(&s) {
                return s;
            }
            assert!(Instant::now() < limit, "{what}: {s:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn labels(&self) -> Vec<Label> {
        let now = self.store.org().now();
        LabelKind::ALL.iter().flat_map(|k| now.of_kind(*k)).cloned().collect()
    }

    fn login(&self, at: &str) {
        let (domain, email) = (at.to_string(), "yo@despacho.example".into());
        self.c.send(Order::Login { domain, email, password: "secreta".into() });
    }
}

fn synced(s: &State) -> bool {
    s.accounts.iter().any(|a| a.on && a.at.is_some() && a.phase == Phase::Idle)
}

#[test]
fn entra_trae_el_catalogo_y_solo_pide_eso() {
    let (at, seen) = instance(usual);
    let t = start();
    t.login(&at);
    let s = t.until("catálogo", synced);
    assert_eq!((s.sign, s.accounts[0].name.as_str()), (Sign::Done, "Despacho"));
    let all = t.labels();
    let [acme, luz, case, juan] = &all[..] else { panic!("{all:?}") };
    assert_eq!((acme.name.as_str(), &acme.aliases[..]), ("Acme, S.A. de C.V.", &["Acme".to_string()][..]));
    assert_eq!(acme.keys, ["ACM010101AB1", "ana@acme.example"]);
    assert!(luz.keys.is_empty(), "un RFC genérico es de todos");
    assert_eq!((case.client, juan.client), (Some(acme.id), Some(acme.id)));
    assert_eq!(case.keys, ["EXP-2026-014"]);
    // La sesión queda para las demás apps.
    assert!(t.suite.session.lock().unwrap().as_ref().unwrap().contains("r2"));
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.iter().filter(|l| !l.starts_with("GET ")).collect::<Vec<_>>(),
        ["POST /api/auth/login", "POST /api/auth/refresh"]
    );
    assert_eq!(seen.len(), 7, "{seen:?}");
    drop(seen);
    // Apagarla quita lo que nadie usa.
    let a = &s.accounts[0];
    t.c.send(Order::Turn { domain: a.domain.clone(), email: a.email.clone(), on: false });
    t.until("apagada", |s| s.accounts.iter().all(|a| !a.on));
    let limit = Instant::now() + Duration::from_secs(10);
    while !t.labels().is_empty() && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(t.labels().is_empty());
}

#[test]
fn el_codigo_de_dos_pasos_se_puede_corregir() {
    let (at, _) = instance(|line, body| match line {
        "POST /api/auth/login" if !body.contains("secreta") => (401, "{}".into()),
        "POST /api/auth/login" => (200, r#"{"requires_totp":true,"totp_token":"t"}"#.into()),
        "POST /api/auth/verify-totp" if !body.contains("123456") => (401, "{}".into()),
        _ => usual(line, body),
    });
    let t = start();
    t.c.send(Order::Login { domain: at.clone(), email: "yo@x.example".into(), password: "otra".into() });
    t.until("contraseña", |s| matches!(s.sign, Sign::Wrong(_)));
    t.login(&at);
    t.until("pide código", |s| s.sign == Sign::Code(None));
    t.c.send(Order::Code("000000".into()));
    t.until("código malo", |s| matches!(s.sign, Sign::Code(Some(_))));
    t.c.send(Order::Code("123456".into()));
    t.until("dentro", synced);
    // Sin cifrar no se manda una contraseña.
    t.login("http://despacho.example");
    t.until("sin https", |s| matches!(&s.sign, Sign::Wrong(e) if e.contains("https")));
}

#[test]
fn una_sesion_vencida_no_borra_nada_y_una_parte_sin_permiso_no_estorba() {
    let mode = Arc::new(Mutex::new("bien"));
    let m = Arc::clone(&mode);
    let (at, _) = instance(move |line, body| match *m.lock().unwrap() {
        "vencida" if line.contains("refresh") => (401, "{}".into()),
        "caída" => (502, String::new()),
        "términos" if line.contains("/me") => (403, r#"{"code":"terms_acceptance_required"}"#.into()),
        "sin clientes" if line.contains("/clients") => (403, r#"{"error":"no"}"#.into()),
        "basura" if line.contains("/contacts") => (200, "<html>".into()),
        _ => usual(line, body),
    });
    let t = start();
    t.login(&at);
    t.until("bien", synced);
    let n = t.labels().len();
    type Good = fn(&Phase) -> bool;
    let all: [(&str, Good); 4] = [
        ("vencida", |p| *p == Phase::SignIn),
        ("caída", |p| *p == Phase::Offline),
        ("términos", |p| *p == Phase::Terms),
        ("basura", |p| matches!(p, Phase::Failed(_))),
    ];
    for (name, good) in all {
        *mode.lock().unwrap() = name;
        t.c.send(Order::Now);
        t.until(name, |s| good(&s.accounts[0].phase));
        assert_eq!(t.labels().len(), n, "{name}");
    }
    *mode.lock().unwrap() = "sin clientes";
    t.c.send(Order::Now);
    t.until("sin clientes", |s| s.accounts[0].denied == [LabelKind::Cliente]);
    assert_eq!(t.labels().len(), n);
}

#[test]
fn los_nombres_de_una_empresa() {
    for (long, short) in [
        ("Acme, S.A. de C.V.", Some("Acme")),
        ("Grupo Norte S. de R.L. de C.V.", Some("Grupo Norte")),
        ("Díaz y Asociados S C", Some("Díaz y Asociados")),
        ("Globex Inc.", Some("Globex")),
        ("SA de CV", None),
        ("XY SA", None),
        ("La Casa", None),
        ("Juan Pérez", None),
    ] {
        assert_eq!(fetch::without_suffix(long).as_deref(), short, "{long}");
    }
    let one = |t: &str| serde_json::from_str(t).unwrap();
    assert_eq!(fetch::client(&one(r#"{"first_name":"Luz","last_name":"Díaz"}"#)).unwrap().name, "Luz Díaz");
    assert!(fetch::client(&one("{}")).is_none());
    assert_eq!(fetch::contact(&one(r#"{"company":"Notaría 5","email":null}"#)).unwrap().name, "Notaría 5");
}

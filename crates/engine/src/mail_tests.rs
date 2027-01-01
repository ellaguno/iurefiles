#![allow(clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use serde_json::Value;

use super::*;

type Parts = (u64, u64, &'static str, &'static str, &'static str);

/// Un IureDesk de mentira: (mensaje, buzón, remitente, nombre, contenido).
#[cfg_attr(not(unix), allow(dead_code))]
struct FakeDesk {
    mail: Arc<Mutex<Vec<Parts>>>,
    opened: Arc<Mutex<Vec<String>>>,
    file: PathBuf,
}

fn desk_at(dir: &Path, mail: Vec<Parts>) -> FakeDesk {
    std::fs::create_dir_all(dir).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let file = dir.join("bridge-1.json");
    let say =
        json!({"v": 1, "token": "secreto", "store": "/x/store", "transport": "tcp", "addr": l.local_addr().unwrap()});
    std::fs::write(&file, say.to_string()).unwrap();
    // Otra que ya se cerró y dejó su archivo.
    let dead = json!({"v": 1, "token": "x", "store": "/a", "transport": "tcp", "addr": "127.0.0.1:1"});
    std::fs::write(dir.join("bridge-0.json"), dead.to_string()).unwrap();
    let (mail, opened) = (Arc::new(Mutex::new(mail)), Arc::<Mutex<Vec<String>>>::default());
    let (m, o) = (Arc::clone(&mail), Arc::clone(&opened));
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut line = String::new();
            BufReader::new(c.try_clone().unwrap()).read_line(&mut line).unwrap();
            let q: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(q["token"], "secreto");
            let _ = writeln!(&c, "{}", answer(&q, &m.lock().unwrap(), &o));
        }
    });
    FakeDesk { mail, opened, file }
}

fn answer(q: &Value, mail: &[Parts], opened: &Mutex<Vec<String>>) -> Value {
    if let Some(l) = q["open"][0].as_str() {
        opened.lock().unwrap().push(l.into());
        return json!({"ok": true, "kind": "text", "value": "open"});
    }
    let a = &q["args"];
    let ok = |v: Value| json!({"ok": true, "kind": "data", "value": v});
    match q["op"].as_str().unwrap() {
        "buzones" => ok(json!({"buzones": [
            {"id": 1, "nombre": "Trabajo", "correo": "yo@trabajo.mx"},
            {"id": 2, "nombre": "Casa", "correo": "yo@casa.mx"},
        ]})),
        // De uno en uno, para probar las páginas. También lo de un buzón que no se pidió.
        "anexos" => {
            let after = a["despues"].as_u64().unwrap_or(0);
            let all: Vec<&Parts> = mail.iter().filter(|m| m.0 > after).collect();
            let one: Vec<Value> = all
                .iter()
                .take(1)
                .map(|(msg, account, from, name, text)| {
                    json!({"mensaje": msg, "numero": 0, "cuenta": account, "nombre": name, "tipo": "x/y",
                        "bytes": text.len(), "fecha": 1_700_000_000 + msg, "de": from, "correo": format!("{from}@Acme.mx"),
                        "asunto": format!("Asunto {msg}"), "enviado": false, "id": format!("{msg}@acme.mx")})
                })
                .collect();
            ok(json!({"anexos": one, "siguiente": all.first().filter(|_| all.len() > 1).map(|m| m.0)}))
        }
        "exportar" => {
            assert_eq!(a["que"], "anexo");
            let m = mail.iter().find(|m| Some(m.0) == a["mensaje"].as_u64());
            match m {
                Some(m) => {
                    std::fs::write(a["archivo"].as_str().unwrap(), m.4).unwrap();
                    ok(json!({"objetos": 1}))
                }
                None => json!({"ok": false, "kind": "failed", "error": "ya no está"}),
            }
        }
        _ => json!({"ok": false, "kind": "params", "error": "op"}),
    }
}

/// El lector es un guion de `sh`: donde no lo hay, no hay con qué probar.
#[cfg(unix)]
mod flow {
    use iurefiles_extract::pool::WorkerCommand;
    use iurefiles_store::Search;

    use super::*;
    use crate::{Answer, Ask};

    const WORKER: &str = r#"while read -r l; do
    p=$(echo "$l" | sed 's/.*"path":"\([^"]*\)".*/\1/')
    echo "{\"status\":\"leido\",\"text\":\"$(tr '\n' ' ' <"$p")\",\"truncated\":false,\"error\":null}"
done"#;

    struct Rig {
        mail: Mail,
        main: Arc<Store>,
        index: PathBuf,
    }

    fn rig(root: &Path, key: &StoreKey) -> Rig {
        let index = root.join("indice");
        let main = Arc::new(Store::create(&index, Some(key)).unwrap());
        let worker = WorkerCommand { program: "/bin/sh".into(), args: vec!["-c".into(), WORKER.into()] };
        let key = StoreKey::from_hex(&key.to_hex());
        let home = Home { index: index.clone(), key, desk: root.join("run"), data: root.join("no") };
        let mail = Mail::start(Some(home), Arc::clone(&main), ReadOptions::new(worker), Arc::new(|| {})).unwrap();
        Rig { mail, main, index }
    }

    fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(t) = f() {
                return t;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "esperando {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    impl Rig {
        fn until(&self, what: &str, f: impl Fn(&State) -> bool) -> State {
            wait(what, || Some(self.mail.state()).filter(|s| f(s)))
        }

        fn said(&self) -> Said {
            self.mail.said.recv_timeout(Duration::from_secs(20)).unwrap()
        }

        fn shelf(&self) -> Box<Shelf> {
            loop {
                if let Said::Shelf(Some(s)) = self.said() {
                    return s;
                }
            }
        }
    }

    fn find(s: &Shelf, text: &str, within: Vec<String>) -> Vec<(String, FileRecord)> {
        let search = Search { text: text.into(), within: Some(within), limit: 100, ..Search::default() };
        s.finder.ask(Ask::Find(search));
        match s.finder.answers.recv_timeout(Duration::from_secs(20)).unwrap() {
            Answer::Found { rows, .. } => rows.into_iter().map(|r| (r.path, r.rec)).collect(),
            a => panic!("{a:?}"),
        }
    }

    fn names(all: &[(String, FileRecord)]) -> Vec<&str> {
        all.iter().map(|(p, _)| p.rsplit('/').next().unwrap()).collect()
    }

    fn sample() -> Vec<Parts> {
        vec![
            (10, 1, "Ana", "contrato.txt", "la renta mensual"),
            (11, 1, "Luis", "../../fuera.txt", "el plano"),
            (12, 2, "Ana", "foto\u{202e}gpj.exe", "x"),
        ]
    }

    #[test]
    fn anexos_de_principio_a_fin() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let desk = desk_at(&d.path().join("run"), sample());
        let key = StoreKey::generate().unwrap();
        let r = rig(d.path(), &key);
        // Hasta que se enciende un buzón no se guarda nada.
        let s = r.until("buzones", |s| s.boxes.len() == 2);
        assert!(s.installed && s.on().count() == 0 && s.letters.is_empty());
        assert!(!r.index.join("correo").exists());

        r.mail.allow(1, true);
        let shelf = r.shelf();
        let s = r.until("lectura", |s| s.letters.len() == 2 && s.pending == 0);
        assert_eq!(s.on().map(|b| (b.id, b.files)).collect::<Vec<_>>(), [(1, 2)]);
        // Por contenido, por quién lo mandó y por asunto.
        let all = || vec![under(1)];
        for (text, want) in [("renta", "contrato.txt"), ("ana", "contrato.txt"), ("\"asunto 11\"", ".._.._fuera.txt")] {
            assert_eq!(names(&find(&shelf, text, all())), [want], "{text}");
        }
        assert_eq!(names(&find(&shelf, "", vec![under_sender(1, "Luis@acme.mx")])), [".._.._fuera.txt"]);
        let (path, rec) = find(&shelf, "renta", all()).remove(0);
        assert!(is_mail(&rec) && rec.status == Status::Leido && rec.chars == 16);
        let letter = s.letters.get(&rec.id).unwrap();
        assert_eq!((letter.who(), letter.subject.as_str()), ("Ana", "Asunto 10"));
        // El índice principal no se entera: los asistentes solo ven ese.
        assert!(r.main.files().unwrap().is_empty());

        // Una copia para verlo, que no se puede cambiar; y dónde está lo mismo.
        let mine = d.path().join("ya.txt");
        std::fs::write(&mine, "la renta mensual").unwrap();
        let m = std::fs::metadata(&mine).unwrap();
        let have = FileRecord { id: 1, size: m.len(), mtime: iurefiles_scan::mtime(&m), ..rec.clone() };
        let mut w = r.main.writer().unwrap();
        w.put(mine.to_str().unwrap(), &have, "").unwrap();
        w.finish().unwrap();
        r.mail.copy(&rec, &path);
        let Said::Copy { path: Ok(copy), .. } = r.said() else { panic!() };
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "la renta mensual");
        assert_eq!(copy.file_name().unwrap(), "contrato.txt");
        let m = std::fs::metadata(&copy).unwrap();
        assert!(m.permissions().readonly() && iurefiles_scan::mtime(&m) == rec.mtime);
        let dir = copy.ancestors().nth(3).unwrap();
        assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o077, 0);
        let Said::Same { paths, .. } = r.said() else { panic!() };
        assert_eq!(paths, [mine.to_str().unwrap()]);

        // Para guardarla, una que sí.
        r.mail.save(vec![(path, rec.mtime), ("/1/x/99-0/no.txt".into(), 0)], d.path().into());
        let Said::Save { files, failed, .. } = r.said() else { panic!() };
        assert!(!std::fs::metadata(&files[0]).unwrap().permissions().readonly());
        assert!(is_copy(&files[0]) && !is_copy(&mine));
        assert_eq!(failed, Some((1, Fail::Other("ya no está".into()))));
        r.mail.show("<a b@c>");
        wait("mensaje", || desk.opened.lock().unwrap().first().cloned().filter(|l| l == "iuredesk://message/a%20b@c"));

        // Lo borrado en IureDesk se va; lo nuevo llega.
        *desk.mail.lock().unwrap() =
            vec![(11, 1, "Luis", "../../fuera.txt", "el plano"), (20, 1, "Eva", "b.txt", "nuevo")];
        r.mail.look();
        wait("repaso", || {
            let s = r.mail.state();
            assert!(s.on().count() == 1, "un repaso no apaga el buzón ni por un instante");
            s.letters.values().any(|l| l.name == "Eva").then_some(())
        });
        r.until("cambios", |s| s.pending == 0 && s.letters.values().any(|l| l.name == "Eva"));
        assert!(find(&shelf, "renta", all()).is_empty());
        assert_eq!(names(&find(&shelf, "nuevo", all())), ["b.txt"]);

        // Al volver a abrir sigue ahí, aunque IureDesk esté cerrado.
        let copies = dir.to_path_buf();
        drop((r, shelf));
        assert!(!copies.exists());
        std::fs::remove_file(&desk.file).unwrap();
        wait("cierre", || Store::open(&d.path().join("indice"), Some(&key)).ok().map(drop));
        let r = rig(d.path(), &key);
        let shelf = r.shelf();
        let s = r.until("cerrado", |s| s.asked);
        assert_eq!((s.fail, s.letters.len(), s.installed), (Some(Fail::Closed), 2, false));
        let (path, rec) = find(&shelf, "nuevo", all()).remove(0);
        r.mail.copy(&rec, &path);
        assert!(matches!(r.said(), Said::Copy { path: Err(Fail::Closed), .. }));

        // Apagarlo borra lo suyo.
        drop(shelf);
        r.mail.allow(1, false);
        r.until("apagado", |s| s.letters.is_empty() && s.on().count() == 0);
        wait("borrado", || (!r.index.join("correo").exists()).then_some(()));
    }

    #[test]
    fn un_buzon_no_trae_lo_de_otro() {
        let d = tempfile::tempdir().unwrap();
        let _desk = desk_at(&d.path().join("run"), sample());
        let r = rig(d.path(), &StoreKey::generate().unwrap());
        r.until("buzones", |s| s.boxes.len() == 2);
        r.mail.allow(2, true);
        let shelf = r.shelf();
        r.until("casa", |s| s.letters.len() == 1);
        // El nombre no puede disfrazar lo que es.
        assert_eq!(names(&find(&shelf, "", vec![under(2)])), ["fotogpj.exe"]);
        r.mail.allow(1, true);
        r.until("los dos", |s| s.letters.len() == 3 && s.pending == 0);
        r.mail.allow(2, false);
        r.until("solo trabajo", |s| s.letters.len() == 2);
        assert!(find(&shelf, "", vec![under(2)]).is_empty());
        assert_eq!(find(&shelf, "", vec![under(1)]).len(), 2);
    }
}

#[test]
fn iuredesk_anterior_o_ausente() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(desk::call::<Value>(d.path(), "buzones", json!({})), Err(Fail::Closed));
    let _desk = desk_at(d.path(), Vec::new());
    assert_eq!(desk::call::<Value>(d.path(), "otra", json!({})), Err(Fail::Old));
    // Fuera de este equipo, nunca.
    let far = json!({"v": 1, "token": "x", "store": "/", "transport": "tcp", "addr": "192.0.2.1:80"});
    // La cerrada también estorba: Windows tarda en decir que nadie contesta.
    for n in ["bridge-0.json", "bridge-1.json"] {
        std::fs::remove_file(d.path().join(n)).unwrap();
    }
    std::fs::write(d.path().join("bridge-2.json"), far.to_string()).unwrap();
    let start = Instant::now();
    assert_eq!(desk::call::<Value>(d.path(), "buzones", json!({})), Err(Fail::Closed));
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn el_texto_del_anexo_va_solo() {
    let l = Letter { name: "Ana".into(), address: "ana@x.mx".into(), subject: "Renta".into(), ..Letter::default() };
    let head = l.head();
    let (mut body, n) = (format!("{head}la renta"), head.len());
    let mut marks = vec![17..22, n + 3..n + 8];
    l.strip(&mut body, &mut marks);
    assert_eq!((body.as_str(), &body[marks[0].clone()], marks.len()), ("la renta", "renta", 1));
    l.strip(&mut body, &mut marks);
    assert_eq!(body, "la renta");
}

#[test]
fn lo_que_dejo_un_cierre_de_golpe() {
    let live = outside::temp().unwrap();
    let left = live.path().with_file_name(format!("{}prueba-{}", outside::PREFIX, std::process::id()));
    let other = left.with_extension("ajena");
    for d in [&left, &other] {
        std::fs::create_dir(d).unwrap();
        std::fs::write(d.join("contrato.txt"), "x").unwrap();
    }
    std::fs::write(left.join("en-uso"), "").unwrap();
    outside::sweep();
    // Sin la marca puede ser de una versión anterior que sigue abierta.
    assert!(!left.exists() && live.path().exists() && other.exists());
    std::fs::remove_dir_all(other).unwrap();
}

#[test]
fn nombres_ajenos() {
    assert_eq!(clean("a/b\\c:d.pdf"), "a_b_c_d.pdf");
    assert_eq!(clean(" .. "), "_");
    assert_eq!(clean(""), "_");
    let long = clean(&format!("{}.pdf", "ñ".repeat(500)));
    assert!(long.ends_with(".pdf") && long.chars().count() <= MAX_NAME && long.len() <= 255);
    assert_eq!(place("/1/a@b/12-3/x.pdf"), Some((12, 3, "x.pdf")));
    assert_eq!(place("/1/a@b/x"), None);
}

//! Lo que ve un asistente, y sobre todo lo que no.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use iurefiles_mcp::{Desk, Failure, Show, bridge, call, list, serve};
use iurefiles_model::{FileRecord, Kind, Label, LabelKind, Remote, Status};
use iurefiles_store::Store;
use iurefiles_store::org::Target;
use serde_json::{Value, json};

fn rec(id: u64) -> FileRecord {
    FileRecord {
        id,
        size: 10,
        mtime: 1_700_000_000_000,
        ext: "pdf".into(),
        kind: Kind::Pdf,
        status: if id.is_multiple_of(5) { Status::Pendiente } else { Status::Leido },
        chars: 0,
        truncated: false,
        ms: 0,
        error: None,
        scan: false,
        ocr: false,
        remote: false,
    }
}

const OPEN: &str = "/casa/ana/Trabajo";

/// Dos carpetas: una permitida, y otra con secretos y un nombre que empieza igual.
fn store(dir: &Path) -> Store {
    let s = Store::create(&dir.join("indice"), None).unwrap();
    let mut w = s.writer().unwrap();
    for i in 1..=60 {
        let body = format!("La renta del contrato {i} vence en marzo. {}", "relleno ".repeat(20));
        w.put(&format!("{OPEN}/Acme/contrato {i}.pdf"), &rec(i), &body).unwrap();
    }
    w.put("/casa/ana/Trabajo privado/SECRETO.pdf", &rec(101), "La renta SECRETA del contrato en marzo").unwrap();
    w.put("/casa/ana/Diario/SECRETO dos.pdf", &rec(102), "renta CONFIDENCIAL marzo").unwrap();
    w.finish().unwrap();
    s.org()
        .change(|o| {
            let id = o.put_label(Label { kind: LabelKind::Cliente, name: "Acme".into(), ..Label::default() });
            for (at, path) in
                [(1, format!("{OPEN}/Acme/contrato 1.pdf")), (101, "/casa/ana/Trabajo privado/SECRETO.pdf".into())]
            {
                o.link(&Target { at, path, size: 10, mtime: 1_700_000_000_000, node: None }, id, true);
            }
        })
        .unwrap();
    s
}

/// Ninguna herramienta revela nada de una carpeta sin permiso.
#[test]
fn nada_sin_permiso() {
    let d = tempfile::tempdir().unwrap();
    let s = store(d.path());
    let allowed = [OPEN.to_string()];
    let names: Vec<String> = list().as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().into()).collect();
    assert_eq!(names, ["buscar_archivos", "leer_archivo", "estado_indice"]);
    let queries = [
        "renta",
        "secreto",
        "secreta",
        "confidencial",
        "carpeta:diario",
        "carpeta:privado",
        "nombre:secreto",
        "cliente:acme",
        "-contrato",
        "sin:vinculo",
        "tipo:pdf",
        "marzo -relleno",
        "estado:leido",
        "\"SECRETA del contrato\"",
        "despues:2000",
        "Diario",
        "etiqueta:x",
        "privado",
        "-tipo:docx",
    ];
    let mut asked: Vec<(&str, Value)> = Vec::new();
    for q in queries {
        for orden in ["mejor", "nuevos", "viejos"] {
            asked.push(("buscar_archivos", json!({"consulta": q, "orden": orden, "maximo": 50})));
            asked.push(("buscar_archivos", json!({"consulta": q, "orden": orden, "desde": 50, "maximo": 50})));
        }
    }
    asked.extend((0..200).chain([u64::MAX]).map(|id| ("leer_archivo", json!({"id": id}))));
    asked.push(("estado_indice", json!({})));
    for (tool, args) in &asked {
        let r = call(&s, &allowed, tool, args);
        let text = format!("{r:?}");
        for bad in ["SECRET", "CONFIDENCIAL", "Diario", "privado", "/casa", "ana"] {
            assert!(!text.contains(bad), "{tool} {args}: {text}");
        }
        if let Ok(v) = &r
            && let Some(total) = v.get("total")
        {
            assert!(total.as_u64().unwrap() <= 60, "{args}: {total}");
        }
    }
    // Lo oculto y lo que no existe se contestan exactamente igual.
    let no = |id: u64| call(&s, &allowed, "leer_archivo", &json!({"id": id})).unwrap_err();
    assert_eq!(no(101), no(999));
    let r = call(&s, &allowed, "estado_indice", &json!({})).unwrap();
    assert_eq!((&r["archivos"], &r["por_leer"], &r["carpetas"]), (&json!(60), &json!(12), &json!(["Trabajo"])));
    assert_eq!(call(&s, &allowed, "buscar_archivos", &json!({"consulta": "cliente:acme"})).unwrap()["total"], 1);

    // Apagada, no contesta nada, y no anota nada.
    let before = s.org().log_entries().unwrap().len();
    for (tool, args) in &asked {
        assert!(matches!(call(&s, &[], tool, args), Err(Failure::Tool(_))));
    }
    assert_eq!(s.org().log_entries().unwrap().len(), before);
}

#[test]
fn buscar_y_leer() {
    let d = tempfile::tempdir().unwrap();
    let s = store(d.path());
    let allowed = [OPEN.to_string()];
    let get = |tool: &str, args: Value| call(&s, &allowed, tool, &args).unwrap();
    let r = get("buscar_archivos", json!({"consulta": "contrato renta"}));
    assert_eq!((&r["total"], &r["siguiente"], r["resultados"].as_array().unwrap().len()), (&json!(60), &json!(20), 20));
    let one = &r["resultados"][0];
    assert_eq!((&one["carpeta"], &one["aparece_en"]), (&json!("Trabajo › Acme"), &json!(["nombre", "contenido"])));
    assert!(one["fragmento"].as_str().unwrap().contains("renta"));
    let r = get("buscar_archivos", json!({"consulta": "contrato", "desde": 40}));
    assert_eq!((&r["siguiente"], r["resultados"].as_array().unwrap().len()), (&Value::Null, 20));
    // Por partes, sin perder ni repetir letras.
    let (mut text, mut from) = (String::new(), json!(0));
    while !from.is_null() {
        let r = get("leer_archivo", json!({"id": 1, "desde": from, "maximo": 33}));
        text += r["texto"].as_str().unwrap();
        from = r["siguiente"].clone();
        assert_eq!(r["archivo"]["vinculos"], json!([{"tipo": "cliente", "nombre": "Acme"}]));
    }
    assert_eq!(text, s.body(1).unwrap().unwrap());
    let log = s.org().log_entries().unwrap();
    assert_eq!((log[0].tool.as_str(), log[0].what.as_str()), ("leer_archivo", "contrato 1.pdf"));
    for (tool, args) in [
        ("borrar", json!({})),
        ("buscar_archivos", json!({})),
        ("buscar_archivos", json!({"consulta": "x", "desde": -1})),
        ("leer_archivo", json!({"ruta": "/etc/passwd"})),
        ("leer_archivo", json!({"id": "/etc/passwd"})),
    ] {
        assert!(matches!(call(&s, &allowed, tool, &args), Err(Failure::Params(_))), "{tool} {args}");
    }
    assert!(matches!(
        call(&s, &allowed, "buscar_archivos", &json!({"consulta": "antes:nunca"})),
        Err(Failure::Tool(_))
    ));
}

/// Con la ventana abierta: por el puente, y solo con la clave.
#[test]
fn por_la_ventana_abierta() {
    let d = tempfile::tempdir().unwrap();
    let s = Arc::new(store(d.path()));
    let dir = d.path().join("indice");
    let ask = |q: &str| bridge::ask(&dir, "buscar_archivos", &json!({"consulta": q}));
    assert!(ask("renta").is_none());
    let allowed = Arc::new(Mutex::new(vec![OPEN.to_string()]));
    let now = Arc::clone(&allowed);
    let b = bridge::Bridge::start(&s, &dir, Arc::new(move || now.lock().unwrap().clone()), Desk::off()).unwrap();
    assert_eq!(ask("renta").unwrap().unwrap()["total"], 60);
    assert!(matches!(bridge::ask(&dir, "nada", &json!({})), Some(Err(Failure::Params(_)))));
    // Apagarla vale para la siguiente llamada.
    allowed.lock().unwrap().clear();
    assert!(matches!(ask("renta"), Some(Err(Failure::Tool(_)))));
    allowed.lock().unwrap().push(OPEN.into());
    // Con otra clave no contesta.
    let file = dir.join("puente.json");
    let good = std::fs::read_to_string(&file).unwrap();
    let mut v: Value = serde_json::from_str(&good).unwrap();
    v["clave"] = json!("0".repeat(64));
    std::fs::write(&file, v.to_string()).unwrap();
    assert!(ask("renta").is_none());
    std::fs::write(&file, good).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    }
    drop(b);
    assert!(ask("renta").is_none());
    assert!(!file.exists());
    // Y se puede volver a encender.
    let _b = bridge::Bridge::start(&s, &dir, Arc::new(|| vec![OPEN.into()]), Desk::off()).unwrap();
    assert!(ask("renta").unwrap().is_ok());
}

#[test]
fn protocolo() {
    let lines = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": "x", "method": "tools/call", "params": {"name": "a", "arguments": {"b": 1}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "falla"}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "resources/list"}),
        json!([]),
    ];
    let input = lines.map(|l| l.to_string()).join("\n") + "\n\nbasura\n";
    let mut out = Vec::new();
    serve(input.as_bytes(), &mut out, &|name, args| match name {
        "falla" => Err(Failure::Tool("no se pudo".into())),
        _ => Ok(json!({"eco": args})),
    })
    .unwrap();
    let v: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(v.len(), 7);
    assert_eq!(v[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(v[1]["result"]["tools"].as_array().unwrap().len(), 3);
    assert_eq!((&v[2]["id"], &v[2]["result"]["structuredContent"]["eco"]["b"]), (&json!("x"), &json!(1)));
    assert_eq!(v[3]["result"]["isError"], true);
    assert_eq!((&v[4]["error"]["code"], &v[5]["error"]["code"]), (&json!(-32601), &json!(-32600)));
    assert_eq!(v[6]["error"]["code"], -32700);
}

/// Lo que se ve en IureDesk junto a un correo.
#[test]
fn para_iuredesk() {
    let d = tempfile::tempdir().unwrap();
    let s = Arc::new(store(d.path()));
    let dir = d.path().join("indice");
    let acme = s.org().now().labels.keys().copied().next().unwrap();
    let case = s
        .org()
        .change(|o| {
            let put = |o: &mut iurefiles_store::org::State, kind, name: &str, key: &str, id: &str| {
                let keys = vec![key.to_string()];
                let remote = Remote { instance: "uno.example".into(), kind, id: id.into(), ..Remote::default() };
                let remote = (!id.is_empty()).then_some(remote);
                o.put_label(Label { kind, name: name.into(), keys, client: Some(acme), remote, ..Label::default() })
            };
            let ana = put(o, LabelKind::Contacto, "Ana", "ana@acme.example", "");
            let case = put(o, LabelKind::Proyecto, "Arrendamiento", "EXP-1", "77");
            for at in 2..=30 {
                let path = format!("{OPEN}/Acme/contrato {at}.pdf");
                let t = Target { at, path, size: 10, mtime: 1_700_000_000_000 + at as i64, node: None };
                o.link(&t, if at > 25 { case } else { ana }, true);
            }
            case
        })
        .unwrap();
    let on = Arc::new(AtomicBool::new(false));
    let shown = Arc::new(Mutex::new(Vec::new()));
    let (on2, shown2) = (Arc::clone(&on), Arc::clone(&shown));
    let desk = Desk {
        on: Arc::new(move || on2.load(Ordering::Relaxed)),
        show: Arc::new(move |s| shown2.lock().unwrap().push(s)),
    };
    let _b = bridge::Bridge::start(&s, &dir, Arc::new(Vec::new), desk).unwrap();
    let ask = |op: &str, args: Value| bridge::ask_as(&dir, Some("iuredesk"), op, &args).unwrap();
    let ana_mail = json!({"correos": ["ANA@acme.example"]});

    // Apagado no cuenta nada, pero sí puede pedir el permiso.
    assert_eq!(ask("archivos", ana_mail.clone()).unwrap(), json!({"apagado": true}));
    assert_eq!(ask("mostrar", json!({"id": acme})).unwrap(), json!({"apagado": true}));
    ask("permiso", json!({})).unwrap();
    assert_eq!(*shown.lock().unwrap(), [Show::Permission]);

    on.store(true, Ordering::Relaxed);
    let groups = |args: Value| {
        let v = ask("archivos", args).unwrap();
        let g = v["grupos"].as_array().unwrap().clone();
        g.iter().map(|g| (g["nombre"].as_str().unwrap().to_string(), g["total"].as_u64().unwrap())).collect::<Vec<_>>()
    };
    // Por el correo de Ana se llega a todo lo de su cliente.
    assert_eq!(groups(ana_mail.clone()), [("Acme".to_string(), 31)]);
    let v = ask("archivos", ana_mail).unwrap();
    let first = &v["grupos"][0]["archivos"][0];
    assert_eq!((first["nombre"].as_str(), first["carpeta"].as_str()), (Some("contrato 30.pdf"), Some("Acme")));
    assert_eq!(v["grupos"][0]["archivos"].as_array().unwrap().len(), 12);
    // El expediente va primero, y sus archivos no se repiten en lo del cliente.
    let card =
        |id: &str, host: &str| json!({"fichas": [{"tipo": "proyecto", "instancia": host, "id": id, "nombre": "x"}]});
    assert_eq!(groups(card("77", "UNO.example")), [("Arrendamiento".to_string(), 5), ("Acme".to_string(), 31)]);
    let v = ask("archivos", card("77", "uno.example")).unwrap();
    assert_eq!(v["grupos"][1]["archivos"][0]["nombre"], "contrato 25.pdf");
    // El mismo número en otra instancia es de otro.
    assert!(groups(card("77", "dos.example")).is_empty());
    // Sin catálogo, por el nombre completo de la ficha; un pedazo no basta.
    let named = |n: &str| json!({"fichas": [{"tipo": "cliente", "instancia": "dos.example", "id": "5", "nombre": n}]});
    assert_eq!(groups(named("ACME")).len(), 1);
    assert!(groups(named("Acm")).is_empty());
    for nobody in
        [json!({}), json!({"correos": ["acme.example", "", "otra@acme.example", 5]}), json!({"correos": "ana"})]
    {
        assert!(groups(nobody).is_empty());
    }
    ask("mostrar", json!({"id": case})).unwrap();
    assert_eq!(shown.lock().unwrap().last(), Some(&Show::Label(case)));
    assert!(matches!(ask("mostrar", json!({"id": 9999})), Err(Failure::Tool(_))));
    assert!(matches!(ask("leer_archivo", json!({"id": 1})), Err(Failure::Params(_))));
    // Un asistente no llega a nada de esto, y otra aplicación tampoco.
    assert!(matches!(bridge::ask(&dir, "archivos", &json!({})), Some(Err(Failure::Params(_)))));
    assert!(matches!(bridge::ask_as(&dir, Some("otra"), "archivos", &json!({})), Some(Err(Failure::Params(_)))));
}

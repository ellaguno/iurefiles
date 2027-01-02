//! La ventana entera, sin pantalla: agregar una carpeta, buscar, filtrar, recorrer y borrar.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use iurefficient_ui::{Lang, lang};
use iurefiles_engine::Wake;
use iurefiles_engine::passes::ReadOptions;
use iurefiles_extract::pool::WorkerCommand;
use iurefiles_store::{Store, StoreKey};
use iurefiles_ui::{Blocked, Core, Desk, FilesApp, Homes, Host, Sisters, Trash, forget_mail};

const WORKER: &str = r#"while read -r l; do
    p=$(echo "$l" | sed 's/.*"path":"\([^"]*\)".*/\1/')
    case "$l" in
    *'dibujo.html"'*'"picture":'*) echo '{"Ok":{"data":"iVBORw0KGgoAAAANSUhEUgAAAAQAAAACCAAAAABawyK/AAAAEElEQVR4nGP4z8DwnwFEAAAT9gP9uKbxygAAAABJRU5ErkJggg==","pages":1}}'; continue ;;
    *'"picture":'*) echo '{"Err":"sin contenido"}'; continue ;;
    *'.xlsx"'*'"view":true'*|*'"view":true'*'.xlsx"'*) echo "{\"Ok\":$(cat "$p")}"; continue ;;
    *'_minuta.md"'*'"view":true'*|*'"view":true'*'_minuta.md"'*)
        echo "{\"Ok\":{\"kind\":\"Markdown\",\"text\":\"\",\"blocks\":[{\"kind\":\"Parrafo\",\"text\":\"$(cat "$p")\"}]}}"; continue ;;
    *'"view":true'*)
        echo "{\"Ok\":{\"text\":\"$(cat "$p")\",\"encoding\":\"UTF-8\"}}"; continue ;;
    esac
    echo "{\"status\":\"leido\",\"text\":\"$(tr '\n' ' ' <"$p")\",\"truncated\":false,\"error\":null}"
done"#;

/// Un IureTranscribe de mentira, junto al índice.
fn homes(index: &Path) -> Homes {
    let at = |n: &str| index.with_file_name(n);
    Homes::new(&at("cfg"), &at("datos"), &at("Música"))
}

struct TestHost {
    dir: PathBuf,
    key: StoreKey,
    wiped: AtomicUsize,
    /// Falla así la primera vez.
    first: std::sync::Mutex<Option<Blocked>>,
    /// Mientras alguien lo tenga, el índice no abre: como un llavero que espera su contraseña.
    locked: std::sync::Mutex<()>,
}

impl Host for TestHost {
    fn open(&self, wake: Wake) -> Result<Core, Blocked> {
        drop(self.locked.lock().unwrap());
        if let Some(b) = self.first.lock().unwrap().take() {
            return Err(b);
        }
        let store = Store::create(&self.dir, Some(&self.key)).map_err(|e| Blocked::Other(e.to_string()))?;
        store.set_meta("interfaz", r#"{"lang":"es"}"#).unwrap();
        let worker = WorkerCommand { program: "/bin/sh".into(), args: vec!["-c".into(), WORKER.into()] };
        let media = iurefiles_media::Launch { program: "/bin/false".into(), args: Vec::new() };
        // La papelera de verdad no es para pruebas.
        #[cfg(target_os = "linux")]
        let trash = Trash::at(self.dir.with_file_name("papelera"));
        #[cfg(not(target_os = "linux"))]
        let trash = Trash::system();
        let key = StoreKey::from_hex(&self.key.to_hex());
        let (run, data) = (self.dir.with_file_name("iuredesk"), self.dir.with_file_name("correo"));
        let desk = Desk { index: self.dir.clone(), key, desk: run, data };
        let sisters = Sisters { transcribe: Some(homes(&self.dir)), desk: Some(desk), suite: None };
        Core::start(store, &self.dir, ReadOptions::new(worker), media, trash, sisters, wake)
            .map_err(|e| Blocked::Other(e.to_string()))
    }

    fn wipe(&self) -> Result<(), String> {
        self.wiped.fetch_add(1, Ordering::Relaxed);
        forget_mail(&self.dir)?;
        if Store::exists(&self.dir) { Store::destroy(&self.dir).map_err(|e| e.to_string()) } else { Ok(()) }
    }

    fn index_dir(&self) -> PathBuf {
        self.dir.clone()
    }
}

fn host(dir: &Path, first: Option<Blocked>) -> Arc<TestHost> {
    let key = StoreKey::generate().unwrap();
    Arc::new(TestHost {
        dir: dir.join("indice"),
        key,
        wiped: AtomicUsize::new(0),
        first: first.into(),
        locked: Default::default(),
    })
}

fn window(host: Arc<TestHost>) -> Harness<'static> {
    lang::set_lang(Lang::Es);
    let mut app = FilesApp::new(host, String::new());
    Harness::builder().with_size([1180.0, 760.0]).build_ui(move |ui| app.ui(ui))
}

/// Deja correr la ventana hasta ver un texto (o dejar de verlo).
fn until(h: &mut Harness<'_>, text: &str, seen: bool) {
    let start = Instant::now();
    while h.query_all_by_label_contains(text).next().is_some() != seen {
        assert!(start.elapsed() < Duration::from_secs(20), "esperando «{text}» = {seen}\n{}", labels(h));
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    h.step();
}

/// Lo que dice la ventana, para entender una falla.
fn labels(h: &Harness<'_>) -> String {
    let all = h.root().children_recursive();
    all.filter_map(|n| n.accesskit_node().label().or_else(|| n.accesskit_node().value()))
        .collect::<Vec<_>>()
        .join(" | ")
}

fn type_in(h: &mut Harness<'_>, text: &str) {
    h.event(egui::Event::Text(text.into()));
    h.step();
}

#[test]
fn recorrido_completo() {
    let d = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(d.path()).unwrap();
    let docs = root.join("Papeles");
    fs::create_dir_all(docs.join("Acme")).unwrap();
    fs::write(docs.join("Acme/contrato.txt"), "la renta mensual se paga por adelantado").unwrap();
    fs::write(docs.join("minuta.md"), "se habló de la renta").unwrap();
    fs::write(docs.join("lista.csv"), "clavos,tornillos").unwrap();
    let host = host(&root, None);
    let mut h = window(Arc::clone(&host));
    until(&mut h, "¿En qué carpetas quieres buscar?", true);

    // Ajustes: agrega la carpeta escribiendo su ruta.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    until(&mut h, "NUNCA INDEXAR", true);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Ruta de una carpeta").focus();
    h.step();
    type_in(&mut h, docs.to_str().unwrap());
    h.key_press(Key::Enter);
    until(&mut h, "3 archivos", true);
    h.key_press(Key::Escape);
    until(&mut h, "NUNCA INDEXAR", false);

    // Al volver, el cursor está en la búsqueda: se escribe sin tocar nada.
    until(&mut h, "Al día", true);
    type_in(&mut h, "rent");
    until(&mut h, "2 resultados", true);
    until(&mut h, "la renta mensual", true);
    until(&mut h, "1 seleccionados", true);
    // Con las flechas se recorre y la vista previa sigue a lo elegido.
    let shown = |h: &Harness<'_>| h.query_all_by_label("contrato.txt").count();
    let before = shown(&h);
    h.key_press(Key::ArrowDown);
    std::thread::sleep(Duration::from_millis(200));
    until(&mut h, "Abrir", true);
    assert_ne!(shown(&h), before);

    // Un filtro por tipo, y quitarlo con otro clic.
    h.get_by_label("Texto (2)").click();
    until(&mut h, "2 resultados", true);
    h.get_by_label("Hojas de cálculo (1)").click();
    until(&mut h, "No se encontró nada", true);
    // Lo que esconde un filtro se dice, y se quita sin volver a escribir.
    until(&mut h, "Sin los filtros sí hay resultados: 2.", true);
    h.get_by_label("Buscar en todo").click();
    until(&mut h, "2 resultados", true);
    h.key_press(Key::Escape);
    until(&mut h, "3 resultados", true);

    // Un operador mal escrito se explica.
    type_in(&mut h, "antes:nunca");
    until(&mut h, "nunca", true);

    // Borrar todo deja la ventana como el primer día, y los archivos intactos.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    until(&mut h, "NUNCA INDEXAR", true);
    h.get_by_label("Borrar todo el índice…").scroll_to_me();
    // El desplazamiento es animado.
    h.run_steps(60);
    h.get_by_label("Borrar todo el índice…").click();
    until(&mut h, "¿Borrar todo el índice?", true);
    h.get_by_label("Borrar todo").click();
    until(&mut h, "¿En qué carpetas quieres buscar?", true);
    assert_eq!(host.wiped.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read_to_string(docs.join("minuta.md")).unwrap(), "se habló de la renta");
}

#[test]
fn se_usa_mientras_abre() {
    let d = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(d.path()).unwrap();
    let docs = root.join("Papeles");
    fs::create_dir_all(docs.join("Acme")).unwrap();
    fs::write(docs.join("Acme/contrato.txt"), "la renta mensual").unwrap();
    let host = host(&root, None);
    {
        let s = Store::create(&host.dir, Some(&host.key)).unwrap();
        let c = iurefiles_engine::Config { sources: vec![docs.clone()], ..Default::default() };
        c.save(&s).unwrap();
    }
    // La segunda vez, con el índice todavía cerrado, ya hay carpetas y se puede escribir.
    let wait = host.locked.lock().unwrap();
    let mut h = window(Arc::clone(&host));
    until(&mut h, "Abriendo tu índice…", true);
    until(&mut h, "Inicio", true);
    type_in(&mut h, "ren");
    until(&mut h, "Tu búsqueda seguirá dentro de los archivos.", true);
    until(&mut h, "Quizá tu sistema te pida desbloquear su llavero.", true);
    drop(wait);
    // Al abrir, la búsqueda sigue, con el cursor donde estaba.
    until(&mut h, "Al día", true);
    type_in(&mut h, "ta");
    until(&mut h, "la renta mensual", true);
    assert!(h.query_all_by_label_contains("contrato.txt").next().is_some());
    // Quedó anotado cómo se ve, y nada más.
    let look = fs::read_to_string(host.dir.join("apariencia.json")).unwrap();
    assert!(look.contains("\"lang\":\"es\"") && !look.contains("Papeles"), "{look}");
}

#[test]
fn sin_llavero_no_hay_indice() {
    let d = tempfile::tempdir().unwrap();
    let host = host(d.path(), Some(Blocked::NoKeyring("sin servicio".into())));
    let mut h = window(Arc::clone(&host));
    until(&mut h, "El llavero del sistema no contestó", true);
    assert!(!host.dir.exists());
    // Sin llavero no se ofrece borrar nada.
    assert!(h.query_by_label_contains("Borrar el índice").is_none());
    h.get_by_label("Volver a intentar").click();
    until(&mut h, "¿En qué carpetas quieres buscar?", true);
}

#[test]
fn llave_perdida_ofrece_rehacer() {
    let d = tempfile::tempdir().unwrap();
    let host = host(d.path(), Some(Blocked::LostKey));
    let mut h = window(Arc::clone(&host));
    until(&mut h, "Falta la llave de tu índice", true);
    h.get_by_label("Borrar el índice y empezar de nuevo").click();
    until(&mut h, "¿En qué carpetas quieres buscar?", true);
    assert_eq!(host.wiped.load(Ordering::Relaxed), 1);
}

#[test]
fn navegar_por_carpetas() {
    let d = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(d.path()).unwrap();
    let docs = root.join("Papeles");
    fs::create_dir_all(docs.join("Acme/2026")).unwrap();
    fs::create_dir_all(root.join("Aparte")).unwrap();
    fs::write(docs.join("Acme/contrato.txt"), "la renta mensual").unwrap();
    fs::write(docs.join("minuta.md"), "se habló de la renta").unwrap();
    fs::write(docs.join(".oculto"), "x").unwrap();
    fs::write(root.join("Aparte/suelto.txt"), "nadie me indexó").unwrap();
    let host = host(&root, None);
    let mut h = window(Arc::clone(&host));
    until(&mut h, "¿En qué carpetas quieres buscar?", true);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    until(&mut h, "NUNCA INDEXAR", true);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Ruta de una carpeta").focus();
    h.step();
    type_in(&mut h, docs.to_str().unwrap());
    h.key_press(Key::Enter);
    until(&mut h, "2 archivos", true);
    h.key_press(Key::Escape);
    until(&mut h, "Al día", true);

    // Entrar a la carpeta enseña lo que tiene, carpetas incluidas y sin lo oculto.
    h.get_by_label("Papeles (2)").click();
    until(&mut h, "1 carpeta · 1 archivo", true);
    // Desde la búsqueda, con las flechas y Enter se entra a la primera.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    h.step();
    h.key_press(Key::ArrowDown);
    h.step();
    h.key_press(Key::Enter);
    until(&mut h, "contrato.txt", true);
    // Al escribir se busca dentro de esa carpeta, no en todo el índice.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    h.step();
    type_in(&mut h, "renta");
    until(&mut h, "1 resultado", true);
    h.key_press(Key::Escape);
    until(&mut h, "1 carpeta · 1 archivo", true);

    // Subir deja elegida la carpeta de la que se viene; atrás y adelante recorren lo andado.
    h.key_press_modifiers(egui::Modifiers::ALT, Key::ArrowUp);
    until(&mut h, "minuta.md", true);
    h.key_press_modifiers(egui::Modifiers::ALT, Key::ArrowLeft);
    until(&mut h, "contrato.txt", true);
    h.key_press_modifiers(egui::Modifiers::ALT, Key::ArrowRight);
    until(&mut h, "minuta.md", true);
    // Lo oculto se puede ver.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::H);
    until(&mut h, ".oculto", true);

    // Un archivo nuevo aparece solo.
    fs::write(docs.join("nuevo.md"), "recién llegado").unwrap();
    until(&mut h, "nuevo.md", true);

    // Fuera del índice también se navega: se filtra por nombre y se ofrece indexar.
    h.key_press_modifiers(egui::Modifiers::ALT, Key::ArrowUp);
    until(&mut h, "Indexarla", true);
    until(&mut h, "Aparte", true);
    type_in(&mut h, "apar");
    until(&mut h, "Papeles (", true);
    until(&mut h, "1 carpeta · 0 archivos", true);
    h.key_press(Key::Enter);
    until(&mut h, "suelto.txt", true);
    assert_eq!(fs::read_to_string(root.join("Aparte/suelto.txt")).unwrap(), "nadie me indexó");
}

#[test]
fn secciones_plegables() {
    let d = tempfile::tempdir().unwrap();
    let host = host(&fs::canonicalize(d.path()).unwrap(), None);
    let mut h = window(Arc::clone(&host));
    until(&mut h, "Todas (0)", true);
    h.get_by_label("Carpetas").click();
    until(&mut h, "Todas (0)", false);
    h.get_by_label("Carpetas").click();
    until(&mut h, "Todas (0)", true);
}

/// Abre la ventana en una carpeta con cosas, con el teclado en la lista.
fn with_folder(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, Harness<'static>) {
    with_folder_at(tempfile::tempdir().unwrap(), files)
}

fn with_folder_at(d: tempfile::TempDir, files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, Harness<'static>) {
    let docs = fs::canonicalize(d.path()).unwrap().join("Papeles");
    for (p, text) in files {
        fs::create_dir_all(docs.join(p).parent().unwrap()).unwrap();
        fs::write(docs.join(p), text).unwrap();
    }
    let mut h = window(host(docs.parent().unwrap(), None));
    until(&mut h, "¿En qué carpetas quieres buscar?", true);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    until(&mut h, "NUNCA INDEXAR", true);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Ruta de una carpeta").focus();
    h.step();
    type_in(&mut h, docs.to_str().unwrap());
    h.key_press(Key::Enter);
    let n = files.len();
    until(&mut h, &if n == 1 { "1 archivo ·".into() } else { format!("{n} archivos") }, true);
    h.key_press(Key::Escape);
    until(&mut h, &format!("Papeles ({})", files.len()), true);
    h.get_by_label(&format!("Papeles ({})", files.len())).click();
    h.step();
    until(&mut h, "Modificado", true);
    (d, docs, h)
}

/// Deja correr la ventana hasta que se cumpla.
fn wait(h: &mut Harness<'_>, what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(20), "esperando {what}\n{}", labels(h));
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    h.step();
}

#[test]
fn ordenar_archivos() {
    let ctrl = egui::Modifiers::COMMAND;
    let (_d, docs, mut h) = with_folder(&[("a.txt", "uno"), ("b.txt", "dos"), ("Acme/a.txt", "tres")]);
    let row = |h: &mut Harness<'_>, name: &str| {
        until(h, name, true);
        // El renglón dice también el tipo y la fecha.
        let start = format!("{name},");
        let found = h
            .get_all_by_role(egui::accesskit::Role::ListItem)
            .rfind(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(&start)));
        found.unwrap().click();
        h.step();
        h.step();
    };

    // Carpeta nueva: el nombre propuesto está elegido y se escribe encima.
    h.key_press_modifiers(ctrl | egui::Modifiers::SHIFT, Key::N);
    until(&mut h, "Crear", true);
    h.step();
    type_in(&mut h, "Beta");
    h.key_press(Key::Enter);
    wait(&mut h, "la carpeta", || docs.join("Beta").is_dir());
    until(&mut h, "2 carpetas · 2 archivos", true);

    // Renombrar respeta la extensión.
    row(&mut h, "b.txt");
    h.key_press(Key::F2);
    until(&mut h, "Renombrar", true);
    h.step();
    type_in(&mut h, "minuta");
    h.key_press(Key::Enter);
    wait(&mut h, "el nombre", || docs.join("minuta.txt").exists());
    until(&mut h, "Ahora se llama «minuta.txt»", true);
    h.key_press_modifiers(ctrl, Key::Z);
    wait(&mut h, "deshacer", || docs.join("b.txt").exists());
    // Al terminar queda elegido; hacer clic antes en otro sería una carrera.
    until(&mut h, &format!("{}/b.txt", docs.display()), true);

    // Copiar a donde ya hay uno igual pregunta antes.
    row(&mut h, "a.txt");
    h.event(egui::Event::Copy);
    h.step();
    until(&mut h, "Copiado: «a.txt»", true);
    row(&mut h, "Acme");
    h.key_press(Key::Enter);
    until(&mut h, "0 carpetas · 1 archivo", true);
    h.key_press_modifiers(ctrl, Key::V);
    until(&mut h, "Ya hay algo con ese nombre", true);
    assert_eq!(fs::read_to_string(docs.join("Acme/a.txt")).unwrap(), "tres");
    // En su primer cuadro todavía no está centrada.
    h.run_steps(5);
    h.get_by_label("Conservar ambos").click();
    wait(&mut h, "la copia", || docs.join("Acme/a (2).txt").exists());
    until(&mut h, "0 carpetas · 2 archivos", true);

    // Todo a la papelera, y de vuelta con el botón del aviso.
    h.key_press_modifiers(ctrl, Key::A);
    until(&mut h, "2 elegidos", true);
    h.key_press(Key::Delete);
    wait(&mut h, "la papelera", || fs::read_dir(docs.join("Acme")).unwrap().count() == 0);
    until(&mut h, "Esta carpeta está vacía", true);
    until(&mut h, "En la papelera: 2 elementos", true);
    h.get_all_by_label("Deshacer").last().unwrap().click();
    wait(&mut h, "traerlos", || docs.join("Acme/a.txt").exists() && docs.join("Acme/a (2).txt").exists());
    assert_eq!(fs::read_to_string(docs.join("Acme/a.txt")).unwrap(), "tres");
}

#[test]
fn mientras_se_escribe_las_teclas_son_del_texto() {
    let (_d, docs, mut h) = with_folder(&[("renta.txt", "la renta"), ("otra.txt", "x")]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    h.step();
    type_in(&mut h, "renta");
    until(&mut h, "1 resultado", true);
    h.key_press(Key::Delete);
    h.event(egui::Event::Cut);
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
    assert!(docs.join("renta.txt").exists());
    assert_eq!(h.query_all_by_label_contains("papelera").count(), 0, "{}", labels(&h));
}

/// Lo que se ve de un renglón, por el principio de lo que dice.
fn place(h: &Harness<'_>, start: &str) -> egui::Rect {
    let mut all = h.get_all_by_role(egui::accesskit::Role::ListItem);
    all.find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(start))).unwrap().rect()
}

#[test]
fn agrandar_ver_datos_y_quitar_carpeta() {
    let ctrl = egui::Modifiers::COMMAND;
    let sheet = r#"{"kind":"Hoja","text":"Monto","sheets":[{"name":"Gastos","widths":[12.0],"rows":[[{"t":"Monto","s":4}]]},{"name":"Resumen","widths":[],"rows":[]}]}"#;
    let (_d, docs, mut h) = with_folder(&[("a.txt", "uno"), ("b.xlsx", sheet)]);
    until(&mut h, "a.txt", true);

    // Con el teclado, en la lista y en la cuadrícula; y con Ctrl y la rueda.
    let start = place(&h, "a.txt").height();
    h.key_press_modifiers(ctrl, Key::Plus);
    h.run_steps(3);
    let once = place(&h, "a.txt").height();
    h.key_press_modifiers(ctrl, Key::Equals);
    h.run_steps(3);
    let twice = place(&h, "a.txt").height();
    assert!(start < once && once < twice, "{start} {once} {twice}");
    h.key_press_modifiers(ctrl, Key::Num0);
    h.run_steps(3);
    assert_eq!(place(&h, "a.txt").height(), start);
    h.key_press_modifiers(ctrl, Key::Num2);
    h.run_steps(3);
    let normal = place(&h, "a.txt").width();
    h.hover_at(place(&h, "a.txt").center());
    h.event(egui::Event::Zoom(0.7));
    h.run_steps(3);
    assert!(place(&h, "a.txt").width() < normal);
    // Un diente de la rueda es justo un paso.
    for up in [1.0, 1.0, -1.0] {
        let turn = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, up),
            phase: egui::TouchPhase::Move,
            modifiers: ctrl,
            source: egui::MouseWheelSource::Wheel,
        };
        h.event_modifiers(turn, ctrl);
        h.run_steps(4);
    }
    assert_eq!(place(&h, "a.txt").width(), normal);
    h.key_press_modifiers(ctrl, Key::Num1);
    h.run_steps(3);
    assert_eq!(place(&h, "a.txt").height(), start, "cada vista guarda su tamaño");

    // Los datos, al dejar el mouse encima.
    h.hover_at(place(&h, "a.txt").center() + egui::vec2(3.0, 0.0));
    let tip = format!("{}/a.txt", docs.display());
    until(&mut h, &tip, true);

    // Un libro: su tabla, sus hojas y las pestañas junto a los botones.
    let at = place(&h, "b.xlsx").center();
    h.hover_at(at);
    h.get_all_by_role(egui::accesskit::Role::ListItem)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("b.xlsx")))
        .unwrap()
        .click();
    until(&mut h, "Excel · 2 hojas", true);
    h.get_by_label("Resumen").click();
    until(&mut h, "Esta hoja no tiene datos.", true);
    let tabs = h.get_all_by_label("Texto").last().unwrap().rect();
    let open = h.get_by_label("Abrir").rect();
    assert!((tabs.center().y - open.center().y).abs() < 4.0, "{tabs:?} {open:?}");

    // Quitar la carpeta desde la barra lateral: pregunta, y no toca los archivos.
    h.get_by_label("Papeles (2)").click_secondary();
    until(&mut h, "Quitar de IureFiles…", true);
    h.get_by_label("Quitar de IureFiles…").click();
    until(&mut h, "¿Quitar esta carpeta?", true);
    h.run_steps(5);
    h.get_by_label("Quitar").click();
    until(&mut h, "Papeles (2)", false);
    assert!(docs.join("a.txt").exists());
}

/// Una página web se ve dibujada, con su código a un clic; si no se puede, queda el código.
#[test]
fn pagina_web() {
    let files = [("dibujo.html", "<b>hola</b>"), ("programa.html", "<i>nada</i>")];
    let (_d, _docs, mut h) = with_folder(&files);
    click_row(&mut h, "dibujo.html");
    until(&mut h, "Dibujada aquí", true);
    h.get_by_label("Código").click();
    until(&mut h, "Dibujada aquí", false);
    h.get_by_label("Página").click();
    until(&mut h, "Dibujada aquí", true);
    click_row(&mut h, "programa.html");
    until(&mut h, "No se puede dibujar aquí", true);
    assert!(h.query_by_label("Página").is_none());
}

/// El renglón de una lista que empieza así.
fn click_row(h: &mut Harness<'_>, start: &str) {
    until(h, start, true);
    h.get_all_by_role(egui::accesskit::Role::ListItem)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(start)))
        .unwrap()
        .click();
    h.run_steps(2);
}

#[test]
fn etiquetas_clientes_y_repetidos() {
    let ctrl = egui::Modifiers::COMMAND;
    let (_d, docs, mut h) = with_folder(&[
        ("contrato.txt", "la renta"),
        ("minuta.txt", "se habló"),
        ("Copias/contrato (2).txt", "la renta"),
    ]);

    // Con el teclado: elegir, Ctrl+T, escribir y Enter crea la etiqueta.
    click_row(&mut h, "contrato.txt");
    h.key_press_modifiers(ctrl, Key::T);
    until(&mut h, "Etiquetar o ligar «contrato.txt»", true);
    h.run_steps(5);
    type_in(&mut h, "Urgente");
    h.key_press(Key::Enter);
    until(&mut h, "Urgente (1)", true);
    // Y un cliente, con el ratón.
    h.run_steps(3);
    type_in(&mut h, "Acme");
    until(&mut h, "Crear cliente «Acme»", true);
    h.get_by_label_contains("Crear cliente «Acme»").click();
    until(&mut h, "Acme (1)", true);
    until(&mut h, "Acme (Cliente)", true);
    h.get_by_label("Listo").click();
    until(&mut h, "Listo", false);

    // Se busca por su nombre, y la barra lateral filtra.
    h.key_press_modifiers(ctrl, Key::F);
    h.step();
    type_in(&mut h, "cliente:acme");
    until(&mut h, "1 resultado", true);
    h.key_press(Key::Escape);
    until(&mut h, "2 archivos", true);
    h.get_by_label("Acme (1)").click();
    until(&mut h, "1 resultado", true);

    // La búsqueda se guarda, con el filtro.
    h.key_press_modifiers(ctrl, Key::S);
    until(&mut h, "Guardar esta búsqueda", true);
    h.key_press(Key::Enter);
    until(&mut h, "Acme · Papeles", true);

    // El mapa también se queda con lo de la etiqueta, y los repetidos salen en lista desde él.
    h.key_press_modifiers(ctrl, Key::Num3);
    until(&mut h, "1 archivo · ", true);
    h.get_by_label("Archivos repetidos").click();
    until(&mut h, "1 grupo", true);
    until(&mut h, "Mapa de tamaños", false);
    h.key_press_modifiers(ctrl, Key::Num3);
    until(&mut h, "3 archivos · ", true);
    h.key_press_modifiers(ctrl, Key::Num1);
    h.get_by_label("Acme (1)").click();
    until(&mut h, "1 resultado", true);
    // Con Esc se quita, como cualquier filtro.
    h.key_press(Key::Escape);
    until(&mut h, "3 resultados", true);
    h.get_by_label("Acme (1)").click();
    until(&mut h, "1 resultado", true);

    // El archivo cambia de nombre y de lugar por fuera, y su cliente va con él.
    fs::create_dir(docs.join("2026")).unwrap();
    fs::rename(docs.join("contrato.txt"), docs.join("2026/firmado.txt")).unwrap();
    h.key_press(Key::F5);
    until(&mut h, "firmado.txt", true);
    until(&mut h, "Acme (1)", true);

    // Borrar la etiqueta pregunta, y quita el filtro si era ella.
    h.get_by_label("Acme (1)").click_secondary();
    until(&mut h, "Borrar…", true);
    h.get_by_label("Borrar…").click();
    until(&mut h, "¿Borrarla?", true);
    h.run_steps(5);
    h.get_by_label("Borrar").click();
    until(&mut h, "Acme (1)", false);

    // Los repetidos: se eligen las copias y se van a la papelera.
    h.get_by_label("Archivos repetidos").click();
    until(&mut h, "1 grupo", true);
    h.get_by_label("Elegir las copias").click();
    h.run_steps(3);
    // El que se iba a quedar desaparece por fuera: no se borra la única copia.
    fs::rename(docs.join("2026/firmado.txt"), docs.with_file_name("firmado.txt")).unwrap();
    h.key_press(Key::Delete);
    until(&mut h, "no se borró nada", true);
    assert!(docs.join("Copias/contrato (2).txt").exists());
    // Cada espera es un cambio que se ve: así ninguna se cumple con lo de antes.
    h.key_press(Key::F5);
    until(&mut h, "Sin encontrar", true);
    fs::rename(docs.with_file_name("firmado.txt"), docs.join("2026/firmado.txt")).unwrap();
    h.key_press(Key::F5);
    until(&mut h, "Sin encontrar", false);
    until(&mut h, "Urgente (1)", true);
    until(&mut h, "Buscar otra vez", true);
    h.get_by_label("Buscar otra vez").click();
    until(&mut h, "1 grupo", true);
    h.get_by_label("Elegir las copias").click();
    h.run_steps(3);
    h.key_press(Key::Delete);
    until(&mut h, "No hay repetidos", true);
    // Se queda el que tiene la etiqueta.
    assert!(docs.join("2026/firmado.txt").exists());
    let left =
        [docs.join("2026/firmado.txt"), docs.join("Copias/contrato (2).txt")].iter().filter(|p| p.exists()).count();
    assert_eq!(left, 1);
}

#[test]
fn permiso_para_asistentes() {
    let (d, _, mut h) = with_folder(&[("a.txt", "la renta")]);
    let dir = fs::canonicalize(d.path()).unwrap().join("indice");
    let ask = || iurefiles_mcp::bridge::ask(&dir, "buscar_archivos", &serde_json::json!({"consulta": "renta"}));
    let total = |r: Option<Result<serde_json::Value, _>>| {
        r.and_then(Result::ok).and_then(|v: serde_json::Value| v["total"].as_u64())
    };
    let _: Option<Result<_, iurefiles_mcp::Failure>> = ask();
    assert!(ask().is_none(), "apagado por omisión");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    until(&mut h, "ASISTENTES DE IA", true);
    let on = "Dejar que un asistente de este equipo";
    h.get_by_label_contains(on).focus();
    h.step();
    h.key_press(Key::Space);
    until(&mut h, "Todavía ninguna carpeta", true);
    assert!(matches!(ask(), Some(Err(_))), "sin carpetas no ve nada");
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Papeles").focus();
    h.step();
    h.key_press(Key::Space);
    until(&mut h, "Todavía ninguna carpeta", false);
    // El permiso vale ya; el texto puede tardar un poco en leerse.
    let start = Instant::now();
    while total(ask()) != Some(1) {
        assert!(start.elapsed() < Duration::from_secs(20), "el asistente no ve la carpeta permitida");
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    h.get_by_label_contains(on).focus();
    h.step();
    h.key_press(Key::Space);
    until(&mut h, "Cómo conectarlo", false);
    assert!(ask().is_none());
}

#[test]
fn mapa_y_palabras_de_tipo() {
    let big = "x".repeat(40_000);
    let (_d, docs, mut h) =
        with_folder(&[("v/a.mp4", &big), ("v/Enya.OrinocoFlow.mid", "MThd"), ("t/nota.txt", "hola")]);
    let ctrl = egui::Modifiers::COMMAND;
    // Se busca por su tipo con palabras, y se dice qué se entendió.
    h.key_press_modifiers(ctrl, Key::F);
    h.step();
    type_in(&mut h, "todos los archivos midi");
    until(&mut h, "Solo: .mid", true);
    until(&mut h, "1 resultado", true);
    h.key_press(Key::Escape);
    h.run_steps(3);

    // El tipo se quita desde su propia etiqueta, desde «Todos los tipos» o con Esc.
    h.get_by_label("Audio (1)").click();
    until(&mut h, "Quitar el filtro: Audio", true);
    h.get_by_label("Quitar el filtro: Audio").click();
    until(&mut h, "Quitar el filtro: Audio", false);
    h.get_by_label("Video (1)").click();
    until(&mut h, "Quitar el filtro: Video", true);
    h.get_by_label("Todos los tipos (3)").click();
    until(&mut h, "Quitar el filtro: Video", false);

    h.key_press_modifiers(ctrl, Key::Num3);
    until(&mut h, "Mapa de tamaños", true);
    until(&mut h, "3 archivos · 40 KB", true);
    // Aunque el mapa siga acomodándose, un clic cuenta.
    h.ctx.all_styles_mut(|s| s.animation_time = 1.0);
    h.get_by_label("Por tipo").click();
    until(&mut h, "Video 40 KB", true);
    // El archivo grande ocupa casi todo: un clic en medio lo elige.
    let at = h.get_by_label("Mapa de tamaños").rect().center();
    h.hover_at(at);
    h.drag_at(at);
    h.drop_at(at);
    until(&mut h, "a.mp4", true);
    until(&mut h, "Ver en su carpeta", true);
    // En capas sigue elegido.
    h.get_by_label("Capas").click();
    h.run_steps(40);
    until(&mut h, "Ver en su carpeta", true);
    // Desde su tarjeta se manda a la papelera, y desaparece del mapa.
    h.get_by_label("A la papelera").click();
    until(&mut h, "2 archivos · 8 B", true);
    until(&mut h, "Ver en su carpeta", false);
    assert!(!docs.join("v/a.mp4").exists());
}

#[test]
fn reuniones() {
    let d = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(d.path()).unwrap();
    let docs = root.join("Papeles");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("nota.txt"), "nada que ver").unwrap();
    let host = host(&root, None);
    {
        let s = Store::create(&host.dir, Some(&host.key)).unwrap();
        let c = iurefiles_engine::Config { sources: vec![docs], ..Default::default() };
        c.save(&s).unwrap();
    }
    let homes = homes(&host.dir);
    for d in [&homes.config, &homes.data, &homes.recordings] {
        fs::create_dir_all(d).unwrap();
    }
    let file = |n: &str, t: &str| {
        let p = homes.recordings.join(n);
        fs::write(&p, t).unwrap();
        p
    };
    let wav = file("Junta 7.wav", "x");
    file("Junta 7_minuta.md", "Entregar el dictamen");
    file(
        "Junta 7.srt",
        "1\n00:00:01,000 --> 00:00:03,000\nAna: hola\n\n2\n00:01:05,000 --> 00:01:09,000\nAna: el presupuesto queda en cinco mil\n\n",
    );
    let old = std::time::SystemTime::now() - Duration::from_secs(86_400);
    fs::File::options().write(true).open(file("Otra.wav", "x")).unwrap().set_modified(old).unwrap();
    let jobs = format!(
        r#"[{{"path":{:?},"durationSecs":125,"meta":{{"title":"Arranque con Acme","participants":"Ana\nLuis"}}}}]"#,
        wav.to_str().unwrap()
    );
    fs::write(homes.data.join("jobs.json"), jobs).unwrap();

    let mut h = window(Arc::clone(&host));
    until(&mut h, "Reuniones (2)", true);
    h.get_by_label("Reuniones (2)").click();
    until(&mut h, "2 reuniones", true);
    // Se busca en lo que se dijo; queda elegida, con la frase a la vista.
    type_in(&mut h, "presup");
    until(&mut h, "1 reunión", true);
    until(&mut h, "1:05 Ana: el presupuesto queda en cinco mil", true);
    until(&mut h, "Ana, Luis", true);
    h.get_by_label("Minuta").click();
    until(&mut h, "Entregar el dictamen", true);
    h.get_by_label("Transcripción").click();
    until(&mut h, "0:01 Ana: hola", true);
    h.get_by_label("0:01 Ana: hola").click();
    until(&mut h, "0:01 / –:––", true);

    // Los nombres de sus archivos van juntos.
    h.key_press(Key::F2);
    until(&mut h, "Cámbiale el nombre en IureTranscribe", true);
    h.key_press(Key::Escape);
    until(&mut h, "2 reuniones", true);
    #[cfg(target_os = "linux")]
    {
        // A la papelera se va completa, y vuelve completa.
        let files = || fs::read_dir(&homes.recordings).unwrap().count();
        h.key_press(Key::ArrowDown);
        until(&mut h, "Resultados, 2 elementos, 1 seleccionados", true);
        h.key_press(Key::Delete);
        until(&mut h, "Deshacer", true);
        assert_eq!(files(), 1);
        until(&mut h, "Reuniones (1)", true);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        until(&mut h, "Reuniones (2)", true);
        assert_eq!(files(), 4);
    }
    h.get_by_label("Incluir en todas las búsquedas").click();
    until(&mut h, "Incluir en todas las búsquedas", false);
    until(&mut h, "Al día", true);
    h.get_by_label("Todas (5)").click();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    h.step();
    type_in(&mut h, "presupuesto");
    until(&mut h, "1 resultado", true);
    // Desde una búsqueda cualquiera, la transcripción lleva a su grabación.
    until(&mut h, "Con su grabación", true);
    h.get_by_label("Con su grabación").click();
    until(&mut h, "1:05 Ana: el presupuesto queda en cinco mil", true);
}

/// Un IureDesk de mentira con dos buzones y dos anexos.
fn fake_desk(dir: &Path) {
    use std::io::{BufRead as _, Write as _};
    fs::create_dir_all(dir).unwrap();
    let sock = dir.join("s");
    let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let say = format!(r#"{{"v":1,"token":"t","store":"/s","transport":"unix","path":{sock:?}}}"#);
    fs::write(dir.join("bridge-1.json"), say).unwrap();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut q = String::new();
            std::io::BufReader::new(&c).read_line(&mut q).unwrap();
            let a = if q.contains("buzones") {
                r#"{"buzones":[{"id":1,"nombre":"Trabajo","correo":"yo@trabajo.mx"},{"id":2,"nombre":"Casa","correo":"yo@casa.mx"}]}"#
            } else if q.contains("exportar") {
                let to = q.split(r#""archivo":""#).nth(1).unwrap().split('"').next().unwrap();
                fs::write(to, if to.ends_with("sh") { "rm" } else { "la renta del local" }).unwrap();
                "{}"
            } else {
                r#"{"anexos":[
                {"mensaje":1,"numero":0,"cuenta":1,"nombre":"contrato.txt","tipo":"text/plain","bytes":18,"fecha":1700000000,"de":"Ana Ruiz","correo":"ana@acme.mx","asunto":"Arrendamiento","enviado":false,"id":"1@acme.mx"},
                {"mensaje":2,"numero":0,"cuenta":1,"nombre":"instala.sh","tipo":"text/plain","bytes":2,"fecha":1700000500,"de":null,"correo":"x@y.z","asunto":"Abre esto","enviado":false,"id":null}
                ],"siguiente":null}"#
            };
            writeln!(c, r#"{{"ok":true,"kind":"data","value":{}}}"#, a.replace('\n', "")).unwrap();
        }
    });
}

#[test]
fn anexos_del_correo() {
    let d = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(d.path()).unwrap();
    let docs = root.join("Papeles");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("ya.txt"), "la renta del local").unwrap();
    let host = host(&root, None);
    {
        let s = Store::create(&host.dir, Some(&host.key)).unwrap();
        let c = iurefiles_engine::Config { sources: vec![docs], ..Default::default() };
        c.save(&s).unwrap();
    }
    fake_desk(&root.join("iuredesk"));
    let mut h = window(Arc::clone(&host));
    // Nada se ve hasta elegir de qué buzones.
    until(&mut h, "Anexos del correo", true);
    h.get_by_label("Anexos del correo").click();
    until(&mut h, "¿De qué buzones quieres ver los anexos?", true);
    h.get_by_label("Trabajo").click();
    until(&mut h, "Anexos del correo (2)", true);
    h.get_by_label("Ver los anexos").click();
    until(&mut h, "Resultados, 2 elementos", true);
    until(&mut h, "Arrendamiento", true);
    until(&mut h, "Por leer", false);

    // Se busca por lo que dicen; el elegido se ve, y se sabe de quién es y que ya lo tengo.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    h.step();
    type_in(&mut h, "renta");
    until(&mut h, "1 anexo", true);
    until(&mut h, "Ya lo tienes en", true);
    until(&mut h, "Ver el correo", true);
    until(&mut h, "la renta del local", true);
    // Vive en el correo: aquí no se borra ni cambia de nombre.
    h.key_press(Key::F2);
    until(&mut h, "Vive en tu correo", true);
    h.get_by_label("Ana Ruiz").click();
    until(&mut h, "Resultados, 1 elementos", true);
    until(&mut h, "Ana Ruiz ⏷", true);
    // Al archivo igual se llega con un clic.
    until(&mut h, "Ya lo tienes en", true);
    h.get_all_by_label_contains("ya.txt").next().unwrap().click();
    until(&mut h, "Resultados, 1 elementos, 1 seleccionados", true);
    until(&mut h, "Ver el correo", false);

    // Un programa no se abre desde aquí.
    h.get_by_label("Anexos del correo (2)").click();
    until(&mut h, "Resultados, 2 elementos", true);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::F);
    h.step();
    type_in(&mut h, "instala");
    until(&mut h, "1 anexo", true);
    h.key_press(Key::Enter);
    until(&mut h, "Es un programa o trae macros", true);

    // Apagarlo borra lo suyo.
    h.get_by_label("Buzones").click();
    until(&mut h, "¿De qué buzones quieres ver los anexos?", true);
    h.get_by_label("Trabajo").click();
    until(&mut h, "Anexos del correo", true);
    let start = Instant::now();
    while host.dir.join("correo").exists() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// IureDesk pregunta por los archivos de alguien: solo con permiso, y puede pedir verlos aquí.
#[test]
fn permiso_para_iuredesk() {
    let d = tempfile::tempdir().unwrap();
    // IureDesk está en el equipo.
    fs::create_dir_all(d.path().join("correo")).unwrap();
    let (d, _, mut h) = with_folder_at(d, &[("a.txt", "la renta"), ("b.txt", "otra cosa")]);
    let dir = fs::canonicalize(d.path()).unwrap().join("indice");
    let ask = |op: &str, args| iurefiles_mcp::bridge::ask_as(&dir, Some("iuredesk"), op, &args);
    let mail = || serde_json::json!({"fichas": [{"tipo": "cliente", "nombre": "Acme"}]});
    assert_eq!(ask("archivos", mail()).unwrap().unwrap()["apagado"], true);
    click_row(&mut h, "a.txt");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::T);
    until(&mut h, "Etiquetar o ligar «a.txt»", true);
    h.run_steps(5);
    type_in(&mut h, "Acme");
    until(&mut h, "Crear cliente «Acme»", true);
    h.get_by_label_contains("Crear cliente «Acme»").click();
    until(&mut h, "Acme (1)", true);
    h.get_by_label("Listo").click();
    h.run_steps(3);

    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Comma);
    until(&mut h, "ASISTENTES DE IA", true);
    let on = "Mostrar en IureDesk, junto a cada correo, los archivos que ya ligué";
    until(&mut h, on, true);
    h.get_by_label(on).focus();
    h.step();
    h.key_press(Key::Space);
    h.run_steps(3);
    let v = ask("archivos", mail()).unwrap().unwrap();
    let g = &v["grupos"][0];
    assert_eq!((&g["nombre"], &g["total"], &g["archivos"][0]["nombre"]), (&"Acme".into(), &1.into(), &"a.txt".into()));
    assert!(!matches!(iurefiles_mcp::bridge::ask(&dir, "archivos", &mail()), Some(Ok(_))), "no es de asistentes");
    // Pide verlos: se cierran los ajustes y solo queda lo de Acme.
    ask("mostrar", serde_json::json!({"id": g["id"]})).unwrap().unwrap();
    until(&mut h, "ASISTENTES DE IA", false);
    until(&mut h, "a.txt", true);
    until(&mut h, "b.txt", false);
    // Y pedir el permiso abre los ajustes.
    ask("permiso", serde_json::json!({})).unwrap().unwrap();
    until(&mut h, on, true);
}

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
use iurefiles_ui::{Blocked, Core, FilesApp, Host};

const WORKER: &str = r#"while read -r l; do
    p=$(echo "$l" | sed 's/.*"path":"\([^"]*\)".*/\1/')
    case "$l" in *'"view":true'*)
        echo "{\"Ok\":{\"text\":\"$(cat "$p")\",\"encoding\":\"UTF-8\"}}"; continue ;;
    esac
    echo "{\"status\":\"leido\",\"text\":\"$(cat "$p")\",\"truncated\":false,\"error\":null}"
done"#;

struct TestHost {
    dir: PathBuf,
    key: StoreKey,
    wiped: AtomicUsize,
    /// Falla así la primera vez.
    first: std::sync::Mutex<Option<Blocked>>,
}

impl Host for TestHost {
    fn open(&self, wake: Wake) -> Result<Core, Blocked> {
        if let Some(b) = self.first.lock().unwrap().take() {
            return Err(b);
        }
        let store = Store::create(&self.dir, Some(&self.key)).map_err(|e| Blocked::Other(e.to_string()))?;
        store.set_meta("interfaz", r#"{"lang":"es"}"#).unwrap();
        let worker = WorkerCommand { program: "/bin/sh".into(), args: vec!["-c".into(), WORKER.into()] };
        let media = iurefiles_media::Launch { program: "/bin/false".into(), args: Vec::new() };
        Core::start(store, &self.dir, ReadOptions::new(worker), media, wake).map_err(|e| Blocked::Other(e.to_string()))
    }

    fn wipe(&self) -> Result<(), String> {
        self.wiped.fetch_add(1, Ordering::Relaxed);
        if Store::exists(&self.dir) { Store::destroy(&self.dir).map_err(|e| e.to_string()) } else { Ok(()) }
    }

    fn index_dir(&self) -> PathBuf {
        self.dir.clone()
    }
}

fn host(dir: &Path, first: Option<Blocked>) -> Arc<TestHost> {
    let key = StoreKey::generate().unwrap();
    Arc::new(TestHost { dir: dir.join("indice"), key, wiped: AtomicUsize::new(0), first: first.into() })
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
    h.get_by_label("Quitar búsqueda y filtros").click();
    until(&mut h, "3 resultados", true);

    // Un operador mal escrito se explica.
    type_in(&mut h, "antes:ayer");
    until(&mut h, "ayer", true);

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

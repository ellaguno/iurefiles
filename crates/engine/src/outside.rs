//! Lo que hacen otros programas ya instalados: IureProject lee los planes de MS Project y Blender
//! dibuja una escena.
//!
//! Son programas en los que el usuario ya confía, pero abren archivos que no: corren con tiempo y
//! memoria contados, con prioridad baja, sin guiones del archivo y escribiendo en una carpeta
//! temporal que se borra al terminar.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use iurefiles_extract::card::Card;
use iurefiles_extract::pool::Pictures;
use iurefiles_extract::view::{View, ViewKind};

const PLAN_TIME: Duration = Duration::from_secs(20);
const DRAW_TIME: Duration = Duration::from_secs(60);
/// Memoria de verdad, no reservada: Blender reserva mucho más de lo que usa.
const MAX_MEMORY: u64 = 4 * 1024 * 1024 * 1024;
const MAX_PICTURE: u64 = 32 * 1024 * 1024;

type Halt<'a> = &'a dyn Fn() -> bool;

/// Los planes que solo entiende IureProject.
pub fn is_plan(ext: &str) -> bool {
    matches!(ext, "mpp" | "mpt" | "mpx")
}

/// ¿Está instalado Blender?
pub fn blender() -> Option<&'static Path> {
    static AT: OnceLock<Option<PathBuf>> = OnceLock::new();
    AT.get_or_init(|| {
        let mut also = vec![PathBuf::from("/Applications/Blender.app/Contents/MacOS/Blender")];
        if let Some(p) = std::env::var_os("ProgramFiles") {
            // Cada versión tiene su carpeta; sirve la más nueva.
            let mut v = inside(&PathBuf::from(p).join("Blender Foundation"));
            v.sort();
            also.extend(v.into_iter().rev().map(|d| d.join("blender.exe")));
        }
        find("blender", also)
    })
    .as_deref()
}

/// No se recuerda: se puede instalar mientras la ventana está abierta.
fn iureproject() -> Option<PathBuf> {
    let name = "iureproject-cli";
    let mut also = vec![PathBuf::from("/Applications/IureProject.app/Contents/MacOS").join(name)];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        also.push(home.join(".local/bin").join(name));
        // Donde lo deja iureApps si no hay paquete para el sistema.
        let apps = home.join(".local/share/iureapps/apps/iureproject");
        also.push(apps.join(name));
        also.extend(inside(&apps).into_iter().flat_map(|d| [d.join(name), d.join("bin").join(name)]));
    }
    find(name, also)
}

fn inside(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

fn find(name: &str, also: Vec<PathBuf>) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    // Una ruta relativa buscaría en la carpeta actual.
    let dirs = std::env::split_paths(&path).filter(|d| d.is_absolute()).map(|d| d.join(&name));
    dirs.chain(also).find(|p| p.is_file())
}

/// Un plan de MS Project, convertido por IureProject y leído como los suyos.
pub fn plan(pictures: &mut Pictures, path: &Path, halt: Halt<'_>) -> Result<Option<View>, String> {
    let Some(cli) = iureproject() else {
        let card = Card { facts: vec![("falta".into(), "IureProject".into())], ..Card::default() };
        return Ok(Some(View {
            kind: ViewKind::Ficha,
            format: Some("mpp".into()),
            card: Some(Box::new(card)),
            ..View::default()
        }));
    };
    let dir = temp()?;
    let out = dir.path().join("plan.iurp");
    let mut c = Command::new(cli);
    c.arg("convert").arg(path).arg(&out).current_dir(dir.path()).env_remove("IUREPROJECT_PASSWORD");
    if !run(c, PLAN_TIME, halt)? {
        return Ok(None);
    }
    let mut v = pictures.view(&out, "iurp", halt)?;
    if let Some(v) = &mut v {
        v.format = Some("mpp".into());
    }
    Ok(v)
}

/// Un cuadro de la escena con el motor de trabajo de Blender: sin luces, texturas ni efectos.
const SCRIPT: &str = r"
import bpy, sys
from mathutils import Vector
s = bpy.context.scene
r = s.render
r.engine = 'BLENDER_WORKBENCH'
r.filepath = sys.argv[-1]
r.image_settings.file_format = 'PNG'
r.resolution_x, r.resolution_y, r.resolution_percentage = 800, 600, 100
r.use_compositing = r.use_sequencer = False
r.use_simplify, r.simplify_subdivision_render = True, 1
s.display.render_aa = '8'
s.display.shading.light = 'STUDIO'
if not s.camera:
    c = bpy.data.objects.new('IureFiles', bpy.data.cameras.new('IureFiles'))
    s.collection.objects.link(c)
    s.camera = c
    c.rotation_euler = (1.1, 0, 0.7)
    bpy.context.view_layer.update()
    seen = [o for o in s.objects if o.type in {'MESH', 'CURVE', 'SURFACE', 'FONT', 'META'}]
    points = [v for o in seen for b in o.bound_box for v in o.matrix_world @ Vector(b)]
    if points:
        c.location = c.camera_fit_coords(bpy.context.evaluated_depsgraph_get(), points)[0]
        c.data.clip_end = 1e5
bpy.ops.render.render(write_still=True)
";

/// La escena dibujada por Blender, en PNG.
pub fn draw(path: &Path, halt: Halt<'_>) -> Result<Option<Vec<u8>>, String> {
    let program = blender().ok_or("Blender no está instalado")?;
    let dir = temp()?;
    let (script, out) = (dir.path().join("dibujar.py"), dir.path().join("escena.png"));
    std::fs::write(&script, SCRIPT).map_err(|e| e.to_string())?;
    let mut c = Command::new(program);
    // Los guiones que traiga el archivo no se ejecutan, ni la configuración del usuario se toca.
    c.args(["--background", "--factory-startup", "--disable-autoexec", "-noaudio"]);
    c.arg(path).arg("--python").arg(&script).arg("--").arg(&out);
    c.current_dir(dir.path()).env("TMPDIR", dir.path());
    if !run(c, DRAW_TIME, halt)? {
        return Ok(None);
    }
    let size = std::fs::metadata(&out).map_err(|_| "Blender no pudo dibujarlo")?.len();
    if size > MAX_PICTURE {
        return Err("demasiado grande".into());
    }
    std::fs::read(&out).map(Some).map_err(|e| e.to_string())
}

pub(crate) const PREFIX: &str = "iurefiles-";

/// Una carpeta que se borra sola y que nadie más puede ver; en memoria si el sistema tiene dónde.
pub(crate) fn temp() -> Result<Temp, String> {
    let mut b = tempfile::Builder::new();
    b.prefix(PREFIX);
    #[cfg(unix)]
    b.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let own = std::env::var_os("XDG_RUNTIME_DIR").and_then(|d| b.tempdir_in(d).ok());
    let dir = own.map_or_else(|| b.tempdir(), Ok).map_err(|e| e.to_string())?;
    // Con otro nombre hasta que está tomado: sin él, `sweep` no la toca.
    let (new, used) = (dir.path().join("nueva"), dir.path().join(IN_USE));
    let lock = File::create(&new).and_then(|f| f.lock().and(std::fs::rename(&new, used)).map(|()| f));
    Ok(Temp { _lock: lock.map_err(|e| e.to_string())?, dir })
}

const IN_USE: &str = "en-uso";

/// La carpeta de `temp`. Se suelta antes de borrarla: Windows no borra un archivo tomado.
pub(crate) struct Temp {
    _lock: File,
    dir: tempfile::TempDir,
}

impl Temp {
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// Borra las carpetas que dejó un cierre de golpe. Las de otro proceso vivo están tomadas.
pub(crate) fn sweep() {
    let Ok(mine) = temp() else { return };
    let Some(owner) = owner(mine.path()) else { return };
    for parent in std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).into_iter().chain([std::env::temp_dir()]) {
        for e in std::fs::read_dir(parent).into_iter().flatten().flatten() {
            let (dir, name) = (e.path(), e.file_name());
            if !name.to_string_lossy().starts_with(PREFIX) || self::owner(&dir) != Some(owner) {
                continue;
            }
            let free = File::open(dir.join(IN_USE)).is_ok_and(|f| f.try_lock().is_ok());
            if free {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
}

/// De quién es una carpeta; nada si no lo es. Una ajena no se toca ni se mira por dentro.
fn owner(dir: &Path) -> Option<u32> {
    let m = std::fs::symlink_metadata(dir).ok().filter(std::fs::Metadata::is_dir)?;
    #[cfg(unix)]
    return Some(std::os::unix::fs::MetadataExt::uid(&m));
    #[cfg(not(unix))]
    return Some(u32::from(!m.is_dir()));
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Espera a que termine. `Ok(false)`: se abandonó porque ya no hace falta.
fn run(mut c: Command, time: Duration, halt: Halt<'_>) -> Result<bool, String> {
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut p = Running(c.spawn().map_err(|e| e.to_string())?);
    let start = Instant::now();
    loop {
        if let Some(s) = p.0.try_wait().map_err(|e| e.to_string())? {
            return if s.success() { Ok(true) } else { Err("el programa no pudo abrirlo".into()) };
        }
        if halt() {
            return Ok(false);
        }
        if start.elapsed() > time {
            return Err("tardó demasiado".into());
        }
        if memory(p.0.id()).is_some_and(|m| m > MAX_MEMORY) {
            return Err("necesita demasiada memoria".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// La memoria que ocupa un proceso, donde se puede saber sin más.
fn memory(pid: u32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb = s.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    Some(kb.split_whitespace().next()?.parse::<u64>().ok()? * 1024)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn se_detiene_lo_que_tarda_o_ya_no_hace_falta() {
        let sleep = || {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        let start = Instant::now();
        assert!(run(sleep(), Duration::from_millis(100), &|| false).is_err());
        assert_eq!(run(sleep(), Duration::from_secs(20), &|| true), Ok(false));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(run(Command::new("true"), Duration::from_secs(5), &|| false), Ok(true));
        assert!(run(Command::new("false"), Duration::from_secs(5), &|| false).is_err());
    }
}

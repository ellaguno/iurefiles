//! El lado de la ventana: qué cuadro toca, cuánto lleva y las órdenes del usuario.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::Picture;
use crate::sound::{self, Sink};
use crate::worker::{Head, Info, Request, What};

/// Cuadros listos por adelantado.
const FRAMES: usize = 6;
/// Sonido entregado por adelantado, en segundos.
const AHEAD: f64 = 0.12;
/// Con este retraso del video se salta a donde va el sonido.
const LATE: f64 = 1.5;
/// Lado más grande que se acepta del otro proceso.
const MAX_SIDE: u32 = 4096;

type Wake = Arc<dyn Fn() + Send + Sync>;
type OpenSink = Arc<dyn Fn(u32, u16) -> Option<Box<dyn Sink>> + Send + Sync>;

/// Cómo arrancar el proceso que decodifica.
#[derive(Clone, Debug)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

/// Lo que la ventana dibuja.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub playing: bool,
    pub ended: bool,
    /// Todavía no hay nada que enseñar.
    pub loading: bool,
    pub position: f64,
    pub duration: Option<f64>,
    /// Por qué no se ve, por qué no se oye.
    pub no_video: Option<String>,
    pub no_audio: Option<String>,
    /// Este equipo no alcanza a decodificarlo a tiempo.
    pub slow: bool,
}

/// Una de las dos mitades: imagen o sonido.
#[derive(Default)]
struct Half {
    info: Option<Head>,
    /// Lista para empezar.
    ready: bool,
    done: bool,
    /// Hasta dónde llegó, en segundos.
    end: f64,
}

impl Half {
    fn absent() -> Self {
        Self { ready: true, done: true, ..Self::default() }
    }

    fn duration(&self) -> Option<f64> {
        self.info.as_ref()?.as_ref().ok()?.duration
    }

    fn error(&self) -> Option<String> {
        self.info.as_ref()?.as_ref().err().cloned()
    }
}

/// Una salida que no suena.
struct Nowhere;

impl Sink for Nowhere {
    fn write(&mut self, _: &[i16]) -> bool {
        true
    }
    fn quiet(&mut self) {}
}

struct Inner {
    base: f64,
    /// Desde cuándo corre el reloj; `None`, detenido.
    since: Option<Instant>,
    want: bool,
    volume: f32,
    video: Half,
    audio: Half,
    frames: VecDeque<(f64, Picture)>,
    /// Los procesos, para detenerlos desde fuera.
    children: Vec<Child>,
    quit: bool,
    /// Este equipo no tiene por dónde sonar.
    mute: bool,
}

impl Inner {
    fn now(&self) -> f64 {
        self.base + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64())
    }

    fn hold(&mut self) {
        self.base = self.now();
        self.since = None;
    }

    /// El reloj arranca cuando las dos mitades están listas, para que empiecen juntas.
    fn start_if_ready(&mut self) {
        if self.want && self.since.is_none() && self.video.ready && self.audio.ready {
            self.since = Some(Instant::now());
        }
    }
}

struct Shared {
    inner: Mutex<Inner>,
    changed: Condvar,
    wake: Wake,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, g: MutexGuard<'a, Inner>, time: Duration) -> MutexGuard<'a, Inner> {
        self.changed.wait_timeout(g, time).unwrap_or_else(PoisonError::into_inner).0
    }

    fn tell(&self) {
        self.changed.notify_all();
        (self.wake)();
    }
}

/// Reproduce un archivo. Al soltarlo se detiene todo.
pub struct Player {
    launch: Launch,
    path: PathBuf,
    /// Lado mayor de la imagen, si es un video.
    px: Option<u32>,
    wake: Wake,
    sink: OpenSink,
    now: Arc<Shared>,
    duration: Option<f64>,
    ended: bool,
    skips: usize,
    /// Lo que se sabía antes de saltar, para no parpadear.
    known: (Option<String>, Option<String>),
}

impl Player {
    /// Prepara el archivo, en pausa y con el primer cuadro a la vista.
    pub fn open(launch: Launch, path: &Path, px: Option<u32>, wake: Wake) -> Self {
        Self::with_sink(launch, path, px, wake, Arc::new(sound::open))
    }

    /// Igual, pero el sonido no va a ninguna parte. Para pruebas.
    #[doc(hidden)]
    pub fn silent(launch: Launch, path: &Path, px: Option<u32>, wake: Wake) -> Self {
        Self::with_sink(launch, path, px, wake, Arc::new(|_, _| Some(Box::new(Nowhere))))
    }

    /// Como en un equipo sin salida de sonido, para las pruebas.
    #[doc(hidden)]
    pub fn deaf(launch: Launch, path: &Path, px: Option<u32>, wake: Wake) -> Self {
        Self::with_sink(launch, path, px, wake, Arc::new(|_, _| None))
    }

    fn with_sink(launch: Launch, path: &Path, px: Option<u32>, wake: Wake, sink: OpenSink) -> Self {
        let now = begin(&launch, path, px, 0.0, false, 1.0, &wake, &sink);
        Self {
            launch,
            path: path.into(),
            px,
            wake,
            sink,
            now,
            duration: None,
            ended: false,
            skips: 0,
            known: (None, None),
        }
    }

    pub fn set_playing(&mut self, on: bool) {
        if on && self.ended {
            self.restart(0.0, true);
            return;
        }
        let mut g = self.now.lock();
        g.want = on;
        if on {
            g.start_if_ready()
        } else {
            g.hold()
        }
        drop(g);
        self.now.tell();
    }

    pub fn toggle(&mut self) {
        let on = self.now.lock().want && !self.ended;
        self.set_playing(!on);
    }

    /// Salta a ese segundo.
    pub fn seek(&mut self, to: f64) {
        let to = to.clamp(0.0, self.duration.map_or(f64::MAX, |d| (d - 0.1).max(0.0)));
        let playing = self.now.lock().want && !self.ended;
        self.skips = 0;
        self.restart(to, playing);
    }

    fn restart(&mut self, at: f64, playing: bool) {
        let volume = self.volume();
        end(&self.now);
        self.ended = false;
        self.now = begin(&self.launch, &self.path, self.px, at, playing, volume, &self.wake, &self.sink);
    }

    /// De 0 a 1.
    pub fn volume(&self) -> f32 {
        self.now.lock().volume
    }

    pub fn set_volume(&mut self, v: f32) {
        self.now.lock().volume = v.clamp(0.0, 1.0);
    }

    /// El cuadro que toca, si cambió desde la última vez.
    pub fn picture(&mut self) -> Option<Picture> {
        let mut g = self.now.lock();
        let now = g.now();
        let still = g.since.is_none();
        let mut out = None;
        let mut at = now;
        // Detenido se enseña el primero que llegue: es el del momento al que se saltó.
        while g.frames.front().is_some_and(|(t, _)| *t <= now || still && out.is_none() && g.video.end == 0.0) {
            if let Some((t, p)) = g.frames.pop_front() {
                (at, out) = (t, Some(p));
            }
        }
        if out.is_some() {
            g.video.end = at.max(f64::MIN_POSITIVE);
            self.now.changed.notify_all();
        }
        let late = out.is_some() && now - at > LATE && !g.video.done;
        let playing = g.want;
        drop(g);
        if late && self.skips < 3 {
            self.skips += 1;
            self.restart(now + 0.5, playing);
        }
        out
    }

    /// Cuánto falta para volver a dibujar; `None` si no hace falta.
    pub fn next(&self) -> Option<Duration> {
        let g = self.now.lock();
        g.since?;
        let left = g.frames.front().map_or(0.1, |(t, _)| t - g.now());
        Some(Duration::from_secs_f64(left.clamp(0.002, 0.1)))
    }

    pub fn state(&mut self) -> State {
        let mut g = self.now.lock();
        let known = [&g.video, &g.audio].into_iter().filter_map(Half::duration).reduce(f64::max);
        if known.is_some() {
            self.duration = known;
        }
        let now = g.now();
        let over = g.video.done && g.audio.done && g.frames.is_empty() && now >= g.video.end.max(g.audio.end);
        if over && g.since.is_some() {
            g.hold();
            g.want = false;
            self.ended = true;
        }
        if g.video.info.is_some() {
            self.known.0 = g.video.error();
        }
        if g.audio.info.is_some() {
            self.known.1 = g.audio.error().or_else(|| g.mute.then(|| "no hay salida de sonido".into()));
        }
        let position = if self.ended { self.duration.unwrap_or(now) } else { now };
        State {
            playing: g.want,
            ended: self.ended,
            loading: !g.video.ready || g.want && g.since.is_none(),
            position: self.duration.map_or(position, |d| position.min(d)),
            duration: self.duration,
            no_video: self.known.0.clone(),
            no_audio: self.known.1.clone(),
            slow: self.skips >= 3,
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        end(&self.now);
    }
}

#[allow(clippy::too_many_arguments)]
fn begin(
    launch: &Launch,
    path: &Path,
    px: Option<u32>,
    at: f64,
    want: bool,
    volume: f32,
    wake: &Wake,
    sink: &OpenSink,
) -> Arc<Shared> {
    let inner = Inner {
        base: at,
        since: None,
        want,
        volume,
        video: if px.is_some() { Half::default() } else { Half::absent() },
        audio: Half::default(),
        frames: VecDeque::new(),
        children: Vec::new(),
        quit: false,
        mute: false,
    };
    let s = Arc::new(Shared { inner: Mutex::new(inner), changed: Condvar::new(), wake: Arc::clone(wake) });
    let ask = |what| Request { path: path.to_path_buf(), what, start: at };
    if let Some(px) = px {
        let (s, launch, r) = (Arc::clone(&s), launch.clone(), ask(What::Video { px }));
        std::thread::spawn(move || {
            let e = connect(&s, &launch, &r).and_then(|(i, out)| {
                s.lock().video.info = Some(Ok(i));
                video(&s, out)
            });
            finish(&s, e, |g| &mut g.video);
        });
    }
    let (t, launch, r, sink) = (Arc::clone(&s), launch.clone(), ask(What::Audio), Arc::clone(sink));
    std::thread::spawn(move || {
        let e = connect(&t, &launch, &r).and_then(|(i, out)| {
            t.lock().audio.info = Some(Ok(i));
            audio(&t, i, out, at, &sink)
        });
        finish(&t, e, |g| &mut g.audio);
    });
    s
}

fn finish(s: &Shared, r: Result<(), String>, half: impl Fn(&mut Inner) -> &mut Half) {
    let mut g = s.lock();
    let h = half(&mut g);
    if let Err(e) = r {
        h.info = Some(Err(e));
    }
    (h.ready, h.done) = (true, true);
    g.start_if_ready();
    drop(g);
    s.tell();
}

fn end(s: &Shared) {
    let mut g = s.lock();
    g.quit = true;
    g.since = None;
    g.frames.clear();
    let children = std::mem::take(&mut g.children);
    drop(g);
    s.changed.notify_all();
    for mut c in children {
        let _ = c.kill();
        let _ = c.wait();
    }
}

type Out = BufReader<std::process::ChildStdout>;

fn connect(s: &Shared, launch: &Launch, r: &Request) -> Result<(Info, Out), String> {
    let mut command = Command::new(&launch.program);
    command.args(&launch.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Sin ventana de consola.
        command.creation_flags(0x0800_0000);
    }
    let line = serde_json::to_string(r).map_err(|_| "el nombre no es Unicode")?;
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let mut g = s.lock();
    if g.quit {
        let _ = child.kill();
        let _ = child.wait();
        return Err(String::new());
    }
    g.children.push(child);
    drop(g);
    let (Some(mut stdin), Some(stdout)) = (stdin, stdout) else { return Err("sin tubería".into()) };
    writeln!(stdin, "{line}").map_err(|e| e.to_string())?;
    drop(stdin);
    let mut out = BufReader::with_capacity(256 * 1024, stdout);
    let mut head = String::new();
    out.by_ref().take(4096).read_line(&mut head).map_err(|e| e.to_string())?;
    let head: Head = serde_json::from_str(&head).map_err(|_| "el decodificador se detuvo")?;
    head.map(|i| (i, out))
}

fn video(s: &Shared, mut out: Out) -> Result<(), String> {
    let mut head = [0u8; 16];
    while out.read_exact(&mut head).is_ok() {
        let [t0, t1, t2, t3, t4, t5, t6, t7, w0, w1, w2, w3, h0, h1, h2, h3] = head;
        let at = f64::from_le_bytes([t0, t1, t2, t3, t4, t5, t6, t7]);
        let (w, h) = (u32::from_le_bytes([w0, w1, w2, w3]), u32::from_le_bytes([h0, h1, h2, h3]));
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || !at.is_finite() {
            return Err("respuesta inválida".into());
        }
        let mut rgba = vec![0; w as usize * h as usize * 4];
        if out.read_exact(&mut rgba).is_err() {
            break;
        }
        let mut g = s.lock();
        while g.frames.len() >= FRAMES && !g.quit {
            g = s.wait(g, Duration::from_millis(200));
        }
        if g.quit {
            return Ok(());
        }
        g.frames.push_back((at, Picture { width: w as usize, height: h as usize, rgba }));
        let first = !std::mem::replace(&mut g.video.ready, true);
        g.start_if_ready();
        drop(g);
        if first {
            s.tell();
        }
    }
    Ok(())
}

fn audio(s: &Shared, i: Info, mut out: Out, from: f64, open: &OpenSink) -> Result<(), String> {
    let channels = usize::from(i.channels);
    if !(1..=2).contains(&channels) || !(1000..=400_000).contains(&i.rate) {
        return Err("respuesta inválida".into());
    }
    // Veintitantas milésimas por vuelta.
    let mut bytes = vec![0u8; (i.rate as usize / 40) * channels * 2];
    let mut sink: Option<Box<dyn Sink>> = None;
    let mut at = from;
    loop {
        let n = fill(&mut out, &mut bytes);
        let block = bytes.get(..n - n % (channels * 2)).unwrap_or_default();
        if block.is_empty() {
            break;
        }
        let mut g = s.lock();
        // Espera a que se quiera oír; la salida no se abre antes.
        while !g.quit && !(g.want && sink.is_none() || g.since.is_some() && at <= g.now() + AHEAD) {
            if g.since.is_none()
                && let Some(k) = &mut sink
            {
                k.quiet();
            }
            let left = if g.since.is_some() { (at - AHEAD - g.now()).clamp(0.002, 0.2) } else { 0.2 };
            g = s.wait(g, Duration::from_secs_f64(left));
        }
        if g.quit {
            return Ok(());
        }
        if sink.is_none() {
            drop(g);
            let out = open(i.rate, i.channels);
            g = s.lock();
            // Sin salida el tiempo corre igual: una transcripción se puede seguir en silencio.
            g.mute = out.is_none();
            sink = Some(out.unwrap_or_else(|| Box::new(Nowhere)));
            g.audio.ready = true;
            g.start_if_ready();
            s.tell();
        }
        let volume = g.volume;
        drop(g);
        let samples: Vec<i16> = block
            .chunks_exact(2)
            .map(|b| match b {
                [a, b] => (f32::from(i16::from_le_bytes([*a, *b])) * volume) as i16,
                _ => 0,
            })
            .collect();
        if !sink.as_mut().is_some_and(|k| k.write(&samples)) {
            return Err("la salida de sonido se cerró".into());
        }
        at += samples.len() as f64 / channels as f64 / f64::from(i.rate);
        s.lock().audio.end = at;
    }
    // Lo último entregado todavía está sonando.
    let mut g = s.lock();
    while sink.is_some() && !g.quit && g.now() < at + 0.2 {
        g = s.wait(g, Duration::from_millis(50));
        g.audio.done = true;
    }
    Ok(())
}

/// Llena `buf` hasta donde alcance el archivo.
fn fill(out: &mut impl Read, buf: &mut [u8]) -> usize {
    let mut n = 0;
    while let Some(rest) = buf.get_mut(n..).filter(|r| !r.is_empty()) {
        match out.read(rest) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    n
}

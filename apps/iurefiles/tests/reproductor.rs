//! El reproductor con el proceso de verdad, sin tarjeta de sonido.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iurefiles_media::{Launch, Picture, Player, State};

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos").join(name)
}

fn player(path: &Path, px: Option<u32>) -> Player {
    let launch = Launch { program: env!("CARGO_BIN_EXE_iurefiles").into(), args: vec!["reproductor".into()] };
    Player::silent(launch, path, px, Arc::new(|| {}))
}

fn until(p: &mut Player, what: &str, ok: impl Fn(&State, Option<&Picture>) -> bool) -> (State, Option<Picture>) {
    let start = Instant::now();
    loop {
        let (pic, s) = (p.picture(), p.state());
        if ok(&s, pic.as_ref()) {
            return (s, pic);
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{what}: {s:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn video_con_sonido() {
    for name in ["h264.mp4", "vp9.webm"] {
        let mut p = player(&data(name), Some(96));
        // En pausa enseña el primer cuadro y no avanza.
        let (s, pic) = until(&mut p, name, |_, pic| pic.is_some());
        let pic = pic.unwrap();
        assert_eq!((pic.width, pic.height), (96, 54));
        assert!(!s.playing && s.position == 0.0 && s.no_video.is_none(), "{s:?}");
        assert!((1.8..2.3).contains(&s.duration.unwrap()), "{s:?}");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(p.state().position, 0.0);

        // Corre a su velocidad y termina.
        let start = Instant::now();
        p.set_playing(true);
        let mut frames = 0;
        while !p.state().ended {
            frames += usize::from(p.picture().is_some());
            std::thread::sleep(Duration::from_millis(3));
            assert!(start.elapsed() < Duration::from_secs(20), "{:?}", p.state());
        }
        assert!(start.elapsed() >= Duration::from_millis(1800), "{:?}", start.elapsed());
        assert!(frames > 15, "{frames} cuadros");
        let s = p.state();
        assert!(!s.playing && s.no_audio.is_none() && s.no_video.is_none(), "{s:?}");

        // Saltar en pausa enseña otro cuadro; volver a tocar al final empieza de nuevo.
        p.seek(1.0);
        let (s, other) = until(&mut p, "salto", |_, pic| pic.is_some());
        assert!(!s.playing && (s.position - 1.0).abs() < 0.01);
        assert_ne!(other.unwrap(), pic);
        p.toggle();
        until(&mut p, "sigue", |s, _| s.position > 1.1);
        p.toggle();
        let at = p.state().position;
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(p.state().position, at);
    }
}

#[test]
fn video_de_telefono_girado() {
    let mut p = player(&data("girado.mp4"), Some(96));
    let (_, pic) = until(&mut p, "girado", |_, pic| pic.is_some());
    let pic = pic.unwrap();
    assert_eq!((pic.width, pic.height), (54, 96));
}

#[test]
fn audio_solo() {
    let mut p = player(&data("tono.mp3"), None);
    p.set_playing(true);
    let (s, _) = until(&mut p, "avanza", |s, _| s.position > 0.3);
    assert!(s.playing && !s.loading && s.duration.is_some_and(|d| (1.8..2.3).contains(&d)), "{s:?}");
    p.seek(1.7);
    until(&mut p, "termina", |s, _| s.ended);
}

#[test]
fn archivos_dañados() {
    let d = tempfile::tempdir().unwrap();
    let junk = d.path().join("basura.mp4");
    std::fs::write(&junk, vec![7u8; 5000]).unwrap();
    let mut p = player(&junk, Some(96));
    p.set_playing(true);
    let (s, _) = until(&mut p, "basura", |s, _| s.no_video.is_some() && s.no_audio.is_some());
    assert!(!s.loading, "{s:?}");
    // Cortado a la mitad del video: se ve lo que alcanzó o se dice que no, pero no se cuelga.
    let all = std::fs::read(data("vp9.webm")).unwrap();
    let cut = d.path().join("cortado.webm");
    std::fs::write(&cut, &all[..all.len() / 2]).unwrap();
    let mut p = player(&cut, Some(96));
    p.set_playing(true);
    until(&mut p, "cortado", |s, _| s.ended);
}

#[test]
fn sin_salida_de_sonido_el_tiempo_corre() {
    let launch = Launch { program: env!("CARGO_BIN_EXE_iurefiles").into(), args: vec!["reproductor".into()] };
    let mut p = Player::deaf(launch, &data("h264.mp4"), None, Arc::new(|| {}));
    p.set_playing(true);
    p.seek(1.0);
    let (s, _) = until(&mut p, "avanza", |s, _| s.position > 1.05);
    assert!(s.playing && s.position < 1.9, "{s:?}");
    assert_eq!(s.no_audio.as_deref(), Some("no hay salida de sonido"));
    until(&mut p, "termina", |s, _| s.ended);
}

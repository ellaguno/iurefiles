//! Un lector que se cuelga o muere no detiene la indexación.
#![cfg(unix)]

use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use iurefiles_extract::pool::{Job, WorkerCommand, run};
use iurefiles_model::Status;

#[test]
fn sobrevive_a_cuelgues_y_caidas() {
    let script = r#"while read -r l; do case "$l" in
        *cuelga*) sleep 60 ;; *muere*) kill -9 $$ ;; *basura*) echo '{' ;;
        *) echo '{"status":"leido","text":"ok","truncated":false,"error":null}' ;; esac; done"#;
    let cmd = WorkerCommand { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()] };
    let names = ["a", "cuelga", "b", "muere", "c", "basura", "d"];
    let jobs = names
        .iter()
        .enumerate()
        .map(|(i, n)| Job { id: i as u64, path: PathBuf::from(n), ext: "txt".into() })
        .collect();
    let mut got = vec![None; names.len()];
    let t = Instant::now();
    run(&cmd, 2, Duration::from_secs(1), jobs, &AtomicBool::new(false), |d| -> Result<(), Infallible> {
        got[d.id as usize] = Some(d.result.status);
        Ok(())
    })
    .unwrap();
    use Status::*;
    assert_eq!(got.into_iter().flatten().collect::<Vec<_>>(), [Leido, Tiempo, Leido, Caido, Leido, Caido, Leido]);
    assert!(t.elapsed() < Duration::from_secs(20));
}

#[test]
fn se_detiene_si_falla_quien_recibe() {
    let cmd = WorkerCommand { program: "/no/existe".into(), args: vec![] };
    let jobs = (0..100).map(|id| Job { id, path: "x".into(), ext: "txt".into() }).collect();
    let mut n = 0;
    let r = run(&cmd, 3, Duration::from_secs(1), jobs, &AtomicBool::new(false), |_| {
        n += 1;
        Err("alto")
    });
    assert_eq!((r, n), (Err("alto"), 1));
}

#[test]
fn se_detiene_a_medio_archivo() {
    let cmd = WorkerCommand { program: "/bin/sh".into(), args: vec!["-c".into(), "exec sleep 60".into()] };
    let jobs = (0..10).map(|id| Job { id, path: "x".into(), ext: "txt".into() }).collect();
    let stop = AtomicBool::new(false);
    let t = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            stop.store(true, Ordering::Relaxed);
        });
        run(&cmd, 2, Duration::from_secs(30), jobs, &stop, |_| Err("no debe entregar nada")).unwrap();
    });
    assert!(t.elapsed() < Duration::from_secs(5));
}

#![allow(clippy::unwrap_used)]

use super::*;

struct Desk {
    _dir: tempfile::TempDir,
    root: PathBuf,
    homes: Homes,
    store: Arc<Store>,
}

fn desk() -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let homes = Homes::new(&root.join("cfg"), &root.join("datos"), &root.join("Música"));
    for d in [&homes.config, &homes.data, &homes.recordings] {
        std::fs::create_dir_all(d).unwrap();
    }
    let store = Arc::new(Store::create(&root.join("indice"), None).unwrap());
    Desk { _dir: dir, root, homes, store }
}

impl Desk {
    fn reader(&self) -> Reader {
        Reader::new(Some(self.homes.clone()), Arc::clone(&self.store))
    }
    fn rec(&self, name: &str, text: &str) -> PathBuf {
        let p = self.homes.recordings.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }
}

const SRT: &str = "1\n00:00:01,000 --> 00:00:03,500\nAna Torres: Buenos días a todos\n\n2\n00:01:05,000 --> 00:01:09,000\nInterlocutor: el presupuesto de Acmé queda en cinco mil\n\n3\n00:02:00,000 --> 00:02:01,000\nAna Torres: de acuerdo\n\n";

fn all(r: &mut Reader, text: &str) -> List {
    r.list(text, true, &|| false).unwrap()
}

#[test]
fn una_reunion_por_renglon() {
    let d = desk();
    let wav = d.rec("Junta.wav", "x");
    d.rec("Junta.srt", SRT);
    d.rec("Junta.txt", "lo mismo");
    d.rec("Junta_minuta.md", "# Minuta\nEntregar el dictamen el viernes");
    d.rec("Junta_resumen.md", "Se aprobó");
    d.rec("sola.mp3", "x");
    d.rec("notas.txt", "no es una reunión");
    let jobs = serde_json::json!([
        {"path": wav, "durationSecs": 125.5, "status": "done",
         "meta": {"title": "Arranque con Acmé", "participants": "Ana Torres\nLuis, Eva", "date": "", "place": "Sala 2", "notes": ""}},
        7, {"path": 3}, {"path": "relativo.wav"},
        {"path": d.homes.recordings.join("ya-no-existe.wav")},
    ]);
    std::fs::write(d.homes.data.join("jobs.json"), jobs.to_string()).unwrap();
    let mut r = d.reader();
    let l = all(&mut r, "");
    assert!(l.installed && l.total == 2 && l.folders == [d.homes.recordings.clone()]);
    let m = l.meetings.iter().find(|m| m.title == "Arranque con Acmé").unwrap();
    assert_eq!((m.people.join("|").as_str(), m.place.as_str(), m.secs), ("Ana Torres|Luis|Eva", "Sala 2", Some(125.5)));
    assert_eq!((m.parts.transcripts.len(), m.parts.all().count()), (2, 5));
    assert!(l.meetings.iter().any(|m| m.title == "sola" && !m.parts.is_talk()));

    // Lo que se dijo, sin acentos y a medias palabras, con su minuto.
    let l = all(&mut r, "acme presu");
    assert_eq!((l.meetings.len(), l.total), (1, 2));
    let (at, line, marks) = l.meetings[0].hit.clone().unwrap();
    assert_eq!(at, Some(65_000));
    assert_eq!(marks.iter().map(|m| &line[m.clone()]).collect::<Vec<_>>(), ["presupuesto", "Acmé"]);
    // Entre su título, sus participantes y la minuta.
    let l = all(&mut r, "eva dictamen");
    assert_eq!(l.meetings[0].hit.as_ref().map(|h| h.0), Some(None));
    assert!(all(&mut r, "eva inexistente").meetings.is_empty());
    assert!(r.list("eva", false, &|| true).is_none(), "se abandona si ya se escribió otra cosa");
}

#[test]
fn abre_desde_cualquiera_de_sus_archivos() {
    let d = desk();
    let wav = d.rec("Junta.wav", "x");
    let srt = d.rec("Junta.srt", SRT);
    let minutes = d.rec("Junta_minutes.md", "# Minutes");
    let mut r = d.reader();
    for p in [&wav, &srt, &minutes] {
        let t = r.open(p).unwrap();
        assert_eq!(t.media.as_ref().map(|r| PathBuf::from(&r.path)), Some(wav.clone()));
        assert!(t.timed && t.minutes.is_some() && t.summary.is_none());
        let who: Vec<_> = t.segments.iter().map(|s| s.who.as_deref().unwrap_or("-")).collect();
        // «Interlocutor» habla una sola vez: se queda en el texto.
        assert_eq!(who, ["Ana Torres", "-", "Ana Torres"]);
        assert_eq!((t.segments[1].start, t.segments[2].text.as_str()), (65_000, "de acuerdo"));
    }
    // En cualquier otra carpeta, y sin IureTranscribe.
    let other = d.root.join("Papeles");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("voz.m4a"), "x").unwrap();
    std::fs::write(other.join("suelto.srt"), SRT).unwrap();
    std::fs::write(other.join("voz.json"), r#"[{"startMs":5,"endMs":9,"text":" hola ","speaker":"Luz"}]"#).unwrap();
    let mut r = Reader::new(None, Arc::clone(&d.store));
    let t = r.open(&other.join("voz.m4a")).unwrap();
    assert_eq!(t.segments, [Segment { start: 5, end: 9, who: Some("Luz".into()), text: "hola".into() }]);
    assert!(r.open(&other.join("suelto.srt")).is_none());
    assert!(all(&mut r, "").meetings.is_empty());
}

#[test]
fn carpetas_elegidas_y_pendientes() {
    let d = desk();
    let (rec, out) = (d.root.join("Juntas"), d.root.join("Actas"));
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let s = serde_json::json!({"recordingsDir": rec, "outputMode": "custom", "outputDir": out, "openrouterKey": "x"});
    std::fs::write(d.homes.config.join("settings.json"), s.to_string()).unwrap();
    std::fs::write(rec.join("a.wav"), "x").unwrap();
    std::fs::write(out.join("a.vtt"), "WEBVTT\n\n00:02.000 --> 00:03.000 align:start\nhola\n").unwrap();
    std::fs::write(rec.join("b.wav"), "x").unwrap();
    // Grabada desde IureDesk con la ventana de IureTranscribe cerrada; la otra se está grabando.
    let inbox = d.homes.data.join("jobs-inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let one = |status: &str, title: &str| {
        serde_json::json!({"path": rec.join("a.wav"), "status": status, "meta": {"title": title}, "at": 1}).to_string()
    };
    std::fs::write(inbox.join("001-1-1.json"), one("recorded", "Vieja")).unwrap();
    std::fs::write(inbox.join("002-1-1.json"), one("done", "Consejo")).unwrap();
    std::fs::write(inbox.join("003-1-1.json"), "{roto").unwrap();
    std::fs::write(inbox.join("004-1-1.json.tmp"), one("done", "A medias")).unwrap();
    let l = all(&mut d.reader(), "");
    assert_eq!(l.folders, [rec, out.clone()]);
    let m = l.meetings.iter().find(|m| m.title == "Consejo").unwrap();
    assert_eq!(m.parts.transcripts, [out.join("a.vtt")]);
    assert_eq!(read_transcript(&out.join("a.vtt")).0[0].start, 2000);
}

#[test]
fn archivos_ajenos() {
    let d = desk();
    let p = d.rec("x.srt", "99999999999:99:99,1 --> 1:2:3:4:5:6:7:8:9:10:11:12:13:14,0\nhola\n\n-1:00 --> 00:01\nno\n");
    assert!(read_transcript(&p).0.len() <= 1);
    for (name, body) in [("y.json", "{"), ("z.json", "[1,2]"), ("w.json", r#"[{"startMs":-5,"text":"a"}]"#)] {
        let (s, _) = read_transcript(&d.rec(name, body));
        assert!(s.iter().all(|s| s.start == 0));
    }
    std::fs::write(d.homes.config.join("settings.json"), "[]").unwrap();
    std::fs::write(d.homes.data.join("jobs.json"), "{\"a\":1}").unwrap();
    assert_eq!(all(&mut d.reader(), "").total, 0);
    let long = format!("{} aquí está lo buscado", "ñandú ".repeat(200));
    let marks = d.store.marks("buscado", &long);
    let (line, marks) = piece(long, marks);
    assert!(line.starts_with('…') && line.len() < 200 && &line[marks[0].clone()] == "buscado");
}

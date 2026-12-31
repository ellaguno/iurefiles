//! `muestras/` se hizo con los programas de cada formato: Blender, 7-Zip, dpkg-deb, genisoimage, tar.

use std::path::PathBuf;

use super::*;

struct T(tempfile::TempDir);

impl T {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn write(&self, name: &str, data: &[u8]) -> PathBuf {
        let p = self.0.path().join(name);
        std::fs::write(&p, data).unwrap();
        p
    }

    fn card(&self, name: &str, data: &[u8]) -> (String, Card, usize) {
        let ext = name.rsplit_once('.').unwrap().1;
        let v = view(&self.write(name, data), ext).unwrap().unwrap_or_else(|| panic!("{name}"));
        assert_eq!(v.kind, ViewKind::Ficha, "{name}");
        (v.format.unwrap(), *v.card.unwrap(), v.images.len())
    }
}

fn fact<'a>(c: &'a Card, k: &str) -> &'a str {
    c.facts.iter().find(|f| f.0 == k).map_or("", |f| f.1.as_str())
}

fn names(c: &Card) -> Vec<&str> {
    c.entries.iter().filter(|e| !e.dir).map(|e| e.path.as_str()).collect()
}

#[test]
fn comprimidos() {
    let t = T::new();
    for (name, format, data) in [
        ("m.7z", "7z", include_bytes!("muestras/m.7z").as_slice()),
        ("m.tgz", "comprimido", include_bytes!("muestras/m.tgz")),
        ("m.tbz2", "comprimido", include_bytes!("muestras/m.tbz2")),
        ("m.txz", "comprimido", include_bytes!("muestras/m.txz")),
        ("m.tzst", "comprimido", include_bytes!("muestras/m.tzst")),
    ] {
        let (f, c, _) = t.card(name, data);
        assert_eq!(f, format);
        assert_eq!((c.files, c.bytes), (2, 8), "{name}");
        assert_eq!(names(&c), ["docs/ñandú.txt", "Léeme.txt"], "{name}");
    }
    let (_, c, _) = t.card("s.7z", include_bytes!("muestras/secreto.7z"));
    assert_eq!((fact(&c, "protegido"), c.files), ("nombres", 0));
    let (f, c, _) = t.card("m.rar", include_bytes!("muestras/m.rar"));
    assert_eq!((f.as_str(), c.files), ("rar", 2));
    assert!(names(&c).contains(&"viaje/ñandú.txt"));

    let mut z = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    let op = zip::write::SimpleFileOptions::default();
    z.start_file("carta.txt", op).unwrap();
    io::Write::write_all(&mut z, b"hola").unwrap();
    // Un nombre que intenta salir de su carpeta solo se muestra.
    z.start_file("../../fuera.txt", op).unwrap();
    let data = z.finish().unwrap().into_inner();
    let (f, c, _) = t.card("m.zip", &data);
    assert_eq!((f.as_str(), c.files, c.bytes), ("zip", 2, 4));
}

#[test]
fn paquetes_y_discos() {
    let t = T::new();
    let (f, c, _) = t.card("m.deb", include_bytes!("muestras/m.deb"));
    assert_eq!((f.as_str(), fact(&c, "nombre"), fact(&c, "version")), ("deb", "muestra", "1.2-1"));
    assert!(fact(&c, "descripcion").contains("dos renglones"));
    assert!(names(&c).contains(&"usr/share/doc/muestra/LEEME"));
    let (f, c, _) = t.card("m.rpm", include_bytes!("muestras/m.rpm"));
    assert_eq!((f.as_str(), fact(&c, "nombre"), fact(&c, "licencia")), ("rpm", "rpm-basic", "MPL-2.0"));
    assert!(names(&c).contains(&"/usr/bin/rpm-basic"));
    let mut iso = Vec::new();
    flate2::read::GzDecoder::new(include_bytes!("muestras/m.iso.gz").as_slice()).read_to_end(&mut iso).unwrap();
    let (f, c, _) = t.card("m.iso", &iso);
    assert_eq!((f.as_str(), fact(&c, "volumen")), ("iso", "RESPALDO"));
    assert_eq!(names(&c), ["docs/ñandú.txt", "Léeme.txt"]);
}

fn midi() -> Vec<u8> {
    // Medio segundo por negra, 480 pasos: cuatro notas de una negra.
    let mut track = b"\0\xff\x03\x07Orinoco\0\xff\x51\x03\x07\xa1\x20".to_vec();
    for k in [60, 64, 67, 72] {
        track.extend([0, 0x90, k, 90, 0x83, 0x60, 0x80, k, 0]);
    }
    track.extend(b"\0\xff\x2f\0");
    let mut m = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk".to_vec();
    m.extend((track.len() as u32).to_be_bytes());
    m.extend(track);
    m
}

#[test]
fn musica_y_planes() {
    let t = T::new();
    let (f, c, images) = t.card("Enya.OrinocoFlow.mid", &midi());
    assert_eq!((f.as_str(), fact(&c, "duracion"), fact(&c, "notas"), images), ("midi", "0:02", "4", 1));
    assert_eq!((fact(&c, "tempo"), fact(&c, "pistas")), ("120 BPM", "Orinoco"));
    let (f, c, _) = t.card("m.iurp", include_bytes!("muestras/m.iurp"));
    assert_eq!((f.as_str(), fact(&c, "nombre")), ("iurp", "Mudanza de oficina (ejemplo)"));
    assert_eq!(c.tasks.len(), 10);
    assert!(c.tasks.iter().all(|t| t.start <= t.finish) && c.tasks.iter().any(|t| t.critical));
    // Uno con contraseña no es un ZIP.
    let (_, c, _) = t.card("s.iurp", b"IUREPROJECT-CIFRADO.......................");
    assert_eq!(fact(&c, "protegido"), "nombres");
}

const CUBE: &str = "v 0 0 0\nv 2 0 0\nv 2 1 0\nv 0 1 0\nv 0 0 3\nv 2 0 3\nv 2 1 3\nv 0 1 3\n\
    f 1 2 3 4\nf 5 6 7 8\nf 1 2 6 5\nf 3 4 8 7\nf 1 4 8 5\nf -6 -7 -3 -2\n";

#[test]
fn modelos() {
    let t = T::new();
    let (f, c, _) = t.card("m.blend", include_bytes!("muestras/m.blend"));
    assert_eq!((f.as_str(), fact(&c, "version"), fact(&c, "mallas")), ("blend", "4.0", "1"));
    let (f, c, images) = t.card("cubo.obj", CUBE.as_bytes());
    assert_eq!((f.as_str(), fact(&c, "triangulos"), images), ("3d", "12", 1));
    assert_eq!(fact(&c, "medidas"), "2 × 1 × 3");
    let i = image(&t.0.path().join("cubo.obj"), "obj", 64).unwrap();
    assert!(i.width() <= 64 && i.height() <= 64);
    // Índices que no existen.
    t.card("roto.obj", b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\nf 1 2 900\nf 0 0 0\nf -9 1 2\n");
}

/// Ningún archivo dañado tira al lector.
#[test]
fn danados() {
    let t = T::new();
    let mut iso = Vec::new();
    flate2::read::GzDecoder::new(include_bytes!("muestras/m.iso.gz").as_slice()).read_to_end(&mut iso).unwrap();
    let midi = midi();
    let samples: [(&str, &[u8]); 11] = [
        ("7z", include_bytes!("muestras/m.7z")),
        ("tgz", include_bytes!("muestras/m.tgz")),
        ("txz", include_bytes!("muestras/m.txz")),
        ("tzst", include_bytes!("muestras/m.tzst")),
        ("rar", include_bytes!("muestras/m.rar")),
        ("deb", include_bytes!("muestras/m.deb")),
        ("rpm", include_bytes!("muestras/m.rpm")),
        ("iurp", include_bytes!("muestras/m.iurp")),
        ("iso", &iso),
        ("mid", &midi),
        ("obj", CUBE.as_bytes()),
    ];
    // Siempre los mismos daños, para poder repetir una falla.
    let mut seed = 0x2545_f491u32;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n.max(1)
    };
    for (ext, data) in samples {
        for i in 0..25 {
            let mut d = data.to_vec();
            if i % 3 == 0 {
                d.truncate(next(d.len()));
            }
            // En un disco lo que importa está después de los primeros 32 KB vacíos.
            let from = if ext == "iso" { 0x8000.min(d.len()) } else { 0 };
            for _ in 0..1 + i % 8 {
                let at = from + next(d.len() - from);
                if let Some(b) = d.get_mut(at) {
                    *b = [0, 0xff, 0x7f, 0x80][next(4)];
                }
            }
            let p = t.write(&format!("x.{ext}"), &d);
            let _ = view(&p, ext);
        }
    }
}

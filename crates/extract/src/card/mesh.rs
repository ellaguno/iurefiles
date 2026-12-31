//! Modelos en 3D dibujados aquí mismo: triángulos con una luz, sin texturas y sin tarjeta gráfica. No
//! es para admirarlos, sino para reconocerlos.

use std::fs::File;
use std::path::Path;
use std::time::{Duration, Instant};

use image::{DynamicImage, RgbaImage};
use serde_json::Value;

use super::{Card, Res, bad, le16, le32, some};
use crate::ooxml::Package;

const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_TRIANGLES: usize = 6_000_000;
const MAX_TIME: Duration = Duration::from_secs(8);
const MARGIN: f32 = 0.08;

type V3 = [f32; 3];
type Tri = [V3; 3];

fn sub([a, b, c]: V3, [x, y, z]: V3) -> V3 {
    [a - x, b - y, c - z]
}

fn cross([a, b, c]: V3, [x, y, z]: V3) -> V3 {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}

fn dot([a, b, c]: V3, [x, y, z]: V3) -> f32 {
    a * x + b * y + c * z
}

pub fn read(path: &Path, ext: &str, px: u32, card: Option<&mut Card>) -> Res<DynamicImage> {
    let f = File::open(path)?;
    if f.metadata()?.len() > MAX_FILE {
        return Err(bad("demasiado grande"));
    }
    let data = some(&mut std::io::BufReader::new(f), MAX_FILE)?;
    let (tris, z_up) = match ext {
        "stl" => (stl(&data)?, true),
        "ply" => (ply(&data).ok_or_else(|| bad("PLY dañado"))?, true),
        "glb" => (glb(&data)?, false),
        _ => (obj(&data), false),
    };
    done(tris, z_up, px, card)
}

pub fn three_mf(pack: &mut Package, px: u32, card: &mut Card) -> Res<DynamicImage> {
    use quick_xml::events::Event;
    let data = pack.bytes("3D/3dmodel.model").ok_or_else(|| bad("sin modelo"))?;
    let mut xml = quick_xml::Reader::from_reader(data.as_slice());
    let (mut buf, mut points, mut tris): (Vec<u8>, Vec<V3>, Vec<Tri>) = Default::default();
    let mut base = 0;
    while let Ok(e) = xml.read_event_into(&mut buf) {
        let e = match e {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) => e,
            _ => continue,
        };
        let num = |name: &str| {
            let a = e.attributes().flatten().find(|a| a.key.as_ref() == name)?;
            crate::plain::html(&a.value).s.trim().parse::<f32>().ok()
        };
        match e.local_name().as_ref() {
            "vertices" => base = points.len(),
            "vertex" => points.push(["x", "y", "z"].map(|n| num(n).unwrap_or(0.0))),
            "triangle" => {
                let [a, b, c] = ["v1", "v2", "v3"].map(|n| points.get(base + num(n)? as usize).copied());
                if let (Some(a), Some(b), Some(c), true) = (a, b, c, tris.len() < MAX_TRIANGLES) {
                    tris.push([a, b, c]);
                }
            }
            _ => {}
        }
        buf.clear();
    }
    done(tris, true, px, Some(card))
}

fn done(mut tris: Vec<Tri>, z_up: bool, px: u32, card: Option<&mut Card>) -> Res<DynamicImage> {
    tris.retain(|t| t.iter().flatten().all(|v| v.is_finite()));
    if tris.is_empty() {
        return Err(bad("sin caras"));
    }
    let (low, high) = bounds(&tris);
    if let Some(c) = card {
        let [x, y, z] = sub(high, low).map(|v| (v * 100.0).round() / 100.0);
        c.fact("triangulos", tris.len().to_string());
        c.fact("medidas", format!("{x} × {y} × {z}"));
    }
    draw(&tris, (low, high), z_up, px).ok_or_else(|| bad("sin memoria"))
}

fn bounds(tris: &[Tri]) -> (V3, V3) {
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in tris.iter().flatten() {
        for ((l, h), v) in low.iter_mut().zip(&mut high).zip(p) {
            (*l, *h) = (l.min(*v), h.max(*v));
        }
    }
    (low, high)
}

/// Visto de tres cuartos, desde un poco arriba.
fn draw(tris: &[Tri], (low, high): (V3, V3), z_up: bool, px: u32) -> Option<DynamicImage> {
    let until = Instant::now() + MAX_TIME;
    let [cx, cy, cz] = [0, 1, 2].map(|i| {
        let at = |v: &V3| v.get(i).copied().unwrap_or(0.0);
        f32::midpoint(at(&low), at(&high))
    });
    let (sy, cyaw) = (-35f32).to_radians().sin_cos();
    let (sp, cp) = 28f32.to_radians().sin_cos();
    // A la pantalla: x a la derecha, y hacia arriba, z hacia quien mira.
    let turn = |[x, y, z]: V3| {
        let [x, y, z] = [x - cx, y - cy, z - cz];
        let [x, y, z] = if z_up { [x, z, -y] } else { [x, y, z] };
        let (x, z) = (x * cyaw + z * sy, z * cyaw - x * sy);
        [x, y * cp - z * sp, y * sp + z * cp]
    };
    let turned: Vec<Tri> = tris.iter().map(|t| t.map(turn)).collect();
    let (low, high) = bounds(&turned);
    let [w, h, _] = sub(high, low);
    let [lx, _, _] = low;
    let [_, hy, _] = high;
    // Al doble, para suavizar las orillas al reducir.
    let side = px.clamp(16, 1024) as f32 * 2.0;
    let k = side * (1.0 - 2.0 * MARGIN) / w.max(h).max(f32::MIN_POSITIVE);
    let pad = side * MARGIN;
    let (iw, ih) = ((w * k + 2.0 * pad).ceil() as usize, (h * k + 2.0 * pad).ceil() as usize);
    let (mut depth, mut color) = (vec![f32::MIN; iw * ih], vec![255u8; iw * ih * 4]);
    let light = [0.35f32, 0.75, 0.56];
    for (n, t) in turned.iter().enumerate() {
        if n % 4096 == 0 && Instant::now() > until {
            break;
        }
        let [a, b, c] = t.map(|[x, y, z]| [(x - lx) * k + pad, (hy - y) * k + pad, z]);
        let normal = {
            let [p, q, r] = *t;
            let n = cross(sub(q, p), sub(r, p));
            let l = dot(n, n).sqrt();
            if l <= 0.0 {
                continue;
            }
            let [_, _, z] = n;
            // Muchos modelos traen caras al revés: se iluminan por el lado que se ve.
            n.map(|v| v / l * z.signum())
        };
        let shade = 0.38 + 0.62 * dot(normal, light).max(0.0);
        let ink = [0x8f, 0xb4, 0xe8].map(|v: u8| (f32::from(v) * shade).min(255.0) as u8);
        fill(&mut depth, &mut color, iw, [a, b, c], ink);
    }
    let img = RgbaImage::from_raw(iw as u32, ih as u32, color)?;
    let half = DynamicImage::ImageRgba8(img);
    Some(half.resize((iw / 2).max(1) as u32, (ih / 2).max(1) as u32, image::imageops::FilterType::Triangle))
}

fn fill(depth: &mut [f32], color: &mut [u8], width: usize, [a, b, c]: Tri, [r, g, bl]: [u8; 3]) {
    let ([ax, ay, az], [bx, by, bz], [cx, cy, cz]) = (a, b, c);
    let area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
    if area == 0.0 || !area.is_finite() {
        return;
    }
    let height = depth.len() / width.max(1);
    let from = |v: f32| v.floor().max(0.0) as usize;
    let (x0, x1) = (from(ax.min(bx).min(cx)), (from(ax.max(bx).max(cx)) + 1).min(width));
    let (y0, y1) = (from(ay.min(by).min(cy)), (from(ay.max(by).max(cy)) + 1).min(height));
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let u = ((bx - px) * (cy - py) - (cx - px) * (by - py)) / area;
            let v = ((cx - px) * (ay - py) - (ax - px) * (cy - py)) / area;
            let w = 1.0 - u - v;
            if u < -1e-4 || v < -1e-4 || w < -1e-4 {
                continue;
            }
            let z = u * az + v * bz + w * cz;
            let at = y * width + x;
            if let (Some(d), Some(p)) = (depth.get_mut(at), color.get_mut(at * 4..at * 4 + 4))
                && z > *d
            {
                *d = z;
                p.copy_from_slice(&[r, g, bl, 255]);
            }
        }
    }
}

fn point(b: &[u8], at: usize) -> Option<V3> {
    let f = |i| le32(b, at + i).map(f32::from_bits);
    Some([f(0)?, f(4)?, f(8)?])
}

fn stl(d: &[u8]) -> Res<Vec<Tri>> {
    let n = le32(d, 80).unwrap_or(0) as usize;
    // Los binarios también pueden empezar con «solid»: decide el tamaño.
    if n > 0 && d.len() >= 84 && n <= (d.len() - 84) / 50 {
        let one = |t: &[u8]| Some([point(t, 12)?, point(t, 24)?, point(t, 36)?]);
        return Ok(d
            .get(84..)
            .unwrap_or_default()
            .chunks_exact(50)
            .take(n.min(MAX_TRIANGLES))
            .filter_map(one)
            .collect());
    }
    let text = String::from_utf8_lossy(d);
    if !text.trim_start().starts_with("solid") {
        return Err(bad("no es un STL"));
    }
    let points: Vec<V3> = text.lines().filter_map(|l| numbers(l.trim().strip_prefix("vertex")?)).collect();
    Ok(points.chunks_exact(3).take(MAX_TRIANGLES).filter_map(|c| c.try_into().ok()).collect())
}

fn numbers(s: &str) -> Option<V3> {
    let mut n = s.split_whitespace().map(|v| v.parse::<f32>().ok());
    Some([n.next()??, n.next()??, n.next()??])
}

/// Un polígono en triángulos, en abanico.
fn fan(points: &[V3], face: &[usize], out: &mut Vec<Tri>) {
    let at = |i: usize| points.get(i).copied();
    for w in face.windows(2).skip(1) {
        if let ([b, c], Some(a)) = (w, face.first())
            && let (Some(a), Some(b), Some(c), true) = (at(*a), at(*b), at(*c), out.len() < MAX_TRIANGLES)
        {
            out.push([a, b, c]);
        }
    }
}

fn obj(d: &[u8]) -> Vec<Tri> {
    let (mut points, mut out, mut face) = (Vec::new(), Vec::new(), Vec::new());
    for l in String::from_utf8_lossy(d).lines() {
        if let Some(v) = l.strip_prefix("v ") {
            // Una línea mala no debe correr los números de las que siguen.
            points.push(numbers(v).unwrap_or_default());
        } else if let Some(f) = l.strip_prefix("f ") {
            face.clear();
            face.extend(f.split_whitespace().filter_map(|p| {
                let i: i64 = p.split('/').next()?.parse().ok()?;
                // Los negativos cuentan desde el último.
                usize::try_from(if i < 0 { points.len() as i64 + i } else { i - 1 }).ok()
            }));
            fan(&points, &face, &mut out);
        }
    }
    out
}

fn ply(d: &[u8]) -> Option<Vec<Tri>> {
    let end = d.windows(11).take(64 * 1024).position(|w| w == b"end_header\n")? + 11;
    let head = std::str::from_utf8(d.get(..end)?).ok()?;
    let ascii = head.contains("format ascii");
    if !ascii && !head.contains("format binary_little_endian") {
        return None;
    }
    let width = |t: &str| match t {
        "char" | "uchar" | "int8" | "uint8" => 1,
        "short" | "ushort" | "int16" | "uint16" => 2,
        "double" | "float64" => 8,
        _ => 4,
    };
    let (mut vertices, mut faces, mut props, mut list, mut now) = (0usize, 0usize, Vec::new(), None, "");
    for l in head.lines() {
        match l.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["element", name, n] => {
                now = if *name == "vertex" {
                    "v"
                } else if *name == "face" {
                    "f"
                } else {
                    ""
                };
                let n = n.parse().ok()?;
                if now == "v" {
                    vertices = n
                } else if now == "f" {
                    faces = n
                }
            }
            ["property", "list", count, index, _] if now == "f" => list = Some((width(count), width(index))),
            ["property", kind, name] if now == "v" => props.push((width(kind), *name)),
            _ => {}
        }
    }
    let body = d.get(end..)?;
    let (mut points, mut out) = (Vec::new(), Vec::new());
    if ascii {
        let text = String::from_utf8_lossy(body);
        let mut lines = text.lines();
        points.extend(lines.by_ref().take(vertices).map(|l| numbers(l).unwrap_or_default()));
        for l in lines.take(faces) {
            let f: Vec<usize> = l.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
            fan(&points, &f, &mut out);
        }
        return Some(out);
    }
    let stride: usize = props.iter().map(|p| p.0).sum();
    let offset = |n: &str| {
        let i = props.iter().position(|p| p.1 == n)?;
        // Solo coordenadas de 32 bits, que son casi todas.
        (props.get(i)?.0 == 4).then(|| props.iter().take(i).map(|p| p.0).sum::<usize>())
    };
    let (x, y, z) = (offset("x")?, offset("y")?, offset("z")?);
    for v in body.chunks_exact(stride.max(1)).take(vertices) {
        let f = |at| le32(v, at).map(f32::from_bits);
        points.push([f(x)?, f(y)?, f(z)?]);
    }
    let mut rest = body.get(vertices.checked_mul(stride)?..)?;
    let (count, index) = list?;
    let num = |b: &[u8]| b.iter().rev().fold(0usize, |v, b| v << 8 | usize::from(*b));
    for _ in 0..faces {
        let n = num(rest.get(..count)?);
        let ids = rest.get(count..count.checked_add(n.checked_mul(index)?)?)?;
        let f: Vec<usize> = ids.chunks_exact(index).map(num).collect();
        fan(&points, &f, &mut out);
        rest = rest.get(count + n * index..)?;
    }
    Some(out)
}

type Matrix = [f32; 16];
const SAME: Matrix = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

fn glb(d: &[u8]) -> Res<Vec<Tri>> {
    let size = le32(d, 12).unwrap_or(0) as usize;
    if !d.starts_with(b"glTF") {
        return Err(bad("no es un GLB"));
    }
    let json: Value = serde_json::from_slice(d.get(20..20 + size).unwrap_or_default())?;
    let bin = d.get(28 + size..).unwrap_or_default();
    let mut out = Vec::new();
    let scene = json["scene"].as_u64().unwrap_or(0) as usize;
    let roots = json["scenes"][scene]["nodes"].as_array().cloned().unwrap_or_default();
    let mut todo: Vec<(usize, Matrix, u8)> =
        roots.iter().filter_map(|n| Some((n.as_u64()? as usize, SAME, 0))).collect();
    let mut left = 100_000;
    while let Some((i, m, depth)) = todo.pop() {
        left -= 1;
        if left == 0 || depth > 64 {
            break;
        }
        let node = &json["nodes"][i];
        let m = times(&m, &local(node));
        for k in node["children"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
            todo.push((k as usize, m, depth + 1));
        }
        let Some(mesh) = node["mesh"].as_u64() else { continue };
        for p in json["meshes"][mesh as usize]["primitives"].as_array().into_iter().flatten() {
            if p["mode"].as_u64().unwrap_or(4) == 4 {
                part(&json, bin, p, &m, &mut out);
            }
        }
    }
    Ok(out)
}

fn part(json: &Value, bin: &[u8], p: &Value, m: &Matrix, out: &mut Vec<Tri>) -> Option<()> {
    let of = |id: &Value| {
        let a = &json["accessors"][id.as_u64()? as usize];
        let v = &json["bufferViews"][a["bufferView"].as_u64()? as usize];
        // Solo lo que va dentro del mismo archivo.
        (v["buffer"].as_u64() == Some(0)).then_some(())?;
        let at = v["byteOffset"].as_u64().unwrap_or(0) + a["byteOffset"].as_u64().unwrap_or(0);
        let stride = v["byteStride"].as_u64().unwrap_or(0) as usize;
        Some((
            bin.get(usize::try_from(at).ok()?..)?,
            a["count"].as_u64()? as usize,
            a["componentType"].as_u64()?,
            stride,
        ))
    };
    let (data, n, kind, stride) = of(&p["attributes"]["POSITION"])?;
    (kind == 5126).then_some(())?;
    let stride = stride.max(12);
    let points: Vec<V3> =
        (0..n.min(data.len() / 12 + 1)).map_while(|i| Some(apply(m, point(data, i * stride)?))).collect();
    let mut add = |ids: [usize; 3]| {
        let [a, b, c] = ids.map(|i| points.get(i).copied());
        if let (Some(a), Some(b), Some(c), true) = (a, b, c, out.len() < MAX_TRIANGLES) {
            out.push([a, b, c]);
        }
    };
    if p["indices"].is_null() {
        (0..points.len() / 3).for_each(|i| add([i * 3, i * 3 + 1, i * 3 + 2]));
        return Some(());
    }
    let (data, n, kind, _) = of(&p["indices"])?;
    let id = |i: usize| match kind {
        5121 => data.get(i).map(|v| usize::from(*v)),
        5123 => le16(data, i * 2).map(usize::from),
        _ => le32(data, i * 4).map(|v| v as usize),
    };
    for i in 0..n / 3 {
        add([id(i * 3)?, id(i * 3 + 1)?, id(i * 3 + 2)?]);
    }
    Some(())
}

fn local(node: &Value) -> Matrix {
    let nums = |v: &Value| -> Vec<f32> {
        v.as_array().into_iter().flatten().filter_map(|n| Some(n.as_f64()? as f32)).collect()
    };
    if let Ok(m) = Matrix::try_from(nums(&node["matrix"])) {
        return m;
    }
    let three = |k: &str, or: V3| V3::try_from(nums(&node[k])).unwrap_or(or);
    let ([tx, ty, tz], [sx, sy, sz]) = (three("translation", [0.0; 3]), three("scale", [1.0; 3]));
    let [x, y, z, w] = <[f32; 4]>::try_from(nums(&node["rotation"])).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    [
        (1.0 - 2.0 * (y * y + z * z)) * sx,
        2.0 * (x * y + z * w) * sx,
        2.0 * (x * z - y * w) * sx,
        0.0,
        2.0 * (x * y - z * w) * sy,
        (1.0 - 2.0 * (x * x + z * z)) * sy,
        2.0 * (y * z + x * w) * sy,
        0.0,
        2.0 * (x * z + y * w) * sz,
        2.0 * (y * z - x * w) * sz,
        (1.0 - 2.0 * (x * x + y * y)) * sz,
        0.0,
        tx,
        ty,
        tz,
        1.0,
    ]
}

/// Por columnas, como las guarda glTF.
fn times(a: &Matrix, b: &Matrix) -> Matrix {
    let at = |m: &Matrix, c: usize, r: usize| m.get(c * 4 + r).copied().unwrap_or(0.0);
    std::array::from_fn(|i| (0..4).map(|k| at(a, k, i % 4) * at(b, i / 4, k)).sum())
}

fn apply(m: &Matrix, [x, y, z]: V3) -> V3 {
    let [a, b, c, _, d, e, f, _, g, h, i, _, tx, ty, tz, _] = *m;
    [a * x + d * y + g * z + tx, b * x + e * y + h * z + ty, c * x + f * y + i * z + tz]
}

//! De un cuadro decodificado a los pixeles que se dibujan, ya reducidos al tamaño de la ventana.

use craft_video::frame::{ColorFamily, Plane, VideoFrame};

/// RGBA de 8 bits.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Lee un plano como si fuera de 8 bits.
struct Rows<'a> {
    p: &'a Plane,
    shift: u8,
}

enum Row<'a> {
    Eight(&'a [u8]),
    More(&'a [u16], u8),
}

impl<'a> Rows<'a> {
    fn new(p: &'a Plane) -> Self {
        Self { shift: p.bit_depth().saturating_sub(8), p }
    }

    fn row(&self, y: usize) -> Row<'a> {
        let y = (y as u32).min(self.p.height().saturating_sub(1));
        match self.p.row_u8(y) {
            Some(r) => Row::Eight(r),
            None => Row::More(self.p.row_u16(y).unwrap_or_default(), self.shift),
        }
    }
}

impl Row<'_> {
    fn sum(&self, from: usize, to: usize) -> u32 {
        match self {
            Row::Eight(r) => r.get(from..to).unwrap_or_default().iter().map(|v| u32::from(*v)).sum(),
            Row::More(r, s) => r.get(from..to).unwrap_or_default().iter().map(|v| u32::from(*v >> s)).sum(),
        }
    }

    fn at(&self, x: usize) -> i32 {
        match self {
            Row::Eight(r) => r.get(x).or(r.last()).map_or(0, |v| i32::from(*v)),
            Row::More(r, s) => r.get(x).or(r.last()).map_or(0, |v| i32::from(*v >> s)),
        }
    }
}

/// Coeficientes en milésimas de 1024: luz, y rojo, verde y azul de cada color.
fn matrix(f: &VideoFrame) -> (i32, i32, [f32; 4]) {
    let hd = f.height() >= 720 || f.width() >= 1280;
    let (kr, kb) = match f.color.matrix {
        1 => (0.2126, 0.0722),
        5 | 6 => (0.299, 0.114),
        9 | 10 => (0.2627, 0.0593),
        _ if hd => (0.2126, 0.0722),
        _ => (0.299, 0.114),
    };
    let kg: f32 = 1.0 - kr - kb;
    let (low, y, c) = if f.color.full_range { (0, 1.0, 1.0) } else { (16, 255.0 / 219.0, 255.0 / 224.0) };
    let k =
        [2.0 * (1.0 - kr) * c, 2.0 * (1.0 - kb) * kb / kg * c, 2.0 * (1.0 - kr) * kr / kg * c, 2.0 * (1.0 - kb) * c];
    (low, (y * 1024.0) as i32, k)
}

/// Reduce el cuadro para que su lado mayor quepa en `px` (nunca lo agranda), lo gira y lo pasa a RGBA.
pub(crate) fn convert(f: &VideoFrame, px: u32, turns: u8, aspect: f32) -> Option<Picture> {
    let (w, h) = (f.width() as usize, f.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let aspect = if (0.1..=10.0).contains(&aspect) { aspect } else { 1.0 };
    let (sw, sh) = (w as f32 * aspect.max(1.0), h as f32 / aspect.min(1.0));
    let k = (px.max(16) as f32 / sw.max(sh)).min(1.0);
    let (ow, oh) = (((sw * k) as usize).max(1), ((sh * k) as usize).max(1));
    let luma = Rows::new(f.plane(0)?);
    let mut rgba = vec![255u8; ow * oh * 4];
    // Qué columnas del original promedia cada columna de la salida.
    let cols: Vec<(usize, usize)> =
        (0..ow).map(|x| (x * w / ow, ((x + 1) * w / ow).max(x * w / ow + 1).min(w))).collect();
    let (low, ky, [rv, gu, gv, bu]) = matrix(f);
    let [rv, gu, gv, bu] = [rv, gu, gv, bu].map(|v| (v * 1024.0) as i32);
    let color = match f.family() {
        ColorFamily::Gray => None,
        _ => Some((Rows::new(f.plane(1)?), Rows::new(f.plane(2)?))),
    };
    let (dx, dy) = (f.subsampling().x, f.subsampling().y);
    let rgb = f.family() == ColorFamily::Rgb;
    let mut sums = vec![0u32; ow];
    for (y, line) in rgba.chunks_exact_mut(ow * 4).enumerate() {
        let (top, bottom) = (y * h / oh, ((y + 1) * h / oh).max(y * h / oh + 1).min(h));
        sums.fill(0);
        for sy in top..bottom {
            let r = luma.row(sy);
            for (s, (a, b)) in sums.iter_mut().zip(&cols) {
                *s += r.sum(*a, *b);
            }
        }
        let mid = (top + bottom) / 2;
        let chroma = color.as_ref().map(|(u, v)| (u.row(mid >> dy), v.row(mid >> dy)));
        for ((out, s), (a, b)) in line.chunks_exact_mut(4).zip(&sums).zip(&cols) {
            let n = ((b - a) * (bottom - top)).max(1) as u32;
            let l = (*s / n) as i32;
            let at = ((a + b) / 2) >> dx;
            let px = match &chroma {
                Some((u, v)) if rgb => [l, u.at(at), v.at(at)],
                Some((u, v)) => {
                    let (l, u, v) = ((l - low) * ky, u.at(at) - 128, v.at(at) - 128);
                    [(l + rv * v) >> 10, (l - gu * u - gv * v) >> 10, (l + bu * u) >> 10]
                }
                None => [((l - low) * ky) >> 10; 3],
            };
            for (o, v) in out.iter_mut().zip(px) {
                *o = v.clamp(0, 255) as u8;
            }
        }
    }
    Some(turn(Picture { width: ow, height: oh, rgba }, turns % 4))
}

/// Gira `turns` cuartos de vuelta a la derecha.
fn turn(p: Picture, turns: u8) -> Picture {
    if turns == 0 {
        return p;
    }
    let (w, h) = (p.width, p.height);
    let (nw, nh) = if turns == 2 { (w, h) } else { (h, w) };
    let mut rgba = Vec::with_capacity(p.rgba.len());
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match turns {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (w - 1 - y, x),
            };
            let i = (sy * w + sx) * 4;
            rgba.extend_from_slice(p.rgba.get(i..i + 4).unwrap_or(&[0; 4]));
        }
    }
    Picture { width: nw, height: nh, rgba }
}

#[cfg(test)]
mod tests {
    use craft_video::frame::{ColorTags, Samples, Subsampling};

    use super::*;

    fn flat(w: u32, h: u32, yuv: [u8; 3], matrix: u8) -> VideoFrame {
        let plane = |w: u32, h: u32, v| Plane::packed(w, h, 8, Samples::U8(vec![v; (w * h) as usize])).unwrap();
        let [y, u, v] = yuv;
        let planes = vec![plane(w, h, y), plane(w / 2, h / 2, u), plane(w / 2, h / 2, v)];
        let mut f = VideoFrame::new(w, h, ColorFamily::YCbCr, Subsampling::S420, planes, None).unwrap();
        f.color = ColorTags { matrix, ..ColorTags::UNSPECIFIED };
        f
    }

    fn close(p: &Picture, want: [u8; 3]) {
        for (got, want) in p.rgba[..3].iter().zip(want) {
            assert!(got.abs_diff(want) <= 3, "{:?} ≠ {want:?}", &p.rgba[..3]);
        }
        assert_eq!(p.rgba[3], 255);
    }

    #[test]
    fn colores() {
        close(&convert(&flat(64, 32, [235, 128, 128], 1), 64, 0, 1.0).unwrap(), [255, 255, 255]);
        close(&convert(&flat(64, 32, [16, 128, 128], 1), 64, 0, 1.0).unwrap(), [0, 0, 0]);
        // Rojo puro en BT.601 y en BT.709.
        close(&convert(&flat(64, 32, [81, 90, 240], 6), 64, 0, 1.0).unwrap(), [255, 0, 0]);
        close(&convert(&flat(64, 32, [63, 102, 240], 1), 64, 0, 1.0).unwrap(), [255, 0, 0]);
    }

    #[test]
    fn tamanos_y_giros() {
        let f = flat(640, 360, [100, 128, 128], 1);
        let size = |px, turns, aspect| convert(&f, px, turns, aspect).map(|p| (p.width, p.height)).unwrap();
        assert_eq!(size(320, 0, 1.0), (320, 180));
        assert_eq!(size(4000, 0, 1.0), (640, 360));
        assert_eq!(size(320, 1, 1.0), (180, 320));
        // Pixeles anchos: el video es más ancho de lo que dicen sus columnas.
        assert_eq!(size(4000, 0, 2.0), (1280, 360));
    }

    #[test]
    fn giro_a_la_derecha() {
        let p = |v: &[u8], w, h| Picture { width: w, height: h, rgba: v.iter().flat_map(|v| [*v; 4]).collect() };
        // 1 2 3      4 1
        // 4 5 6  →   5 2
        //            6 3
        assert_eq!(turn(p(&[1, 2, 3, 4, 5, 6], 3, 2), 1), p(&[4, 1, 5, 2, 6, 3], 2, 3));
        assert_eq!(turn(p(&[1, 2, 3, 4, 5, 6], 3, 2), 2), p(&[6, 5, 4, 3, 2, 1], 3, 2));
        assert_eq!(turn(p(&[1, 2, 3, 4, 5, 6], 3, 2), 3), p(&[3, 6, 2, 5, 1, 4], 2, 3));
    }
}

//! Formas con degradado para el mapa de tamaños: egui solo rellena de un color.

use egui::epaint::{CubicBezierShape, Mesh, Shadow};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};
use iurefficient_ui::theme::blend;

/// Hacia el blanco si `k` es positivo, hacia el negro si no.
pub fn shift(c: Color32, k: f32) -> Color32 {
    blend(c, if k > 0.0 { Color32::WHITE } else { Color32::BLACK }.gamma_multiply(k.abs()))
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

/// Un rectángulo redondeado con un degradado de la esquina de arriba a la de abajo.
pub fn tile(p: &Painter, r: Rect, radius: f32, from: Color32, to: Color32) {
    let k = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    let (w, h) = (r.width().max(0.1), r.height().max(0.1));
    // El color es lineal con la posición, así que basta interpolar entre los vértices.
    let color = |q: Pos2| mix(from, to, ((q.x - r.left()) / w + (q.y - r.top()) / h) / 2.0);
    let mut m = Mesh::default();
    m.colored_vertex(r.center(), color(r.center()));
    let steps = if k < 1.0 { 0 } else { (k as u32 / 2).clamp(2, 5) };
    let corners = [
        (r.right() - k, r.top() + k),
        (r.right() - k, r.bottom() - k),
        (r.left() + k, r.bottom() - k),
        (r.left() + k, r.top() + k),
    ];
    for (i, (x, y)) in corners.into_iter().enumerate() {
        for s in 0..=steps {
            let part = if steps == 0 { 0.5 } else { s as f32 / steps as f32 };
            let a = (i as f32 - 1.0 + part) * std::f32::consts::FRAC_PI_2;
            let q = if steps == 0 {
                [r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()][i]
            } else {
                pos2(x + k * a.cos(), y + k * a.sin())
            };
            m.colored_vertex(q, color(q));
        }
    }
    let n = m.vertices.len() as u32 - 1;
    for i in 1..=n {
        m.add_triangle(0, i, i % n + 1);
    }
    p.add(Shape::mesh(m));
}

/// Resplandor alrededor de lo elegido.
pub fn glow(p: &Painter, r: Rect, radius: f32, color: Color32) {
    let s = Shadow { offset: [0, 0], blur: 18, spread: 3, color: color.gamma_multiply(0.75) };
    p.add(s.as_shape(r, radius));
    p.rect_stroke(r, radius, Stroke::new(2.0, shift(color, 0.65)), StrokeKind::Outside);
}

/// Cuánto sube o baja la orilla de una capa. La de abajo de una y la de arriba de la siguiente
/// llevan el mismo `phase`, para que el hueco entre ellas sea parejo.
fn wave(x: f32, width: f32, phase: f32) -> f32 {
    3.5 * (x / width.max(1.0) * 5.2 + phase).sin()
}

/// Una capa: orillas onduladas, degradado a lo ancho y una franja de color a la izquierda.
pub fn layer(p: &Painter, r: Rect, phase: f32, (from, to): (Color32, Color32), edge: Color32) {
    const ROUND: f32 = 9.0;
    let w = r.width();
    let n = ((w / 10.0) as usize).clamp(2, 400);
    // Cerca de los lados los puntos van juntos, para las esquinas.
    let near = [0.0, 0.6, 2.0, 4.2, 6.5, ROUND];
    let mut xs: Vec<f32> = near.to_vec();
    xs.extend((1..n).map(|i| w * i as f32 / n as f32).filter(|x| *x > ROUND && *x < w - ROUND));
    xs.extend(near.iter().rev().map(|d| w - d));
    let bend = |x: f32| {
        let d = ROUND - x.min(w - x).min(ROUND);
        ROUND - (ROUND * ROUND - d * d).max(0.0).sqrt()
    };
    let top: Vec<Pos2> = xs.iter().map(|x| pos2(r.left() + x, r.top() + wave(*x, w, phase) + bend(*x))).collect();
    let low: Vec<Pos2> =
        xs.iter().map(|x| pos2(r.left() + x, r.bottom() + wave(*x, w, phase + 0.7) - bend(*x))).collect();
    let fill = |upto: f32, color: &dyn Fn(f32) -> Color32| {
        let mut m = Mesh::default();
        for ((x, a), b) in xs.iter().zip(&top).zip(&low).filter(|((x, _), _)| **x <= upto) {
            let i = m.vertices.len() as u32;
            m.colored_vertex(*a, color(*x));
            m.colored_vertex(*b, shift(color(*x), -0.08));
            if i > 0 {
                m.add_triangle(i - 2, i - 1, i);
                m.add_triangle(i - 1, i, i + 1);
            }
        }
        p.add(Shape::mesh(m));
    };
    fill(w, &|x| mix(from, to, x / w));
    fill(6.6, &|_| edge);
    let mut around = top;
    around.extend(low.into_iter().rev());
    p.add(Shape::closed_line(around, Stroke::new(1.2, mix(to, edge, 0.75))));
}

/// La curva que une una capa con cada una de sus barras.
pub fn link(p: &Painter, a: Pos2, b: Pos2, color: Color32) {
    let mid = (a.x + b.x) / 2.0;
    let points = [a, pos2(mid, a.y), pos2(mid, b.y), b];
    p.add(CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, Stroke::new(1.2, color)));
}

/// Una dona. Cada parte es su peso y su color; `on`, la que se resalta.
pub fn donut(p: &Painter, r: Rect, parts: &[(f64, Color32)], on: Option<usize>, back: Color32) {
    let total: f64 = parts.iter().map(|x| x.0).sum();
    let (c, out) = (r.center(), r.width() / 2.0 - 1.0);
    let hole = out * 0.6;
    let mut at = 0.0f64;
    for (i, (size, color)) in parts.iter().enumerate() {
        let to = at + size / total.max(1.0);
        let color = if on.is_none_or(|o| o == i) { *color } else { blend(back, color.gamma_multiply(0.35)) };
        let steps = (((to - at) * 90.0) as u32).max(1);
        let mut m = Mesh::default();
        for s in 0..=steps {
            let part = at + (to - at) * f64::from(s) / f64::from(steps);
            let a = (part * std::f64::consts::TAU) as f32 - std::f32::consts::FRAC_PI_2;
            let d = vec2(a.cos(), a.sin());
            m.colored_vertex(c + d * hole, shift(color, -0.1));
            m.colored_vertex(c + d * out, shift(color, 0.1));
            if s > 0 {
                let i = s * 2;
                m.add_triangle(i - 2, i - 1, i);
                m.add_triangle(i - 1, i, i + 1);
            }
        }
        p.add(Shape::mesh(m));
        at = to;
    }
    // Las orillas, para que no se vean escalones.
    for k in [hole, out] {
        p.circle_stroke(c, k, Stroke::new(1.5, back));
    }
}

/// Qué parte de la dona está en `at`.
pub fn slice(r: Rect, parts: &[(f64, Color32)], at: Pos2) -> Option<usize> {
    let d = at - r.center();
    let out = r.width() / 2.0;
    if !(out * 0.5..=out).contains(&d.length()) {
        return None;
    }
    let turn = f64::from((d.angle() + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU));
    let total: f64 = parts.iter().map(|x| x.0).sum();
    let mut left = turn / std::f64::consts::TAU * total;
    parts.iter().position(|(s, _)| {
        left -= s;
        left < 0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partes_de_la_dona() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let parts = [(3.0, Color32::RED), (1.0, Color32::BLUE)];
        assert_eq!(slice(r, &parts, pos2(90.0, 50.0)), Some(0));
        assert_eq!(slice(r, &parts, pos2(20.0, 20.0)), Some(1));
        assert!(slice(r, &parts, r.center()).is_none() && slice(r, &parts, pos2(1.0, 1.0)).is_none());
    }
}

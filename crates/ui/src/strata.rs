//! El mapa en capas: una por carpeta o por tipo, con sus partes en barras, de mayor a menor. Las
//! medidas empiezan en cero; quien dibuja las lleva a su lugar.

use egui::{Pos2, Rect, pos2, vec2};
use iurefiles_engine::Node;

use crate::map::Cell;

/// Capas que se enseñan; las demás van juntas en la última.
const MAX_LAYERS: usize = 14;
const ROWS: usize = 3;
const GAP: f32 = 10.0;
/// Aire dentro de una capa: las orillas ondulan.
const PAD: f32 = 13.0;
/// Lugar para lo demás al final del último renglón.
const MORE: f32 = 54.0;
/// Lo más angosto que se puede señalar con el mouse.
const THIN: f32 = 9.0;
/// Si una barra es más corta que `SHORT`, su nombre va a un lado y toma `ASIDE`.
const SHORT: f32 = 90.0;
const ASIDE: f32 = 190.0;

pub struct Layer {
    /// La capa entera.
    pub cell: Cell,
    /// Dónde empieza cada renglón de barras.
    pub rows: Vec<Pos2>,
}

/// Lo que ocupa a la izquierda el nombre de cada capa.
pub fn side(width: f32) -> f32 {
    (width * 0.24).clamp(110.0, 230.0)
}

/// Las capas, sus barras y el alto de todo.
pub fn lay(root: &Node, width: f32) -> (Vec<Layer>, Vec<Cell>, f32) {
    // Los archivos sueltos van juntos: uno por capa no diría nada.
    let (loose, mut dirs): (Vec<&Node>, Vec<&Node>) = root.kids.iter().partition(|k| k.rec.is_some() || k.rest);
    let others = if dirs.len() > MAX_LAYERS { dirs.split_off(MAX_LAYERS - 1) } else { Vec::new() };
    let mut groups: Vec<(Cell, Vec<&Node>)> =
        dirs.into_iter().map(|d| (Cell::of(d, Rect::ZERO), d.kids.iter().collect())).collect();
    for (kids, dirs) in [(loose, false), (others, true)] {
        if let Some(mut c) = Cell::sum(&kids, Rect::ZERO) {
            c.loose = !dirs;
            groups.push((c, kids));
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.0.size));

    let (mut layers, mut cells, mut y) = (Vec::new(), Vec::new(), 4.0);
    let left = side(width);
    let room = (width - left - PAD).max(40.0);
    for (mut cell, kids) in groups {
        let share = cell.size as f32 / root.size.max(1) as f32;
        let bar = 21.0 + 13.0 * share.sqrt();
        let n = kids.len().clamp(1, ROWS);
        let tall = (n as f32 * (bar + 5.0) - 5.0 + PAD * 2.0).max(74.0);
        cell.rect = Rect::from_min_size(pos2(0.0, y), vec2(width, tall));
        let first = cell.rect.center().y - (n as f32 * (bar + 5.0) - 5.0) / 2.0;
        let rows: Vec<Pos2> = (0..n).map(|i| pos2(left, first + i as f32 * (bar + 5.0))).collect();
        // En una misma capa, el largo siempre es el tamaño.
        let biggest = kids.first().map_or(1, |k| k.size.max(1)) as f32;
        let scale = if kids.len() > ROWS { room - MORE } else { room } / biggest;
        let mut small = kids.iter().skip(n).copied().peekable();
        for (i, (k, at)) in kids.iter().zip(&rows).enumerate() {
            let w = (k.size as f32 * scale).max(THIN);
            let mut cell = Cell::of(k, Rect::from_min_size(*at, vec2(w, bar)));
            let last = i + 1 == n;
            let mut x = at.x + w + 5.0;
            let end = left + room - if last && kids.len() > ROWS { MORE + 5.0 } else { 0.0 };
            if w < SHORT && x + ASIDE <= end {
                cell.aside = ASIDE - 8.0;
                x += ASIDE;
            }
            cells.push(cell);
            while let Some(k) = small.next_if(|k| x + (k.size as f32 * scale).max(THIN) <= end) {
                let w = (k.size as f32 * scale).max(THIN);
                cells.push(Cell::of(k, Rect::from_min_size(pos2(x, at.y), vec2(w, bar))));
                x += w + 5.0;
            }
            if last {
                let more: Vec<&Node> = small.by_ref().collect();
                let r = Rect::from_min_size(pos2(x, at.y), vec2(MORE, bar));
                cells.extend(Cell::sum(&more, r));
            }
        }
        y = cell.rect.bottom() + GAP;
        layers.push(Layer { cell, rows });
    }
    (layers, cells, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, size: u64, kids: Vec<Node>) -> Node {
        Node { name: name.into(), path: format!("/{name}"), size, files: 1, kids, ..Node::default() }
    }

    #[test]
    fn nada_se_pierde_ni_se_sale() {
        let mut dirs: Vec<Node> = (0..30u64)
            .map(|i| {
                let kids: Vec<Node> = (0..i + 1).map(|k| node("k", 1000 / (k + 1) + 1, vec![])).collect();
                node("d", kids.iter().map(|k| k.size).sum(), kids)
            })
            .collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.size));
        let root = node("", dirs.iter().map(|d| d.size).sum(), dirs);
        for width in [260.0, 700.0, 1600.0] {
            let (layers, cells, tall) = lay(&root, width);
            assert_eq!(layers.len(), MAX_LAYERS);
            assert_eq!(layers.iter().map(|l| l.cell.size).sum::<u64>(), root.size);
            assert_eq!(cells.iter().map(|c| c.size).sum::<u64>(), root.size);
            for c in &cells {
                let l = layers.iter().find(|l| l.cell.rect.contains_rect(c.rect));
                assert!(l.is_some() && c.rect.bottom() < tall, "{width} {:?}", c.rect);
            }
            for (i, a) in cells.iter().enumerate() {
                assert!(cells.iter().skip(i + 1).all(|b| !a.rect.shrink(0.1).intersects(b.rect)), "{width}");
            }
        }
        assert!(lay(&Node::default(), 500.0).0.is_empty());
    }
}

//! Miniaturas en memoria de video: se piden al verse y se sueltan las que llevan rato sin verse.

use std::collections::HashMap;

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use iurefiles_engine::{Image, Previews, Row, Want, can_thumb};

/// Unos 200 MB de textura como máximo.
const MAX: usize = 500;

enum State {
    Asked,
    Ready(TextureHandle),
    Failed,
}

#[derive(Default)]
pub struct Thumbs {
    map: HashMap<(u64, i64), (State, u64)>,
}

impl Thumbs {
    /// La miniatura de `row`, si ya está. La pide si hace falta.
    pub fn get(&mut self, ctx: &Context, previews: &Previews, row: &Row) -> Option<TextureHandle> {
        if !can_thumb(&row.rec) {
            return None;
        }
        let frame = ctx.cumulative_frame_nr();
        let e = self.map.entry((row.rec.id, row.rec.mtime)).or_insert_with(|| {
            previews.ask(&row.path, &row.rec, Want::Thumb);
            (State::Asked, frame)
        });
        e.1 = frame;
        match &e.0 {
            State::Ready(t) => Some(t.clone()),
            State::Asked | State::Failed => None,
        }
    }

    /// Las que no se pudieron se vuelven a intentar.
    pub fn retry(&mut self) {
        self.map.retain(|_, (s, _)| !matches!(s, State::Failed));
    }

    pub fn put(&mut self, ctx: &Context, id: u64, mtime: i64, image: Result<Option<Image>, String>) {
        let frame = ctx.cumulative_frame_nr();
        let state = match image {
            Ok(Some(i)) => State::Ready(load(ctx, "miniatura", &i, SMALL)),
            // Se descartó sin hacerla: si aún se ve, se vuelve a pedir.
            Ok(None) => {
                self.map.remove(&(id, mtime));
                return;
            }
            Err(_) => State::Failed,
        };
        self.map.insert((id, mtime), (state, frame));
        if self.map.len() > MAX {
            let mut ages: Vec<u64> = self.map.values().map(|(_, f)| *f).collect();
            ages.sort_unstable();
            let old = ages.get(MAX / 4).copied().unwrap_or(0);
            // Nunca las de este cuadro, aunque sean muchas.
            self.map.retain(|_, (_, f)| *f > old || *f + 1 >= frame);
        }
    }
}

/// Las miniaturas se dibujan mucho más chicas de lo que son: sin versiones reducidas saldrían dentadas.
const SMALL: TextureOptions = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));

pub fn texture(ctx: &Context, name: &str, i: &Image) -> TextureHandle {
    load(ctx, name, i, TextureOptions::LINEAR)
}

fn load(ctx: &Context, name: &str, i: &Image, options: TextureOptions) -> TextureHandle {
    let img = if i.rgba.len() == i.width * i.height * 4 {
        ColorImage::from_rgba_unmultiplied([i.width, i.height], &i.rgba)
    } else {
        ColorImage::example()
    };
    ctx.load_texture(name, img, options)
}

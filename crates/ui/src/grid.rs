//! Vista de miniaturas.

use egui::{Align2, Key, Modifiers, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use iurefficient_ui::list::ListState;
use iurefficient_ui::theme;
use iurefiles_engine::{Previews, Row};

use crate::clip::Clip;
use crate::kinds;
use crate::thumbs::Thumbs;

const SIDE: f32 = 150.0;
const LABEL: f32 = 34.0;
const GAP: f32 = 8.0;

#[derive(Default)]
pub struct Action {
    pub open: bool,
    pub menu: Option<Response>,
}

pub fn show(
    ui: &mut Ui,
    rows: &[Row],
    list: &mut ListState,
    thumbs: &mut Thumbs,
    apps: &mut crate::apps::Apps,
    previews: &Previews,
    clip: &Clip,
) -> Action {
    let c = theme::colors(ui);
    let mut act = Action::default();
    let cols = (((ui.available_width() - GAP) / (SIDE + GAP)).floor() as usize).max(1);
    let cell_h = SIDE + LABEL + GAP;
    let lines = rows.len().div_ceil(cols);
    let body = ui.scope_id().with("miniaturas");
    let before = list.selection.cursor();
    let key_of = |i: usize| rows.get(i).map_or(0, |r| r.rec.id);
    if ui.memory(|m| m.has_focus(body)) {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                body,
                egui::EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: false },
            );
        });
        // Con Mayús, la selección se extiende.
        let shift = ui.input(|i| i.modifiers.shift);
        let mods = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
        let step = |k| ui.input_mut(|i| i.count_and_consume_key(mods, k)) as isize;
        let wide = isize::try_from(cols).unwrap_or(1);
        let by = step(Key::ArrowRight) - step(Key::ArrowLeft) + wide * (step(Key::ArrowDown) - step(Key::ArrowUp));
        if by != 0 {
            let to = before.map_or(0, |b| b.saturating_add_signed(by).min(rows.len().saturating_sub(1)));
            if to < rows.len() {
                list.selection.move_to(to, shift, false, &key_of);
            }
        }
        act.open |= ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    }
    let moved = list.selection.cursor().filter(|c| Some(*c) != ui.data(|d| d.get_temp::<usize>(body)));
    if let Some(cur) = list.selection.cursor() {
        ui.data_mut(|d| d.insert_temp(body, cur));
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_viewport(ui, |ui, view| {
        ui.set_height(lines as f32 * cell_h + GAP);
        let origin = ui.max_rect().min + vec2(GAP, GAP);
        let place = |i: usize| {
            let at = vec2((i % cols) as f32 * (SIDE + GAP), (i / cols) as f32 * cell_h);
            Rect::from_min_size(origin + at, vec2(SIDE, SIDE + LABEL))
        };
        if let Some(m) = moved {
            ui.scroll_to_rect(place(m).expand(GAP), None);
        }
        let first = ((view.min.y / cell_h).floor().max(0.0) as usize) * cols;
        let last = (((view.max.y / cell_h).ceil().max(0.0) as usize) * cols).min(rows.len());
        let area = Rect::from_min_size(ui.max_rect().min + vec2(0.0, view.min.y), view.size());
        let resp = ui.interact(area, body, Sense::click());
        let at = |p: egui::Pos2| (first..last).find(|i| place(*i).contains(p));
        let clicked = resp.clicked() || resp.secondary_clicked();
        if let Some(p) = resp.interact_pointer_pos().filter(|_| clicked) {
            resp.request_focus();
            match at(p) {
                // El menú es de todo lo elegido, si se pidió sobre algo elegido.
                Some(i) if resp.secondary_clicked() => {
                    if !list.selection.is_selected(key_of(i)) {
                        list.selection.select_only(i, key_of(i));
                    }
                }
                Some(i) => {
                    list.selection.click(i, ui.input(|i| i.modifiers), &key_of);
                    ui.data_mut(|d| d.insert_temp(body, i));
                    act.open |= resp.double_clicked();
                }
                None => list.selection.clear(),
            }
        }
        let hover = resp.hover_pos().and_then(at);
        for i in first..last {
            let Some(r) = rows.get(i) else { break };
            let rect = place(i);
            let p = ui.painter_at(rect.expand(2.0));
            let selected = list.selection.is_selected(r.rec.id);
            if selected || hover == Some(i) {
                p.rect_filled(rect, 6.0, if selected { c.selection } else { c.hover });
            }
            let pic = Rect::from_min_size(rect.min, vec2(SIDE, SIDE)).shrink(8.0);
            match thumbs.get(ui.ctx(), previews, r) {
                Some(t) => {
                    let s = t.size_vec2();
                    let k = (pic.width() / s.x).min(pic.height() / s.y).min(1.0);
                    let at = Rect::from_center_size(pic.center(), s * k);
                    p.image(t.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
                    p.rect_stroke(at, 0.0, Stroke::new(1.0, c.separator), egui::StrokeKind::Outside);
                }
                None => {
                    let icon = Rect::from_center_size(pic.center(), vec2(44.0, 44.0));
                    if !kinds::app_icon(&p, icon, r, apps) {
                        kinds::paint_row(&p, icon, r, c.text_muted, if r.dir { c.accent } else { c.text_muted });
                    }
                    if !r.rec.ext.is_empty() {
                        let at = icon.center_bottom() + vec2(0.0, 6.0);
                        p.text(
                            at,
                            Align2::CENTER_TOP,
                            r.rec.ext.to_uppercase(),
                            theme::small_font(ui.ctx()),
                            c.text_muted,
                        );
                    }
                }
            }
            let name = r.name();
            let ink = if clip.is_cut(&r.path) { c.text_muted } else { c.text };
            let mut job = egui::text::LayoutJob::simple(name.into(), theme::small_font(ui.ctx()), ink, SIDE - 8.0);
            job.wrap.max_rows = 2;
            job.wrap.break_anywhere = true;
            job.halign = egui::Align::Center;
            let g = p.layout_job(job);
            p.galley(pos2(rect.center().x, pic.bottom() + 6.0), g, ink);
            let a = ui.interact(rect, body.with(i), Sense::hover());
            a.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, name));
        }
        act.menu = Some(resp);
    });
    act
}

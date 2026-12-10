//! Symbol buttons drawn with the painter: no words, no emoji, sharp corners.
//! Every button has a hover tooltip carrying its real name.

use egui::{pos2, Color32, Pos2, Response, Sense, Shape, Stroke, Ui, Vec2};

use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Up,
    Back,
    Forward,
    Refresh,
    SelectAll,
    SelectNone,
    InvertSelection,
    NewFolder,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    Info,
    Filter,
    Columns,
    Open,
    NewTab,
    Reveal,
    /// A folder with a view of its own.
    FolderView,
}

fn seg(ui: &Ui, a: Pos2, b: Pos2, s: Stroke) {
    ui.painter().line_segment([a, b], s);
}

fn arrow(ui: &Ui, c: Pos2, dir: Vec2, s: Stroke) {
    // dir is a unit vector pointing where the arrow points.
    let r = 7.0;
    let perp = Vec2::new(-dir.y, dir.x);
    let tip = c + dir * r;
    let tail = c - dir * r;
    seg(ui, tail, tip, s);
    seg(ui, tip, tip - dir * 5.0 + perp * 5.0, s);
    seg(ui, tip, tip - dir * 5.0 - perp * 5.0, s);
}

pub fn paint(ui: &Ui, icon: Icon, c: Pos2, col: Color32) {
    let s = Stroke::new(1.6_f32, col);
    match icon {
        Icon::Up => arrow(ui, c, Vec2::new(0.0, -1.0), s),
        Icon::Back => arrow(ui, c, Vec2::new(-1.0, 0.0), s),
        Icon::Forward => arrow(ui, c, Vec2::new(1.0, 0.0), s),
        Icon::Refresh => {
            let r = 7.0_f32;
            let mut pts = Vec::new();
            let steps = 20;
            for i in 0..=steps {
                let a = (-0.2 + 4.9 * i as f32 / steps as f32) as f32;
                pts.push(pos2(c.x + r * a.cos(), c.y + r * a.sin()));
            }
            let end = *pts.last().unwrap();
            ui.painter().add(Shape::line(pts, s));
            seg(ui, end, end + Vec2::new(5.0, -1.0), s);
            seg(ui, end, end + Vec2::new(0.0, -5.5), s);
        }
        Icon::SelectAll => {
            let r = egui::Rect::from_center_size(c, Vec2::splat(14.0));
            ui.painter().rect_stroke(r, 0.0, s);
            ui.painter().rect_filled(r.shrink(3.5), 0.0, col);
        }
        Icon::SelectNone => {
            let r = egui::Rect::from_center_size(c, Vec2::splat(14.0));
            ui.painter().rect_stroke(r, 0.0, s);
        }
        Icon::NewFolder => {
            let r = egui::Rect::from_center_size(c + Vec2::new(0.0, 1.0), Vec2::new(16.0, 12.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, r.left_top(), r.left_top() + Vec2::new(0.0, -2.5), s);
            seg(ui, r.left_top() + Vec2::new(0.0, -2.5), r.left_top() + Vec2::new(6.0, -2.5), s);
            seg(ui, c + Vec2::new(0.0, -1.0), c + Vec2::new(0.0, 5.0), s);
            seg(ui, c + Vec2::new(-3.0, 2.0), c + Vec2::new(3.0, 2.0), s);
        }
        Icon::Cut => {
            seg(ui, c + Vec2::new(-5.0, -8.0), c + Vec2::new(4.0, 3.0), s);
            seg(ui, c + Vec2::new(5.0, -8.0), c + Vec2::new(-4.0, 3.0), s);
            ui.painter().circle_stroke(c + Vec2::new(-4.5, 6.0), 3.0, s);
            ui.painter().circle_stroke(c + Vec2::new(4.5, 6.0), 3.0, s);
        }
        Icon::Copy => {
            let a = egui::Rect::from_min_size(c + Vec2::new(-8.0, -8.0), Vec2::new(10.0, 12.0));
            let b = egui::Rect::from_min_size(c + Vec2::new(-3.0, -4.0), Vec2::new(10.0, 12.0));
            ui.painter().rect_stroke(a, 0.0, s);
            ui.painter().rect_filled(b, 0.0, theme::BG_PANEL);
            ui.painter().rect_stroke(b, 0.0, s);
        }
        Icon::Paste => {
            let r = egui::Rect::from_center_size(c + Vec2::new(0.0, 1.0), Vec2::new(14.0, 16.0));
            ui.painter().rect_stroke(r, 0.0, s);
            let clip = egui::Rect::from_center_size(c + Vec2::new(0.0, -7.0), Vec2::new(7.0, 3.5));
            ui.painter().rect_filled(clip, 0.0, col);
            seg(ui, c + Vec2::new(-4.0, 0.0), c + Vec2::new(4.0, 0.0), s);
            seg(ui, c + Vec2::new(-4.0, 4.0), c + Vec2::new(2.0, 4.0), s);
        }
        Icon::Rename => {
            seg(ui, c + Vec2::new(0.0, -7.0), c + Vec2::new(0.0, 7.0), s);
            seg(ui, c + Vec2::new(-3.0, -7.0), c + Vec2::new(3.0, -7.0), s);
            seg(ui, c + Vec2::new(-3.0, 7.0), c + Vec2::new(3.0, 7.0), s);
            seg(ui, c + Vec2::new(5.0, -4.0), c + Vec2::new(8.0, -4.0), s);
            seg(ui, c + Vec2::new(5.0, 4.0), c + Vec2::new(8.0, 4.0), s);
            seg(ui, c + Vec2::new(8.0, -4.0), c + Vec2::new(8.0, 4.0), s);
        }
        Icon::Delete => {
            seg(ui, c + Vec2::new(-8.0, -5.0), c + Vec2::new(8.0, -5.0), s);
            seg(ui, c + Vec2::new(-2.5, -5.0), c + Vec2::new(-2.5, -8.0), s);
            seg(ui, c + Vec2::new(2.5, -5.0), c + Vec2::new(2.5, -8.0), s);
            seg(ui, c + Vec2::new(-2.5, -8.0), c + Vec2::new(2.5, -8.0), s);
            seg(ui, c + Vec2::new(-6.0, -5.0), c + Vec2::new(-5.0, 8.0), s);
            seg(ui, c + Vec2::new(6.0, -5.0), c + Vec2::new(5.0, 8.0), s);
            seg(ui, c + Vec2::new(-5.0, 8.0), c + Vec2::new(5.0, 8.0), s);
            seg(ui, c + Vec2::new(0.0, -2.0), c + Vec2::new(0.0, 5.0), s);
        }
        Icon::Info => {
            ui.painter().circle_stroke(c, 8.0, s);
            seg(ui, c + Vec2::new(0.0, -1.0), c + Vec2::new(0.0, 4.5), s);
            ui.painter().circle_filled(c + Vec2::new(0.0, -4.0), 1.1, col);
        }
        Icon::Filter => {
            seg(ui, c + Vec2::new(-8.0, -7.0), c + Vec2::new(8.0, -7.0), s);
            seg(ui, c + Vec2::new(-8.0, -7.0), c + Vec2::new(-1.5, 1.0), s);
            seg(ui, c + Vec2::new(8.0, -7.0), c + Vec2::new(1.5, 1.0), s);
            seg(ui, c + Vec2::new(-1.5, 1.0), c + Vec2::new(-1.5, 7.0), s);
            seg(ui, c + Vec2::new(1.5, 1.0), c + Vec2::new(1.5, 5.0), s);
            seg(ui, c + Vec2::new(-1.5, 7.0), c + Vec2::new(1.5, 5.0), s);
        }
        Icon::Columns => {
            let r = egui::Rect::from_center_size(c, Vec2::new(16.0, 14.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, pos2(c.x - 2.7, r.min.y), pos2(c.x - 2.7, r.max.y), s);
            seg(ui, pos2(c.x + 2.7, r.min.y), pos2(c.x + 2.7, r.max.y), s);
        }
        Icon::Open => {
            let r = egui::Rect::from_center_size(c + Vec2::new(-1.5, 1.5), Vec2::splat(13.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, c + Vec2::new(-1.0, 1.0), c + Vec2::new(7.0, -7.0), s);
            seg(ui, c + Vec2::new(7.0, -7.0), c + Vec2::new(2.0, -7.0), s);
            seg(ui, c + Vec2::new(7.0, -7.0), c + Vec2::new(7.0, -2.0), s);
        }
        Icon::NewTab => {
            let r = egui::Rect::from_center_size(c + Vec2::new(0.0, 2.0), Vec2::new(16.0, 11.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, r.left_top(), r.left_top() + Vec2::new(0.0, -4.0), s);
            seg(ui, r.left_top() + Vec2::new(0.0, -4.0), r.left_top() + Vec2::new(7.0, -4.0), s);
            seg(ui, r.left_top() + Vec2::new(7.0, -4.0), r.left_top() + Vec2::new(7.0, 0.0), s);
            seg(ui, c + Vec2::new(0.0, -1.0), c + Vec2::new(0.0, 5.0), s);
            seg(ui, c + Vec2::new(-3.0, 2.0), c + Vec2::new(3.0, 2.0), s);
        }
        Icon::Reveal => {
            let r = egui::Rect::from_center_size(c + Vec2::new(0.0, 1.0), Vec2::new(16.0, 12.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, r.left_top(), r.left_top() + Vec2::new(0.0, -2.5), s);
            seg(ui, r.left_top() + Vec2::new(0.0, -2.5), r.left_top() + Vec2::new(6.0, -2.5), s);
            ui.painter().circle_stroke(c + Vec2::new(-1.0, 1.0), 2.8, s);
            seg(ui, c + Vec2::new(1.0, 3.0), c + Vec2::new(4.0, 6.0), s);
        }
        Icon::FolderView => {
            let r = egui::Rect::from_center_size(c + Vec2::new(0.0, 1.5), Vec2::new(16.0, 11.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, r.left_top(), r.left_top() + Vec2::new(0.0, -3.0), s);
            seg(ui, r.left_top() + Vec2::new(0.0, -3.0), r.left_top() + Vec2::new(6.0, -3.0), s);
            for dx in [-4.0_f32, 0.0, 4.0] {
                let tile = egui::Rect::from_center_size(c + Vec2::new(dx, 2.0), Vec2::splat(2.6));
                ui.painter().rect_filled(tile, 0.0, col);
            }
        }
        Icon::InvertSelection => {
            let r = egui::Rect::from_center_size(c, Vec2::splat(14.0));
            ui.painter().rect_stroke(r, 0.0, s);
            let half = egui::Rect::from_min_max(r.min, pos2(c.x, r.max.y));
            ui.painter().rect_filled(half.shrink(2.5), 0.0, col);
        }
    }
}

/// A square symbol button. Returns the response; check `.clicked()`.
/// Disabled buttons stay in place (dimmed) so the row never shifts.
pub fn button(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool) -> Response {
    toggle_button(ui, icon, tip, enabled, false)
}

/// A symbol button that can be lit (on) to show a state, like the own-view button.
pub fn toggle_button(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool, on: bool) -> Response {
    let size = Vec2::splat(28.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        if on && enabled {
            ui.painter().rect_filled(rect, 0.0, theme::BG_SELECTED);
            ui.painter()
                .rect_stroke(rect, 0.0, Stroke::new(1.0_f32, theme::ACCENT));
        } else if enabled && resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, theme::BG_ELEVATED);
            ui.painter()
                .rect_stroke(rect, 0.0, Stroke::new(1.0_f32, theme::BORDER_ACTIVE));
        }
        let col = if !enabled {
            theme::TEXT_MUTED.gamma_multiply(0.45)
        } else if resp.hovered() {
            Color32::WHITE
        } else {
            theme::TEXT_PRIMARY
        };
        paint(ui, icon, rect.center(), col);
    }
    resp.on_hover_text(tip)
}

/// Small, quiet arrow that opens a sub-folder list. No frame, no padding.
pub fn crumb_arrow(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        let v = &mut ui.style_mut().visuals;
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.weak_bg_fill = Color32::TRANSPARENT;
            w.bg_fill = Color32::TRANSPARENT;
            w.bg_stroke = Stroke::NONE;
        }
        ui.spacing_mut().button_padding = Vec2::new(1.0, 0.0);
        ui.spacing_mut().interact_size.y = 18.0;
        ui.menu_button(
            egui::RichText::new("\u{203A}").size(12.0).color(theme::TEXT_MUTED),
            add,
        );
    });
}

/// A symbol button that opens a dropdown panel below it.
pub fn menu_icon(ui: &mut Ui, icon: Icon, tip: &str, close_on_click: bool, add: impl FnOnce(&mut Ui)) {
    let resp = button(ui, icon, tip, true);
    let id = ui.make_persistent_id(("menu_icon", tip));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    let behavior = if close_on_click {
        egui::PopupCloseBehavior::CloseOnClick
    } else {
        egui::PopupCloseBehavior::CloseOnClickOutside
    };
    egui::popup::popup_below_widget(ui, id, &resp, behavior, add);
}

/// Right-click menu for any text box: Cut, Copy, Paste, Select all, Clear.
/// Returns true when the text was changed from the menu.
pub fn text_menu(resp: &Response, text: &mut String) -> bool {
    text_menu_impl(resp, text, false)
}

/// Status line message left by a copy menu; the app picks it up on the next frame.
pub fn copied_note_id() -> egui::Id {
    egui::Id::new("hanap_copied_note")
}

pub fn copy_and_note(ctx: &egui::Context, what: &str, text: String) {
    ctx.copy_text(text);
    ctx.data_mut(|d| d.insert_temp(copied_note_id(), format!("Copied {} to clipboard.", what)));
    ctx.request_repaint();
}

/// Right-click Copy menu for text that is only displayed. Each entry is (what, text).
pub fn copy_menu(resp: &Response, entries: &[(&str, &str)]) {
    resp.context_menu(|ui| {
        for (what, text) in entries {
            if ui.button(format!("Copy {}", what)).clicked() {
                copy_and_note(ui.ctx(), what, text.to_string());
                ui.close_menu();
            }
        }
    });
}

/// Same as text_menu, for multi-line boxes (pasted line breaks are kept).
pub fn text_menu_multiline(resp: &Response, text: &mut String) -> bool {
    text_menu_impl(resp, text, true)
}

fn text_menu_impl(resp: &Response, text: &mut String, multiline: bool) -> bool {
    let id = resp.id;
    let mut changed = false;
    let ctx0 = resp.ctx.clone();
    let open_now = resp.context_menu_opened();
    // A right-click moves the text cursor before the menu opens, so remember the
    // selection from the frames before the click and use that inside the menu.
    let sel_id = id.with("menu_sel");
    let right = ctx0.input(|i| i.pointer.secondary_down() || i.pointer.secondary_pressed());
    if !open_now && !right {
        if let Some(r) = egui::TextEdit::load_state(&ctx0, id).and_then(|s| s.cursor.char_range()) {
            let x = r.primary.index;
            let y = r.secondary.index;
            ctx0.data_mut(|d| d.insert_temp(sel_id, (x.min(y), x.max(y))));
        }
    }
    // When the menu closes without another box taking focus, give focus back.
    let was_id = id.with("menu_was_open");
    let was_open: bool = ctx0.data(|d| d.get_temp(was_id)).unwrap_or(false);
    if was_open && !open_now && ctx0.memory(|m| m.focused().is_none()) {
        ctx0.memory_mut(|m| m.request_focus(id));
    }
    ctx0.data_mut(|d| d.insert_temp(was_id, open_now));

    resp.context_menu(|ui| {
        let ctx = ui.ctx().clone();
        let n = text.chars().count();
        let (a, b) = ctx
            .data(|d| d.get_temp::<(usize, usize)>(sel_id))
            .map(|(x, y)| (x.min(n), y.min(n)))
            .unwrap_or((n, n));
        let has_sel = b > a;
        let byte = |s: &str, ci: usize| s.char_indices().nth(ci).map(|(i, _)| i).unwrap_or(s.len());
        let (ba, bb) = (byte(text, a), byte(text, b));
        let set_cursor = |from: usize, to: usize| {
            if let Some(mut s) = egui::TextEdit::load_state(&ctx, id) {
                s.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(from),
                    egui::text::CCursor::new(to),
                )));
                s.store(&ctx, id);
            }
            ctx.memory_mut(|m| m.request_focus(id));
        };

        if ui.add_enabled(has_sel, egui::Button::new("Cut")).clicked() {
            ctx.copy_text(text[ba..bb].to_string());
            text.replace_range(ba..bb, "");
            changed = true;
            set_cursor(a, a);
            ui.close_menu();
        }
        if ui.add_enabled(has_sel || !text.is_empty(), egui::Button::new("Copy")).clicked() {
            let t = if has_sel { text[ba..bb].to_string() } else { text.clone() };
            ctx.copy_text(t);
            set_cursor(a, b);
            ui.close_menu();
        }
        let clip = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok());
        if ui.add_enabled(clip.as_ref().map_or(false, |c| !c.is_empty()), egui::Button::new("Paste")).clicked() {
            if let Some(c) = clip {
                let c = if multiline {
                    c.replace("\r\n", "\n")
                } else {
                    // One-line boxes: drop trailing line breaks, turn inner ones into spaces.
                    c.trim_end_matches(['\r', '\n']).replace("\r\n", " ").replace(['\r', '\n'], " ")
                };
                text.replace_range(ba..bb, &c);
                changed = true;
                let end = a + c.chars().count();
                set_cursor(end, end);
            }
            ui.close_menu();
        }
        ui.separator();
        if ui.add_enabled(!text.is_empty(), egui::Button::new("Select all")).clicked() {
            set_cursor(0, n);
            ui.close_menu();
        }
        if ui.add_enabled(!text.is_empty(), egui::Button::new("Clear")).clicked() {
            text.clear();
            changed = true;
            set_cursor(0, 0);
            ui.close_menu();
        }
    });
    changed
}

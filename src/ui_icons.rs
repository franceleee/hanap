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
    Sort,
    View,
    More,
    NavPane,
    PreviewPane,
    CommandPalette,
    MoveUp,
    MoveDown,
    Plus,
    Close,
    Folder,
    Drive,
    ThisPc,
    Star,
    Pin,
    Trash,
    Search,
    Duplicates,
    Sql,
    Settings,
    Guide,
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
            ui.painter().rect_filled(b, 0.0, theme::bg_panel());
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
        Icon::Sort => {
            // Up arrow on left, down arrow on right
            seg(ui, c + Vec2::new(-4.0, 6.5), c + Vec2::new(-4.0, -6.5), s);
            seg(ui, c + Vec2::new(-4.0, -6.5), c + Vec2::new(-7.5, -2.5), s);
            seg(ui, c + Vec2::new(-4.0, -6.5), c + Vec2::new(-0.5, -2.5), s);
            seg(ui, c + Vec2::new(4.0, -6.5), c + Vec2::new(4.0, 6.5), s);
            seg(ui, c + Vec2::new(4.0, 6.5), c + Vec2::new(0.5, 2.5), s);
            seg(ui, c + Vec2::new(4.0, 6.5), c + Vec2::new(7.5, 2.5), s);
        }
        Icon::View => {
            // 2x2 grid
            for dx in [-4.0_f32, 4.0] {
                for dy in [-4.0_f32, 4.0] {
                    let r = egui::Rect::from_center_size(c + Vec2::new(dx, dy), Vec2::splat(5.5));
                    ui.painter().rect_stroke(r, 0.0, s);
                }
            }
        }
        Icon::More => {
            for dx in [-5.5_f32, 0.0, 5.5] {
                ui.painter().circle_filled(c + Vec2::new(dx, 0.0), 1.5, col);
            }
        }
        Icon::NavPane => {
            // Right-docked sidebar icon
            let r = egui::Rect::from_center_size(c, Vec2::new(16.0, 13.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, pos2(c.x + 2.5, r.min.y), pos2(c.x + 2.5, r.max.y), s);
            seg(ui, pos2(c.x + 4.5, c.y - 2.5), pos2(r.max.x - 2.0, c.y - 2.5), s);
            seg(ui, pos2(c.x + 4.5, c.y + 1.5), pos2(r.max.x - 2.0, c.y + 1.5), s);
        }
        Icon::PreviewPane => {
            // Eye / inspection frame
            let r = egui::Rect::from_center_size(c, Vec2::new(16.0, 12.0));
            ui.painter().rect_stroke(r, 0.0, s);
            ui.painter().circle_stroke(c, 3.0, s);
            ui.painter().circle_filled(c, 1.0, col);
        }
        Icon::CommandPalette => {
            // >_ prompt inside sharp frame
            let r = egui::Rect::from_center_size(c, Vec2::new(16.0, 13.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, c + Vec2::new(-5.0, -3.0), c + Vec2::new(-1.5, 0.0), s);
            seg(ui, c + Vec2::new(-1.5, 0.0), c + Vec2::new(-5.0, 3.0), s);
            seg(ui, c + Vec2::new(0.5, 3.0), c + Vec2::new(5.0, 3.0), s);
        }
        Icon::MoveUp => {
            seg(ui, c + Vec2::new(-4.0, 2.0), c + Vec2::new(0.0, -2.5), s);
            seg(ui, c + Vec2::new(0.0, -2.5), c + Vec2::new(4.0, 2.0), s);
        }
        Icon::MoveDown => {
            seg(ui, c + Vec2::new(-4.0, -2.0), c + Vec2::new(0.0, 2.5), s);
            seg(ui, c + Vec2::new(0.0, 2.5), c + Vec2::new(4.0, -2.0), s);
        }
        Icon::Plus => {
            seg(ui, c + Vec2::new(-5.0, 0.0), c + Vec2::new(5.0, 0.0), s);
            seg(ui, c + Vec2::new(0.0, -5.0), c + Vec2::new(0.0, 5.0), s);
        }
        Icon::Close => {
            seg(ui, c + Vec2::new(-4.0, -4.0), c + Vec2::new(4.0, 4.0), s);
            seg(ui, c + Vec2::new(4.0, -4.0), c + Vec2::new(-4.0, 4.0), s);
        }
        Icon::Folder => {
            let r = egui::Rect::from_center_size(c + Vec2::new(0.0, 1.0), Vec2::new(13.0, 9.5));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, r.left_top(), r.left_top() + Vec2::new(0.0, -2.2), s);
            seg(ui, r.left_top() + Vec2::new(0.0, -2.2), r.left_top() + Vec2::new(5.0, -2.2), s);
            seg(ui, r.left_top() + Vec2::new(5.0, -2.2), r.left_top() + Vec2::new(6.5, 0.0), s);
        }
        Icon::Drive => {
            let r = egui::Rect::from_center_size(c, Vec2::new(13.0, 9.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, pos2(r.min.x, c.y + 1.5), pos2(r.max.x, c.y + 1.5), s);
            ui.painter().circle_filled(pos2(r.max.x - 3.0, c.y + 3.0), 1.0, col);
        }
        Icon::ThisPc => {
            let r = egui::Rect::from_center_size(c + Vec2::new(0.0, -1.5), Vec2::new(13.0, 8.5));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, c + Vec2::new(0.0, 2.8), c + Vec2::new(0.0, 5.5), s);
            seg(ui, c + Vec2::new(-4.0, 5.5), c + Vec2::new(4.0, 5.5), s);
        }
        Icon::Star => {
            let mut pts = Vec::with_capacity(11);
            for i in 0..=10 {
                let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                let r = if i % 2 == 0 { 6.5 } else { 2.8 };
                pts.push(pos2(c.x + r * a.cos(), c.y + r * a.sin()));
            }
            ui.painter().add(Shape::line(pts, s));
        }
        Icon::Pin => {
            seg(ui, c + Vec2::new(-3.5, -5.0), c + Vec2::new(3.5, -5.0), s);
            seg(ui, c + Vec2::new(-2.5, -5.0), c + Vec2::new(-3.5, 0.5), s);
            seg(ui, c + Vec2::new(2.5, -5.0), c + Vec2::new(3.5, 0.5), s);
            seg(ui, c + Vec2::new(-5.0, 0.5), c + Vec2::new(5.0, 0.5), s);
            seg(ui, c + Vec2::new(0.0, 0.5), c + Vec2::new(0.0, 6.0), s);
        }
        Icon::Trash => {
            seg(ui, c + Vec2::new(-6.0, -4.0), c + Vec2::new(6.0, -4.0), s);
            seg(ui, c + Vec2::new(-2.0, -4.0), c + Vec2::new(-2.0, -6.2), s);
            seg(ui, c + Vec2::new(2.0, -4.0), c + Vec2::new(2.0, -6.2), s);
            seg(ui, c + Vec2::new(-2.0, -6.2), c + Vec2::new(2.0, -6.2), s);
            seg(ui, c + Vec2::new(-4.5, -4.0), c + Vec2::new(-3.8, 6.0), s);
            seg(ui, c + Vec2::new(4.5, -4.0), c + Vec2::new(3.8, 6.0), s);
            seg(ui, c + Vec2::new(-3.8, 6.0), c + Vec2::new(3.8, 6.0), s);
        }
        Icon::Search => {
            ui.painter().circle_stroke(c + Vec2::new(-1.5, -1.5), 4.5, s);
            seg(ui, c + Vec2::new(1.8, 1.8), c + Vec2::new(5.8, 5.8), s);
        }
        Icon::Duplicates => {
            let a = egui::Rect::from_min_size(c + Vec2::new(-6.0, -6.0), Vec2::new(8.5, 9.5));
            let b = egui::Rect::from_min_size(c + Vec2::new(-2.0, -2.5), Vec2::new(8.5, 9.5));
            ui.painter().rect_stroke(a, 0.0, s);
            ui.painter().rect_filled(b, 0.0, theme::bg_panel());
            ui.painter().rect_stroke(b, 0.0, s);
        }
        Icon::Sql => {
            let r = egui::Rect::from_center_size(c, Vec2::new(12.0, 12.0));
            ui.painter().rect_stroke(r, 0.0, s);
            seg(ui, pos2(r.min.x, c.y - 2.0), pos2(r.max.x, c.y - 2.0), s);
            seg(ui, pos2(r.min.x, c.y + 2.0), pos2(r.max.x, c.y + 2.0), s);
        }
        Icon::Settings => {
            ui.painter().circle_stroke(c, 4.5, s);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let dir = Vec2::new(a.cos(), a.sin());
                seg(ui, c + dir * 4.8, c + dir * 7.0, s);
            }
        }
        Icon::Guide => {
            let l = egui::Rect::from_min_size(c + Vec2::new(-6.5, -5.5), Vec2::new(6.5, 11.0));
            let r = egui::Rect::from_min_size(c + Vec2::new(0.0, -5.5), Vec2::new(6.5, 11.0));
            ui.painter().rect_stroke(l, 0.0, s);
            ui.painter().rect_stroke(r, 0.0, s);
        }
    }
}

/// Compact 20x20 ghost icon button (for reorder arrows, tab close/new, etc.).
pub fn mini_button(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool) -> Response {
    let size = Vec2::splat(20.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        if enabled && resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, theme::bg_elevated());
            ui.painter()
                .rect_stroke(rect, 0.0, Stroke::new(1.0_f32, theme::border_active()));
        }
        let col = if !enabled {
            theme::text_muted().gamma_multiply(0.35)
        } else if resp.hovered() {
            theme::text_strong()
        } else {
            theme::text_secondary()
        };
        paint(ui, icon, rect.center(), col);
    }
    resp.on_hover_text(tip)
}

/// Inline painted icon + text row for nav items and tabs (sharp, no raw emoji).
pub fn icon_row(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    let text_col = if selected {
        theme::text_strong()
    } else {
        theme::text_primary()
    };
    let icon_col = if selected {
        theme::accent_soft()
    } else {
        theme::text_secondary()
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::TextStyle::Body.resolve(ui.style()),
        text_col,
    );
    let h = galley.size().y.max(20.0) + 4.0;
    let w = (22.0 + galley.size().x + 8.0).max(ui.available_width().min(120.0));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        if selected {
            ui.painter().rect_filled(rect, 0.0, theme::bg_selected());
            ui.painter()
                .rect_stroke(rect, 0.0, Stroke::new(1.0_f32, theme::border_active()));
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
        }
        let icon_center = pos2(rect.left() + 11.0, rect.center().y);
        paint(ui, icon, icon_center, icon_col);
        let text_pos = pos2(rect.left() + 24.0, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(text_pos, galley, text_col);
    }
    resp
}

/// A page tab at the top: symbol and name, or in a small window only the symbol.
pub fn tab_row(ui: &mut Ui, icon: Icon, label: &str, selected: bool, small: bool) -> Response {
    if small {
        toggle_button(ui, icon, label, true, selected)
    } else {
        icon_row(ui, icon, label, selected)
    }
}

/// Full-width selectable row with painted icon for the sidebar.
pub fn sidebar_row(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    let text_col = if selected {
        theme::text_strong()
    } else {
        theme::text_primary()
    };
    let icon_col = if selected {
        theme::accent_soft()
    } else {
        theme::text_secondary()
    };
    let avail_w = ui.available_width().max(80.0);
    let h = (ui.text_style_height(&egui::TextStyle::Body) + 5.0).max(24.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail_w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        if selected {
            ui.painter().rect_filled(rect, 0.0, theme::bg_selected());
            let bar = egui::Rect::from_min_size(
                pos2(rect.left(), rect.top() + 2.0),
                Vec2::new(2.5, (rect.height() - 4.0).max(4.0)),
            );
            ui.painter().rect_filled(bar, 0.0, theme::accent());
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
        }
        let icon_center = pos2(rect.left() + 13.0, rect.center().y);
        paint(ui, icon, icon_center, icon_col);
        let text_x = rect.left() + 26.0;
        let max_text_w = (rect.right() - text_x - 4.0).max(16.0);
        let galley = egui::WidgetText::from(egui::RichText::new(label).color(text_col))
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                max_text_w,
                egui::TextStyle::Body,
            );
        let text_pos = pos2(text_x, rect.center().y - galley.size().y * 0.5);
        ui.painter()
            .with_clip_rect(rect.intersect(ui.clip_rect()))
            .galley(text_pos, galley, text_col);
    }
    resp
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
            ui.painter().rect_filled(rect, 0.0, theme::bg_selected());
            ui.painter()
                .rect_stroke(rect, 0.0, Stroke::new(1.0_f32, theme::accent()));
        } else if enabled && resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, theme::bg_elevated());
            ui.painter()
                .rect_stroke(rect, 0.0, Stroke::new(1.0_f32, theme::border_active()));
        }
        let col = if !enabled {
            theme::text_muted().gamma_multiply(0.45)
        } else if resp.hovered() {
            theme::text_strong()
        } else {
            theme::text_primary()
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
            egui::RichText::new("\u{203A}").size(12.0).color(theme::text_muted()),
            |ui| {
                theme::menu_look(ui);
                add(ui)
            },
        );
    });
}

/// A symbol button that opens a dropdown panel below it.
pub fn menu_icon(ui: &mut Ui, icon: Icon, tip: &str, close_on_click: bool, add: impl FnOnce(&mut Ui)) {
    menu_icon_id(ui, tip, icon, tip, close_on_click, add);
}

/// Same as menu_icon, with a stable popup ID separate from the tooltip text.
pub fn menu_icon_id(
    ui: &mut Ui,
    id_salt: &str,
    icon: Icon,
    tip: &str,
    close_on_click: bool,
    add: impl FnOnce(&mut Ui),
) {
    let id = ui.make_persistent_id(("menu_icon", id_salt));
    let is_open = ui.memory(|m| m.is_popup_open(id));
    let resp = toggle_button(ui, icon, tip, true, is_open);
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    let behavior = if close_on_click {
        egui::PopupCloseBehavior::CloseOnClick
    } else {
        egui::PopupCloseBehavior::CloseOnClickOutside
    };
    egui::popup::popup_below_widget(ui, id, &resp, behavior, |ui| {
        theme::menu_look(ui);
        add(ui)
    });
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
        theme::menu_look(ui);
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

#[derive(Clone)]
struct TextMenuState {
    owner: egui::Id,
    pos: Pos2,
    rect: egui::Rect,
    clip_seq: Option<u32>,
    clip_text: Option<String>,
    opened_pass: u64,
    last_drawn_pass: u64,
}

fn text_menu_state_key() -> egui::Id {
    egui::Id::new("hanap_text_menu_state")
}

fn text_menu_rpress_key() -> egui::Id {
    egui::Id::new("hanap_text_menu_rpress")
}

fn text_menu_kept_key() -> egui::Id {
    egui::Id::new("hanap_text_menu_kept")
}

#[cfg(test)]
fn test_clip_key() -> egui::Id {
    egui::Id::new("hanap_test_clip_override")
}

/// Test-only clipboard override scoped to one egui::Context so headless tests never touch
/// the user's Windows clipboard.
#[cfg(test)]
pub fn set_test_clipboard(ctx: &egui::Context, text: Option<&str>) {
    ctx.data_mut(|d| match text {
        Some(t) => d.insert_temp(test_clip_key(), Some(t.to_string())),
        None => d.insert_temp(test_clip_key(), Option::<String>::None),
    });
}

fn read_clipboard_text(ctx: &egui::Context, state: &mut TextMenuState) -> Option<String> {
    #[cfg(test)]
    if let Some(ov) = ctx.data(|d| d.get_temp::<Option<String>>(test_clip_key())) {
        return ov;
    }
    let _ = ctx;
    let cur_seq = crate::win_fs::clipboard_sequence();
    if state.clip_seq.is_none() || state.clip_seq != Some(cur_seq) {
        state.clip_seq = Some(cur_seq);
        state.clip_text = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok());
    }
    state.clip_text.clone()
}

/// True while `id`'s right-click text menu is open, being right-pressed, or just closed
/// by a menu action / Escape / clicking back into `id` on this frame.
pub fn text_menu_keeps_focus(ctx: &egui::Context, id: egui::Id) -> bool {
    let pass = ctx.cumulative_pass_nr();
    if let Some(st) = ctx.data(|d| d.get_temp::<TextMenuState>(text_menu_state_key())) {
        if st.owner == id && pass <= st.last_drawn_pass.saturating_add(1) {
            return true;
        }
    }
    if ctx.data(|d| d.get_temp::<egui::Id>(text_menu_rpress_key())) == Some(id) {
        return true;
    }
    if let Some((kept_id, kept_pass)) = ctx.data(|d| d.get_temp::<(egui::Id, u64)>(text_menu_kept_key())) {
        if kept_id == id && kept_pass == pass {
            return true;
        }
    }
    false
}

/// True while any text box right-click menu is open or just handled Escape this frame.
pub fn any_text_menu_open(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    if let Some(st) = ctx.data(|d| d.get_temp::<TextMenuState>(text_menu_state_key())) {
        if pass <= st.last_drawn_pass.saturating_add(1) {
            return true;
        }
    }
    if let Some((_, kept_pass)) = ctx.data(|d| d.get_temp::<(egui::Id, u64)>(text_menu_kept_key())) {
        if kept_pass == pass {
            return true;
        }
    }
    false
}

fn text_menu_impl(resp: &Response, text: &mut String, multiline: bool) -> bool {
    let id = resp.id;
    let ctx = resp.ctx.clone();
    let pass = ctx.cumulative_pass_nr();
    let sel_id = id.with("menu_sel");
    let mut changed = false;

    let mut active: Option<TextMenuState> = ctx.data(|d| d.get_temp(text_menu_state_key()));
    if active
        .as_ref()
        .is_some_and(|s| pass > s.last_drawn_pass.saturating_add(1))
    {
        active = None;
        ctx.data_mut(|d| d.remove::<TextMenuState>(text_menu_state_key()));
    }
    let mut open_for_me = active.as_ref().is_some_and(|s| s.owner == id);
    let mut rpress_for_me =
        ctx.data(|d| d.get_temp::<egui::Id>(text_menu_rpress_key())) == Some(id);

    let (sec_pressed, sec_down, sec_released, any_pressed, interact_pos, latest_pos, esc_pressed) =
        ctx.input(|i| {
            (
                i.pointer.secondary_pressed(),
                i.pointer.secondary_down(),
                i.pointer.secondary_released(),
                i.pointer.any_pressed(),
                i.pointer.interact_pos(),
                i.pointer.latest_pos(),
                i.key_pressed(egui::Key::Escape),
            )
        });
    let sec_clicked = resp.secondary_clicked();
    let ptr_pos = interact_pos.or(latest_pos);
    let in_box = ptr_pos.is_some_and(|p| resp.interact_rect.contains(p));
    let any_right = sec_pressed || sec_down || sec_released || sec_clicked || rpress_for_me;

    // Remember the cursor/selection on ordinary frames before right-click touches it.
    if !open_for_me && !any_right {
        if let Some(r) = egui::TextEdit::load_state(&ctx, id).and_then(|s| s.cursor.char_range()) {
            let x = r.primary.index;
            let y = r.secondary.index;
            ctx.data_mut(|d| d.insert_temp(sel_id, (x.min(y), x.max(y))));
        }
    }

    let set_cursor = |from: usize, to: usize, focus: bool| {
        if let Some(mut s) = egui::TextEdit::load_state(&ctx, id) {
            s.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(from),
                egui::text::CCursor::new(to),
            )));
            s.store(&ctx, id);
        }
        if focus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    };

    let restore_saved_cursor = |text_len: usize| {
        if let Some((x, y)) = ctx.data(|d| d.get_temp::<(usize, usize)>(sel_id)) {
            set_cursor(x.min(text_len), y.min(text_len), true);
        }
    };

    // Escape closes only this menu and hands focus back to the text box.
    if open_for_me && esc_pressed {
        ctx.data_mut(|d| {
            d.remove::<TextMenuState>(text_menu_state_key());
            d.insert_temp(text_menu_kept_key(), (id, pass));
        });
        ctx.memory_mut(|m| m.request_focus(id));
        ctx.request_repaint();
        return false;
    }

    // Pressing outside an already-open menu closes it.
    if let Some(ref st) = active {
        if st.owner == id && pass > st.opened_pass && any_pressed {
            let inside_menu = ptr_pos.is_some_and(|p| st.rect.width() > 0.0 && st.rect.contains(p));
            if !inside_menu {
                ctx.data_mut(|d| d.remove::<TextMenuState>(text_menu_state_key()));
                active = None;
                open_for_me = false;
                if in_box {
                    ctx.data_mut(|d| d.insert_temp(text_menu_kept_key(), (id, pass)));
                    ctx.memory_mut(|m| m.request_focus(id));
                }
                ctx.request_repaint();
            }
        }
    }

    // Right-button press on this text box: capture it and preserve the selection so egui's
    // TextEdit cannot collapse or right-drag-select over it.
    if sec_pressed && resp.hovered() {
        rpress_for_me = true;
        ctx.data_mut(|d| d.insert_temp(text_menu_rpress_key(), id));
        let n = text.chars().count();
        if ctx.memory(|m| m.had_focus_last_frame(id))
            || ctx.data(|d| d.get_temp::<(usize, usize)>(sel_id)).is_some() && resp.has_focus()
        {
            restore_saved_cursor(n);
        } else {
            // Unfocused text box: keep the cursor where the user right-clicked.
            if let Some(r) = egui::TextEdit::load_state(&ctx, id).and_then(|s| s.cursor.char_range()) {
                let x = r.primary.index;
                let y = r.secondary.index;
                ctx.data_mut(|d| d.insert_temp(sel_id, (x.min(y), x.max(y))));
            }
            ctx.memory_mut(|m| m.request_focus(id));
        }
    } else if rpress_for_me && sec_down {
        // Keep selection intact while right button is held, even if the mouse drifts.
        restore_saved_cursor(text.chars().count());
    }

    // Open on right-button release inside the box (tolerates mouse drift and slow clicks),
    // or on egui's own secondary_clicked (e.g. touch long-press).
    if (rpress_for_me && sec_released && in_box) || (resp.hovered() && sec_clicked) {
        ctx.data_mut(|d| d.remove::<egui::Id>(text_menu_rpress_key()));
        rpress_for_me = false;
        let open_pos = ptr_pos.unwrap_or_else(|| resp.interact_rect.center());
        let st = TextMenuState {
            owner: id,
            pos: open_pos,
            rect: egui::Rect::from_min_size(open_pos, Vec2::ZERO),
            clip_seq: None,
            clip_text: None,
            opened_pass: pass,
            last_drawn_pass: pass,
        };
        restore_saved_cursor(text.chars().count());
        ctx.data_mut(|d| d.insert_temp(text_menu_state_key(), st.clone()));
        active = Some(st);
        open_for_me = true;
        ctx.request_repaint();
    } else if rpress_for_me && (sec_released || (!sec_down && !sec_pressed)) {
        ctx.data_mut(|d| d.remove::<egui::Id>(text_menu_rpress_key()));
        rpress_for_me = false;
    }
    let _ = rpress_for_me;

    if !open_for_me {
        return false;
    }

    let Some(mut st) = active else {
        return false;
    };
    st.last_drawn_pass = pass;

    let clip = read_clipboard_text(&ctx, &mut st);
    let mut close_after_action = false;

    let area_resp = egui::Area::new(egui::Id::new("hanap_text_context_menu"))
        .kind(egui::UiKind::Menu)
        .order(egui::Order::Foreground)
        .fixed_pos(st.pos)
        .constrain(true)
        .default_width(132.0)
        .sense(Sense::hover())
        .show(&ctx, |ui| {
            let v = &mut ui.style_mut().visuals;
            v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            v.widgets.inactive.bg_stroke = Stroke::NONE;
            v.widgets.active.bg_stroke = Stroke::NONE;
            v.widgets.hovered.bg_stroke = Stroke::NONE;

            egui::Frame::menu(ui.style()).show(ui, |ui| {
                theme::menu_look(ui);
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                    let n = text.chars().count();
                    let (a, b) = ctx
                        .data(|d| d.get_temp::<(usize, usize)>(sel_id))
                        .map(|(x, y)| (x.min(n), y.min(n)))
                        .unwrap_or((n, n));
                    let has_sel = b > a;
                    let byte = |s: &str, ci: usize| {
                        s.char_indices().nth(ci).map(|(i, _)| i).unwrap_or(s.len())
                    };
                    let (ba, bb) = (byte(text, a), byte(text, b));

                    if ui.add_enabled(has_sel, egui::Button::new("Cut")).clicked() {
                        ctx.copy_text(text[ba..bb].to_string());
                        text.replace_range(ba..bb, "");
                        changed = true;
                        set_cursor(a, a, true);
                        ctx.data_mut(|d| d.insert_temp(sel_id, (a, a)));
                        close_after_action = true;
                    }
                    if ui
                        .add_enabled(has_sel || !text.is_empty(), egui::Button::new("Copy"))
                        .clicked()
                    {
                        let t = if has_sel {
                            text[ba..bb].to_string()
                        } else {
                            text.clone()
                        };
                        ctx.copy_text(t);
                        set_cursor(a, b, true);
                        close_after_action = true;
                    }
                    if ui
                        .add_enabled(
                            clip.as_ref().map_or(false, |c| !c.is_empty()),
                            egui::Button::new("Paste"),
                        )
                        .clicked()
                    {
                        if let Some(c) = clip {
                            let c = if multiline {
                                c.replace("\r\n", "\n")
                            } else {
                                // One-line boxes: drop trailing line breaks, turn inner ones into spaces.
                                c.trim_end_matches(['\r', '\n'])
                                    .replace("\r\n", " ")
                                    .replace(['\r', '\n'], " ")
                            };
                            text.replace_range(ba..bb, &c);
                            changed = true;
                            let end = a + c.chars().count();
                            set_cursor(end, end, true);
                            ctx.data_mut(|d| d.insert_temp(sel_id, (end, end)));
                        }
                        close_after_action = true;
                    }
                    ui.separator();
                    if ui
                        .add_enabled(!text.is_empty(), egui::Button::new("Select all"))
                        .clicked()
                    {
                        set_cursor(0, n, true);
                        ctx.data_mut(|d| d.insert_temp(sel_id, (0, n)));
                        close_after_action = true;
                    }
                    if ui
                        .add_enabled(!text.is_empty(), egui::Button::new("Clear"))
                        .clicked()
                    {
                        text.clear();
                        changed = true;
                        set_cursor(0, 0, true);
                        ctx.data_mut(|d| d.insert_temp(sel_id, (0, 0)));
                        close_after_action = true;
                    }
                });
            });
        });

    ctx.move_to_top(area_resp.response.layer_id);

    if close_after_action {
        ctx.data_mut(|d| {
            d.remove::<TextMenuState>(text_menu_state_key());
            d.insert_temp(text_menu_kept_key(), (id, pass));
        });
        ctx.request_repaint();
    } else {
        st.rect = area_resp.response.rect;
        ctx.data_mut(|d| d.insert_temp(text_menu_state_key(), st));
    }
    changed
}

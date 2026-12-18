//! Light animations. Every one is painter-only (no extra textures), runs only while
//! it is moving (egui repaints on demand), and has its own switch under one master toggle.

use egui::{pos2, Color32, Context, Id, Pos2, Rect, Stroke, Ui, Vec2};
use serde::{Deserialize, Serialize};

use crate::theme;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimSettings {
    /// Master switch. Off = nothing animates.
    pub enabled: bool,
    /// 0.5 = slow, 1.0 = normal, 2.0 = fast.
    pub speed: f32,
    pub hover_fade: bool,
    pub hover_grow: bool,
    pub select_glow: bool,
    pub cascade: bool,
    pub ripple: bool,
    /// Light that travels across an icon on hover. Off by default since 1.0.0 (Franz: too much).
    /// Stored under a new key so configs saved before this change also start with it off.
    #[serde(rename = "metal_sheen")]
    pub sheen: bool,
    pub drive_bars: bool,
}

impl Default for AnimSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            speed: 1.0,
            hover_fade: true,
            hover_grow: true,
            select_glow: true,
            cascade: true,
            ripple: true,
            sheen: false,
            drive_bars: true,
        }
    }
}

impl AnimSettings {
    fn secs(&self, base: f32) -> f32 {
        base / self.speed.clamp(0.25, 4.0)
    }
    pub fn on(&self, flag: bool) -> bool {
        self.enabled && flag
    }
}

/// 0..1 easing toward `value`; instant when the effect is off.
pub fn fade(ctx: &Context, id: Id, value: bool, on: bool, cfg: &AnimSettings, base: f32) -> f32 {
    if !cfg.on(on) {
        return if value { 1.0 } else { 0.0 };
    }
    ctx.animate_bool_with_time(id, value, cfg.secs(base))
}

pub fn value(ctx: &Context, id: Id, target: f32, on: bool, cfg: &AnimSettings, base: f32) -> f32 {
    if !cfg.on(on) {
        return target;
    }
    // First sight: start from 0 so the value visibly fills up.
    let seen = id.with("seen");
    if !ctx.data(|d| d.get_temp::<bool>(seen)).unwrap_or(false) {
        ctx.data_mut(|d| d.insert_temp(seen, true));
        ctx.animate_value_with_time(id, 0.0, cfg.secs(base));
    }
    ctx.animate_value_with_time(id, target, cfg.secs(base))
}

fn now(ctx: &Context) -> f64 {
    ctx.input(|i| i.time)
}

/// Call once per frame with a key for the folder being shown; restarts the cascade on change.
pub fn mark_location(ctx: &Context, key: &str) {
    let kid = Id::new("anim_cascade_key");
    let tid = Id::new("anim_cascade_t0");
    let last: Option<String> = ctx.data(|d| d.get_temp(kid));
    if last.as_deref() != Some(key) {
        let t = now(ctx);
        ctx.data_mut(|d| {
            d.insert_temp(kid, key.to_string());
            d.insert_temp(tid, t);
        });
    }
}

/// Reveal progress 0..1 for item `idx` (a short diagonal wave, capped for big folders).
pub fn cascade_t(ctx: &Context, idx: usize, cfg: &AnimSettings) -> f32 {
    if !cfg.on(cfg.cascade) {
        return 1.0;
    }
    let t0: f64 = ctx.data(|d| d.get_temp(Id::new("anim_cascade_t0"))).unwrap_or(0.0);
    let delay = cfg.secs(0.018) as f64 * idx.min(40) as f64;
    let dur = cfg.secs(0.20) as f64;
    let t = ((now(ctx) - t0 - delay) / dur).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    t
}

/// Scanline reveal: covers the not-yet-revealed part of `rect` and draws the moving edge.
pub fn paint_reveal(ui: &Ui, rect: Rect, t: f32, bg: Color32) {
    if t >= 1.0 {
        return;
    }
    let e = 1.0 - (1.0 - t).powi(3);
    let y = rect.top() + rect.height() * e;
    let cover = Rect::from_min_max(pos2(rect.left(), y), rect.max);
    ui.painter().rect_filled(cover, 0.0, bg);
    let a = ((1.0 - t) * 220.0) as u8;
    ui.painter().line_segment(
        [pos2(rect.left(), y), pos2(rect.right(), y)],
        Stroke::new(1.5_f32, theme::with_alpha(theme::accent_soft(), a)),
    );
}

/// Start a click ripple for `id` at `pos`.
pub fn ripple_start(ctx: &Context, id: Id, pos: Pos2) {
    let t = now(ctx);
    ctx.data_mut(|d| d.insert_temp(id.with("ripple"), (pos, t)));
}

/// Square ripple spreading from the click point, clipped to `clip`.
pub fn paint_ripple(ui: &Ui, id: Id, clip: Rect, cfg: &AnimSettings) {
    if !cfg.on(cfg.ripple) {
        return;
    }
    let Some((pos, t0)) = ui.ctx().data(|d| d.get_temp::<(Pos2, f64)>(id.with("ripple"))) else {
        return;
    };
    let dur = cfg.secs(0.38) as f64;
    let t = ((now(ui.ctx()) - t0) / dur) as f32;
    if !(0.0..1.0).contains(&t) {
        return;
    }
    let r = 6.0 + t * clip.width().max(clip.height()) * 0.8;
    let a = ((1.0 - t) * 200.0) as u8;
    ui.painter().with_clip_rect(clip).rect_stroke(
        Rect::from_center_size(pos, Vec2::splat(r * 2.0)),
        0.0,
        Stroke::new(1.5_f32, theme::with_alpha(theme::accent(), a)),
    );
    ui.ctx().request_repaint();
}

/// One light sweep across `rect` while `t` runs 0..1 (driven by hover).
pub fn paint_sheen(ui: &Ui, rect: Rect, t: f32) {
    if t <= 0.0 || t >= 1.0 {
        return;
    }
    let w = rect.width() * 0.22;
    let x = rect.left() - w + (rect.width() + w * 2.0) * t;
    let skew = rect.height() * 0.35;
    let a = (60.0 * (1.0 - (2.0 * t - 1.0).abs())) as u8;
    let col = if theme::is_light() { theme::with_alpha(theme::accent(), a / 2) } else { Color32::from_rgba_unmultiplied(255, 255, 255, a) };
    ui.painter().with_clip_rect(rect).add(egui::Shape::convex_polygon(
        vec![
            pos2(x + skew, rect.top()),
            pos2(x + skew + w, rect.top()),
            pos2(x + w, rect.bottom()),
            pos2(x, rect.bottom()),
        ],
        col,
        Stroke::NONE,
    ));
}

/// Soft blue edge glow (like the icon art), strength 0..1.
pub fn paint_glow(ui: &Ui, rect: Rect, k: f32) {
    if k <= 0.0 {
        return;
    }
    for i in 1..=3 {
        let a = (k * 70.0 / i as f32) as u8;
        ui.painter().rect_stroke(
            rect.expand(i as f32 * 1.5),
            0.0,
            Stroke::new(1.5_f32, theme::with_alpha(theme::accent(), a)),
        );
    }
    ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0_f32, theme::accent()));
}

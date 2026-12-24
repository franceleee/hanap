use std::time::Duration;

use chrono::Datelike;
use egui::{Color32, Context, LayerId, Order, Pos2, Shape, Stroke, Vec2};

use crate::models::FlourishMode;

const PARTICLE_COUNT: usize = 45;

/// [Claude] 1.0.20: white snow and stars vanish on a light colour scheme; there they are drawn
/// in the scheme's faint text colour instead.
fn on_light_bg(c: Color32) -> Color32 {
    if crate::theme::is_light() {
        crate::theme::with_alpha(crate::theme::text_muted(), c.a())
    } else {
        c
    }
}

#[derive(Clone, Copy)]
struct Particle {
    /// Normalized X position (0.0..1.0)
    x: f32,
    /// Normalized Y position (0.0..1.0)
    y: f32,
    /// Fall / drift speed
    speed: f32,
    /// Visual radius in logical pixels
    size: f32,
    /// Phase offset for gentle sway / twinkle
    phase: f32,
    /// Sway amplitude
    sway: f32,
    /// Color variant index
    variant: u8,
}

/// Ultra-lightweight, pure-math seasonal ambient flourish.
/// Zero textures, zero per-frame allocations, ~45 tiny particles, and 0% CPU when Off.
pub struct SeasonalFlourish {
    particles: Vec<Particle>,
    last_time: f64,
    /// [Claude] 1.0.19: where the Starfield looks (window widths/heights); Back, Forward and Up
    /// move `sky_target`, and `sky_view` glides there.
    sky_view: Vec2,
    sky_target: Vec2,
}

/// [Claude] 1.0.19: which way a folder change looks across the Starfield sky.
#[derive(Clone, Copy, Debug)]
pub enum SkyTurn {
    Back,
    Forward,
    Up,
}

/// How far one Back, Forward or Up turns the sky, as a share of the window.
const SKY_STEP: f32 = 0.07;

/// Outline of one petal or leaf: an almond with curved sides and tapered tips, a little fuller
/// toward one end, its middle bowed slightly like a real leaf. `len` and `width` in points,
/// `angle` in radians, `bend` -1..1 bows it, `flip` 0..1 narrows it as it turns over in the air.
pub fn petal_outline(center: Pos2, len: f32, width: f32, angle: f32, bend: f32, flip: f32) -> Vec<Pos2> {
    const SIDE: usize = 9;
    let (sin, cos) = angle.sin_cos();
    let half_len = len * 0.5;
    let half_w = width * 0.5 * flip;
    let place = |s: f32, side: f32| -> Pos2 {
        let body = (1.0 - s * s).max(0.0);
        let hw = half_w * body.powf(0.7) * (1.0 + 0.2 * s);
        let mid = bend * half_w * 0.35 * body;
        let local = Vec2::new(s * half_len, mid + side * hw);
        center + Vec2::new(local.x * cos - local.y * sin, local.x * sin + local.y * cos)
    };
    let mut pts = Vec::with_capacity(SIDE * 2);
    for k in 0..=SIDE {
        pts.push(place(-1.0 + 2.0 * k as f32 / SIDE as f32, 1.0));
    }
    for k in (1..SIDE).rev() {
        pts.push(place(-1.0 + 2.0 * k as f32 / SIDE as f32, -1.0));
    }
    pts
}

/// [Claude] 1.0.24: one falling snowflake as the eye sees it: a round bit of white fluff, densest
/// in the middle, with a soft and slightly uneven edge. `seed` gives each its own edge.
fn snow_fluff(center: Pos2, radius: f32, seed: f32, color: Color32) -> Shape {
    const AROUND: u32 = 16;
    // How far out each ring is and how much of the colour is left there.
    const RINGS: [(f32, f32); 3] = [(0.4, 0.92), (0.72, 0.45), (1.0, 0.0)];
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    for (out, strength) in RINGS {
        for k in 0..AROUND {
            let angle = k as f32 / AROUND as f32 * std::f32::consts::TAU;
            let uneven = 1.0 + 0.045 * (angle * 2.0 + seed).sin() + 0.03 * (angle * 3.0 - seed * 1.7).sin();
            let at = center + Vec2::angled(angle) * (radius * out * uneven);
            mesh.colored_vertex(at, color.gamma_multiply(strength));
        }
    }
    for k in 0..AROUND {
        let next = (k + 1) % AROUND;
        mesh.add_triangle(0, 1 + k, 1 + next);
        for ring in 0..RINGS.len() as u32 - 1 {
            let (inner, outer) = (1 + ring * AROUND, 1 + (ring + 1) * AROUND);
            mesh.add_triangle(inner + k, outer + k, outer + next);
            mesh.add_triangle(inner + k, outer + next, inner + next);
        }
    }
    Shape::mesh(mesh)
}

impl SeasonalFlourish {
    pub fn new() -> Self {
        let mut particles = Vec::with_capacity(PARTICLE_COUNT);
        // Simple deterministic hash so particles start naturally scattered across the window.
        let mut seed: u32 = 0x5A17_2026;
        let mut next_f32 = || -> f32 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) as f32) / ((1u32 << 24) as f32)
        };

        for i in 0..PARTICLE_COUNT {
            particles.push(Particle {
                x: next_f32(),
                y: next_f32(),
                speed: 0.018 + next_f32() * 0.042,
                size: 1.6 + next_f32() * 3.2,
                phase: next_f32() * std::f32::consts::TAU,
                sway: 0.008 + next_f32() * 0.022,
                variant: (i % 3) as u8,
            });
        }

        Self {
            particles,
            last_time: 0.0,
            sky_view: Vec2::ZERO,
            sky_target: Vec2::ZERO,
        }
    }

    /// [Claude] 1.0.19: a folder change by Back, Forward or Up looks a little further across the
    /// Starfield sky. Back looks left, Forward right (so Back then Forward shows the same sky
    /// again), Up looks higher.
    pub fn turn_sky(&mut self, turn: SkyTurn) {
        self.sky_target += match turn {
            SkyTurn::Back => Vec2::new(-SKY_STEP, 0.0),
            SkyTurn::Forward => Vec2::new(SKY_STEP, 0.0),
            SkyTurn::Up => Vec2::new(0.0, -SKY_STEP),
        };
    }

    pub fn resolve_active_mode(mode: FlourishMode) -> FlourishMode {
        if mode != FlourishMode::Auto {
            return mode;
        }
        let month = chrono::Local::now().month();
        match month {
            12 | 1 | 2 => FlourishMode::Snow,
            3 | 4 | 5 => FlourishMode::Blossoms,
            6 | 7 | 8 => FlourishMode::Fireflies,
            _ => FlourishMode::Leaves,
        }
    }

    pub fn paint(&mut self, ctx: &Context, requested_mode: FlourishMode) {
        let mode = Self::resolve_active_mode(requested_mode);
        if mode == FlourishMode::Off {
            return;
        }

        let now = ctx.input(|i| i.time);
        let dt = if self.last_time == 0.0 {
            0.033
        } else {
            ((now - self.last_time) as f32).clamp(0.0, 0.1)
        };
        self.last_time = now;

        // Gentle ~30 FPS cap keeps CPU/GPU usage practically invisible.
        ctx.request_repaint_after(Duration::from_millis(33));

        let rect = ctx.screen_rect();
        let w = rect.width().max(1.0);
        let h = rect.height().max(1.0);

        // Paint on a non-interactive foreground layer at subtle opacity so it never
        // blocks clicks or hurts text readability.
        let painter = ctx.layer_painter(LayerId::new(
            Order::Foreground,
            egui::Id::new("hanap_seasonal_flourish"),
        ));

        let t = now as f32;
        // The sky glides to where Back/Forward/Up turned it (about half a second).
        self.sky_view += (self.sky_target - self.sky_view) * (1.0 - (-dt * 6.0).exp());
        let sky = self.sky_view;

        for p in &mut self.particles {
            match mode {
                FlourishMode::Snow => {
                    p.y += p.speed * dt;
                    if p.y > 1.03 {
                        p.y = -0.03;
                    }
                    let drift_x = (t * 0.9 + p.phase).sin() * p.sway;
                    let px = rect.left() + ((p.x + drift_x).rem_euclid(1.0)) * w;
                    let py = rect.top() + p.y * h;
                    let alpha = (70.0 + p.size * 22.0).min(155.0) as u8;
                    let color = match p.variant {
                        0 => Color32::from_rgba_unmultiplied(235, 246, 255, alpha),
                        1 => Color32::from_rgba_unmultiplied(200, 228, 255, alpha),
                        _ => Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
                    };
                    let color = on_light_bg(color);

                    let center = Pos2::new(px, py);
                    painter.add(snow_fluff(center, p.size * 1.25, p.phase, color));
                }
                FlourishMode::Blossoms => {
                    p.y += p.speed * 0.85 * dt;
                    p.x = (p.x + p.speed * 0.35 * dt).rem_euclid(1.0);
                    if p.y > 1.03 {
                        p.y = -0.03;
                    }
                    let drift_x = (t * 1.4 + p.phase).sin() * p.sway;
                    let px = rect.left() + ((p.x + drift_x).rem_euclid(1.0)) * w;
                    let py = rect.top() + p.y * h;
                    let color = match p.variant {
                        0 => Color32::from_rgba_unmultiplied(255, 192, 213, 125),
                        1 => Color32::from_rgba_unmultiplied(255, 218, 232, 110),
                        _ => Color32::from_rgba_unmultiplied(248, 165, 194, 120),
                    };
                    let angle = t * 1.5 + p.phase;
                    let flip = 0.4 + 0.6 * (t * 0.9 + p.phase * 1.7).cos().abs();
                    painter.add(Shape::convex_polygon(
                        petal_outline(Pos2::new(px, py), p.size * 2.6, p.size * 1.3, angle, 0.6, flip),
                        color,
                        Stroke::NONE,
                    ));
                }
                FlourishMode::Fireflies => {
                    let px = rect.left()
                        + ((p.x + (t * 0.25 + p.phase).sin() * 0.04).rem_euclid(1.0)) * w;
                    let py = rect.top()
                        + ((p.y + (t * 0.35 + p.phase * 1.3).cos() * 0.03).rem_euclid(1.0)) * h;
                    let pulse = 0.25 + 0.75 * ((t * 1.8 + p.phase).sin() * 0.5 + 0.5);
                    let outer_alpha = (35.0 * pulse) as u8;
                    let inner_alpha = (150.0 * pulse) as u8;
                    let center = Pos2::new(px, py);
                    painter.circle_filled(
                        center,
                        p.size * 2.2,
                        Color32::from_rgba_unmultiplied(255, 224, 110, outer_alpha),
                    );
                    painter.circle_filled(
                        center,
                        p.size * 0.65,
                        Color32::from_rgba_unmultiplied(255, 245, 175, inner_alpha),
                    );
                }
                FlourishMode::Leaves => {
                    p.y += p.speed * 0.9 * dt;
                    if p.y > 1.03 {
                        p.y = -0.03;
                    }
                    let drift_x = (t * 1.6 + p.phase).sin() * p.sway * 1.6;
                    let px = rect.left() + ((p.x + drift_x).rem_euclid(1.0)) * w;
                    let py = rect.top() + p.y * h;
                    let color = match p.variant {
                        0 => Color32::from_rgba_unmultiplied(228, 128, 42, 130),
                        1 => Color32::from_rgba_unmultiplied(204, 72, 48, 120),
                        _ => Color32::from_rgba_unmultiplied(238, 176, 54, 125),
                    };
                    let angle = (t * 1.8 + p.phase).sin() * 1.2;
                    let flip = 0.4 + 0.6 * (t * 1.1 + p.phase * 1.3).cos().abs();
                    painter.add(Shape::convex_polygon(
                        petal_outline(Pos2::new(px, py), p.size * 3.0, p.size * 1.3, angle, -0.6, flip),
                        color,
                        Stroke::NONE,
                    ));
                }
                FlourishMode::Starfield => {
                    // Brighter (bigger) stars are nearer, so they move a little more when the sky
                    // turns; the pattern itself shifts, like another part of the sky.
                    let depth = 0.6 + p.size / 4.8 * 0.8;
                    let px = rect.left() + (p.x - sky.x * depth).rem_euclid(1.0) * w;
                    let py = rect.top() + (p.y - sky.y * depth).rem_euclid(1.0) * h;
                    let twinkle = 0.25 + 0.75 * ((t * 1.4 + p.phase).sin() * 0.5 + 0.5);
                    let alpha = (115.0 * twinkle) as u8;
                    let color = on_light_bg(Color32::from_rgba_unmultiplied(215, 230, 255, alpha));
                    painter.circle_filled(Pos2::new(px, py), p.size * 0.45, color);
                }
                FlourishMode::Auto | FlourishMode::Off => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn petal_has_tapered_tips_and_a_full_middle() {
        let pts = petal_outline(Pos2::ZERO, 30.0, 12.0, 0.0, 0.0, 1.0);
        assert_eq!(pts.len(), 18);
        let xs: Vec<f32> = pts.iter().map(|p| p.x).collect();
        let min_x = xs.iter().cloned().fold(f32::INFINITY, f32::min);
        let max_x = xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        assert!((max_x - min_x - 30.0).abs() < 0.01);
        // Tips are points, the middle is about as wide as asked.
        assert!(pts[0].y.abs() < 0.01 && pts[9].y.abs() < 0.01);
        let widest = pts.iter().map(|p| p.y.abs()).fold(0.0, f32::max);
        assert!(widest > 5.0 && widest < 7.5, "{widest}");
    }

    #[test]
    fn petal_outline_stays_convex_when_bowed_and_turned() {
        for &(bend, flip, angle) in &[(0.6, 1.0, 0.3), (-0.6, 0.4, 2.0), (0.6, 0.4, -1.1)] {
            let pts = petal_outline(Pos2::new(5.0, 5.0), 30.0, 13.0, angle, bend, flip);
            let n = pts.len();
            let mut sign = 0.0f32;
            for i in 0..n {
                let a = pts[i];
                let b = pts[(i + 1) % n];
                let c = pts[(i + 2) % n];
                let cross = (b - a).x * (c - b).y - (b - a).y * (c - b).x;
                if cross.abs() > 1e-3 {
                    if sign == 0.0 {
                        sign = cross.signum();
                    }
                    assert_eq!(cross.signum(), sign, "bend {bend} flip {flip}: dent at {i}");
                }
            }
        }
    }

    #[test]
    fn snow_is_round_fluff_with_a_soft_edge() {
        for seed in [0.0, 1.3, 4.4] {
            let Shape::Mesh(m) = snow_fluff(Pos2::ZERO, 10.0, seed, Color32::WHITE) else { panic!("no mesh") };
            assert!(m.is_valid());
            let edge = &m.vertices[m.vertices.len() - 16..];
            assert!(edge.iter().all(|v| v.color.a() == 0), "fades out");
            assert!(edge.iter().all(|v| (8.7..11.3).contains(&v.pos.to_vec2().length())), "round");
            assert_eq!(m.vertices[0].color.a(), 255);
        }
    }

    /// Snow as it falls in the window, on a dark and a light background, and large to see the
    /// shape. Run with HANAP_SNOW_PNG=<file>.
    #[test]
    #[ignore]
    fn snow_picture() {
        let Ok(out) = std::env::var("HANAP_SNOW_PNG") else { return };
        let (w, h) = (900usize, 420usize);
        let mut px = vec![[17.0f32, 21.0, 29.0]; w * h];
        let mut draw = |shape: Shape| {
            let Shape::Mesh(m) = shape else { return };
            for t in m.indices.chunks(3) {
                let v: Vec<_> = t.iter().map(|i| m.vertices[*i as usize]).collect();
                let area = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
                let all = area(v[0].pos, v[1].pos, v[2].pos);
                let (lo, hi) = v.iter().fold((v[0].pos, v[0].pos), |(l, h), v| (l.min(v.pos), h.max(v.pos)));
                for y in lo.y.max(0.0) as usize..=(hi.y as usize).min(h - 1) {
                    for x in lo.x.max(0.0) as usize..=(hi.x as usize).min(w - 1) {
                        let p = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                        let part = [area(p, v[1].pos, v[2].pos) / all, area(v[0].pos, p, v[2].pos) / all, area(v[0].pos, v[1].pos, p) / all];
                        if part.iter().any(|q| *q < 0.0) {
                            continue;
                        }
                        let mix = |f: fn(Color32) -> u8| (0..3).map(|i| part[i] * f(v[i].color) as f32).sum::<f32>();
                        let left = 1.0 - mix(|c| c.a()) / 255.0;
                        let add = [mix(|c| c.r()), mix(|c| c.g()), mix(|c| c.b())];
                        for i in 0..3 {
                            px[y * w + x][i] = px[y * w + x][i] * left + add[i];
                        }
                    }
                }
            }
        };
        for p in &SeasonalFlourish::new().particles {
            let alpha = (70.0 + p.size * 22.0).min(155.0) as u8;
            let color = Color32::from_rgba_unmultiplied(245, 250, 255, alpha);
            draw(snow_fluff(Pos2::new(p.x * 560.0, p.y * h as f32), p.size * 1.25, p.phase, color));
        }
        for (i, seed) in [0.4f32, 2.1, 5.0].into_iter().enumerate() {
            let color = Color32::from_rgba_unmultiplied(245, 250, 255, 155);
            draw(snow_fluff(Pos2::new(660.0 + 95.0 * i as f32, 200.0), 40.0, seed, color));
        }
        let mut img = image::RgbaImage::new(w as u32, h as u32);
        for (i, c) in px.iter().enumerate() {
            img.put_pixel((i % w) as u32, (i / w) as u32, image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255]));
        }
        img.save(out).unwrap();
    }

    #[test]
    fn back_then_forward_shows_the_same_sky() {
        let mut f = SeasonalFlourish::new();
        f.turn_sky(SkyTurn::Back);
        assert!(f.sky_target.x < 0.0 && f.sky_target.y == 0.0);
        f.turn_sky(SkyTurn::Forward);
        assert_eq!(f.sky_target, Vec2::ZERO);
        f.turn_sky(SkyTurn::Up);
        assert!(f.sky_target.y < 0.0 && f.sky_target.x == 0.0);
    }

    /// Draws petals large into a PNG to look at the shape. Run with HANAP_PETAL_PNG=<file>.
    #[test]
    #[ignore]
    fn petal_picture() {
        let Ok(out) = std::env::var("HANAP_PETAL_PNG") else { return };
        let (w, h) = (640u32, 220u32);
        let mut img = image::RgbaImage::from_pixel(w, h, image::Rgba([24, 28, 36, 255]));
        let shapes = [
            (Pos2::new(90.0, 110.0), 0.3, 0.6, 1.0, [255, 192, 213]),
            (Pos2::new(240.0, 110.0), 1.9, 0.6, 0.5, [248, 165, 194]),
            (Pos2::new(400.0, 110.0), -0.4, -0.6, 1.0, [228, 128, 42]),
            (Pos2::new(550.0, 110.0), 1.2, -0.6, 0.7, [204, 72, 48]),
        ];
        for (c, angle, bend, flip, rgb) in shapes {
            let pts = petal_outline(c, 140.0, 60.0, angle, bend, flip);
            for y in 0..h {
                for x in 0..w {
                    let p = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let mut inside = false;
                    let n = pts.len();
                    for i in 0..n {
                        let (a, b) = (pts[i], pts[(i + n - 1) % n]);
                        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                            inside = !inside;
                        }
                    }
                    if inside {
                        img.put_pixel(x, y, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
                    }
                }
            }
        }
        img.save(out).unwrap();
    }
}

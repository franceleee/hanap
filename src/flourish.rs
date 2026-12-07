use std::time::Duration;

use chrono::Datelike;
use egui::{Color32, Context, LayerId, Order, Pos2, Stroke, Vec2};

use crate::models::FlourishMode;

const PARTICLE_COUNT: usize = 45;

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
        }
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

                    let center = Pos2::new(px, py);
                    if p.size > 3.6 {
                        // Delicate 6-spoke crystal star for the larger foreground flakes
                        let r = p.size * 1.15;
                        let stroke = Stroke::new(1.0_f32, color);
                        for k in 0..3 {
                            let angle = (k as f32) * (std::f32::consts::PI / 3.0) + t * 0.25;
                            let dx = angle.cos() * r;
                            let dy = angle.sin() * r;
                            painter.line_segment(
                                [Pos2::new(px - dx, py - dy), Pos2::new(px + dx, py + dy)],
                                stroke,
                            );
                        }
                    } else {
                        painter.circle_filled(center, p.size * 0.7, color);
                    }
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
                    let offset = Vec2::new(angle.cos() * p.size, angle.sin() * p.size * 0.6);
                    painter.line_segment(
                        [Pos2::new(px, py) - offset, Pos2::new(px, py) + offset],
                        Stroke::new(p.size * 0.85, color),
                    );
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
                    let offset = Vec2::new(angle.cos() * p.size * 1.4, angle.sin() * p.size);
                    painter.line_segment(
                        [Pos2::new(px, py) - offset, Pos2::new(px, py) + offset],
                        Stroke::new(p.size * 0.9, color),
                    );
                }
                FlourishMode::Starfield => {
                    let px = rect.left() + p.x * w;
                    let py = rect.top() + p.y * h;
                    let twinkle = 0.25 + 0.75 * ((t * 1.4 + p.phase).sin() * 0.5 + 0.5);
                    let alpha = (115.0 * twinkle) as u8;
                    let color = Color32::from_rgba_unmultiplied(215, 230, 255, alpha);
                    painter.circle_filled(Pos2::new(px, py), p.size * 0.45, color);
                }
                FlourishMode::Auto | FlourishMode::Off => {}
            }
        }
    }
}

//! [Claude] 1.0.21: pictures of font names written in their own font, for the font lists in
//! Drives & Settings > Appearance. Drawn on a worker thread with ab_glyph (the font reader egui
//! uses), only for names that are on screen, and kept for the rest of the run.

use std::collections::HashSet;
use std::thread;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use crossbeam_channel::{Receiver, Sender};
use egui::ColorImage;

/// A font's name drawn in that font. For symbol fonts (whose letters are pictures) the name
/// cannot be drawn readably, so the picture holds a sample of the font instead.
pub struct Preview {
    pub family: String,
    /// White on see-through; painted tinted with the text colour. None: unreadable font.
    pub image: Option<ColorImage>,
    pub symbol: bool,
}


pub struct FontPreviewWorker {
    tx: Sender<(String, f32)>,
    rx: Receiver<Preview>,
    asked: HashSet<String>,
    received: usize,
}

impl FontPreviewWorker {
    pub fn new() -> Self {
        let (tx, job_rx) = crossbeam_channel::unbounded::<(String, f32)>();
        let (reply_tx, rx) = crossbeam_channel::unbounded::<Preview>();
        thread::spawn(move || {
            crate::util::lower_this_thread(crate::util::WorkPriority::Low);
            while let Ok((family, px)) = job_rx.recv() {
                let preview = draw(&family, px);
                if reply_tx.send(preview).is_err() {
                    break;
                }
            }
        });
        Self { tx, rx, asked: HashSet::new(), received: 0 }
    }

    /// Asks once per family; px is the height in screen pixels.
    pub fn request(&mut self, family: &str, px: f32) {
        if self.asked.insert(family.to_string()) {
            let _ = self.tx.send((family.to_string(), px));
        }
    }

    pub fn try_recv(&mut self) -> Option<Preview> {
        let r = self.rx.try_recv().ok();
        if r.is_some() {
            self.received += 1;
        }
        r
    }

    /// True while names asked for are still being drawn.
    pub fn waiting(&self) -> bool {
        self.received < self.asked.len()
    }
}

fn draw(family: &str, px: f32) -> Preview {
    let none = |symbol| Preview { family: family.to_string(), image: None, symbol };
    let Some(f) = crate::theme::find_font(family) else { return none(false) };
    let Ok(bytes) = std::fs::read(&f.regular.path) else { return none(false) };
    let Ok(font) = FontRef::try_from_slice_and_index(&bytes, f.regular.index) else { return none(false) };
    // A font that has no real letters for its own name is a symbol font.
    let letters: Vec<char> = family.chars().filter(|c| c.is_alphanumeric()).collect();
    let has = letters.iter().filter(|&&c| font.glyph_id(c).0 != 0).count();
    let symbol = letters.is_empty() || has * 10 < letters.len() * 9 || is_symbol_family(family);
    let ids: Vec<ab_glyph::GlyphId> = if symbol { symbol_sample(&font) } else { family.chars().map(|c| font.glyph_id(c)).collect() };
    Preview { family: family.to_string(), image: rasterize(&font, &ids, px), symbol }
}

/// Ten pictures the font really draws, picked by glyph number (ab_glyph cannot look up the
/// character codes symbol fonts use, so their letters all come back empty).
fn symbol_sample(font: &FontRef) -> Vec<ab_glyph::GlyphId> {
    let mut out = Vec::new();
    for n in 30..font.glyph_count().min(u16::MAX as usize) as u16 {
        let id = ab_glyph::GlyphId(n);
        let drawn = font.outline_glyph(id.with_scale(24.0)).map_or(false, |o| o.px_bounds().width() > 2.0);
        if drawn {
            out.push(id);
            if out.len() == 10 {
                break;
            }
        }
    }
    out
}

/// Fonts whose letters map to pictures even though every letter "exists".
fn is_symbol_family(family: &str) -> bool {
    let f = family.to_ascii_lowercase();
    ["wingdings", "webdings", "symbol", "marlett", "mt extra", "holomdl2", "segoe mdl2", "segoe fluent", "bookshelf symbol"]
        .iter()
        .any(|s| f.starts_with(s))
}

/// One line of text, white with coverage as alpha, cropped to its width.
fn rasterize(font: &FontRef, ids: &[ab_glyph::GlyphId], px: f32) -> Option<ColorImage> {
    // Same letter size for every font (fonts differ a lot in how much room they leave above
    // and below their letters, which PxScale counts).
    let scale = font.pt_to_px_scale(px.max(6.0) * 72.0 / 96.0).unwrap_or(PxScale::from(px));
    let scaled = font.as_scaled(scale);
    let ascent = scaled.ascent();
    let height = (scaled.ascent() - scaled.descent()).ceil().max(1.0) as usize + 2;
    let mut x = 1.0f32;
    let mut glyphs = Vec::new();
    let mut prev = None;
    for &id in ids {
        if let Some(p) = prev {
            x += scaled.kern(p, id);
        }
        glyphs.push(id.with_scale_and_position(scaled.scale(), ab_glyph::point(x, ascent + 1.0)));
        x += scaled.h_advance(id);
        prev = Some(id);
    }
    let width = (x.ceil() as usize + 2).clamp(1, 2000);
    let mut alpha = vec![0f32; width * height];
    for g in glyphs {
        if let Some(og) = font.outline_glyph(g) {
            let b = og.px_bounds();
            og.draw(|gx, gy, cov| {
                let px = b.min.x as i64 + gx as i64;
                let py = b.min.y as i64 + gy as i64;
                if px >= 0 && py >= 0 && (px as usize) < width && (py as usize) < height {
                    let a = &mut alpha[py as usize * width + px as usize];
                    *a = (*a + cov).min(1.0);
                }
            });
        }
    }
    // Keep only the rows with ink, so every name sits centred in its row whatever room the
    // font leaves above and below its letters.
    let inked = |y: usize| alpha[y * width..(y + 1) * width].iter().any(|&a| a > 0.02);
    let top = (0..height).find(|&y| inked(y))?;
    let bottom = (0..height).rev().find(|&y| inked(y))?;
    let (top, bottom) = (top.saturating_sub(1), (bottom + 1).min(height - 1));
    let rows = bottom - top + 1;
    let rgba: Vec<u8> = alpha[top * width..(bottom + 1) * width]
        .iter()
        .flat_map(|&a| [255, 255, 255, (a * 255.0).round() as u8])
        .collect();
    Some(ColorImage::from_rgba_unmultiplied([width, rows], &rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_drawn_in_their_own_font() {
        let arial = draw("Arial", 20.0);
        let georgia = draw("Georgia", 20.0);
        assert!(!arial.symbol && !georgia.symbol);
        let (a, g) = (arial.image.expect("Arial drawn"), georgia.image.expect("Georgia drawn"));
        assert!(a.size[1] >= 12 && a.size[0] > 30, "{:?}", a.size);
        // Different fonts give different pictures of their names.
        assert_ne!(a.pixels, g.pixels);
        let wd = draw("Wingdings", 20.0);
        assert!(wd.symbol, "Wingdings is a symbol font");
        assert!(wd.image.is_some(), "it still gets a sample");
        let wf = std::fs::read(&crate::theme::find_font("Wingdings").unwrap().regular.path).unwrap();
        let wfont = FontRef::try_from_slice(&wf).unwrap();
        let sample = symbol_sample(&wfont);
        assert_eq!(sample.len(), 10);
        assert!(sample.iter().all(|id| id.0 != 0), "no empty boxes");
        assert!(draw("No Such Font Anywhere", 20.0).image.is_none());

        // Save a strip to look at by eye.
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tmp/font_previews");
        std::fs::create_dir_all(&out).unwrap();
        for (name, img) in [("arial", &a), ("georgia", &g)] {
            let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
            image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, px).unwrap().save(out.join(format!("{name}.png"))).unwrap();
        }
    }
}

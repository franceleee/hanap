//! Brushed-metal icon art (cut from Franz's icon sheet) plus painted file icons.
//! Textures load once on first use and stay cached in egui memory.

use std::sync::atomic::{AtomicBool, Ordering};

use egui::{pos2, Color32, Context, Rect, Stroke, TextureHandle, Vec2};

use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Art {
    FolderGeneric,
    FolderMusic,
    FolderPictures,
    FolderDocuments,
    FolderVideos,
    FolderDownloads,
    FolderDesktop,
    DriveGray,
    DriveBlue,
    DriveRed,
    DriveOffline,
}

fn bytes(a: Art) -> &'static [u8] {
    match a {
        Art::FolderGeneric => include_bytes!("../assets/icons/folder_generic.png"),
        Art::FolderMusic => include_bytes!("../assets/icons/folder_music.png"),
        Art::FolderPictures => include_bytes!("../assets/icons/folder_pictures.png"),
        Art::FolderDocuments => include_bytes!("../assets/icons/folder_documents.png"),
        Art::FolderVideos => include_bytes!("../assets/icons/folder_videos.png"),
        Art::FolderDownloads => include_bytes!("../assets/icons/folder_downloads.png"),
        Art::FolderDesktop => include_bytes!("../assets/icons/folder_desktop.png"),
        Art::DriveGray => include_bytes!("../assets/icons/drive_gray.png"),
        Art::DriveBlue => include_bytes!("../assets/icons/drive_blue.png"),
        Art::DriveRed => include_bytes!("../assets/icons/drive_red.png"),
        Art::DriveOffline => include_bytes!("../assets/icons/drive_offline.png"),
    }
}

/// [Claude] 1.0.20: the blue glow around the folder pictures (Drives & Settings, Appearance).
static FOLDER_GLOW: AtomicBool = AtomicBool::new(true);

pub fn set_folder_glow(on: bool) {
    FOLDER_GLOW.store(on, Ordering::Relaxed);
}

fn is_folder(a: Art) -> bool {
    !matches!(a, Art::DriveGray | Art::DriveBlue | Art::DriveRed | Art::DriveOffline)
}

/// [Claude] 1.0.20: on a light colour scheme the dark haze around the folder pictures looks
/// like a smudge; there it is faded out (the blue rim stays when the glow is on).
static LIGHT_BACKGROUND: AtomicBool = AtomicBool::new(false);

pub fn set_light_background(on: bool) {
    LIGHT_BACKGROUND.store(on, Ordering::Relaxed);
}

/// The see-through haze outside a picture's solid outline (reached from the picture's edge
/// without crossing a solid pixel), and each pixel's distance in pixels from that haze.
fn outer_haze(img: &image::RgbaImage) -> (Vec<bool>, Vec<u16>) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let solid = |x: usize, y: usize| img.get_pixel(x as u32, y as u32).0[3] >= 250;
    let mut outer = vec![false; w * h];
    let mut queue = std::collections::VecDeque::new();
    for x in 0..w {
        queue.push_back((x, 0));
        queue.push_back((x, h - 1));
    }
    for y in 0..h {
        queue.push_back((0, y));
        queue.push_back((w - 1, y));
    }
    while let Some((x, y)) = queue.pop_front() {
        let i = y * w + x;
        if outer[i] || solid(x, y) {
            continue;
        }
        outer[i] = true;
        if x > 0 {
            queue.push_back((x - 1, y));
        }
        if x + 1 < w {
            queue.push_back((x + 1, y));
        }
        if y > 0 {
            queue.push_back((x, y - 1));
        }
        if y + 1 < h {
            queue.push_back((x, y + 1));
        }
    }
    let mut dist = vec![u16::MAX; w * h];
    let mut queue = std::collections::VecDeque::new();
    for (i, o) in outer.iter().enumerate() {
        if *o {
            dist[i] = 0;
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        let (x, y) = (i % w, i / w);
        let d = dist[i] + 1;
        let mut visit = |j: usize| {
            if dist[j] > d {
                dist[j] = d;
                queue.push_back(j);
            }
        };
        if x > 0 {
            visit(i - 1);
        }
        if x + 1 < w {
            visit(i + 1);
        }
        if y > 0 {
            visit(i - w);
        }
        if y + 1 < h {
            visit(i + w);
        }
    }
    (outer, dist)
}

/// Takes the blue glow off a folder picture: the haze outside the outline goes, the glowing
/// blue rim becomes dark steel, and the blue tint inside turns grey.
pub fn remove_glow(img: &mut image::RgbaImage) {
    let (outer, dist) = outer_haze(img);
    let w = img.width() as usize;
    for (x, y, px) in img.enumerate_pixels_mut() {
        let i = y as usize * w + x as usize;
        let [r, g, b, a] = px.0;
        if a == 0 {
            continue;
        }
        if outer[i] {
            px.0[3] = 0;
            continue;
        }
        let (rf, gf, bf) = (r as f32, g as f32, b as f32);
        let l = 0.299 * rf + 0.587 * gf + 0.114 * bf;
        let blue = ((bf - (rf + gf) / 2.0) / 25.0).clamp(0.0, 1.0);
        let t = if dist[i] <= 7 { l * 0.5 } else { l };
        let mixc = |c: f32| (c + (t - c) * blue).round().clamp(0.0, 255.0) as u8;
        px.0 = [mixc(rf), mixc(gf), mixc(bf), a];
    }
}

/// Removes the dark haze outside a folder picture (for light colour schemes).
pub fn fade_haze(img: &mut image::RgbaImage) {
    let (outer, _) = outer_haze(img);
    let w = img.width() as usize;
    for (x, y, px) in img.enumerate_pixels_mut() {
        if outer[y as usize * w + x as usize] {
            px.0[3] = 0;
        }
    }
}

pub fn texture(ctx: &Context, a: Art) -> Option<TextureHandle> {
    let glow = !is_folder(a) || FOLDER_GLOW.load(Ordering::Relaxed);
    let light = is_folder(a) && LIGHT_BACKGROUND.load(Ordering::Relaxed);
    let id = egui::Id::new(("hanap_art", a, glow, light));
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(t);
    }
    let mut img = image::load_from_memory(bytes(a)).ok()?.to_rgba8();
    if !glow {
        remove_glow(&mut img);
    } else if light {
        fade_haze(&mut img);
    }
    let size = [img.width() as usize, img.height() as usize];
    let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let t = ctx.load_texture(format!("art_{:?}_{}_{}", a, glow, light), ci, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    Some(t)
}

/// Folder art by name: known folders get their own glyph, the rest the plain steel folder.
pub fn folder_art(name: &str) -> Art {
    match name.to_ascii_lowercase().as_str() {
        "music" => Art::FolderMusic,
        "pictures" | "photos" | "images" => Art::FolderPictures,
        "documents" => Art::FolderDocuments,
        "videos" | "movies" => Art::FolderVideos,
        "downloads" => Art::FolderDownloads,
        "desktop" => Art::FolderDesktop,
        _ => Art::FolderGeneric,
    }
}

/// Draws an art texture filling `rect` (kept square, centred).
pub fn paint_art(ui: &egui::Ui, a: Art, rect: Rect, tint: Color32) -> bool {
    let Some(t) = texture(ui.ctx(), a) else { return false };
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), Vec2::splat(s));
    ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
    true
}

/// [Claude] 1.0.16: the front panel of the folder art, as fractions of the 128 px picture.
/// Measured on all seven folder pictures (they share it), just inside the metal rim.
const FOLDER_FACE: [f32; 4] = [16.0 / 128.0, 47.0 / 128.0, 113.0 / 128.0, 102.0 / 128.0];

/// Where a folder's front panel is when its art fills `rect` (square, centred, as paint_art).
pub fn folder_face(rect: Rect) -> Rect {
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), Vec2::splat(s));
    Rect::from_min_max(
        pos2(r.left() + s * FOLDER_FACE[0], r.top() + s * FOLDER_FACE[1]),
        pos2(r.left() + s * FOLDER_FACE[2], r.top() + s * FOLDER_FACE[3]),
    )
}

/// The part of a picture (as texture coordinates) that fills `face` edge to edge without
/// spilling over or squashing: the middle of the picture, cut to the face's shape.
pub fn cover_uv(picture: Vec2, face: Vec2) -> Rect {
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if picture.x <= 0.0 || picture.y <= 0.0 || face.x <= 0.0 || face.y <= 0.0 {
        return full;
    }
    let pic_ratio = picture.x / picture.y;
    let face_ratio = face.x / face.y;
    if pic_ratio > face_ratio {
        let w = face_ratio / pic_ratio;
        Rect::from_min_max(pos2((1.0 - w) / 2.0, 0.0), pos2((1.0 + w) / 2.0, 1.0))
    } else {
        let h = pic_ratio / face_ratio;
        Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
    }
}

/// A folder with a picture from inside it filling its front panel.
pub fn paint_folder_cover(ui: &egui::Ui, rect: Rect, name: &str, picture: &TextureHandle, tint: Color32) {
    paint_art(ui, folder_art(name), rect, tint);
    let face = folder_face(rect);
    let p = ui.painter();
    p.image(picture.id(), face, cover_uv(picture.size_vec2(), face.size()), tint);
    let edge = Color32::from_black_alpha(150).linear_multiply(tint.a() as f32 / 255.0);
    p.rect_stroke(face, 0.0, Stroke::new(1.0_f32, edge));
}

fn category_color(cat: &str) -> Color32 {
    match cat {
        "video" => Color32::from_rgb(92, 164, 255),
        "image" => Color32::from_rgb(110, 231, 168),
        "audio" => Color32::from_rgb(200, 140, 255),
        "archive" => Color32::from_rgb(251, 191, 100),
        "document" => Color32::from_rgb(180, 190, 203),
        _ => Color32::from_rgb(132, 143, 159),
    }
}

/// [Claude] 1.0.20: where paint_file draws the page inside `rect` (the opens-with badge sits on
/// its corner).
pub fn file_page_rect(rect: Rect) -> Rect {
    let s = rect.width().min(rect.height());
    let h = s * 0.92;
    Rect::from_center_size(rect.center(), Vec2::new(h * 0.76, h))
}

/// Angular steel page with a cut corner, a colour band for the kind and the extension.
/// Scales to fill `rect`.
pub fn paint_file(ui: &egui::Ui, rect: Rect, ext: &str, cat: &str, tint: Color32) {
    let s = rect.width().min(rect.height());
    let h = s * 0.92;
    let w = h * 0.76;
    let page = Rect::from_center_size(rect.center(), Vec2::new(w, h));
    let cut = w * 0.28;
    let p = ui.painter();
    let mul = |c: Color32| c.linear_multiply(tint.a() as f32 / 255.0);
    let pts = vec![
        page.left_top(),
        pos2(page.right() - cut, page.top()),
        pos2(page.right(), page.top() + cut),
        page.right_bottom(),
        page.left_bottom(),
    ];
    // brushed steel: vertical gradient approximated with bands
    let bands = 10;
    for i in 0..bands {
        let t0 = i as f32 / bands as f32;
        let t1 = (i + 1) as f32 / bands as f32;
        let g = (150.0 + 40.0 * (1.0 - t0) - 10.0 * ((i % 2) as f32)) as u8;
        let mut band = Rect::from_min_max(
            pos2(page.left(), page.top() + h * t0),
            pos2(page.right(), page.top() + h * t1),
        );
        if band.top() < page.top() + cut {
            // keep the cut corner clean
            band.max.x = page.right() - cut * (1.0 - ((band.top() - page.top()) / cut)).max(0.0);
        }
        p.rect_filled(band, 0.0, mul(Color32::from_gray(g)));
    }
    p.add(egui::Shape::convex_polygon(
        vec![pos2(page.right() - cut, page.top()), pos2(page.right(), page.top() + cut), pos2(page.right() - cut, page.top() + cut)],
        mul(Color32::from_gray(205)),
        Stroke::NONE,
    ));
    let mut closed = pts.clone();
    closed.push(pts[0]);
    p.add(egui::Shape::line(closed, Stroke::new((s * 0.02).max(1.0), mul(theme::accent_soft()))));
    let band = Rect::from_min_size(pos2(page.left(), page.bottom() - h * 0.3), Vec2::new(w, h * 0.18));
    p.rect_filled(band, 0.0, mul(category_color(cat)));
    if !ext.is_empty() && s >= 28.0 {
        let label: String = ext.trim_start_matches('.').to_ascii_uppercase().chars().take(4).collect();
        p.text(
            band.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::new((h * 0.13).max(8.0), theme::semibold_family()),
            mul(Color32::from_rgb(16, 18, 22)),
        );
    }
}

/// Folder or file icon for a record, filling `rect`.
pub fn paint_item(ui: &egui::Ui, rect: Rect, name: &str, ext: &str, cat: &str, is_dir: bool, tint: Color32) {
    if is_dir || cat == "folder" {
        if paint_art(ui, folder_art(name), rect, tint) {
            return;
        }
    }
    paint_file(ui, rect, ext, cat, tint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_fills_the_face_without_spilling() {
        // A wide picture keeps its full height and loses its sides equally.
        let uv = cover_uv(Vec2::new(400.0, 100.0), Vec2::new(200.0, 100.0));
        assert!((uv.width() - 0.5).abs() < 1e-5 && (uv.height() - 1.0).abs() < 1e-5);
        assert!((uv.center().x - 0.5).abs() < 1e-5);
        // A tall picture keeps its full width.
        let uv = cover_uv(Vec2::new(100.0, 400.0), Vec2::new(200.0, 100.0));
        assert!((uv.width() - 1.0).abs() < 1e-5 && (uv.height() - 0.125).abs() < 1e-5);
        // The face stays inside the art's square.
        let rect = Rect::from_min_size(pos2(10.0, 20.0), Vec2::new(256.0, 128.0));
        let face = folder_face(rect);
        let square = Rect::from_center_size(rect.center(), Vec2::splat(128.0));
        assert!(square.contains_rect(face));
        assert_eq!(face.width(), 97.0);
    }
}

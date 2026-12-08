//! Brushed-metal icon art (cut from Franz's icon sheet) plus painted file icons.
//! Textures load once on first use and stay cached in egui memory.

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

pub fn texture(ctx: &Context, a: Art) -> Option<TextureHandle> {
    let id = egui::Id::new(("hanap_art", a));
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(t);
    }
    let img = image::load_from_memory(bytes(a)).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let t = ctx.load_texture(format!("art_{:?}", a), ci, egui::TextureOptions::LINEAR);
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
    p.add(egui::Shape::line(closed, Stroke::new((s * 0.02).max(1.0), mul(theme::ACCENT_SOFT))));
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

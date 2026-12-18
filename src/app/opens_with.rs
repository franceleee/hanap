//! [Claude] 1.0.20: which programs open a file. A small picture of the default program sits
//! in a corner of each file's icon or thumbnail (Appearance: Show the program that opens each
//! file), and the Preview lists every program that can open the selected file.

use super::*;

use crate::open_with::{has_opener, Reply};

/// One program, ready to draw.
pub(super) struct Opener {
    pub name: String,
    pub id: String,
    pub is_default: bool,
    pub icon: Option<TextureHandle>,
}

fn ext_key(ext: &str) -> String {
    ext.trim_start_matches('.').to_ascii_lowercase()
}

impl HanapApp {
    /// Takes in the worker's answers (once per frame, from process_bg_events).
    pub(super) fn drain_openers(&mut self, ctx: &Context) {
        while let Some(reply) = self.open_with.try_recv() {
            match reply {
                Reply::List(ext, list) => {
                    let openers = list
                        .into_iter()
                        .enumerate()
                        .map(|(i, h)| Opener {
                            icon: h.icon.map(|img| {
                                ctx.load_texture(format!("opener_{}_{}", ext, i), img, egui::TextureOptions::LINEAR)
                            }),
                            name: h.name,
                            id: h.id,
                            is_default: h.is_default,
                        })
                        .collect();
                    self.openers.insert(ext, openers);
                    ctx.request_repaint();
                }
                Reply::Opened(Ok(msg)) | Reply::Opened(Err(msg)) => self.status_line = msg,
            }
        }
    }

    /// F5: asks Windows again for every type shown so far (programs installed or removed
    /// since). The old lists stay on screen until the new ones arrive.
    pub(super) fn refresh_openers(&mut self) {
        self.open_with.forget();
        let exts: Vec<String> = self.openers.keys().cloned().collect();
        for e in exts {
            self.open_with.request(&e);
        }
    }

    /// The programs for a file type; None while Windows is still being asked.
    pub(super) fn openers_for(&mut self, ext: &str) -> Option<&[Opener]> {
        let key = ext_key(ext);
        if !has_opener(&key) {
            return Some(&[]);
        }
        if !self.openers.contains_key(&key) {
            self.open_with.request(&key);
            return None;
        }
        self.openers.get(&key).map(|v| v.as_slice())
    }

    /// The default program's picture on a corner of a file's picture: bottom-left on a
    /// thumbnail, top-left on the steel page icon (its bottom carries the extension label).
    /// picture: where the thumbnail or file icon was drawn.
    pub(super) fn paint_opener_badge(&mut self, ui: &egui::Ui, rec: &FileRecord, picture: egui::Rect, on_page: bool, dim: bool) {
        if rec.is_dir || !self.config.appearance.show_opens_with || picture.width() < 28.0 {
            return;
        }
        let Some(tex) = self
            .openers_for(&rec.ext)
            .and_then(|list| list.iter().find(|o| o.is_default))
            .and_then(|o| o.icon.clone())
        else {
            return;
        };
        let side = (picture.width().min(picture.height()) * 0.3).clamp(14.0, 32.0);
        let pad = (side * 0.12).max(1.5);
        let top = if on_page { picture.top() + 1.0 } else { picture.bottom() - side - 2.0 * pad - 1.0 };
        let back = egui::Rect::from_min_size(egui::pos2(picture.left() + 1.0, top), Vec2::splat(side + 2.0 * pad));
        let a = if dim { 140 } else { 255 };
        let p = ui.painter();
        p.rect_filled(back, 0.0, theme::with_alpha(theme::bg_panel(), (a as f32 * 0.9) as u8));
        p.rect_stroke(back, 0.0, egui::Stroke::new(1.0_f32, theme::with_alpha(theme::border_subtle(), a)));
        p.image(
            tex.id(),
            back.shrink(pad),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::from_white_alpha(a),
        );
    }

    /// "Opens with" list in the Preview: every program, the default first. Click one to open
    /// the file with it.
    pub(super) fn ui_openers_list(&mut self, ui: &mut egui::Ui, rec: &FileRecord, actions: &mut Vec<ItemAction>) {
        if rec.is_dir || !has_opener(&rec.ext) {
            return;
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Opens with:").strong());
        let mut open: Option<String> = None;
        match self.openers_for(&rec.ext) {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Asking Windows…").small().color(theme::text_muted()));
                });
            }
            Some([]) => {
                ui.label(RichText::new("No program is set to open this type.").small().color(theme::text_muted()));
            }
            Some(list) => {
                for o in list {
                    let icon = match &o.icon {
                        Some(t) => RowIcon::Picture(t.id()),
                        None => RowIcon::Symbol(crate::ui_icons::Icon::Open),
                    };
                    let note = if o.is_default { "  (default)" } else { "" };
                    let tip = format!("Open {} with {}", rec.name, o.name);
                    if opener_row(ui, icon, &o.name, note, &tip).clicked() {
                        open = Some(o.id.clone());
                    }
                }
            }
        }
        if opener_row(
            ui,
            RowIcon::Symbol(crate::ui_icons::Icon::Open),
            "Choose another program…",
            "",
            "Windows' Open with window, to pick any program",
        )
        .clicked()
        {
            actions.push(ItemAction::OpenWith(rec.path.clone()));
        }
        if let Some(id) = open {
            self.open_with.open(&rec.path, &rec.ext, &id);
            self.status_line = "Opening…".to_string();
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }
}

enum RowIcon {
    Picture(egui::TextureId),
    Symbol(crate::ui_icons::Icon),
}

/// One full-width row of the Opens with list: icon, name, a faint note, hover highlight.
fn opener_row(ui: &mut egui::Ui, icon: RowIcon, name: &str, note: &str, tip: &str) -> egui::Response {
    let row_h = ui.text_style_height(&egui::TextStyle::Body).max(18.0) + 6.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), egui::Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
    }
    let icon_side = (row_h - 6.0).min(20.0);
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 4.0, rect.center().y - icon_side / 2.0),
        Vec2::splat(icon_side),
    );
    match icon {
        RowIcon::Picture(id) => {
            ui.painter().image(
                id,
                icon_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        RowIcon::Symbol(s) => {
            let col = if hovered { theme::text_strong() } else { theme::text_secondary() };
            crate::ui_icons::paint(ui, s, icon_rect.center(), col);
        }
    }
    let mut job = egui::text::LayoutJob::default();
    let body = ui.style().text_styles[&egui::TextStyle::Body].clone();
    let small = ui.style().text_styles[&egui::TextStyle::Small].clone();
    let name_col = if hovered { theme::text_strong() } else { theme::text_primary() };
    job.append(name, 0.0, egui::TextFormat::simple(body, name_col));
    if !note.is_empty() {
        job.append(note, 0.0, egui::TextFormat::simple(small, theme::text_muted()));
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - icon_side - 14.0).max(10.0));
    let galley = ui.fonts(|f| f.layout_job(job));
    let pos = egui::pos2(icon_rect.right() + 8.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(pos, galley, name_col);
    resp.on_hover_text(tip)
}

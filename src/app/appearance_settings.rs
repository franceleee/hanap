//! [Claude] 1.0.20: Drives & Settings, Appearance: colour schemes (presets, Follow Windows,
//! Custom with every colour editable), any installed font at any size for the interface, the
//! file list and SQL, the folder glow and the opens-with badge.

use super::*;

use crate::theme::{Appearance, Scheme, MAX_FONT_SIZE, MIN_FONT_SIZE};

/// Which font setting a picker edits.
#[derive(Clone, Copy, PartialEq)]
enum FontSlot {
    Interface,
    Files,
    Code,
}

impl FontSlot {
    fn label(self) -> &'static str {
        match self {
            FontSlot::Interface => "Interface",
            FontSlot::Files => "File list",
            FontSlot::Code => "SQL and code",
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            FontSlot::Interface => "Menus, buttons, panels, tabs and dialogs.",
            FontSlot::Files => "File and folder names and the columns beside them, in every view.",
            FontSlot::Code => "The SQL Playground's query box and results.",
        }
    }

    fn default_name(self) -> &'static str {
        match self {
            FontSlot::Interface => "Segoe UI (default)",
            FontSlot::Files => "Same as interface",
            FontSlot::Code => "Cascadia Mono (default)",
        }
    }

    fn family(self, a: &mut Appearance) -> &mut String {
        match self {
            FontSlot::Interface => &mut a.ui_font,
            FontSlot::Files => &mut a.file_font,
            FontSlot::Code => &mut a.code_font,
        }
    }
}

impl HanapApp {
    pub(super) fn ui_appearance_settings(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        ui.heading("Appearance");
        ui.label(
            RichText::new("Colours, fonts and text sizes. Changes show at once and apply to every Hanap window.")
                .small()
                .color(theme::text_secondary()),
        );
        ui.add_space(8.0);

        let mut changed = false;
        let mut save_now = true;

        // Colour schemes.
        ui.label(RichText::new("Colours").strong());
        ui.horizontal_wrapped(|ui| {
            for s in Scheme::ALL {
                let on = self.config.appearance.scheme == s;
                if ui.selectable_label(on, s.label()).on_hover_text(s.tooltip()).clicked() && !on {
                    if s == Scheme::Custom {
                        self.config.appearance.make_custom();
                    } else {
                        self.config.appearance.scheme = s;
                    }
                    changed = true;
                }
            }
        });
        swatch_strip(ui, &theme::palette());
        ui.add_space(4.0);

        let open = self.config.is_section_open("settings:edit_colours", false);
        let header = egui::CollapsingHeader::new("Edit colours")
            .id_salt("settings_edit_colours")
            .open(Some(open))
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Click a colour to change it, or type its #rrggbb code. Editing switches to Custom, starting from the colours on screen.")
                        .small()
                        .color(theme::text_muted()),
                );
                ui.add_space(4.0);
                let mut pal = theme::palette();
                let mut edited = false;
                egui::Grid::new("colour_roles").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
                    for (key, label) in theme::ROLES {
                        let Some(slot) = pal.get_mut(key) else { continue };
                        let mut c = *slot;
                        if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).changed() {
                            *slot = c;
                            edited = true;
                        }
                        if hex_box(ui, key, slot) {
                            edited = true;
                        }
                        ui.label(label);
                        ui.end_row();
                    }
                });
                if edited {
                    self.config.appearance.make_custom();
                    self.config.appearance.set_custom(&pal);
                    changed = true;
                    // Colour picker drags: save once the pointer is let go.
                    save_now = !ui.ctx().input(|i| i.pointer.any_down());
                }
            });
        if header.header_response.clicked() {
            self.config.remember_section("settings:edit_colours", !open);
        }
        if !save_now {
            self.appearance_unsaved = true;
        }

        ui.add_space(10.0);
        ui.label(RichText::new("Fonts").strong());
        egui::Grid::new("font_grid").num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
            for slot in [FontSlot::Interface, FontSlot::Files, FontSlot::Code] {
                ui.label(slot.label()).on_hover_text(slot.tooltip());
                if self.font_picker(ui, slot) {
                    changed = true;
                }
                let (size_changed, dragging) = self.font_size_picker(ui, slot);
                if size_changed {
                    changed = true;
                    if dragging {
                        save_now = false;
                        self.appearance_unsaved = true;
                    }
                }
                ui.label(sample_text(ui.ctx(), slot));
                ui.end_row();
            }
        });
        ui.label(
            RichText::new(format!(
                "Sizes go from {} to {}: smaller is hard to read, and larger no longer fits the bars and rows. Click a size to type one, or drag it.",
                MIN_FONT_SIZE as i32, MAX_FONT_SIZE as i32
            ))
            .small()
            .color(theme::text_muted()),
        );

        ui.add_space(8.0);
        changed |= ui
            .checkbox(&mut self.config.appearance.folder_glow, "Blue glow around folders")
            .on_hover_text("On: folders have the glowing blue rim of the icon art. Off: plain steel folders.")
            .changed();
        changed |= ui
            .checkbox(&mut self.config.appearance.show_opens_with, "Show the program that opens each file")
            .on_hover_text("A small picture of the program that opens a file sits in the corner of its icon or thumbnail. The Preview lists every program that can open the selected file.")
            .changed();

        if ui.ctx().input(|i| !i.pointer.any_down()) && self.appearance_unsaved && !changed {
            self.appearance_unsaved = false;
            let _ = self.config.save();
        }
        if changed {
            if save_now {
                self.appearance_unsaved = false;
                self.appearance_changed(ctx);
            } else {
                theme::apply_appearance(ctx, &self.config.appearance, self.config.ui_font_size);
            }
        }
    }

    /// Font family drop-down with a filter box. True when the choice changed.
    fn font_picker(&mut self, ui: &mut egui::Ui, slot: FontSlot) -> bool {
        let current = slot.family(&mut self.config.appearance).clone();
        let missing = !current.is_empty() && !theme::font_loads(&current);
        let shown = if current.is_empty() {
            slot.default_name().to_string()
        } else if missing {
            format!("{} (not found, using default)", current)
        } else {
            current.clone()
        };
        self.drain_font_previews(ui.ctx());
        let mut pick: Option<String> = None;
        let mut wanted: Vec<String> = Vec::new();
        let row_h = 30.0;
        let filter = &mut self.font_filter;
        let previews = &self.font_preview_tex;
        egui::ComboBox::from_id_salt(("font_pick", slot.label()))
            .selected_text(shown)
            .width(260.0)
            .height(420.0)
            .show_ui(ui, |ui| {
                let r = ui.add(egui::TextEdit::singleline(filter).hint_text("Type to filter").desired_width(240.0));
                crate::ui_icons::text_menu(&r, filter);
                if !r.has_focus()
                    && filter.is_empty()
                    && !crate::ui_icons::text_menu_keeps_focus(ui.ctx(), r.id)
                {
                    r.request_focus();
                }
                ui.separator();
                // The default entry, written in the default font where it has one.
                let default_family = match slot {
                    FontSlot::Interface => Some("Segoe UI"),
                    FontSlot::Code => ["Cascadia Mono", "Consolas"].into_iter().find(|f| theme::find_font(f).is_some()),
                    FontSlot::Files => None,
                };
                let default_preview = default_family.and_then(|f| previews.get(f));
                let (clicked, visible) = font_row(ui, slot.default_name(), default_preview, current.is_empty(), row_h);
                if visible && default_preview.is_none() {
                    if let Some(f) = default_family {
                        wanted.push(f.to_string());
                    }
                }
                if clicked {
                    pick = Some(String::new());
                }
                let needle = filter.trim().to_lowercase();
                for f in theme::installed_fonts() {
                    if !needle.is_empty() && !f.family.to_lowercase().contains(&needle) {
                        continue;
                    }
                    let selected = f.family.eq_ignore_ascii_case(&current);
                    let preview = previews.get(&f.family);
                    let (clicked, visible) = font_row(ui, &f.family, preview, selected, row_h);
                    if visible && preview.is_none() {
                        wanted.push(f.family.clone());
                    }
                    if clicked {
                        pick = Some(f.family.clone());
                    }
                }
            });
        // Only names on screen are drawn, a few per frame, so opening the list stays instant.
        let px = 20.0 * ui.ctx().pixels_per_point();
        for fam in wanted {
            self.font_previews.request(&fam, px);
        }
        if self.font_previews.waiting() {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        match pick {
            Some(p) if p != current => {
                *slot.family(&mut self.config.appearance) = p;
                self.font_filter.clear();
                true
            }
            _ => false,
        }
    }

    /// Size box for a font slot. Returns (changed, still being dragged).
    fn font_size_picker(&mut self, ui: &mut egui::Ui, slot: FontSlot) -> (bool, bool) {
        let ui_size = self.config.ui_font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        let range = MIN_FONT_SIZE..=MAX_FONT_SIZE;
        let tip = format!("Text size, {} to {}.", MIN_FONT_SIZE as i32, MAX_FONT_SIZE as i32);
        match slot {
            FontSlot::Interface => {
                let mut v = ui_size;
                let r = ui.add(egui::DragValue::new(&mut v).range(range).speed(0.1).fixed_decimals(1)).on_hover_text(tip);
                if r.changed() {
                    self.config.ui_font_size = v;
                }
                (r.changed(), r.dragged())
            }
            FontSlot::Files | FontSlot::Code => {
                let a = &mut self.config.appearance;
                let (stored, follow_label, follow_value) = match slot {
                    FontSlot::Files => (&mut a.file_font_size, "Same as interface", ui_size),
                    _ => (&mut a.code_font_size, "Interface - 1", (ui_size - 1.0).max(MIN_FONT_SIZE)),
                };
                let mut out = (false, false);
                ui.horizontal(|ui| {
                    let mut follow = *stored <= 0.0;
                    if ui.checkbox(&mut follow, follow_label).changed() {
                        *stored = if follow { 0.0 } else { follow_value };
                        out.0 = true;
                    }
                    let mut v = if follow { follow_value } else { *stored };
                    let r = ui
                        .add_enabled(!follow, egui::DragValue::new(&mut v).range(range).speed(0.1).fixed_decimals(1))
                        .on_hover_text(tip.as_str());
                    if r.changed() && !follow {
                        *stored = v;
                        out = (true, r.dragged());
                    }
                });
                out
            }
        }
    }
}

impl HanapApp {
    fn drain_font_previews(&mut self, ctx: &Context) {
        while let Some(p) = self.font_previews.try_recv() {
            let tex = p.image.map(|img| ctx.load_texture(format!("fontname_{}", p.family), img, egui::TextureOptions::LINEAR));
            self.font_preview_tex.insert(p.family, (tex, p.symbol));
        }
    }
}

/// One font in the list: its name written in that font. A symbol font shows its name in the
/// normal font with a sample of its symbols beside it. Returns (clicked, on screen).
fn font_row(
    ui: &mut egui::Ui,
    family: &str,
    preview: Option<&(Option<TextureHandle>, bool)>,
    selected: bool,
    row_h: f32,
) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(240.0), row_h), egui::Sense::click());
    let visible = ui.is_rect_visible(rect);
    if !visible {
        return (resp.clicked(), false);
    }
    if selected {
        ui.painter().rect_filled(rect, 0.0, theme::bg_selected());
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 0.0, theme::bg_hover());
    }
    let col = if selected || resp.hovered() { theme::text_strong() } else { theme::text_primary() };
    let left = rect.left() + 6.0;
    let ppp = ui.ctx().pixels_per_point();
    let paint_tex = |ui: &egui::Ui, t: &TextureHandle, x: f32| {
        let size = t.size_vec2() / ppp;
        let max_w = (rect.right() - x - 4.0).max(10.0);
        let w = size.x.min(max_w);
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.center().y - size.y / 2.0), Vec2::new(w, size.y));
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(w / size.x, 1.0));
        ui.painter().with_clip_rect(rect).image(t.id(), r, uv, col);
    };
    let plain = |ui: &egui::Ui, text: &str, c: Color32| {
        ui.painter().text(egui::pos2(left, rect.center().y), egui::Align2::LEFT_CENTER, text, egui::TextStyle::Body.resolve(ui.style()), c)
    };
    match preview {
        Some((Some(t), false)) if !family.contains("(default)") => paint_tex(ui, t, left),
        // The default entry: the font's own picture plus "(default)".
        Some((Some(t), false)) => {
            paint_tex(ui, t, left);
            let x = left + t.size_vec2().x / ppp + 6.0;
            ui.painter().text(egui::pos2(x, rect.center().y), egui::Align2::LEFT_CENTER, "(default)", egui::TextStyle::Small.resolve(ui.style()), theme::text_muted());
        }
        Some((Some(t), true)) => {
            let r = plain(ui, family, col);
            paint_tex(ui, t, r.right() + 12.0);
        }
        // Not drawn yet, or a font that cannot be read: the name in the normal font, faint.
        _ => {
            plain(ui, family, theme::text_muted());
        }
    }
    (resp.on_hover_text(family).clicked(), true)
}

/// One row of small squares showing the colours in use.
fn swatch_strip(ui: &mut egui::Ui, p: &theme::Palette) {
    let keys = ["bg_base", "bg_panel", "bg_surface", "bg_selected", "accent", "accent_soft", "text_primary", "text_muted", "success", "warning", "danger"];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for k in keys {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 14.0), egui::Sense::hover());
            if let Some(c) = p.get(k) {
                ui.painter().rect_filled(rect, 0.0, c);
                ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(1.0_f32, theme::border_subtle()));
            }
            let label = theme::ROLES.iter().find(|(r, _)| *r == k).map(|(_, l)| *l).unwrap_or(k);
            resp.on_hover_text(label);
        }
    });
}

/// "#rrggbb" box for one colour. Keeps what is being typed until it is a whole colour.
fn hex_box(ui: &mut egui::Ui, key: &str, slot: &mut Color32) -> bool {
    let id = ui.id().with(("hex", key));
    let mut buf = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| theme::to_hex(*slot));
    let w = ui.fonts(|f| f.glyph_width(&egui::TextStyle::Monospace.resolve(ui.style()), '0')) * 8.0 + 12.0;
    let h = ui.spacing().interact_size.y;
    let mut r = ui.add_sized([w, h], egui::TextEdit::singleline(&mut buf).font(egui::TextStyle::Monospace));
    if crate::ui_icons::text_menu(&r, &mut buf) {
        r.mark_changed();
    }
    let mut edited = false;
    if r.changed() {
        if let Some(c) = theme::from_hex(&buf) {
            if c != *slot {
                *slot = c;
                edited = true;
            }
        }
    }
    if r.has_focus() || crate::ui_icons::text_menu_keeps_focus(ui.ctx(), r.id) {
        ui.data_mut(|d| d.insert_temp(id, buf));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    edited
}

fn sample_text(ctx: &egui::Context, slot: FontSlot) -> RichText {
    match slot {
        FontSlot::Interface => RichText::new("Aa Bb 123"),
        FontSlot::Files => RichText::new("Holiday photo.jpg").font(theme::file_font(ctx, 1.0)),
        FontSlot::Code => RichText::new("SELECT name").monospace(),
    }
}

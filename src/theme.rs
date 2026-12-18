use std::path::PathBuf;

use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Rounding, Stroke, TextStyle, Vec2};

// Calm, high-readability modern slate-dark palette.
pub const BG_BASE: Color32 = Color32::from_rgb(19, 22, 28);
pub const BG_PANEL: Color32 = Color32::from_rgb(24, 28, 36);
pub const BG_SURFACE: Color32 = Color32::from_rgb(31, 36, 47);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(41, 48, 63);
pub const BG_HOVER: Color32 = Color32::from_rgb(33, 39, 52);
pub const BG_SELECTED: Color32 = Color32::from_rgb(29, 54, 86);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(44, 51, 66);
pub const BORDER_HAIRLINE: Color32 = Color32::from_rgb(30, 35, 46);
pub const BORDER_ACTIVE: Color32 = Color32::from_rgb(75, 139, 244);

pub const ACCENT: Color32 = Color32::from_rgb(92, 164, 255);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(138, 198, 255);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(238, 242, 247);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(180, 190, 203);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(132, 143, 159);

pub const SUCCESS: Color32 = Color32::from_rgb(110, 231, 168);
pub const WARNING: Color32 = Color32::from_rgb(251, 191, 100);
pub const DANGER: Color32 = Color32::from_rgb(248, 113, 113);

pub fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn semibold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, semibold_family()))
}

fn windows_fonts_dir() -> PathBuf {
    if let Ok(windir) = std::env::var("WINDIR") {
        let candidate = PathBuf::from(windir).join("Fonts");
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from(r"C:\Windows\Fonts")
}

fn load_first_font(dir: &std::path::Path, candidates: &[&str]) -> Option<Vec<u8>> {
    for name in candidates {
        let path = dir.join(name);
        if let Ok(bytes) = std::fs::read(&path) {
            return Some(bytes);
        }
    }
    None
}

pub fn configure_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let fonts_dir = windows_fonts_dir();

    let mut has_proportional = false;
    if let Some(bytes) = load_first_font(&fonts_dir, &["segoeui.ttf", "calibri.ttf"]) {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), FontData::from_owned(bytes));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
        has_proportional = true;
    }

    let mut has_semibold = false;
    if let Some(bytes) = load_first_font(&fonts_dir, &["seguisb.ttf", "segoeuib.ttf"]) {
        fonts
            .font_data
            .insert("segoe_ui_semibold".to_owned(), FontData::from_owned(bytes));
        has_semibold = true;
    }

    if let Some(bytes) = load_first_font(&fonts_dir, &["CascadiaMono.ttf", "consola.ttf"]) {
        fonts
            .font_data
            .insert("mono_ui".to_owned(), FontData::from_owned(bytes));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "mono_ui".to_owned());
    }

    let mut symbol_names: Vec<String> = Vec::new();
    if let Some(bytes) = load_first_font(&fonts_dir, &["seguisym.ttf"]) {
        fonts
            .font_data
            .insert("segoe_symbol".to_owned(), FontData::from_owned(bytes));
        symbol_names.push("segoe_symbol".to_owned());
    }
    if let Some(bytes) = load_first_font(&fonts_dir, &["seguiemj.ttf"]) {
        fonts
            .font_data
            .insert("segoe_emoji".to_owned(), FontData::from_owned(bytes));
        symbol_names.push("segoe_emoji".to_owned());
    }

    // Build semibold family starting with semibold (or regular proportional fallback),
    // followed by the remaining proportional fallbacks.
    let prop_fallbacks: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let mut semibold_list = Vec::new();
    if has_semibold {
        semibold_list.push("segoe_ui_semibold".to_owned());
    }
    for name in &prop_fallbacks {
        if !semibold_list.contains(name) {
            semibold_list.push(name.clone());
        }
    }
    fonts.families.insert(semibold_family(), semibold_list);

    // Insert symbol & emoji fallbacks right after the primary font in each family.
    if !symbol_names.is_empty() {
        let insert_after_primary = |list: &mut Vec<String>, has_primary: bool| {
            let pos = if has_primary && !list.is_empty() { 1 } else { 0 };
            for (offset, sym) in symbol_names.iter().enumerate() {
                let idx = (pos + offset).min(list.len());
                if !list.contains(sym) {
                    list.insert(idx, sym.clone());
                }
            }
        };

        if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
            insert_after_primary(prop, has_proportional);
        }
        if let Some(sb) = fonts.families.get_mut(&semibold_family()) {
            insert_after_primary(sb, has_semibold || has_proportional);
        }
        let has_mono = fonts.font_data.contains_key("mono_ui");
        if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
            insert_after_primary(mono, has_mono);
        }
    }

    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &Context, base_font_size: f32) {
    let base = base_font_size.clamp(12.5, 19.0);

    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(
        TextStyle::Small,
        FontId::proportional((base - 2.0).max(11.5)),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(base));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::proportional((base - 0.5).max(12.5)),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::monospace((base - 1.0).max(12.0)),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(base + 5.0, semibold_family()),
    );

    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.menu_margin = Margin::same(6.0);
    style.spacing.window_margin = Margin::same(12.0);
    style.spacing.interact_size.y = (base + 12.0).max(26.0);

    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_PANEL;
    visuals.extreme_bg_color = BG_BASE;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.code_bg_color = BG_SURFACE;
    visuals.window_rounding = Rounding::ZERO;
    visuals.menu_rounding = Rounding::ZERO;
    // No vertical guide line beside the contents of folded sections and nested lists.
    visuals.indent_has_left_vline = false;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.selection.bg_fill = BG_SELECTED;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);

    let rounding = Rounding::ZERO;

    visuals.widgets.noninteractive.bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.noninteractive.rounding = rounding;
    visuals.widgets.noninteractive.expansion = 0.0;

    visuals.widgets.inactive.bg_fill = BG_SURFACE;
    visuals.widgets.inactive.weak_bg_fill = BG_SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = rounding;
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = BG_ELEVATED;
    visuals.widgets.hovered.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_ACTIVE);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = rounding;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = BG_SELECTED;
    visuals.widgets.active.weak_bg_fill = BG_SELECTED;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.rounding = rounding;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = BG_ELEVATED;
    visuals.widgets.open.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER_ACTIVE);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.open.rounding = rounding;
    visuals.widgets.open.expansion = 0.0;

    style.visuals = visuals;
    // [Claude] 1.0.18: a widget answers only where it is drawn. egui's default (5) let a button
    // light up and take the click while the pointer was up to 5 points outside it.
    style.interaction.interact_radius = 0.0;
    // Into both of egui's styles, so a Windows light/dark switch while Hanap runs keeps this look.
    ctx.all_styles_mut(|s| *s = style.clone());
}

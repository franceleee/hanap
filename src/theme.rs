//! Colours and fonts. [Claude] 1.0.20: every colour comes from the active palette (a preset,
//! Windows' own colours, or the user's custom set) and the interface, file list and code fonts
//! can be any installed font at any size. Settings live in AppConfig::appearance.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Rounding, Stroke, TextStyle, Vec2};
use serde::{Deserialize, Serialize};

/// Every colour role the app paints with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub bg_base: Color32,
    pub bg_panel: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub bg_hover: Color32,
    pub bg_selected: Color32,
    /// Right-click menus, drop-downs, tooltips and dialogs.
    pub bg_menu: Color32,
    pub border_subtle: Color32,
    pub border_hairline: Color32,
    pub border_active: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub text_strong: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
}

/// Role key and the label Settings shows for it.
pub const ROLES: [(&str, &str); 19] = [
    ("bg_base", "Deepest background (file area, boxes to type in)"),
    ("bg_panel", "Panels"),
    ("bg_surface", "Buttons and cards"),
    ("bg_elevated", "Button under the pointer"),
    ("bg_hover", "Row under the pointer"),
    ("bg_selected", "Selected items"),
    ("bg_menu", "Menus, tooltips and dialogs"),
    ("border_subtle", "Borders"),
    ("border_hairline", "Thin dividing lines"),
    ("border_active", "Border under the pointer"),
    ("accent", "Accent"),
    ("accent_soft", "Accent text and highlights"),
    ("text_primary", "Text"),
    ("text_secondary", "Second-line text"),
    ("text_muted", "Faint text and hints"),
    ("text_strong", "Text under the pointer"),
    ("success", "Done / OK"),
    ("warning", "Warning"),
    ("danger", "Error / delete"),
];

impl Palette {
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Color32> {
        Some(match key {
            "bg_base" => &mut self.bg_base,
            "bg_panel" => &mut self.bg_panel,
            "bg_surface" => &mut self.bg_surface,
            "bg_elevated" => &mut self.bg_elevated,
            "bg_hover" => &mut self.bg_hover,
            "bg_selected" => &mut self.bg_selected,
            "bg_menu" => &mut self.bg_menu,
            "border_subtle" => &mut self.border_subtle,
            "border_hairline" => &mut self.border_hairline,
            "border_active" => &mut self.border_active,
            "accent" => &mut self.accent,
            "accent_soft" => &mut self.accent_soft,
            "text_primary" => &mut self.text_primary,
            "text_secondary" => &mut self.text_secondary,
            "text_muted" => &mut self.text_muted,
            "text_strong" => &mut self.text_strong,
            "success" => &mut self.success,
            "warning" => &mut self.warning,
            "danger" => &mut self.danger,
            _ => return None,
        })
    }

    pub fn get(&self, key: &str) -> Option<Color32> {
        let mut c = *self;
        c.get_mut(key).map(|v| *v)
    }

    /// True when the panels are light (dark text on light panels).
    pub fn is_light(&self) -> bool {
        luma(self.bg_panel) > 0.5
    }

    /// Between a raised button and the accent, so it stands out from panels and the file area.
    fn menu_from_rest(&self) -> Color32 {
        mix(self.bg_elevated, self.accent, if self.is_light() { 0.08 } else { 0.12 })
    }

    /// The edge of menus and dialogs.
    fn menu_edge(&self) -> Color32 {
        mix(self.border_subtle, self.accent, 0.4)
    }

    fn to_map(&self) -> BTreeMap<String, String> {
        ROLES
            .iter()
            .filter_map(|(k, _)| self.get(k).map(|c| (k.to_string(), to_hex(c))))
            .collect()
    }

    fn from_map(map: &BTreeMap<String, String>, base: Palette) -> Palette {
        let mut p = base;
        for (k, v) in map {
            if let (Some(slot), Some(c)) = (p.get_mut(k), from_hex(v)) {
                *slot = c;
            }
        }
        // Colours chosen before 1.0.24 have none for menus: make one that goes with the rest.
        if !map.is_empty() && !map.contains_key("bg_menu") {
            p.bg_menu = p.menu_from_rest();
        }
        p
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub fn to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

pub fn from_hex(s: &str) -> Option<Color32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

pub fn luma(c: Color32) -> f32 {
    (0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32) / 255.0
}

/// a + (b - a) * t, per channel.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Hanap's own look: calm slate blue. Its accent is mint since 1.0.24 (Franz), kept to edges and
/// small highlights; selections and menus stay blue.
pub const SLATE: Palette = Palette {
    bg_base: rgb(11, 13, 18),
    bg_panel: rgb(28, 33, 43),
    bg_surface: rgb(45, 53, 70),
    bg_elevated: rgb(64, 76, 101),
    bg_hover: rgb(40, 50, 70),
    bg_selected: rgb(38, 68, 110),
    bg_menu: rgb(50, 63, 90),
    border_subtle: rgb(82, 95, 122),
    border_hairline: rgb(57, 67, 87),
    border_active: rgb(104, 200, 156),
    accent: rgb(116, 219, 168),
    accent_soft: rgb(166, 236, 203),
    text_primary: rgb(238, 242, 247),
    text_secondary: rgb(190, 200, 213),
    text_muted: rgb(152, 163, 180),
    text_strong: rgb(255, 255, 255),
    success: rgb(110, 231, 168),
    warning: rgb(251, 191, 100),
    danger: rgb(248, 113, 113),
};

pub const MIDNIGHT: Palette = Palette {
    bg_base: rgb(4, 7, 17),
    bg_panel: rgb(17, 24, 46),
    bg_surface: rgb(32, 43, 80),
    bg_elevated: rgb(50, 64, 114),
    bg_hover: rgb(33, 45, 84),
    bg_selected: rgb(48, 74, 154),
    bg_menu: rgb(41, 53, 100),
    border_subtle: rgb(76, 94, 148),
    border_hairline: rgb(49, 62, 104),
    border_active: rgb(124, 140, 255),
    accent: rgb(130, 150, 255),
    accent_soft: rgb(176, 192, 255),
    text_primary: rgb(232, 236, 252),
    text_secondary: rgb(182, 192, 222),
    text_muted: rgb(144, 155, 192),
    text_strong: rgb(255, 255, 255),
    success: rgb(110, 231, 168),
    warning: rgb(251, 191, 100),
    danger: rgb(248, 113, 113),
};

pub const GRAPHITE: Palette = Palette {
    bg_base: rgb(14, 14, 14),
    bg_panel: rgb(35, 35, 35),
    bg_surface: rgb(56, 56, 56),
    bg_elevated: rgb(80, 80, 80),
    bg_hover: rgb(54, 54, 54),
    bg_selected: rgb(34, 94, 90),
    bg_menu: rgb(62, 70, 69),
    border_subtle: rgb(102, 102, 102),
    border_hairline: rgb(68, 68, 68),
    border_active: rgb(90, 200, 185),
    accent: rgb(96, 205, 190),
    accent_soft: rgb(150, 226, 216),
    text_primary: rgb(236, 236, 236),
    text_secondary: rgb(196, 196, 196),
    text_muted: rgb(160, 160, 160),
    text_strong: rgb(255, 255, 255),
    success: rgb(120, 220, 140),
    warning: rgb(240, 190, 90),
    danger: rgb(240, 110, 100),
};

pub const LIGHT: Palette = Palette {
    bg_base: rgb(255, 255, 255),
    bg_panel: rgb(226, 232, 241),
    bg_surface: rgb(250, 252, 254),
    bg_elevated: rgb(202, 217, 238),
    bg_hover: rgb(218, 232, 250),
    bg_selected: rgb(172, 208, 252),
    bg_menu: rgb(196, 216, 243),
    border_subtle: rgb(144, 157, 178),
    border_hairline: rgb(186, 196, 211),
    border_active: rgb(0, 103, 192),
    accent: rgb(0, 103, 192),
    accent_soft: rgb(0, 84, 160),
    text_primary: rgb(24, 28, 36),
    text_secondary: rgb(56, 66, 82),
    text_muted: rgb(80, 90, 106),
    text_strong: rgb(0, 0, 0),
    success: rgb(16, 124, 64),
    warning: rgb(168, 98, 0),
    danger: rgb(196, 43, 28),
};

pub const PAPER: Palette = Palette {
    bg_base: rgb(255, 253, 247),
    bg_panel: rgb(235, 226, 207),
    bg_surface: rgb(252, 248, 239),
    bg_elevated: rgb(221, 205, 172),
    bg_hover: rgb(240, 228, 202),
    bg_selected: rgb(222, 193, 138),
    bg_menu: rgb(228, 209, 170),
    border_subtle: rgb(166, 146, 112),
    border_hairline: rgb(203, 187, 157),
    border_active: rgb(168, 96, 30),
    accent: rgb(170, 94, 28),
    accent_soft: rgb(136, 74, 20),
    text_primary: rgb(42, 35, 28),
    text_secondary: rgb(80, 68, 54),
    text_muted: rgb(98, 84, 68),
    text_strong: rgb(0, 0, 0),
    success: rgb(56, 118, 48),
    warning: rgb(166, 98, 0),
    danger: rgb(178, 48, 38),
};

pub const HIGH_CONTRAST: Palette = Palette {
    bg_base: rgb(0, 0, 0),
    bg_panel: rgb(0, 0, 0),
    bg_surface: rgb(12, 12, 12),
    bg_elevated: rgb(40, 40, 40),
    bg_hover: rgb(32, 32, 32),
    bg_selected: rgb(0, 64, 128),
    bg_menu: rgb(0, 0, 84),
    border_subtle: rgb(200, 200, 200),
    border_hairline: rgb(120, 120, 120),
    border_active: rgb(255, 255, 0),
    accent: rgb(0, 230, 255),
    accent_soft: rgb(255, 255, 0),
    text_primary: rgb(255, 255, 255),
    text_secondary: rgb(235, 235, 235),
    text_muted: rgb(205, 205, 205),
    text_strong: rgb(255, 255, 0),
    success: rgb(60, 255, 60),
    warning: rgb(255, 255, 0),
    danger: rgb(255, 100, 100),
};

/// Windows' own dark mode (File Explorer's greys); the accent comes from Windows.
const WINDOWS_DARK: Palette = Palette {
    bg_base: rgb(14, 14, 14),
    bg_panel: rgb(36, 36, 36),
    bg_surface: rgb(58, 58, 58),
    bg_elevated: rgb(82, 82, 82),
    bg_hover: rgb(54, 54, 54),
    bg_selected: rgb(30, 60, 90),
    bg_menu: rgb(66, 66, 66),
    border_subtle: rgb(104, 104, 104),
    border_hairline: rgb(70, 70, 70),
    border_active: rgb(96, 205, 255),
    accent: rgb(96, 205, 255),
    accent_soft: rgb(153, 235, 255),
    text_primary: rgb(255, 255, 255),
    text_secondary: rgb(208, 208, 208),
    text_muted: rgb(168, 168, 168),
    text_strong: rgb(255, 255, 255),
    success: rgb(108, 203, 95),
    warning: rgb(252, 225, 0),
    danger: rgb(255, 153, 164),
};

const WINDOWS_LIGHT: Palette = Palette {
    bg_base: rgb(255, 255, 255),
    bg_panel: rgb(229, 229, 229),
    bg_surface: rgb(251, 251, 251),
    bg_elevated: rgb(208, 208, 208),
    bg_hover: rgb(222, 222, 222),
    bg_selected: rgb(204, 232, 255),
    bg_menu: rgb(214, 214, 214),
    border_subtle: rgb(150, 150, 150),
    border_hairline: rgb(190, 190, 190),
    border_active: rgb(0, 95, 184),
    accent: rgb(0, 95, 184),
    accent_soft: rgb(0, 74, 152),
    text_primary: rgb(26, 26, 26),
    text_secondary: rgb(62, 62, 62),
    text_muted: rgb(86, 86, 86),
    text_strong: rgb(0, 0, 0),
    success: rgb(15, 123, 15),
    warning: rgb(157, 93, 0),
    danger: rgb(196, 43, 28),
};

/// Which colours are in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Scheme {
    /// Windows' light or dark mode and accent colour, followed while Hanap runs.
    Windows,
    #[default]
    Slate,
    Midnight,
    Graphite,
    Light,
    Paper,
    HighContrast,
    /// The user's own colours (Appearance::custom).
    Custom,
}

impl Scheme {
    pub const ALL: [Scheme; 8] = [
        Scheme::Windows,
        Scheme::Slate,
        Scheme::Midnight,
        Scheme::Graphite,
        Scheme::Light,
        Scheme::Paper,
        Scheme::HighContrast,
        Scheme::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Scheme::Windows => "Follow Windows",
            Scheme::Slate => "Slate (Hanap)",
            Scheme::Midnight => "Midnight",
            Scheme::Graphite => "Graphite",
            Scheme::Light => "Light",
            Scheme::Paper => "Paper",
            Scheme::HighContrast => "High contrast",
            Scheme::Custom => "Custom",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Scheme::Windows => "Windows' light or dark app mode with your Windows accent colour. A change in Windows Settings shows here within a few seconds.",
            Scheme::Slate => "Hanap's own slate blue with a mint accent.",
            Scheme::Midnight => "Deep navy blue.",
            Scheme::Graphite => "Neutral greys with a teal accent.",
            Scheme::Light => "White and light grey with a blue accent.",
            Scheme::Paper => "Warm off-white with an amber accent.",
            Scheme::HighContrast => "Black, white and yellow, for the clearest edges.",
            Scheme::Custom => "Your own colours. Changing any colour below switches to Custom, starting from the colours on screen.",
        }
    }
}

/// Everything the user can change about the look (saved in AppConfig::appearance).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub scheme: Scheme,
    /// Custom colours by role ("#rrggbb"); roles not listed come from Slate.
    pub custom: BTreeMap<String, String>,
    /// Interface font family ("" = Segoe UI).
    pub ui_font: String,
    /// File list font family ("" = the interface font) and size (0 = the interface size).
    pub file_font: String,
    pub file_font_size: f32,
    /// SQL and code font family ("" = Cascadia Mono or Consolas) and size (0 = interface size - 1).
    pub code_font: String,
    pub code_font_size: f32,
    /// The blue glow around the folder pictures.
    pub folder_glow: bool,
    /// A small picture of the program that opens each file, in the corner of its icon.
    pub show_opens_with: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            scheme: Scheme::Slate,
            custom: BTreeMap::new(),
            ui_font: String::new(),
            file_font: String::new(),
            file_font_size: 0.0,
            code_font: String::new(),
            code_font_size: 0.0,
            folder_glow: true,
            show_opens_with: true,
        }
    }
}

/// Font sizes Settings offers: from the smallest still readable to about twice the default.
pub const MIN_FONT_SIZE: f32 = 8.0;
pub const MAX_FONT_SIZE: f32 = 32.0;

impl Appearance {
    pub fn palette(&self) -> Palette {
        match self.scheme {
            Scheme::Windows => windows_palette(),
            Scheme::Slate => SLATE,
            Scheme::Midnight => MIDNIGHT,
            Scheme::Graphite => GRAPHITE,
            Scheme::Light => LIGHT,
            Scheme::Paper => PAPER,
            Scheme::HighContrast => HIGH_CONTRAST,
            Scheme::Custom => Palette::from_map(&self.custom, SLATE),
        }
    }

    /// Starts Custom from the colours on screen, so editing one colour keeps the rest.
    pub fn make_custom(&mut self) {
        if self.scheme != Scheme::Custom {
            self.custom = self.palette().to_map();
            self.scheme = Scheme::Custom;
        }
    }

    pub fn set_custom(&mut self, p: &Palette) {
        self.custom = p.to_map();
    }

    pub fn file_size(&self, ui_size: f32) -> f32 {
        if self.file_font_size > 0.0 {
            self.file_font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
        } else {
            ui_size
        }
    }

    pub fn code_size(&self, ui_size: f32) -> f32 {
        if self.code_font_size > 0.0 {
            self.code_font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
        } else {
            (ui_size - 1.0).max(MIN_FONT_SIZE)
        }
    }

    fn font_key(&self) -> (String, String, String) {
        (self.ui_font.clone(), self.file_font.clone(), self.code_font.clone())
    }
}

static PALETTE: RwLock<Palette> = RwLock::new(SLATE);

pub fn palette() -> Palette {
    PALETTE.read().map(|p| *p).unwrap_or(SLATE)
}

fn set_palette(p: Palette) {
    if let Ok(mut g) = PALETTE.write() {
        *g = p;
    }
}

pub fn bg_base() -> Color32 { palette().bg_base }
pub fn bg_panel() -> Color32 { palette().bg_panel }
pub fn bg_surface() -> Color32 { palette().bg_surface }
pub fn bg_elevated() -> Color32 { palette().bg_elevated }
pub fn bg_hover() -> Color32 { palette().bg_hover }
pub fn bg_selected() -> Color32 { palette().bg_selected }
pub fn bg_menu() -> Color32 { palette().bg_menu }
pub fn border_subtle() -> Color32 { palette().border_subtle }
pub fn border_hairline() -> Color32 { palette().border_hairline }
pub fn border_active() -> Color32 { palette().border_active }
pub fn accent() -> Color32 { palette().accent }
pub fn accent_soft() -> Color32 { palette().accent_soft }
pub fn text_primary() -> Color32 { palette().text_primary }
pub fn text_secondary() -> Color32 { palette().text_secondary }
pub fn text_muted() -> Color32 { palette().text_muted }
pub fn text_strong() -> Color32 { palette().text_strong }
pub fn success() -> Color32 { palette().success }
pub fn warning() -> Color32 { palette().warning }
pub fn danger() -> Color32 { palette().danger }
pub fn is_light() -> bool { palette().is_light() }

pub fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

// Windows colours ------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
struct WinColors {
    light: bool,
    accent: Color32,
    /// AccentPalette shades, lightest first (Windows' own light and dark variants of the accent).
    shades: Option<[Color32; 7]>,
}

#[cfg(windows)]
fn read_reg(path: &str, name: &str) -> Option<Vec<u8>> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_ANY};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (p, n) = (wide(path), wide(name));
    let mut size: u32 = 0;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_ANY, None, None, Some(&mut size)).is_err() || size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_ANY, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)).is_err() {
            return None;
        }
        buf.truncate(size as usize);
        Some(buf)
    }
}

#[cfg(not(windows))]
fn read_reg(_path: &str, _name: &str) -> Option<Vec<u8>> {
    None
}

fn read_windows_colors() -> WinColors {
    let dword = |path: &str, name: &str| {
        read_reg(path, name).filter(|b| b.len() >= 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let light = dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme")
        .map(|v| v != 0)
        .unwrap_or(false);
    // AccentColor is 0xAABBGGRR.
    let accent = dword(r"Software\Microsoft\Windows\DWM", "AccentColor")
        .map(|v| rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8))
        .unwrap_or(rgb(0, 120, 215));
    let shades = read_reg(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentPalette")
        .filter(|b| b.len() >= 28)
        .map(|b| {
            let mut s = [Color32::BLACK; 7];
            for (i, c) in s.iter_mut().enumerate() {
                *c = rgb(b[i * 4], b[i * 4 + 1], b[i * 4 + 2]);
            }
            s
        });
    WinColors { light, accent, shades }
}

static WIN_COLORS: RwLock<Option<WinColors>> = RwLock::new(None);

fn windows_palette() -> Palette {
    let known = WIN_COLORS.read().ok().and_then(|c| *c);
    let wc = known.unwrap_or_else(|| {
        let c = read_windows_colors();
        if let Ok(mut g) = WIN_COLORS.write() {
            *g = Some(c);
        }
        c
    });
    palette_from_windows(wc)
}

/// Reads Windows' colours again; true when they changed since the last read.
pub fn refresh_windows_colors() -> bool {
    let fresh = read_windows_colors();
    let Ok(mut g) = WIN_COLORS.write() else { return false };
    let changed = g.map_or(false, |old| old != fresh);
    *g = Some(fresh);
    changed
}

fn palette_from_windows(wc: WinColors) -> Palette {
    let mut p = if wc.light { WINDOWS_LIGHT } else { WINDOWS_DARK };
    // Windows uses lighter shades of the accent on dark backgrounds and darker ones on light.
    let (accent, soft) = match wc.shades {
        Some(s) if wc.light => (s[4], s[5]),
        Some(s) => (s[1], s[0]),
        None if wc.light => (wc.accent, mix(wc.accent, Color32::BLACK, 0.2)),
        None => (mix(wc.accent, Color32::WHITE, 0.35), mix(wc.accent, Color32::WHITE, 0.6)),
    };
    p.accent = accent;
    p.accent_soft = soft;
    p.border_active = accent;
    p.bg_selected = mix(p.bg_panel, wc.accent, if wc.light { 0.30 } else { 0.48 });
    p.bg_hover = mix(p.bg_panel, wc.accent, if wc.light { 0.12 } else { 0.18 });
    p.bg_menu = mix(p.bg_menu, wc.accent, if wc.light { 0.10 } else { 0.14 });
    p
}

// Fonts ----------------------------------------------------------------------------------------

pub fn semibold_family() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// The file list font (names and columns in every view).
pub fn files_family() -> FontFamily {
    FontFamily::Name("files".into())
}

pub fn semibold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, semibold_family()))
}

fn file_size_id() -> egui::Id {
    egui::Id::new("hanap_file_font_size")
}

/// Size of the file list font in this window (set by apply_appearance). Not to be called
/// inside ui.fonts(..): it needs the context lock.
pub fn file_font_size(ctx: &Context) -> f32 {
    ctx.data_mut(|d| d.get_temp::<f32>(file_size_id())).unwrap_or(15.0)
}

/// The file list font at its size (scale 1.0) or a step smaller or larger.
pub fn file_font(ctx: &Context, scale: f32) -> FontId {
    FontId::new((file_font_size(ctx) * scale).max(MIN_FONT_SIZE - 1.0), files_family())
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

/// One installed font face: the file and its index inside a .ttc collection.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceFile {
    pub path: PathBuf,
    pub index: u32,
}

/// An installed font family with its regular face and, when installed, a bold one.
#[derive(Debug, Clone)]
pub struct InstalledFont {
    pub family: String,
    pub regular: FaceFile,
    pub bold: Option<FaceFile>,
}

const STYLE_WORDS: [&str; 22] = [
    "regular", "bold", "italic", "oblique", "light", "semibold", "semilight", "demibold", "black",
    "thin", "medium", "extralight", "extrabold", "ultralight", "ultrabold", "heavy", "condensed",
    "semicondensed", "narrow", "book", "demi", "extra",
];

/// Splits "Segoe UI Semibold Italic" into ("Segoe UI", ["semibold", "italic"]).
fn split_style(face: &str) -> (String, Vec<String>) {
    let mut words: Vec<&str> = face.split_whitespace().collect();
    let mut style = Vec::new();
    while words.len() > 1 {
        let last = words[words.len() - 1].to_ascii_lowercase();
        if STYLE_WORDS.contains(&last.as_str()) {
            style.insert(0, last);
            words.pop();
        } else {
            break;
        }
    }
    (words.join(" "), style)
}

/// Turns the registry's font list ("Arial Bold (TrueType)" = "arialbd.ttf") into families.
fn families_from_registry(entries: &[(String, String)], fonts_dir: &std::path::Path) -> Vec<InstalledFont> {
    struct Faces {
        regular: Option<FaceFile>,
        bold: Option<(u8, FaceFile)>,
        any: Option<FaceFile>,
    }
    let mut map: BTreeMap<String, (String, Faces)> = BTreeMap::new();
    for (name, file) in entries {
        let lower = file.to_ascii_lowercase();
        if !(lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc")) {
            continue; // bitmap .fon fonts cannot be drawn
        }
        let path = if std::path::Path::new(file).is_absolute() {
            PathBuf::from(file)
        } else {
            fonts_dir.join(file)
        };
        let clean = name
            .trim()
            .trim_end_matches("(TrueType)")
            .trim_end_matches("(OpenType)")
            .trim();
        for (index, face) in clean.split(" & ").enumerate() {
            let (family, style) = split_style(face.trim());
            if family.is_empty() || family.starts_with('@') {
                continue;
            }
            let ff = FaceFile { path: path.clone(), index: index as u32 };
            let entry = map
                .entry(family.to_lowercase())
                .or_insert_with(|| (family.clone(), Faces { regular: None, bold: None, any: None }));
            let faces = &mut entry.1;
            if faces.any.is_none() {
                faces.any = Some(ff.clone());
            }
            if style.iter().any(|s| s == "italic" || s == "oblique") {
                continue;
            }
            let words: Vec<&str> = style.iter().map(|s| s.as_str()).collect();
            let rank = match words.as_slice() {
                [] | ["regular"] => 0,
                ["semibold"] | ["demibold"] => 1,
                ["bold"] => 2,
                _ => 9,
            };
            if rank == 0 {
                faces.regular = Some(ff);
            } else if rank < 9 && faces.bold.as_ref().map_or(true, |(r, _)| rank < *r) {
                faces.bold = Some((rank, ff));
            }
        }
    }
    map.into_values()
        .filter_map(|(family, f)| {
            let regular = f.regular.or(f.any)?;
            Some(InstalledFont { family, regular, bold: f.bold.map(|(_, b)| b) })
        })
        .collect()
}

#[cfg(windows)]
fn registry_font_entries() -> Vec<(String, String)> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    };
    let path: Vec<u16> = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut out = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut key = HKEY::default();
        unsafe {
            if RegOpenKeyExW(root, PCWSTR(path.as_ptr()), 0, KEY_READ, &mut key) != ERROR_SUCCESS {
                continue;
            }
            let mut i = 0u32;
            loop {
                let mut name = vec![0u16; 1024];
                let mut name_len = name.len() as u32;
                let mut data = vec![0u8; 4096];
                let mut data_len = data.len() as u32;
                let r = RegEnumValueW(
                    key,
                    i,
                    PWSTR(name.as_mut_ptr()),
                    &mut name_len,
                    None,
                    None,
                    Some(data.as_mut_ptr()),
                    Some(&mut data_len),
                );
                i += 1;
                if r == windows::Win32::Foundation::ERROR_MORE_DATA {
                    continue; // one unusually long entry: skip it, keep listing
                }
                if r != ERROR_SUCCESS {
                    break;
                }
                let n = String::from_utf16_lossy(&name[..name_len as usize]);
                let wide: Vec<u16> = data[..data_len as usize]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&c| c != 0)
                    .collect();
                out.push((n, String::from_utf16_lossy(&wide)));
            }
            let _ = RegCloseKey(key);
        }
    }
    out
}

#[cfg(not(windows))]
fn registry_font_entries() -> Vec<(String, String)> {
    Vec::new()
}

/// Installed font families, read once.
pub fn installed_fonts() -> &'static [InstalledFont] {
    static LIST: OnceLock<Vec<InstalledFont>> = OnceLock::new();
    LIST.get_or_init(|| families_from_registry(&registry_font_entries(), &windows_fonts_dir()))
}

pub fn find_font(family: &str) -> Option<&'static InstalledFont> {
    if family.trim().is_empty() {
        return None;
    }
    installed_fonts().iter().find(|f| f.family.eq_ignore_ascii_case(family.trim()))
}

/// Reads a face and checks it can be drawn (egui stops the program on a font it cannot read).
fn load_face(face: &FaceFile) -> Option<FontData> {
    let bytes = std::fs::read(&face.path).ok()?;
    ab_glyph::FontRef::try_from_slice_and_index(&bytes, face.index).ok()?;
    let mut fd = FontData::from_owned(bytes);
    fd.index = face.index;
    Some(fd)
}

/// True when the family is installed and can be drawn.
/// Checked once per family (Settings asks every frame).
pub fn font_loads(family: &str) -> bool {
    static SEEN: OnceLock<std::sync::Mutex<std::collections::HashMap<String, bool>>> = OnceLock::new();
    let key = family.trim().to_lowercase();
    let map = SEEN.get_or_init(Default::default);
    if let Some(v) = map.lock().ok().and_then(|m| m.get(&key).copied()) {
        return v;
    }
    let ok = find_font(family).map_or(false, |f| {
        std::fs::read(&f.regular.path)
            .ok()
            .map_or(false, |b| ab_glyph::FontRef::try_from_slice_and_index(&b, f.regular.index).is_ok())
    });
    if let Ok(mut m) = map.lock() {
        m.insert(key, ok);
    }
    ok
}

/// Loads the chosen fonts into egui. A font that is missing or unreadable falls back to the
/// default, and the defaults stay behind each choice for characters it lacks.
pub fn configure_fonts(ctx: &Context, appearance: &Appearance) {
    let mut fonts = FontDefinitions::default();
    let fonts_dir = windows_fonts_dir();

    let mut has_proportional = false;
    if let Some(bytes) = load_first_font(&fonts_dir, &["segoeui.ttf", "calibri.ttf"]) {
        fonts.font_data.insert("segoe_ui".to_owned(), FontData::from_owned(bytes));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe_ui".to_owned());
        has_proportional = true;
    }

    let mut has_semibold = false;
    if let Some(bytes) = load_first_font(&fonts_dir, &["seguisb.ttf", "segoeuib.ttf"]) {
        fonts.font_data.insert("segoe_ui_semibold".to_owned(), FontData::from_owned(bytes));
        has_semibold = true;
    }

    if let Some(bytes) = load_first_font(&fonts_dir, &["CascadiaMono.ttf", "consola.ttf"]) {
        fonts.font_data.insert("mono_ui".to_owned(), FontData::from_owned(bytes));
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "mono_ui".to_owned());
    }

    let mut symbol_names: Vec<String> = Vec::new();
    if let Some(bytes) = load_first_font(&fonts_dir, &["seguisym.ttf"]) {
        fonts.font_data.insert("segoe_symbol".to_owned(), FontData::from_owned(bytes));
        symbol_names.push("segoe_symbol".to_owned());
    }
    if let Some(bytes) = load_first_font(&fonts_dir, &["seguiemj.ttf"]) {
        fonts.font_data.insert("segoe_emoji".to_owned(), FontData::from_owned(bytes));
        symbol_names.push("segoe_emoji".to_owned());
    }

    // Symbol & emoji fallbacks right after the primary font in each family.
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
        let has_mono = fonts.font_data.contains_key("mono_ui");
        if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
            insert_after_primary(mono, has_mono);
        }
    }

    // The chosen interface font goes in front of the defaults.
    let ui_choice = find_font(&appearance.ui_font);
    let mut ui_loaded = false;
    let mut ui_bold_loaded = false;
    if let Some(f) = ui_choice {
        if let Some(fd) = load_face(&f.regular) {
            fonts.font_data.insert("user_ui".to_owned(), fd);
            fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "user_ui".to_owned());
            ui_loaded = true;
            if let Some(fd) = f.bold.as_ref().and_then(load_face) {
                fonts.font_data.insert("user_ui_bold".to_owned(), fd);
                ui_bold_loaded = true;
            }
        }
    }

    // Headings: the chosen font's bold (or the chosen font itself), else Segoe UI Semibold.
    let prop_list: Vec<String> = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut semibold_list = Vec::new();
    if ui_bold_loaded {
        semibold_list.push("user_ui_bold".to_owned());
    } else if !ui_loaded && has_semibold {
        semibold_list.push("segoe_ui_semibold".to_owned());
    }
    for name in &prop_list {
        if !semibold_list.contains(name) {
            semibold_list.push(name.clone());
        }
    }
    fonts.families.insert(semibold_family(), semibold_list);

    // File list: its own font, else the interface font.
    let mut files_list = prop_list.clone();
    if let Some(fd) = find_font(&appearance.file_font).and_then(|f| load_face(&f.regular)) {
        fonts.font_data.insert("user_files".to_owned(), fd);
        files_list.insert(0, "user_files".to_owned());
    }
    fonts.families.insert(files_family(), files_list);

    if let Some(fd) = find_font(&appearance.code_font).and_then(|f| load_face(&f.regular)) {
        fonts.font_data.insert("user_code".to_owned(), fd);
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "user_code".to_owned());
    }

    ctx.set_fonts(fonts);
}

// Applying -------------------------------------------------------------------------------------

/// The fonts last loaded into each egui context, so only a real change reloads them.
fn fonts_applied_id() -> egui::Id {
    egui::Id::new("hanap_fonts_applied")
}

/// Applies colours, fonts and sizes. Cheap when only colours or sizes changed.
pub fn apply_appearance(ctx: &Context, appearance: &Appearance, ui_font_size: f32) {
    let p = appearance.palette();
    set_palette(p);
    crate::art::set_folder_glow(appearance.folder_glow);
    crate::art::set_light_background(p.is_light());
    let key = appearance.font_key();
    let loaded = ctx.data(|d| d.get_temp::<(String, String, String)>(fonts_applied_id()));
    if loaded.as_ref() != Some(&key) {
        configure_fonts(ctx, appearance);
        ctx.data_mut(|d| d.insert_temp(fonts_applied_id(), key));
    }
    let base = ui_font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
    ctx.data_mut(|d| d.insert_temp(file_size_id(), appearance.file_size(base)));
    apply_theme(ctx, base, appearance.code_size(base));
}

fn apply_theme(ctx: &Context, base: f32, code_size: f32) {
    let p = palette();

    let mut style = (*ctx.style()).clone();
    style.text_styles.insert(
        TextStyle::Small,
        FontId::proportional((base - 2.0).max(MIN_FONT_SIZE).min(base)),
    );
    style.text_styles.insert(TextStyle::Body, FontId::proportional(base));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::proportional((base - 0.5).max(MIN_FONT_SIZE).min(base)),
    );
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(code_size));
    style.text_styles.insert(TextStyle::Heading, FontId::new(base + 5.0, semibold_family()));

    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.menu_margin = Margin::same(6.0);
    style.spacing.window_margin = Margin::same(12.0);
    style.spacing.interact_size.y = (base + 12.0).max(26.0);

    let mut visuals = if p.is_light() { egui::Visuals::light() } else { egui::Visuals::dark() };
    visuals.override_text_color = Some(p.text_primary);
    visuals.panel_fill = p.bg_panel;
    visuals.window_fill = p.bg_menu;
    visuals.extreme_bg_color = p.bg_base;
    visuals.faint_bg_color = p.bg_surface;
    visuals.code_bg_color = p.bg_surface;
    visuals.hyperlink_color = p.accent_soft;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.danger;
    visuals.text_cursor.stroke = Stroke::new(2.0_f32, p.accent);
    visuals.window_rounding = Rounding::ZERO;
    visuals.menu_rounding = Rounding::ZERO;
    // No vertical guide line beside the contents of folded sections and nested lists.
    visuals.indent_has_left_vline = false;
    visuals.window_stroke = Stroke::new(1.0_f32, p.menu_edge());
    // A clear shadow lifts menus and dialogs off what is behind them.
    let shadow = |blur: f32| egui::Shadow {
        offset: Vec2::new(0.0, 4.0),
        blur,
        spread: 1.0,
        color: Color32::from_black_alpha(if p.is_light() { 70 } else { 170 }),
    };
    visuals.popup_shadow = shadow(12.0);
    visuals.window_shadow = shadow(20.0);
    visuals.selection.bg_fill = p.bg_selected;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);

    let rounding = Rounding::ZERO;
    let w = &mut visuals.widgets;
    for (state, bg, stroke, fg) in [
        (&mut w.noninteractive, p.bg_panel, p.border_subtle, p.text_secondary),
        (&mut w.inactive, p.bg_surface, p.border_subtle, p.text_primary),
        (&mut w.hovered, p.bg_elevated, p.border_active, p.text_strong),
        (&mut w.active, p.bg_selected, p.accent, p.text_strong),
        (&mut w.open, p.bg_elevated, p.border_active, p.text_strong),
    ] {
        state.bg_fill = bg;
        state.weak_bg_fill = bg;
        state.bg_stroke = Stroke::new(1.0_f32, stroke);
        state.fg_stroke = Stroke::new(1.0_f32, fg);
        state.rounding = rounding;
        state.expansion = 0.0;
    }

    style.visuals = visuals;
    // [Claude] 1.0.18: a widget answers only where it is drawn. egui's default (5) let a button
    // light up and take the click while the pointer was up to 5 points outside it.
    style.interaction.interact_radius = 0.0;
    // Into both of egui's styles, so a Windows light/dark switch while Hanap runs keeps this look.
    ctx.all_styles_mut(|s| *s = style.clone());
}

/// Called first in every menu: the row under the pointer and the dividing lines in colours that
/// show on the menu's own background.
pub fn menu_look(ui: &mut egui::Ui) {
    let p = palette();
    let w = &mut ui.visuals_mut().widgets;
    let row = mix(p.bg_menu, p.text_primary, 0.18);
    for state in [&mut w.hovered, &mut w.active, &mut w.open] {
        state.bg_fill = row;
        state.weak_bg_fill = row;
    }
    w.noninteractive.bg_stroke.color = mix(p.bg_menu, p.text_primary, 0.28);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_fonts_group_into_families() {
        let dir = std::path::Path::new(r"C:\Windows\Fonts");
        let e = |n: &str, f: &str| (n.to_string(), f.to_string());
        let list = families_from_registry(
            &[
                e("Arial (TrueType)", "arial.ttf"),
                e("Arial Bold (TrueType)", "arialbd.ttf"),
                e("Arial Bold Italic (TrueType)", "arialbi.ttf"),
                e("Segoe UI Semibold (TrueType)", "seguisb.ttf"),
                e("Segoe UI Bold (TrueType)", "segoeuib.ttf"),
                e("Segoe UI (TrueType)", "segoeui.ttf"),
                e("Cambria & Cambria Math (TrueType)", "cambria.ttc"),
                e("Modern (All res)", "modern.fon"),
                e("Only Light (OpenType)", r"C:\Users\x\fonts\onlylight.otf"),
            ],
            dir,
        );
        let names: Vec<&str> = list.iter().map(|f| f.family.as_str()).collect();
        assert_eq!(names, ["Arial", "Cambria", "Cambria Math", "Only", "Segoe UI"]);
        let arial = &list[0];
        assert_eq!(arial.regular.path, dir.join("arial.ttf"));
        assert_eq!(arial.bold.as_ref().unwrap().path, dir.join("arialbd.ttf"));
        let segoe = &list[4];
        assert_eq!(segoe.bold.as_ref().unwrap().path, dir.join("seguisb.ttf"), "semibold beats bold");
        assert_eq!(list[2].regular.index, 1, "second face of the collection");
        assert_eq!(list[3].regular.path, std::path::PathBuf::from(r"C:\Users\x\fonts\onlylight.otf"));
    }

    #[test]
    fn installed_fonts_load() {
        // This PC's real font list: Arial and Segoe UI ship with every Windows 10.
        let fonts = installed_fonts();
        assert!(fonts.len() > 20, "found only {} families", fonts.len());
        assert!(font_loads("Arial") && font_loads("segoe ui"));
        assert!(!font_loads("No Such Font Anywhere"));
        let ctx = Context::default();
        let mut a = Appearance::default();
        a.ui_font = "Georgia".into();
        a.file_font = "Consolas".into();
        a.code_font = "Courier New".into();
        a.file_font_size = 20.0;
        apply_appearance(&ctx, &a, 14.0);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label(RichText::new("file").font(file_font(ctx, 1.0)));
                ui.heading("heading");
                ui.monospace("code");
            });
        });
        assert_eq!(file_font_size(&ctx), 20.0);
        assert_eq!(ctx.style().text_styles[&TextStyle::Body].size, 14.0);
        assert_eq!(ctx.style().text_styles[&TextStyle::Monospace].size, 13.0);
    }

    #[test]
    fn custom_colours_round_trip_and_fill_gaps() {
        let mut a = Appearance::default();
        a.scheme = Scheme::Light;
        a.make_custom();
        assert_eq!(a.scheme, Scheme::Custom);
        assert_eq!(a.palette(), LIGHT, "Custom starts from the colours on screen");
        a.custom.remove("accent");
        a.custom.insert("danger".into(), "#010203".into());
        let p = a.palette();
        assert_eq!(p.accent, SLATE.accent, "a missing role comes from Slate");
        assert_eq!(p.danger, rgb(1, 2, 3));
        // Colours of an older version bring no menu colour; it must suit them, not Slate.
        a.custom.remove("bg_menu");
        assert!(luma(a.palette().bg_menu) > 0.5, "a light scheme gets a light menu");
        assert_eq!(from_hex("zz"), None);
        let json = serde_json::to_string(&a).unwrap();
        let back: Appearance = serde_json::from_str(&json).unwrap();
        assert_eq!(back, a);
        // Older configs have no appearance fields at all.
        let old: Appearance = serde_json::from_str("{}").unwrap();
        assert_eq!(old, Appearance::default());
    }

    #[test]
    fn windows_palette_follows_mode_and_accent() {
        let red = rgb(200, 30, 30);
        let dark = palette_from_windows(WinColors { light: false, accent: red, shades: None });
        let light = palette_from_windows(WinColors { light: true, accent: red, shades: None });
        assert!(!dark.is_light() && light.is_light());
        assert!(dark.accent.r() > 200 && light.accent == red);
        // Every scheme keeps text readable on its panels and its selection.
        for p in [SLATE, MIDNIGHT, GRAPHITE, LIGHT, PAPER, HIGH_CONTRAST, dark, light] {
            for bg in [p.bg_panel, p.bg_base, p.bg_surface, p.bg_selected, p.bg_hover, p.bg_menu] {
                assert!((luma(p.text_primary) - luma(bg)).abs() > 0.5, "{:?}", p);
            }
            for bg in [p.bg_panel, p.bg_menu] {
                assert!((luma(p.text_muted) - luma(bg)).abs() > 0.3, "{:?}", p);
            }
            // The areas can be told apart: file area, panels, buttons, menus and borders.
            let far = |a: Color32, b: Color32| {
                let d = |x: u8, y: u8| (x as i32 - y as i32).abs();
                d(a.r(), b.r()) + d(a.g(), b.g()) + d(a.b(), b.b())
            };
            if p == HIGH_CONTRAST {
                // Black everywhere, told apart by its white borders.
                assert!(far(p.border_subtle, p.bg_panel) > 500);
                continue;
            }
            for (a, b, least) in [
                (p.bg_base, p.bg_panel, 50),
                (p.bg_panel, p.bg_surface, 50),
                (p.bg_surface, p.bg_elevated, 60),
                (p.bg_panel, p.bg_menu, 35),
                (p.bg_base, p.bg_menu, 90),
                (p.bg_panel, p.border_subtle, 150),
                (p.menu_edge(), p.bg_menu, 100),
            ] {
                assert!(far(a, b) >= least, "{a:?} and {b:?} blend together ({}): {p:?}", far(a, b));
            }
        }
    }

    #[test]
    fn every_role_has_a_slot() {
        let mut p = SLATE;
        for (k, _) in ROLES {
            assert!(p.get_mut(k).is_some(), "{k}");
        }
    }
}

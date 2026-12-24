//! [Claude] 1.0.23: the Windows right-click items (Count frames, MediaInfo, ShareX, VLC, Git and
//! whatever else is installed on this PC) shown directly in Hanap's own menus, in a second column.
//! shell_menu.rs reads them from Windows each time a menu opens, so nothing is listed by hand.

use super::*;
use crate::shell_menu::{Have, Items, MenuItem, ShellMenu, Target};

fn handle_id() -> egui::Id {
    egui::Id::new("hanap_shell_menu")
}

/// Lets every menu drawn on this context reach the menu thread.
pub(super) fn share_shell_menu(ctx: &Context, menu: &ShellMenu) {
    ctx.data_mut(|d| d.insert_temp(handle_id(), menu.clone()));
}

/// Draws a right-click menu: Hanap's own items on the left, the Windows ones beside them. The
/// second column has its full size from the start, so nothing moves under the pointer when the
/// items arrive.
pub(super) fn with_windows_items(
    ui: &mut egui::Ui,
    target: Target,
    have: Have,
    own: impl FnOnce(&mut egui::Ui),
) {
    let Some(menu) = ui.ctx().data(|d| d.get_temp::<ShellMenu>(handle_id())) else {
        own(ui);
        return;
    };
    let size = egui::TextStyle::Button.resolve(ui.style()).size;
    let column = egui::Layout::top_down_justified(egui::Align::LEFT);
    // A small window scrolls the menu instead of cutting it off.
    let tallest = ui.ctx().screen_rect().height() - size * 3.0;
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
        let left = ui
            .allocate_ui_with_layout(Vec2::new(size * 18.0, tallest), column, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("own_items")
                    .max_height(tallest)
                    .auto_shrink([false, true])
                    .show(ui, own);
            })
            .response
            .rect;
        let gap = ui.spacing().item_spacing.x.max(4.0);
        ui.add_space(gap);
        let height = left.height().max(size * 18.0).min(tallest);
        let right = ui
            .allocate_ui_with_layout(Vec2::new(size * 19.0, height), column, |ui| {
                ui.set_min_height(height);
                windows_column(ui, &menu, &target, have, height);
            })
            .response
            .rect;
        let x = left.right() + gap;
        let bottom = left.bottom().max(right.bottom());
        ui.painter().vline(
            x,
            left.top()..=bottom,
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
    });
}

fn windows_column(ui: &mut egui::Ui, menu: &ShellMenu, target: &Target, have: Have, height: f32) {
    let (shift, pass) = (ui.input(|i| i.modifiers.shift), ui.ctx().cumulative_pass_nr());
    let (list, items) = menu.items(target, have, shift, pass);
    let top = ui.cursor().top();
    ui.label(RichText::new("Windows and your programs").small().color(theme::text_muted()));
    match items {
        Items::Loading => {
            ui.label(RichText::new("Loading…").color(theme::text_muted()));
        }
        Items::Failed(e) => {
            ui.label(RichText::new(e).small().color(theme::text_muted()));
        }
        Items::Ready(items) if items.is_empty() => {
            ui.label(RichText::new("Nothing added here").color(theme::text_muted()));
        }
        Items::Ready(items) => {
            let room = (height - (ui.cursor().top() - top)).max(60.0);
            egui::ScrollArea::vertical()
                .id_salt("windows_items")
                .max_height(room)
                .show(ui, |ui| draw_items(ui, menu, list, &items));
        }
    }
}

fn draw_items(ui: &mut egui::Ui, menu: &ShellMenu, list: u64, items: &[MenuItem]) {
    for item in items {
        if item.separator {
            ui.separator();
            continue;
        }
        let side = egui::TextStyle::Button.resolve(ui.style()).size + 2.0;
        let icon = match &item.icon {
            Some(t) => egui::Image::new(egui::load::SizedTexture::new(t.id(), Vec2::splat(side))),
            // Keeps names in line under each other.
            None => egui::Image::new(egui::load::SizedTexture::new(egui::TextureId::default(), Vec2::splat(side)))
                .tint(Color32::TRANSPARENT),
        }
        .fit_to_exact_size(Vec2::splat(side));
        if !item.children.is_empty() {
            // egui draws no icon on a submenu, so its name is moved in line with spaces.
            let font = egui::TextStyle::Button.resolve(ui.style());
            let space = ui.fonts(|f| f.glyph_width(&font, ' ')).max(1.0);
            let pad = ((side + ui.spacing().icon_spacing) / space).round() as usize;
            ui.menu_button(format!("{}{}", " ".repeat(pad), item.text), |ui| {
                theme::menu_look(ui);
                egui::ScrollArea::vertical()
                    .max_height(ui.ctx().screen_rect().height() * 0.7)
                    .show(ui, |ui| draw_items(ui, menu, list, &item.children));
            });
            continue;
        }
        let text = if item.checked { format!("✔ {}", item.text) } else { item.text.clone() };
        if ui.add_enabled(item.enabled, egui::Button::image_and_text(icon, text)).clicked() {
            if let Err(e) = menu.run(list, item.id) {
                menu.report(e);
            }
            ui.close_menu();
        }
    }
}

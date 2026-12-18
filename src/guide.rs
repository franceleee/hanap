//! In-app Guide: search, contents by section, one topic at a time.

use egui::{RichText, Ui};

use crate::guide_text::{Entry, ENTRIES};
use crate::theme;

fn matches(e: &Entry, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let hay = format!("{} {} {} {} {}", e.title, e.section, e.short, e.long, e.aka.join(" ")).to_lowercase();
    q.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}

pub fn show(ui: &mut Ui) {
    let qid = egui::Id::new("guide_query");
    let kid = egui::Id::new("guide_key");
    let mut q: String = ui.data_mut(|d| d.get_temp(qid)).unwrap_or_default();
    let mut key: String = ui.data_mut(|d| d.get_temp(kid)).unwrap_or_else(|| "start".to_string());

    ui.horizontal(|ui| {
        ui.label(theme::semibold("Guide", 20.0).color(theme::accent()));
        ui.add_space(12.0);
        let r = ui.add(
            egui::TextEdit::singleline(&mut q)
                .hint_text("Search the guide (e.g. go back a folder)")
                .desired_width(360.0),
        );
        crate::ui_icons::text_menu(&r, &mut q);
        ui.label(RichText::new(format!("Hanap {} (build {})", env!("CARGO_PKG_VERSION"), env!("HANAP_BUILD"))).small().color(theme::text_muted()));
    });
    ui.separator();

    let hits: Vec<&Entry> = ENTRIES.iter().filter(|e| matches(e, &q)).collect();
    if !hits.iter().any(|e| e.key == key) {
        if let Some(f) = hits.first() {
            key = f.key.to_string();
        }
    }

    egui::SidePanel::left("guide_contents")
        .resizable(true)
        .default_width(260.0)
        .show_inside(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let mut last = "";
                for e in &hits {
                    if e.section != last {
                        ui.add_space(6.0);
                        ui.label(RichText::new(e.section).strong().color(theme::accent_soft()));
                        last = e.section;
                    }
                    if ui.selectable_label(e.key == key, e.title).clicked() {
                        key = e.key.to_string();
                    }
                }
                if hits.is_empty() {
                    ui.label(RichText::new("Nothing matches. Try other words.").color(theme::text_muted()));
                }
            });
        });

    egui::CentralPanel::default().show_inside(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if let Some(e) = ENTRIES.iter().find(|e| e.key == key) {
                ui.label(RichText::new(e.section).small().color(theme::text_muted()));
                ui.label(theme::semibold(e.title, 22.0));
                ui.add_space(6.0);
                ui.label(RichText::new(e.short).size(16.0));
                ui.add_space(8.0);
                ui.label(e.long);
                if !e.aka.is_empty() {
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!("Also searched as: {}", e.aka.join(", ")))
                            .small()
                            .color(theme::text_muted()),
                    );
                }
                ui.add_space(14.0);
                ui.label(RichText::new("More in this section").strong());
                for o in ENTRIES.iter().filter(|o| o.section == e.section && o.key != e.key) {
                    if ui.link(o.title).clicked() {
                        key = o.key.to_string();
                    }
                }
            }
        });
    });

    ui.data_mut(|d| {
        d.insert_temp(qid, q);
        d.insert_temp(kid, key);
    });
}

/// The whole guide as Markdown (also written to GUIDE.md by the test below).
pub fn markdown() -> String {
    let mut s = format!("# Hanap {} Guide\n\n", env!("CARGO_PKG_VERSION"));
    s.push_str("Open it inside Hanap with F1 or the Guide tab. This file is generated from src/guide_text.rs.\n");
    let mut last = "";
    for e in ENTRIES {
        if e.section != last {
            s.push_str(&format!("\n## {}\n", e.section));
            last = e.section;
        }
        s.push_str(&format!("\n### {}\n\n{}\n\n{}\n", e.title, e.short, e.long));
        if !e.aka.is_empty() {
            s.push_str(&format!("\n*Also searched as: {}*\n", e.aka.join(", ")));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn keys_unique() {
        let mut k: Vec<&str> = super::ENTRIES.iter().map(|e| e.key).collect();
        k.sort();
        let n = k.len();
        k.dedup();
        assert_eq!(n, k.len());
    }

    #[test]
    fn write_guide_markdown() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("GUIDE.md");
        std::fs::write(path, super::markdown()).unwrap();
    }
}

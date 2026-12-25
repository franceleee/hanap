//! [Claude] 1.0.7: Sorting, grouping and column helpers. Moved out of app.rs unchanged.

use super::*;

pub(super) fn sort_records(records: &mut [FileRecord], query: &SearchQuery) {
    let (field, order) = (query.sort_field, query.sort_order);
    records.sort_by(|a, b| {
        if query.folders_first && a.is_dir != b.is_dir {
            return b.is_dir.cmp(&a.is_dir);
        }

        let cmp = match field {
            ColumnId::Name => natural_cmp(&a.name, &b.name),
            ColumnId::Drive => a
                .drive
                .cmp(&b.drive)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Category => friendly_type_label(a)
                .cmp(&friendly_type_label(b))
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Extension => a
                .ext
                .cmp(&b.ext)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Size => a
                .size_bytes
                .cmp(&b.size_bytes)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Duration => compare_opt_f64(a.duration_sec, b.duration_sec, order)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Resolution => compare_opt_i64(
                a.width.zip(a.height).map(|(w, h)| w * h),
                b.width.zip(b.height).map(|(w, h)| w * h),
                order,
            ),
            ColumnId::FrameWidth => compare_opt_i64(a.width, b.width, order),
            ColumnId::FrameHeight => compare_opt_i64(a.height, b.height, order),
            ColumnId::Codec => match (&a.codec, &b.codec) {
                (Some(x), Some(y)) => x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase()),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
            ColumnId::Fps => compare_opt_f64(a.fps, b.fps, order),
            ColumnId::Bitrate => compare_opt_i64(a.bitrate_kbps, b.bitrate_kbps, order),
            ColumnId::Modified => a
                .modified_ts
                .cmp(&b.modified_ts)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::Created => a
                .created_ts
                .cmp(&b.created_ts)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::FolderPath => natural_cmp(&a.parent_dir, &b.parent_dir)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            ColumnId::FullPath => natural_cmp(&a.path, &b.path),
        };

        match order {
            SortOrder::Asc => cmp,
            SortOrder::Desc => cmp.reverse(),
        }
    });
}

pub(super) fn compare_opt_f64(a: Option<f64>, b: Option<f64>, order: SortOrder) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (Some(_), None) => match order {
            SortOrder::Asc => Ordering::Less,
            SortOrder::Desc => Ordering::Greater,
        },
        (None, Some(_)) => match order {
            SortOrder::Asc => Ordering::Greater,
            SortOrder::Desc => Ordering::Less,
        },
        (None, None) => Ordering::Equal,
    }
}

pub(super) fn compare_opt_i64(a: Option<i64>, b: Option<i64>, order: SortOrder) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => match order {
            SortOrder::Asc => Ordering::Less,
            SortOrder::Desc => Ordering::Greater,
        },
        (None, Some(_)) => match order {
            SortOrder::Asc => Ordering::Greater,
            SortOrder::Desc => Ordering::Less,
        },
        (None, None) => Ordering::Equal,
    }
}

pub(super) fn display_name_for(rec: &FileRecord, show_ext: bool) -> String {
    if rec.is_dir || show_ext || rec.ext.is_empty() {
        rec.name.clone()
    } else {
        Path::new(&rec.name)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| rec.name.clone())
    }
}

pub(super) fn column_resizer(
    ui: &mut egui::Ui,
    width: &mut f32,
    min_w: f32,
    max_w: f32,
    height: f32,
) -> (bool, bool) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(8.0, height), egui::Sense::click_and_drag());
    let resp = resp.on_hover_text("Drag to resize column • Double-click to auto-fit");
    let hovered = resp.hovered() || resp.dragged();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let color = if hovered {
        theme::accent()
    } else {
        theme::border_subtle()
    };
    ui.painter().line_segment(
        [
            egui::pos2(rect.center().x, rect.top() + 4.0),
            egui::pos2(rect.center().x, rect.bottom() - 4.0),
        ],
        egui::Stroke::new(if hovered { 2.0_f32 } else { 1.0_f32 }, color),
    );
    if resp.dragged() {
        *width = (*width + resp.drag_delta().x).clamp(min_w, max_w);
    }
    (resp.drag_stopped(), resp.double_clicked())
}

pub(super) fn autofit_column_width(ui: &egui::Ui, col_id: ColumnId, results: &[FileRecord]) -> f32 {
    let mut max_w = egui::WidgetText::from(RichText::new(col_id.label()).strong())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x
        + 28.0;
    for rec in results.iter().take(400) {
        let text = if col_id == ColumnId::Name {
            format!("{} {}", category_icon(&rec.category), &rec.name)
        } else {
            format_column_cell(rec, col_id, 512)
        };
        let w = egui::WidgetText::from(text)
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            )
            .size()
            .x
            + 20.0;
        if w > max_w {
            max_w = w;
        }
    }
    max_w.clamp(col_id.min_width(), col_id.max_width())
}

pub(super) fn paint_aligned_cell_dimmed(
    ui: &mut egui::Ui,
    size: Vec2,
    text: impl Into<egui::WidgetText>,
    base_fill: Option<Color32>,
    hover_fill: Option<Color32>,
    dimmed: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    if ui.is_rect_visible(rect) {
        if let Some(fill) = base_fill {
            ui.painter().rect_filled(rect, 0.0, fill);
        } else if resp.hovered() {
            if let Some(fill) = hover_fill {
                ui.painter().rect_filled(rect, 0.0, fill);
            }
        }
        let text_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 6.0, rect.top()),
            egui::pos2((rect.right() - 4.0).max(rect.left() + 6.0), rect.bottom()),
        );
        let widget_text: egui::WidgetText = text.into();
        let galley = widget_text.into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            text_rect.width().max(1.0),
            egui::TextStyle::Body,
        );
        let pos = egui::pos2(text_rect.left(), rect.center().y - galley.size().y * 0.5);
        let color = if dimmed {
            theme::text_muted()
        } else {
            ui.visuals().text_color()
        };
        ui.painter()
            .with_clip_rect(text_rect.intersect(ui.clip_rect()))
            .galley(pos, galley, color);
    }
    resp
}

pub(super) fn details_header_cell(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    title: &str,
    is_sorted: bool,
    font_size: f32,
) -> egui::Response {
    let color = if is_sorted {
        theme::accent_soft()
    } else {
        theme::text_secondary()
    };
    paint_aligned_cell_dimmed(
        ui,
        Vec2::new(width, height),
        theme::semibold(title, font_size).color(color),
        None,
        Some(theme::bg_elevated()),
        false,
    )
}

pub(super) fn format_column_cell(rec: &FileRecord, id: ColumnId, max_chars: usize) -> String {
    match id {
        ColumnId::Name => truncate_str(&rec.name, max_chars),
        ColumnId::Drive => rec.drive.clone(),
        ColumnId::Category => friendly_type_label(rec),
        ColumnId::Extension => {
            if rec.ext.is_empty() {
                "—".to_string()
            } else {
                format!(".{}", rec.ext)
            }
        }
        ColumnId::Size => {
            if rec.is_dir {
                "—".to_string()
            } else {
                format_bytes(rec.size_bytes)
            }
        }
        ColumnId::Duration => format_duration(rec.duration_sec),
        ColumnId::Resolution => format_resolution(rec.width, rec.height),
        ColumnId::FrameWidth => rec.width.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string()),
        ColumnId::FrameHeight => rec.height.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string()),
        ColumnId::Codec => rec.codec.clone().unwrap_or_else(|| "—".to_string()),
        ColumnId::Fps => rec
            .fps
            .map(|f| format!("{:.2} fps", f))
            .unwrap_or_else(|| "—".to_string()),
        ColumnId::Bitrate => rec
            .bitrate_kbps
            .map(|b| format!("{} kbps", b))
            .unwrap_or_else(|| "—".to_string()),
        ColumnId::Modified => format_timestamp(rec.modified_ts),
        ColumnId::Created => format_timestamp(rec.created_ts),
        ColumnId::FolderPath => truncate_str(&rec.parent_dir, max_chars),
        ColumnId::FullPath => truncate_str(&rec.path, max_chars),
    }
}

/// With `folders_on_top` the folders are a group of their own above the others.
pub(super) fn group_results(
    results: &[FileRecord],
    group_by: GroupBy,
    folders_on_top: bool,
) -> Vec<(String, Vec<usize>)> {
    let now_ts = chrono::Utc::now().timestamp();
    let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut folders = Vec::new();
    for (idx, rec) in results.iter().enumerate() {
        if folders_on_top && rec.is_dir {
            folders.push(idx);
            continue;
        }
        let key = group_label_for(rec, group_by, now_ts);
        map.entry(key).or_default().push(idx);
    }
    let top = (!folders.is_empty()).then(|| ("Folders".to_string(), folders));
    top.into_iter().chain(map).collect()
}

pub(super) fn category_icon(cat: &str) -> &'static str {
    match cat {
        "video" => "🎬",
        "image" => "🖼",
        "audio" => "🎵",
        "folder" => "📁",
        "archive" => "📦",
        "document" => "📄",
        _ => "•",
    }
}

pub(super) fn fit_aspect(src: Vec2, max_box: Vec2) -> Vec2 {
    if src.x <= 0.0 || src.y <= 0.0 {
        return max_box;
    }
    let scale = (max_box.x / src.x).min(max_box.y / src.y).min(1.0);
    Vec2::new((src.x * scale).max(1.0), (src.y * scale).max(1.0))
}

pub(super) fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

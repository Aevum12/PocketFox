use eframe::egui::{self, RichText};
use serde_json::Value;
use std::ops::Range;

const MAX_TREE_DEPTH: usize = 64;
const TREE_PAGE_SIZE: usize = 200;

pub(super) const MAX_TREE_BODY_BYTES: usize = 1024 * 1024;

pub(super) fn render(ui: &mut egui::Ui, source: &str, source_bytes: usize, request_tab_id: u64) {
    if source_bytes > MAX_TREE_BODY_BYTES {
        ui.label(format!(
            "Tree view is limited to {} MiB; use Pretty, Compact, Raw, or Bytes for this response.",
            MAX_TREE_BODY_BYTES / 1024 / 1024
        ));
        return;
    }
    let value: Value = match serde_json::from_str(source) {
        Ok(value) => value,
        Err(error) => {
            ui.colored_label(
                egui::Color32::from_rgb(242, 122, 122),
                format!(
                    "Invalid JSON at line {}, column {}: {error}",
                    error.line(),
                    error.column()
                ),
            );
            ui.label("The original response remains available in Raw view.");
            return;
        }
    };
    render_value(ui, request_tab_id, "$", "$", &value, 0);
}

fn render_value(
    ui: &mut egui::Ui,
    request_tab_id: u64,
    label: &str,
    path: &str,
    value: &Value,
    depth: usize,
) {
    if depth >= MAX_TREE_DEPTH {
        ui.label(format!("{label}: maximum tree depth reached"));
        return;
    }
    match value {
        Value::Object(fields) => {
            egui::CollapsingHeader::new(format!("{label} {{}} · {}", fields.len()))
                .id_salt(path)
                .default_open(depth == 0)
                .show(ui, |ui| {
                    copy_actions(ui, path, value);
                    let range = collection_page(ui, request_tab_id, path, fields.len());
                    for (key, child) in fields.iter().skip(range.start).take(range.len()) {
                        let child_path = object_path(path, key);
                        render_value(ui, request_tab_id, key, &child_path, child, depth + 1);
                    }
                });
        }
        Value::Array(items) => {
            egui::CollapsingHeader::new(format!("{label} [] · {}", items.len()))
                .id_salt(path)
                .default_open(depth == 0)
                .show(ui, |ui| {
                    copy_actions(ui, path, value);
                    let range = collection_page(ui, request_tab_id, path, items.len());
                    for (index, child) in
                        items.iter().enumerate().skip(range.start).take(range.len())
                    {
                        let child_path = format!("{path}[{index}]");
                        render_value(
                            ui,
                            request_tab_id,
                            &format!("[{index}]"),
                            &child_path,
                            child,
                            depth + 1,
                        );
                    }
                });
        }
        _ => {
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).monospace());
                ui.label(RichText::new(display_value(value)).monospace());
                if ui.small_button("Path").clicked() {
                    ui.ctx().copy_text(path.to_owned());
                }
                if ui.small_button("Value").clicked() {
                    ui.ctx().copy_text(copy_value(value));
                }
            });
        }
    }
}

fn collection_page(
    ui: &mut egui::Ui,
    request_tab_id: u64,
    path: &str,
    total_items: usize,
) -> Range<usize> {
    let id = ui.make_persistent_id(("response-json-tree-page", request_tab_id, path));
    let page_count = total_items.div_ceil(TREE_PAGE_SIZE).max(1);
    let mut page = ui
        .ctx()
        .data_mut(|data| data.get_temp::<usize>(id))
        .unwrap_or_default()
        .min(page_count - 1);
    if page_count > 1 {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(page > 0, egui::Button::new("Previous"))
                .clicked()
            {
                page -= 1;
            }
            ui.label(format!(
                "Page {} of {page_count} · {total_items} items",
                page + 1
            ));
            if ui
                .add_enabled(page + 1 < page_count, egui::Button::new("Next"))
                .clicked()
            {
                page += 1;
            }
        });
    }
    ui.ctx().data_mut(|data| data.insert_temp(id, page));
    page_range(total_items, page)
}

fn page_range(total_items: usize, page: usize) -> Range<usize> {
    let page_count = total_items.div_ceil(TREE_PAGE_SIZE).max(1);
    let page = page.min(page_count - 1);
    let start = page * TREE_PAGE_SIZE;
    start..(start + TREE_PAGE_SIZE).min(total_items)
}

fn copy_actions(ui: &mut egui::Ui, path: &str, value: &Value) {
    ui.horizontal(|ui| {
        if ui.small_button("Copy path").clicked() {
            ui.ctx().copy_text(path.to_owned());
        }
        if ui.small_button("Copy value").clicked() {
            ui.ctx().copy_text(copy_value(value));
        }
    });
}

fn copy_value(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        _ => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn display_value(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        _ => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn object_path(parent: &str, key: &str) -> String {
    let mut chars = key.chars();
    let identifier = chars
        .next()
        .is_some_and(|first| first == '_' || first == '$' || first.is_ascii_alphabetic())
        && chars.all(|character| {
            character == '_' || character == '$' || character.is_ascii_alphanumeric()
        });
    if identifier {
        format!("{parent}.{key}")
    } else {
        let quoted = serde_json::to_string(key).unwrap_or_else(|_| "\"\"".into());
        format!("{parent}[{quoted}]")
    }
}

#[cfg(test)]
mod tests {
    use super::{TREE_PAGE_SIZE, object_path, page_range};
    use eframe::egui::{self, Pos2, Rect, Vec2};

    #[test]
    fn json_tree_paths_escape_non_identifier_keys() {
        assert_eq!(object_path("$", "user"), "$.user");
        assert_eq!(
            object_path("$.user", "first name"),
            "$.user[\"first name\"]"
        );
        assert_eq!(object_path("$", "a.b"), "$[\"a.b\"]");
    }

    #[test]
    fn json_tree_pages_cover_all_items_without_exceeding_the_page_limit() {
        let total = TREE_PAGE_SIZE * 2 + 7;
        let first = page_range(total, 0);
        let middle = page_range(total, 1);
        let last = page_range(total, 2);

        assert_eq!(first, 0..TREE_PAGE_SIZE);
        assert_eq!(middle, TREE_PAGE_SIZE..TREE_PAGE_SIZE * 2);
        assert_eq!(last, TREE_PAGE_SIZE * 2..total);
        assert_eq!(page_range(total, usize::MAX), last);
    }

    #[test]
    fn json_tree_limits_first_frame_to_one_container_page() {
        let fields = (0..5_000)
            .map(|index| (format!("field-{index}"), serde_json::json!(index)))
            .collect::<serde_json::Map<_, _>>();
        let source = serde_json::to_string(&serde_json::Value::Object(fields)).unwrap();
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0))),
            ..Default::default()
        };

        let output = context.run_ui(input, |ui| {
            super::render(ui, &source, source.len(), 17);
        });

        let shape_count = output.shapes.len();
        output.drop_without_applying_deltas();
        assert!(
            shape_count < 1_000,
            "rendered {shape_count} shapes for 5,000 object properties"
        );
    }
}

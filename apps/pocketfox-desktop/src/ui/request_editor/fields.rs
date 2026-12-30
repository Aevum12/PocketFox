use eframe::egui::{self, RichText};
use pocketfox_core::NameValue;

use super::super::theme::{BORDER, MUTED, PANEL, focus_outline, menu_item};

pub(super) fn active_header_count(headers: &[NameValue]) -> usize {
    headers
        .iter()
        .filter(|header| header.enabled && !header.name.trim().is_empty())
        .count()
}

pub(super) fn body_has_content(
    mode: pocketfox_core::RequestBodyMode,
    text: &str,
    form_fields: &[NameValue],
    multipart_fields: &[pocketfox_core::MultipartField],
    binary_file_selected: bool,
) -> bool {
    match mode {
        pocketfox_core::RequestBodyMode::None => false,
        pocketfox_core::RequestBodyMode::FormUrlEncoded => form_fields
            .iter()
            .any(|field| field.enabled && (!field.name.is_empty() || !field.value.is_empty())),
        pocketfox_core::RequestBodyMode::Multipart => multipart_fields
            .iter()
            .any(|field| field.enabled && !field.name.is_empty()),
        pocketfox_core::RequestBodyMode::Binary => binary_file_selected,
        _ => !text.is_empty(),
    }
}

pub(super) fn edit_fields(
    ui: &mut egui::Ui,
    rows: &mut Vec<NameValue>,
    bulk_edit: &mut bool,
    bulk_text: &mut String,
    title: &str,
    id: &str,
) -> bool {
    let before = rows.clone();
    ui.push_id(id, |ui| {
        ui.label(RichText::new(title).strong());
        if *bulk_edit {
            let mut return_to_table = false;
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 28.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| return_to_table = ui.button("Key-Value Edit").clicked(),
            );
            if return_to_table {
                *rows = parse_bulk_edit(bulk_text, rows);
                *bulk_edit = false;
                return;
            }
            let panel = egui::Frame::new()
                .fill(PANEL)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_height(144.0);
                    ui.add(
                        egui::TextEdit::multiline(bulk_text)
                            .font(egui::TextStyle::Monospace)
                            .frame(egui::Frame::NONE)
                            .desired_rows(8)
                            .desired_width(f32::INFINITY)
                            .hint_text("Rows separated by new lines\nKeys and values separated by :\nPrefix // to keep a row disabled"),
                    )
                });
            let input = panel.inner;
            focus_outline(ui, &input, panel.response.rect, 2);
            if input.changed() {
                *rows = parse_bulk_edit(bulk_text, rows);
            }
        } else {
            if edit_rows(ui, rows, true) {
                *bulk_text = format_bulk_edit(rows);
                *bulk_edit = true;
            }
        }
    });
    *rows != before
}

pub(super) fn edit_path_fields(ui: &mut egui::Ui, rows: &mut Vec<NameValue>) -> bool {
    let before = rows.clone();
    ui.label(RichText::new("Path Variables").strong());
    let width = ui.available_width().max(0.0);
    let controls_width = 96.0_f32.min(width * 0.24);
    let leading_width = 52.0_f32.min(width * 0.16);
    let fields_width = (width - controls_width - leading_width).max(0.0);
    let widths = [
        fields_width * 0.34,
        fields_width * 0.34,
        fields_width * 0.32,
    ];
    ui.push_id("path-fields", |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        ui.horizontal(|ui| {
            grid_cell(ui, leading_width, 32.0, |_| {});
            for (width, label) in widths.into_iter().zip(["Key", "Value", "Description"]) {
                grid_cell(ui, width, 32.0, |ui| {
                    ui.label(RichText::new(label).strong().color(MUTED));
                });
            }
            grid_cell(ui, controls_width, 32.0, |_| {});
        });
        for (index, row) in rows.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    grid_cell(ui, leading_width, 34.0, |ui| {
                        field_checkbox(ui, &mut row.enabled, false);
                    });
                    grid_cell(ui, widths[0], 34.0, |ui| {
                        ui.add(egui::Label::new(&row.name).truncate());
                    });
                    grid_cell(ui, widths[1], 34.0, |ui| {
                        field_text_input(ui, &mut row.value, "Value");
                    });
                    grid_cell(ui, widths[2], 34.0, |ui| {
                        field_text_input(ui, &mut row.description, "Description");
                    });
                    grid_cell(ui, controls_width, 34.0, |_| {});
                });
            });
        }
    });
    *rows != before
}

pub(super) fn grid_cell<R>(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let mut cell = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(egui::vec2(8.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let result = contents(&mut cell);
    ui.painter().rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0, BORDER),
        egui::StrokeKind::Inside,
    );
    result
}

fn edit_rows(ui: &mut egui::Ui, rows: &mut Vec<NameValue>, show_bulk: bool) -> bool {
    let width = ui.available_width().max(0.0);
    let controls_width = if show_bulk {
        96.0_f32.min(width * 0.24)
    } else {
        42.0_f32.min(width * 0.12)
    };
    let enabled_width = 52.0_f32.min(width * 0.16);
    let fields_width = (width - controls_width - enabled_width).max(0.0);
    let key_width = fields_width * 0.34;
    let value_width = fields_width * 0.34;
    let description_width = fields_width - key_width - value_width;
    let mut bulk_requested = false;
    ui.scope(|ui| {
        let drag_id = ui.make_persistent_id("field-row-drag");
        let mut dragged = ui.ctx().data(|data| data.get_temp::<usize>(drag_id));
        let pointer = ui.ctx().pointer_interact_pos();
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.horizontal(|ui| {
            grid_cell(ui, enabled_width, 32.0, |ui| {
                let has_rows = rows.iter().any(field_has_content);
                if has_rows {
                    let mut all_enabled = rows
                        .iter()
                        .filter(|row| field_has_content(row))
                        .all(|row| row.enabled);
                    let mixed = !all_enabled
                        && rows.iter().any(|row| field_has_content(row) && row.enabled);
                    if field_checkbox(ui, &mut all_enabled, mixed)
                        .on_hover_text("Enable or disable all rows")
                        .changed()
                    {
                        for row in rows.iter_mut().filter(|row| field_has_content(row)) {
                            row.enabled = all_enabled;
                        }
                    }
                }
            });
            for (width, label) in [
                (key_width, "Key"),
                (value_width, "Value"),
                (description_width, "Description"),
            ] {
                grid_cell(ui, width, 32.0, |ui| {
                    ui.label(RichText::new(label).strong().color(MUTED));
                });
            }
            grid_cell(ui, controls_width, 32.0, |ui| {
                if show_bulk {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        bulk_requested = ui.button("Bulk Edit").clicked();
                    });
                }
            });
        });
        let show_empty_row = rows.last().is_none_or(|row| {
            !row.name.is_empty() || !row.value.is_empty() || !row.description.is_empty()
        });
        let mut empty_row = NameValue::new("", "");
        let mut empty_row_changed = false;
        let mut remove = None;
        let mut duplicate = None;
        let mut reorder = None;
        let mut drop_target = None;
        let row_count = rows.len() + usize::from(show_empty_row);
        let movable_count = rows
            .iter()
            .rposition(field_has_content)
            .map_or(0, |index| index + 1);
        for index in 0..row_count {
            let placeholder = index == rows.len();
            let row = if placeholder {
                &mut empty_row
            } else {
                &mut rows[index]
            };
            let empty = !field_has_content(row);
            ui.push_id(index, |ui| {
                let row_rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, 34.0));
                let row_hovered = ui.rect_contains_pointer(row_rect);
                ui.horizontal(|ui| {
                    let enabled = grid_cell(ui, enabled_width, 34.0, |ui| {
                        ui.horizontal(|ui| {
                            let (handle, response) = ui.allocate_exact_size(
                                egui::vec2(12.0, 24.0),
                                if empty {
                                    egui::Sense::hover()
                                } else {
                                    egui::Sense::drag()
                                },
                            );
                            if !empty && (row_hovered || dragged == Some(index)) {
                                let color = ui.visuals().weak_text_color();
                                for x in [-2.0, 2.0] {
                                    for y in [-4.0, 0.0, 4.0] {
                                        ui.painter().circle_filled(
                                            handle.center() + egui::vec2(x, y),
                                            1.0,
                                            color,
                                        );
                                    }
                                }
                            }
                            if response.dragged() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            } else if !empty && response.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                            }
                            if response.drag_started() {
                                dragged = Some(index);
                                ui.ctx().data_mut(|data| data.insert_temp(drag_id, index));
                            }
                            (!empty).then(|| field_checkbox(ui, &mut row.enabled, false).changed())
                        })
                        .inner
                    });
                    let name = grid_cell(ui, key_width, 34.0, |ui| {
                        field_text_input(ui, &mut row.name, "Key")
                    });
                    let value = grid_cell(ui, value_width, 34.0, |ui| {
                        field_text_input(ui, &mut row.value, "Value")
                    });
                    let description = grid_cell(ui, description_width, 34.0, |ui| {
                        field_text_input(ui, &mut row.description, "Description")
                    });
                    if placeholder
                        && (enabled.unwrap_or(false)
                            || name.changed()
                            || value.changed()
                            || description.changed())
                    {
                        empty_row_changed = true;
                    }
                    grid_cell(ui, controls_width, 34.0, |ui| {
                        if empty {
                            return;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.menu_button("⋯", |ui| {
                                if menu_item(ui, "Move up", index > 0).clicked() {
                                    reorder = Some((index, -1));
                                    ui.close();
                                }
                                if menu_item(ui, "Move down", index + 1 < movable_count).clicked() {
                                    reorder = Some((index, 1));
                                    ui.close();
                                }
                                if menu_item(ui, "Duplicate", true).clicked() {
                                    duplicate = Some(index);
                                    ui.close();
                                }
                                if menu_item(ui, "Delete", true).clicked() {
                                    remove = Some(index);
                                    ui.close();
                                }
                            });
                        });
                    });
                });
                if let Some(source) = dragged
                    && index < movable_count
                    && pointer.is_some_and(|pos| row_rect.intersect(ui.clip_rect()).contains(pos))
                {
                    drop_target = Some(index);
                    if source != index {
                        let y = if index < source {
                            row_rect.top()
                        } else {
                            row_rect.bottom()
                        };
                        ui.painter().line_segment(
                            [
                                egui::pos2(row_rect.left(), y),
                                egui::pos2(row_rect.right(), y),
                            ],
                            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                        );
                    }
                }
            });
        }
        let released = ui.input(|input| input.pointer.any_released());
        if released || !ui.input(|input| input.pointer.primary_down()) {
            ui.ctx().data_mut(|data| data.remove::<usize>(drag_id));
            if released && let (Some(source), Some(target)) = (dragged, drop_target) {
                move_row_to(rows, source, target);
            }
        }
        if show_empty_row && empty_row_changed {
            rows.push(empty_row);
        }
        if let Some(index) = remove.filter(|index| *index < rows.len()) {
            rows.remove(index);
        } else if let Some(index) = duplicate {
            if index < rows.len() {
                duplicate_row(rows, index);
            }
        } else if let Some((index, offset)) = reorder {
            move_row(rows, index, offset);
        }
    });
    bulk_requested
}

fn field_has_content(row: &NameValue) -> bool {
    !row.name.is_empty() || !row.value.is_empty() || !row.description.is_empty()
}

fn field_text_input(ui: &mut egui::Ui, value: &mut String, hint: &str) -> egui::Response {
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .desired_width(ui.available_width())
            .hint_text(hint),
    );
    super::super::theme::focus_outline(ui, &response, response.rect.expand(3.0), 2);
    response
}

fn field_checkbox(ui: &mut egui::Ui, checked: &mut bool, mixed: bool) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().icon_width = 18.0;
        ui.spacing_mut().icon_width_inner = 11.0;
        if *checked && !mixed {
            let widgets = &mut ui.visuals_mut().widgets;
            for visual in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                visual.bg_fill = egui::Color32::from_rgb(225, 228, 232);
                visual.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_gray(180));
                visual.fg_stroke = egui::Stroke::new(2.0, egui::Color32::from_gray(35));
            }
        }
        ui.add(egui::Checkbox::new(checked, "").indeterminate(mixed))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    })
    .inner
}

fn move_row(rows: &mut [NameValue], index: usize, offset: isize) {
    let destination = index as isize + offset;
    if destination >= 0 && destination < rows.len() as isize {
        rows.swap(index, destination as usize);
    }
}

fn move_row_to(rows: &mut Vec<NameValue>, source: usize, target: usize) {
    if source != target && source < rows.len() && target < rows.len() {
        let row = rows.remove(source);
        rows.insert(target, row);
    }
}

fn duplicate_row(rows: &mut Vec<NameValue>, index: usize) {
    if index < rows.len() {
        rows.insert(index + 1, rows[index].clone());
    }
}

pub(in crate::ui) fn merge_parsed_parameters(
    mut parsed: Vec<NameValue>,
    existing: &[NameValue],
) -> Vec<NameValue> {
    let mut matched = vec![false; existing.len()];
    let mut parsed_from_existing = vec![None; existing.len()];
    for (parsed_index, row) in parsed.iter_mut().enumerate() {
        if let Some((index, previous)) = existing
            .iter()
            .enumerate()
            .find(|(index, item)| item.enabled && !matched[*index] && item.name == row.name)
        {
            row.description = previous.description.clone();
            matched[index] = true;
            parsed_from_existing[index] = Some(parsed_index);
        }
    }

    let mut disabled_at = vec![Vec::new(); parsed.len() + 1];
    for (index, row) in existing.iter().enumerate().filter(|(_, row)| !row.enabled) {
        let previous_enabled = existing[..index]
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, row)| row.enabled.then_some(parsed_from_existing[index]))
            .flatten();
        let next_enabled = existing[index + 1..]
            .iter()
            .enumerate()
            .find_map(|(offset, row)| {
                row.enabled
                    .then_some(parsed_from_existing[index + 1 + offset])
            })
            .flatten();
        let insertion = previous_enabled
            .map(|parsed_index| parsed_index + 1)
            .or(next_enabled)
            .unwrap_or_else(|| {
                existing[..index]
                    .iter()
                    .filter(|row| row.enabled)
                    .count()
                    .min(parsed.len())
            });
        disabled_at[insertion].push(row.clone());
    }

    let disabled_count = disabled_at.iter().map(Vec::len).sum::<usize>();
    let mut merged = Vec::with_capacity(parsed.len() + disabled_count);
    for (index, row) in parsed.into_iter().enumerate() {
        merged.append(&mut disabled_at[index]);
        merged.push(row);
    }
    merged.append(
        disabled_at
            .last_mut()
            .expect("disabled insertion slots exist"),
    );
    merged
}

pub(super) fn merge_path_parameters(
    mut parsed: Vec<NameValue>,
    existing: &[NameValue],
) -> Vec<NameValue> {
    for row in &mut parsed {
        if let Some(previous) = existing.iter().find(|item| item.name == row.name) {
            row.value = previous.value.clone();
            row.description = previous.description.clone();
            row.enabled = previous.enabled;
        }
    }
    parsed
}

pub(super) fn format_bulk_edit(rows: &[NameValue]) -> String {
    rows.iter()
        .filter(|row| !row.name.is_empty() || !row.value.is_empty())
        .map(|row| {
            format!(
                "{}{}: {}",
                if row.enabled { "" } else { "//" },
                row.name,
                row.value
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_bulk_edit(text: &str, existing: &[NameValue]) -> Vec<NameValue> {
    let mut matched = vec![false; existing.len()];
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (enabled, line) = match line.strip_prefix("//") {
                Some(line) => (false, line),
                None => (true, line),
            };
            let (name, value) = line.split_once(':').unwrap_or((line, ""));
            let mut field = NameValue::new(name, value.strip_prefix(' ').unwrap_or(value));
            field.enabled = enabled;
            let previous =
                existing
                    .iter()
                    .enumerate()
                    .find(|(index, previous)| {
                        !matched[*index]
                            && previous.name == field.name
                            && previous.value == field.value
                            && previous.enabled == field.enabled
                    })
                    .or_else(|| {
                        existing.iter().enumerate().find(|(index, previous)| {
                            !matched[*index]
                                && previous.name == field.name
                                && previous.value == field.value
                        })
                    })
                    .or_else(|| {
                        existing.iter().enumerate().find(|(index, previous)| {
                            !matched[*index]
                                && previous.name == field.name
                                && previous.enabled == field.enabled
                        })
                    })
                    .or_else(|| {
                        existing.iter().enumerate().find(|(index, previous)| {
                            !matched[*index] && previous.name == field.name
                        })
                    })
                    .or_else(|| {
                        existing.iter().enumerate().find(|(index, previous)| {
                            !matched[*index] && previous.value == field.value
                        })
                    });
            if let Some((index, previous)) = previous {
                matched[index] = true;
                field.description = previous.description.clone();
            }
            field
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        active_header_count, body_has_content, duplicate_row, edit_fields, edit_path_fields,
        field_text_input, format_bulk_edit, grid_cell, merge_parsed_parameters,
        merge_path_parameters, move_row, parse_bulk_edit,
    };
    use eframe::egui;
    use pocketfox_core::{NameValue, RequestBodyMode};

    #[test]
    fn path_fields_edit_values_without_creating_or_renaming_url_keys() {
        let context = egui::Context::default();
        let mut rows = vec![NameValue::new("id", "")];
        let mut frame = |events| {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(720.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        edit_path_fields(ui, &mut rows);
                    });
                },
            );
            output.textures_delta.clear();
        };
        frame(vec![]);
        let pos = egui::pos2(350.0, 79.0);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        frame(vec![egui::Event::Text("42".into())]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "id");
        assert_eq!(rows[0].value, "42");
    }

    #[test]
    fn focused_field_draws_a_visible_outline() {
        let context = egui::Context::default();
        let mut value = String::new();
        let mut frame =
            |events| {
                let mut focused = false;
                let mut rect = egui::Rect::NOTHING;
                let mut output = context.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |context| {
                        egui::CentralPanel::default().show(context, |ui| {
                            let response = field_text_input(ui, &mut value, "Key");
                            rect = response.rect;
                            focused = response.has_focus();
                        });
                    },
                );
                let outlined = output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(rect) if rect.stroke.color == super::super::super::theme::BLUE
            ));
                output.textures_delta.clear();
                (focused, outlined, rect)
            };
        let (focused, outlined, rect) = frame(vec![]);
        assert_eq!((focused, outlined), (false, false));
        let pos = rect.center();
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        let (focused, outlined, _) = frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!((focused, outlined), (true, true));
    }

    #[test]
    fn dragging_a_field_reorders_the_complete_row() {
        let context = egui::Context::default();
        let mut rows = vec![
            NameValue::new("a", "1"),
            NameValue::new("b", "2"),
            NameValue::new("c", "3"),
        ];
        rows[0].description = "first".into();
        rows[0].enabled = false;
        let mut bulk = false;
        let mut text = String::new();
        let mut frame = |events| {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |context| {
                        egui::CentralPanel::default().show(context, |ui| {
                            edit_fields(ui, &mut rows, &mut bulk, &mut text, "Params", "drag-test");
                        });
                    },
                )
                .drop_without_applying_deltas();
        };
        let start = egui::pos2(22.0, 79.0);
        let end = egui::pos2(22.0, 147.0);
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![egui::Event::PointerMoved(end)]);
        frame(vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["b", "c", "a"]
        );
        assert_eq!(rows[2].description, "first");
        assert!(!rows[2].enabled);
    }

    #[test]
    fn bulk_input_updates_rows_before_returning_to_table() {
        let context = egui::Context::default();
        let mut rows = vec![NameValue::new("name", "Fox")];
        let mut bulk = true;
        let mut text = format_bulk_edit(&rows);
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = context.run_ui(input, |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    edit_fields(ui, &mut rows, &mut bulk, &mut text, "Params", "test");
                });
            });
            output.textures_delta.clear();
        };
        frame(vec![]);
        let pos = egui::pos2(50.0, 90.0);
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            },
            egui::Event::Text("name: Wolf".into()),
        ]);
        assert!(bulk);
        assert_eq!(rows[0].value, "Wolf");
    }

    #[test]
    fn grid_cells_share_edges_at_different_widths() {
        for width in [80.0, 180.0, 320.0] {
            let context = egui::Context::default();
            let mut cells = Vec::new();
            let mut output = context.run_ui(egui::RawInput::default(), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.horizontal(|ui| {
                        for _ in 0..3 {
                            grid_cell(ui, width, 34.0, |cell| cells.push(cell.max_rect()));
                        }
                    });
                });
            });
            output.textures_delta.clear();
            assert_eq!(cells.len(), 3);
            for pair in cells.windows(2) {
                assert!((pair[0].right() + 16.0 - pair[1].left()).abs() < 0.1);
                assert_eq!(pair[0].top(), pair[1].top());
                assert_eq!(pair[0].bottom(), pair[1].bottom());
            }
        }
    }

    #[test]
    fn header_count_includes_only_enabled_named_rows() {
        let mut disabled = NameValue::new("X-Disabled", "value");
        disabled.enabled = false;
        let headers = vec![
            NameValue::new("X-One", "1"),
            NameValue::new("X-Two", "2"),
            NameValue::new("", "placeholder"),
            disabled,
        ];
        assert_eq!(active_header_count(&headers), 2);
    }

    #[test]
    fn body_indicator_tracks_content_for_current_body_mode() {
        assert!(!body_has_content(
            RequestBodyMode::None,
            "ignored",
            &[],
            &[],
            false
        ));
        assert!(body_has_content(
            RequestBodyMode::Json,
            "{}",
            &[],
            &[],
            false
        ));
        assert!(!body_has_content(
            RequestBodyMode::Json,
            "",
            &[],
            &[],
            false
        ));

        let mut disabled = NameValue::new("name", "value");
        disabled.enabled = false;
        assert!(!body_has_content(
            RequestBodyMode::FormUrlEncoded,
            "ignored",
            &[disabled],
            &[],
            false
        ));
        assert!(body_has_content(
            RequestBodyMode::FormUrlEncoded,
            "",
            &[NameValue::new("name", "value")],
            &[],
            false
        ));
    }

    #[test]
    fn bulk_edit_preserves_repeated_keys_empty_values_and_disabled_rows() {
        let rows = parse_bulk_edit("id: 1\n//id: 2\nempty:", &[]);
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].name.as_str(), rows[0].value.as_str()), ("id", "1"));
        assert!(rows[0].enabled);
        assert_eq!((rows[1].name.as_str(), rows[1].value.as_str()), ("id", "2"));
        assert!(!rows[1].enabled);
        assert_eq!(
            (rows[2].name.as_str(), rows[2].value.as_str()),
            ("empty", "")
        );
    }

    #[test]
    fn bulk_edit_round_trip_keeps_description() {
        let mut row = NameValue::new("id", "1");
        row.description = "identifier".to_owned();
        let serialized = format_bulk_edit(std::slice::from_ref(&row));
        let restored = parse_bulk_edit(&serialized, &[row]);
        assert_eq!(restored[0].description, "identifier");
        assert_eq!(restored[0].name, "id");
        assert_eq!(restored[0].value, "1");
    }

    #[test]
    fn bulk_edit_moves_descriptions_with_matching_rows() {
        let mut id = NameValue::new("id", "1");
        id.description = "Record identifier".into();
        let mut state = NameValue::new("state", "draft");
        state.description = "Current state".into();
        let existing = [id, state];

        let restored = parse_bulk_edit("state: published\nid: 1", &existing);

        assert_eq!(restored[0].description, "Current state");
        assert_eq!(restored[1].description, "Record identifier");
    }

    #[test]
    fn bulk_edit_does_not_assign_an_unmatched_rows_description_by_position() {
        let mut id = NameValue::new("id", "1");
        id.description = "Record identifier".into();
        let mut state = NameValue::new("state", "draft");
        state.description = "Current state".into();

        let restored = parse_bulk_edit("filter: active\nstate: draft", &[id, state]);

        assert!(restored[0].description.is_empty());
        assert_eq!(restored[1].description, "Current state");
    }

    #[test]
    fn move_row_changes_order_and_ignores_out_of_range_moves() {
        let mut rows = vec![NameValue::new("a", "1"), NameValue::new("b", "2")];
        move_row(&mut rows, 1, -1);
        assert_eq!(rows[0].name, "b");
        move_row(&mut rows, 0, -1);
        assert_eq!(rows[0].name, "b");
    }

    #[test]
    fn duplicate_row_keeps_values_description_and_enabled_state() {
        let mut rows = vec![NameValue::new("tag", "one")];
        rows[0].enabled = false;
        rows[0].description = "kept disabled".to_owned();
        duplicate_row(&mut rows, 0);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], rows[1]);
        assert!(!rows[1].enabled);
        assert_eq!(rows[1].description, "kept disabled");
    }

    #[test]
    fn url_refresh_keeps_disabled_rows_and_existing_descriptions() {
        let mut existing = vec![NameValue::new("a", "old"), NameValue::new("b", "off")];
        existing[0].description = "query description".to_owned();
        existing[1].enabled = false;
        let merged = merge_parsed_parameters(vec![NameValue::new("a", "new")], &existing);
        assert_eq!(merged[0].description, "query description");
        assert_eq!(merged[1], existing[1]);
    }

    #[test]
    fn path_refresh_keeps_matching_values_and_drops_removed_placeholders() {
        let mut existing = vec![NameValue::new("id", "fox/42")];
        existing[0].enabled = false;
        existing[0].description = "Resource identifier".into();

        let merged = merge_path_parameters(
            vec![NameValue::new("id", ""), NameValue::new("slug", "")],
            &existing,
        );

        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].value, "fox/42");
        assert!(!merged[0].enabled);
        assert_eq!(merged[0].description, "Resource identifier");
        assert_eq!(merged[1], NameValue::new("slug", ""));
    }

    #[test]
    fn url_refresh_keeps_disabled_rows_between_their_existing_neighbors() {
        let mut existing = vec![
            NameValue::new("first", "old"),
            NameValue::new("disabled", "kept"),
            NameValue::new("last", "old"),
        ];
        existing[1].enabled = false;

        let merged = merge_parsed_parameters(
            vec![
                NameValue::new("first", "new"),
                NameValue::new("last", "new"),
            ],
            &existing,
        );

        assert_eq!(
            merged
                .iter()
                .map(|row| (row.name.as_str(), row.value.as_str(), row.enabled))
                .collect::<Vec<_>>(),
            [
                ("first", "new", true),
                ("disabled", "kept", false),
                ("last", "new", true),
            ]
        );
    }

    #[test]
    fn url_refresh_keeps_disabled_row_after_its_previous_parameter_when_order_changes() {
        let mut existing = vec![
            NameValue::new("first", "old"),
            NameValue::new("disabled", "kept"),
            NameValue::new("last", "old"),
        ];
        existing[1].enabled = false;

        let merged = merge_parsed_parameters(
            vec![
                NameValue::new("last", "new"),
                NameValue::new("first", "new"),
            ],
            &existing,
        );

        assert_eq!(merged[0].name, "last");
        assert_eq!(merged[1].name, "first");
        assert_eq!(merged[2], existing[1]);
    }

    #[test]
    fn url_refresh_keeps_descriptions_with_matching_repeated_parameter_names() {
        let mut existing = vec![
            NameValue::new("a", "1"),
            NameValue::new("b", "2"),
            NameValue::new("a", "3"),
        ];
        existing[0].description = "alpha".to_owned();
        existing[1].description = "beta".to_owned();
        existing[2].description = "second alpha".to_owned();

        let merged = merge_parsed_parameters(
            vec![
                NameValue::new("new", "0"),
                NameValue::new("a", "updated"),
                NameValue::new("b", "updated"),
                NameValue::new("a", "updated again"),
            ],
            &existing,
        );

        assert_eq!(merged[0].description, "");
        assert_eq!(merged[1].description, "alpha");
        assert_eq!(merged[2].description, "beta");
        assert_eq!(merged[3].description, "second alpha");
    }
}

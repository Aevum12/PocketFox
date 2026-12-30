use eframe::egui::{self, Color32, RichText};
use pocketfox_core::{
    MultipartField, MultipartFieldValue, RequestFileReference, copy_request_file_to_collection,
    register_local_request_file, resolve_request_file,
};

use super::super::super::{
    state::RequestDocument,
    theme::{MUTED, menu_item},
};

fn copy_selected_asset(
    state: &mut RequestDocument,
    reference: &RequestFileReference,
    field: Option<(usize, &str)>,
) -> Result<Option<RequestFileReference>, String> {
    let root = state
        .workspace_root
        .as_ref()
        .ok_or_else(|| "Workspace unavailable".to_owned())?;
    let collection = state
        .collection_path
        .as_ref()
        .ok_or_else(|| "Collection unavailable".to_owned())?;
    let request_id = state
        .saved_request_id
        .as_deref()
        .ok_or_else(|| "Save the request before adding a file to the collection".to_owned())?;
    if let Some(warning) = pocketfox_core::request_file_reference_warning(
        root,
        collection,
        reference,
        Some(request_id),
        Some(&state.title),
        field.map(|(_, name)| name),
    )? && !copy_is_pending(state, reference, field.map(|(index, _)| index))
    {
        state.pending_large_file_copy = Some((reference.clone(), field.map(|(index, _)| index)));
        state.last_request_warning = Some(warning.message());
        return Ok(None);
    }
    state.pending_large_file_copy = None;
    copy_request_file_to_collection(root, collection, request_id, reference).map(Some)
}

fn copy_is_pending(
    state: &RequestDocument,
    reference: &RequestFileReference,
    index: Option<usize>,
) -> bool {
    state
        .pending_large_file_copy
        .as_ref()
        .is_some_and(|(pending, row)| pending == reference && *row == index)
}

fn copy_buttons(ui: &mut egui::Ui, can_copy: bool, pending: bool) -> (bool, bool) {
    let copy = ui
        .add_enabled(
            can_copy,
            egui::Button::new(if pending {
                "Confirm copy"
            } else {
                "Add to collection"
            }),
        )
        .clicked();
    let cancel = pending && ui.button("Cancel copy").clicked();
    (copy, cancel)
}

fn cancel_pending_copy(state: &mut RequestDocument) {
    if state.pending_large_file_copy.take().is_some()
        && state
            .last_request_warning
            .as_deref()
            .is_some_and(|warning| warning.starts_with("Large file for request `"))
    {
        state.last_request_warning = None;
    }
}

fn replace_multipart_file_reference(
    fields: &mut [MultipartField],
    index: usize,
    expected: &RequestFileReference,
    copied: RequestFileReference,
) {
    if let Some(MultipartField {
        value: MultipartFieldValue::File { reference, .. },
        ..
    }) = fields.get_mut(index)
        && reference == expected
    {
        *reference = copied;
    }
}

fn file_name_button(ui: &mut egui::Ui, name: &str) -> egui::Response {
    let size = egui::vec2(ui.available_width().max(0.0), ui.spacing().interact_size.y);
    ui.add_sized(size, egui::Button::new(name).truncate())
        .on_hover_text(name)
}

fn part_value(
    ui: &mut egui::Ui,
    field: &mut MultipartField,
    index: usize,
    root: Option<&std::path::Path>,
    collection: Option<&std::path::Path>,
    selected_file: &mut Option<usize>,
    framed: bool,
) {
    let is_file = matches!(field.value, MultipartFieldValue::File { .. });
    egui::ComboBox::from_id_salt(("part-type", index))
        .width(55.0)
        .selected_text(if is_file { "File" } else { "Text" })
        .show_ui(ui, |ui| {
            if ui.selectable_label(!is_file, "Text").clicked() && is_file {
                field.value = MultipartFieldValue::Text(String::new());
            }
            if ui.selectable_label(is_file, "File").clicked() && !is_file {
                *selected_file = Some(index);
            }
        });
    ui.add_space(8.0);
    match &mut field.value {
        MultipartFieldValue::Text(value) => {
            let edit = egui::TextEdit::singleline(value)
                .desired_width(ui.available_width().max(20.0))
                .hint_text("Value");
            ui.add(if framed {
                edit
            } else {
                edit.frame(egui::Frame::NONE).margin(egui::Margin::ZERO)
            });
        }
        MultipartFieldValue::File { reference, .. } => {
            let name = root
                .and_then(|root| {
                    resolve_request_file(root, collection.unwrap_or(root), reference).ok()
                })
                .map(|file| file.file_name)
                .unwrap_or_else(|| "File unavailable".into());
            if file_name_button(ui, &name).clicked() {
                *selected_file = Some(index);
            }
        }
    }
}

enum PartAction {
    SelectFile,
    MoveUp,
    MoveDown,
    Delete,
}

fn part_menu(
    ui: &mut egui::Ui,
    field: &mut MultipartField,
    index: usize,
    count: usize,
) -> Option<PartAction> {
    let mut action = None;
    ui.menu_button("⋯", |ui| {
        if menu_item(ui, "Change to text", true).clicked() {
            field.value = MultipartFieldValue::Text(String::new());
            ui.close();
        }
        for (label, enabled, item) in [
            ("Select file…", true, PartAction::SelectFile),
            ("Move up", index > 0, PartAction::MoveUp),
            ("Move down", index + 1 < count, PartAction::MoveDown),
            ("Delete", true, PartAction::Delete),
        ] {
            if menu_item(ui, label, enabled).clicked() {
                action = Some(item);
                ui.close();
            }
        }
    });
    action
}

pub(super) fn render_multipart(ui: &mut egui::Ui, state: &mut RequestDocument) {
    use super::super::fields::grid_cell;

    let width = ui.available_width().max(0.0);
    let compact = width < 520.0;
    let check_width = 34.0_f32.min(width * 0.08);
    let actions_width = 42.0_f32.min(width * 0.10);
    let fields_width = (width - check_width - actions_width).max(0.0);
    let key_width = fields_width * 0.28;
    let value_width = fields_width * 0.43;
    let details_width = fields_width - key_width - value_width;
    let mut remove = None;
    let mut reorder = None;
    let mut copy_action = None;
    let mut cancel_copy = false;
    let mut selected_file = None;
    let count = state.multipart_fields.len();
    let mut empty = MultipartField {
        name: String::new(),
        enabled: true,
        value: MultipartFieldValue::Text(String::new()),
        headers: vec![],
    };

    ui.scope(|ui| {
        if !compact {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.spacing_mut().item_spacing.y = 0.0;
        }
        if !compact {
            ui.horizontal(|ui| {
                grid_cell(ui, check_width, 30.0, |_| {});
                for (width, label) in [
                    (key_width, "Key"),
                    (value_width, "Value"),
                    (details_width, "Part headers"),
                    (actions_width, ""),
                ] {
                    grid_cell(ui, width, 30.0, |ui| {
                        ui.label(RichText::new(label).strong().color(MUTED));
                    });
                }
            });
        }
        for (index, field) in state
            .multipart_fields
            .iter_mut()
            .chain(std::iter::once(&mut empty))
            .enumerate()
        {
            ui.push_id(("multipart-row", index), |ui| {
                if compact {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut field.enabled, "");
                        ui.add(
                            egui::TextEdit::singleline(&mut field.name)
                                .desired_width((ui.available_width() - 48.0).max(20.0))
                                .hint_text("Key"),
                        );
                        if index < count {
                            match part_menu(ui, field, index, count) {
                                Some(PartAction::SelectFile) => selected_file = Some(index),
                                Some(PartAction::MoveUp) => {
                                    reorder = index.checked_sub(1).map(|target| (index, target))
                                }
                                Some(PartAction::MoveDown) => reorder = Some((index, index + 1)),
                                Some(PartAction::Delete) => remove = Some(index),
                                None => {}
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        part_value(
                            ui,
                            field,
                            index,
                            state.workspace_root.as_deref(),
                            state.collection_path.as_deref(),
                            &mut selected_file,
                            true,
                        );
                    });
                    if index < count
                        && ui
                            .button(format!("Headers ({})", field.headers.len()))
                            .clicked()
                    {
                        let id = ui.make_persistent_id(("part-headers", index));
                        ui.ctx().data_mut(|data| {
                            let open = data.get_temp::<bool>(id).unwrap_or(false);
                            data.insert_temp(id, !open);
                        });
                    }
                } else {
                    ui.horizontal(|ui| {
                        grid_cell(ui, check_width, 34.0, |ui| {
                            ui.checkbox(&mut field.enabled, "");
                        });
                        grid_cell(ui, key_width, 34.0, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut field.name)
                                    .frame(egui::Frame::NONE)
                                    .margin(egui::Margin::ZERO)
                                    .desired_width(ui.available_width())
                                    .hint_text("Key"),
                            );
                        });
                        grid_cell(ui, value_width, 34.0, |ui| {
                            part_value(
                                ui,
                                field,
                                index,
                                state.workspace_root.as_deref(),
                                state.collection_path.as_deref(),
                                &mut selected_file,
                                false,
                            );
                        });
                        grid_cell(ui, details_width, 34.0, |ui| {
                            if index == count {
                                return;
                            }
                            if ui
                                .button(format!("Headers ({})", field.headers.len()))
                                .clicked()
                            {
                                let id = ui.make_persistent_id(("part-headers", index));
                                ui.ctx().data_mut(|data| {
                                    let open = data.get_temp::<bool>(id).unwrap_or(false);
                                    data.insert_temp(id, !open);
                                });
                            }
                        });
                        grid_cell(ui, actions_width, 34.0, |ui| {
                            if index == count {
                                return;
                            }
                            match part_menu(ui, field, index, count) {
                                Some(PartAction::SelectFile) => selected_file = Some(index),
                                Some(PartAction::MoveUp) => {
                                    reorder = index.checked_sub(1).map(|target| (index, target))
                                }
                                Some(PartAction::MoveDown) => reorder = Some((index, index + 1)),
                                Some(PartAction::Delete) => remove = Some(index),
                                None => {}
                            }
                        });
                    });
                }
                let headers_id = ui.make_persistent_id(("part-headers", index));
                if let MultipartFieldValue::File {
                    reference,
                    content_type,
                } = &mut field.value
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label("Content-Type");
                        ui.add(
                            egui::TextEdit::singleline(
                                content_type.get_or_insert_with(String::new),
                            )
                            .desired_width(170.0_f32.min(ui.available_width().max(40.0)))
                            .hint_text("Automatic"),
                        );
                        if matches!(reference, RequestFileReference::Runtime { .. }) {
                            let can_copy =
                                state.collection_path.is_some() && state.saved_request_id.is_some();
                            let pending = state.pending_large_file_copy.as_ref().is_some_and(
                                |(pending, row)| pending == reference && *row == Some(index),
                            );
                            let (copy, cancel) = copy_buttons(ui, can_copy, pending);
                            cancel_copy |= cancel;
                            if copy {
                                copy_action = Some((index, reference.clone(), field.name.clone()));
                            }
                        }
                    });
                }
                if ui
                    .ctx()
                    .data(|data| data.get_temp::<bool>(headers_id).unwrap_or(false))
                {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        let mut remove_header = None;
                        for (header_index, header) in field.headers.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut header.enabled, "");
                                ui.text_edit_singleline(&mut header.name);
                                ui.text_edit_singleline(&mut header.value);
                                if ui.small_button("×").clicked() {
                                    remove_header = Some(header_index);
                                }
                            });
                        }
                        if let Some(index) = remove_header {
                            field.headers.remove(index);
                        }
                        if ui.small_button("Add header").clicked() {
                            field.headers.push(pocketfox_core::NameValue::new("", ""));
                        }
                    });
                }
                if compact {
                    ui.separator();
                }
            });
        }
    });
    if !empty.name.is_empty()
        || matches!(&empty.value, MultipartFieldValue::Text(value) if !value.is_empty())
    {
        state.multipart_fields.push(empty);
    }
    if let Some(index) = selected_file
        && let Some(path) = rfd::FileDialog::new().pick_file()
        && let Some(root) = &state.workspace_root
    {
        match register_local_request_file(root, &path) {
            Ok(reference) => {
                state.pending_large_file_copy = None;
                let value = MultipartFieldValue::File {
                    reference,
                    content_type: None,
                };
                if let Some(field) = state.multipart_fields.get_mut(index) {
                    field.value = value;
                } else {
                    state.multipart_fields.push(MultipartField {
                        name: path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("file")
                            .to_owned(),
                        enabled: true,
                        value,
                        headers: vec![],
                    });
                }
            }
            Err(error) => state.last_request_warning = Some(error),
        }
    }
    if cancel_copy {
        cancel_pending_copy(state);
    }
    if let Some(index) = remove {
        state.multipart_fields.remove(index);
        state.pending_large_file_copy = None;
    } else if let Some((index, target)) = reorder {
        state.multipart_fields.swap(index, target);
        state.pending_large_file_copy = None;
    }
    if let Some((index, reference, field_name)) = copy_action {
        match copy_selected_asset(state, &reference, Some((index, &field_name))) {
            Ok(Some(copied)) => {
                replace_multipart_file_reference(
                    &mut state.multipart_fields,
                    index,
                    &reference,
                    copied,
                );
            }
            Ok(None) => {}
            Err(error) => state.last_request_warning = Some(error),
        }
    }
    ui.label(RichText::new("Selected files stay in local runtime. Save the request before adding a file to the collection.").small().color(MUTED));
}

pub(super) fn render_binary(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let mut copy_action = None;
    let mut cancel_copy = false;
    ui.horizontal(|ui| {
        ui.label("Content-Type");
        ui.text_edit_singleline(&mut state.binary_content_type);
    });
    ui.horizontal(|ui| {
        if let Some(reference) = &mut state.binary_file {
            let resolved = state.workspace_root.as_ref().map(|root| {
                resolve_request_file(
                    root,
                    state.collection_path.as_deref().unwrap_or(root),
                    reference,
                )
            });
            match resolved {
                Some(Ok(file)) => {
                    ui.label(format!("{} · {} bytes", file.file_name, file.size_bytes))
                }
                Some(Err(error)) => ui.colored_label(
                    Color32::from_rgb(242, 122, 122),
                    format!("File unavailable: {error}"),
                ),
                None => ui.colored_label(Color32::from_rgb(242, 122, 122), "Workspace unavailable"),
            };
            if matches!(reference, RequestFileReference::Runtime { .. }) {
                let can_copy = state.collection_path.is_some() && state.saved_request_id.is_some();
                let pending = state
                    .pending_large_file_copy
                    .as_ref()
                    .is_some_and(|(pending, row)| pending == reference && row.is_none());
                let (copy, cancel) = copy_buttons(ui, can_copy, pending);
                cancel_copy = cancel;
                if copy {
                    copy_action = Some(reference.clone());
                }
            }
        } else {
            ui.label("No file selected");
        }
        if ui.button("Select file…").clicked()
            && let Some(path) = rfd::FileDialog::new().pick_file()
            && let Some(root) = &state.workspace_root
        {
            match register_local_request_file(root, &path) {
                Ok(reference) => {
                    state.binary_file = Some(reference);
                    state.pending_large_file_copy = None;
                }
                Err(error) => state.last_request_warning = Some(error),
            }
        }
    });
    if cancel_copy {
        cancel_pending_copy(state);
    }
    if let Some(reference) = copy_action {
        match copy_selected_asset(state, &reference, None) {
            Ok(Some(copied)) => state.binary_file = Some(copied),
            Ok(None) => {}
            Err(error) => state.last_request_warning = Some(error),
        }
    }
    ui.label(
        RichText::new(
            "The file remains in local runtime unless explicitly added to the collection.",
        )
        .small()
        .color(MUTED),
    );
}

#[cfg(test)]
mod tests {
    use super::{copy_selected_asset, file_name_button, replace_multipart_file_reference};
    use crate::ui::state::RequestDocument;
    use pocketfox_core::{
        Application, MultipartField, MultipartFieldValue, RequestFileReference, create_collection,
        register_local_request_file,
    };
    use std::{fs, sync::Arc, time::SystemTime};

    #[test]
    fn multipart_fields_fit_compact_and_wide_panels() {
        use eframe::egui;

        for width in [320.0, 480.0, 800.0] {
            let context = egui::Context::default();
            let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
            document.multipart_fields = vec![
                MultipartField {
                    name: "file".into(),
                    enabled: true,
                    value: MultipartFieldValue::File {
                        reference: RequestFileReference::Runtime { id: "aabb".into() },
                        content_type: Some("application/octet-stream".into()),
                    },
                    headers: vec![],
                },
                MultipartField {
                    name: "description".into(),
                    enabled: true,
                    value: MultipartFieldValue::Text("value".into()),
                    headers: vec![],
                },
            ];
            let mut right = 0.0;
            let mut height = 0.0;
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 900.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let top = ui.cursor().top();
                        super::render_multipart(ui, &mut document);
                        right = ui.min_rect().right();
                        height = ui.cursor().top() - top;
                    },
                )
                .drop_without_applying_deltas();
            assert!(right <= width, "multipart exceeds {width}: {right}");
            assert!(height > 100.0, "multipart rows missing at {width}");
            assert_eq!(document.multipart_fields.len(), 2);
        }
    }

    #[test]
    fn long_file_names_stay_inside_the_value_cell() {
        use eframe::egui;

        for width in [140.0, 220.0, 400.0] {
            let context = egui::Context::default();
            let mut bounds = None;
            let mut output = context.run_ui(egui::RawInput::default(), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    super::super::super::fields::grid_cell(ui, width, 34.0, |cell| {
                        cell.add_sized([55.0, 24.0], egui::Button::new("File"));
                        cell.add_space(8.0);
                        let right = file_name_button(cell, &"long-file-name-".repeat(12))
                            .rect
                            .right();
                        bounds = Some((right, cell.max_rect().right()));
                    });
                });
            });
            output.textures_delta.clear();
            let (right, limit) = bounds.unwrap();
            assert!(right <= limit + 0.1, "{right} > {limit} at width {width}");
        }
    }

    #[test]
    fn copying_a_repeated_file_updates_only_the_selected_part() {
        let original = RequestFileReference::Runtime { id: "local".into() };
        let copied = RequestFileReference::CollectionAsset {
            path: "files/upload.bin".into(),
        };
        let field = |name: &str| MultipartField {
            name: name.into(),
            enabled: true,
            value: MultipartFieldValue::File {
                reference: original.clone(),
                content_type: Some("application/octet-stream".into()),
            },
            headers: vec![],
        };
        let mut fields = vec![field("first"), field("second")];
        replace_multipart_file_reference(&mut fields, 1, &original, copied.clone());
        assert!(
            matches!(&fields[0].value, MultipartFieldValue::File { reference, .. } if reference == &original)
        );
        assert!(
            matches!(&fields[1].value, MultipartFieldValue::File { reference, content_type: Some(content_type) } if reference == &copied && content_type == "application/octet-stream")
        );
    }

    #[test]
    fn large_runtime_file_requires_confirmation_before_collection_copy() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-large-file-copy-{}-{suffix}",
            std::process::id()
        ));
        let collection = create_collection(&root, "Large file copy test").unwrap();
        let source = root.join("large-fixture.bin");
        fs::write(&source, vec![0_u8; 10 * 1024 * 1024]).unwrap();
        let reference = register_local_request_file(&root, &source).unwrap();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.workspace_root = Some(root.clone());
        document.collection_path = Some(collection.path.clone());
        document.saved_request_id = Some("upload".into());

        let first = copy_selected_asset(&mut document, &reference, None).unwrap();
        assert_eq!(first, None);
        assert!(super::copy_is_pending(&document, &reference, None));
        assert!(
            !collection
                .path
                .join("request-files/upload/large-fixture.bin")
                .exists()
        );

        super::cancel_pending_copy(&mut document);
        assert!(!super::copy_is_pending(&document, &reference, None));
        assert!(document.last_request_warning.is_none());
        assert!(
            !collection
                .path
                .join("request-files/upload/large-fixture.bin")
                .exists()
        );
        assert_eq!(
            copy_selected_asset(&mut document, &reference, None).unwrap(),
            None
        );
        let second = copy_selected_asset(&mut document, &reference, None).unwrap();
        assert!(matches!(
            second,
            Some(RequestFileReference::CollectionAsset { .. })
        ));
        assert!(
            collection
                .path
                .join("request-files/upload/large-fixture.bin")
                .exists()
        );
        assert_eq!(
            copy_selected_asset(&mut document, &reference, Some((0, "first"))).unwrap(),
            None
        );
        assert_eq!(
            copy_selected_asset(&mut document, &reference, Some((1, "second"))).unwrap(),
            None
        );
        assert!(!super::copy_is_pending(&document, &reference, Some(0)));
        assert!(super::copy_is_pending(&document, &reference, Some(1)));
        let _ = fs::remove_dir_all(root);
    }
}

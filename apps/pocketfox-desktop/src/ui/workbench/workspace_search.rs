use crate::ui::{
    state::{WorkbenchState, WorkspaceSearchState},
    theme::{BLUE, MUTED},
};
use eframe::egui::{self, Color32, RichText};
use pocketfox_core::{WorkspaceSearchEntityType, WorkspaceSearchResult};

fn search_controls(
    ui: &mut egui::Ui,
    search: &mut WorkspaceSearchState,
    searching: bool,
    width: f32,
) -> (bool, bool) {
    let narrow = width < 440.0;
    let query_width = if narrow {
        width.min(ui.available_width())
    } else {
        (width.min(ui.available_width()) - 148.0).max(40.0)
    };
    let mut submitted = false;
    let mut closed = false;
    let query = |ui: &mut egui::Ui, search: &mut WorkspaceSearchState| {
        let response = super::super::theme::search_input(
            ui,
            &mut search.query,
            query_width,
            34.0,
            "Search workspace…",
        );
        if search.focus_query {
            response.request_focus();
            search.focus_query = false;
        }
        !searching && response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
    };
    let actions = |ui: &mut egui::Ui, submitted: &mut bool, closed: &mut bool| {
        *submitted |= ui
            .add_enabled_ui(!searching, |ui| {
                ui.add_sized(
                    [84.0, 34.0],
                    egui::Button::new(RichText::new("Search").strong().color(Color32::WHITE))
                        .fill(BLUE),
                )
            })
            .inner
            .clicked();
        *closed |= ui
            .add_sized([52.0, 34.0], egui::Button::new("Close"))
            .clicked();
    };
    if narrow {
        submitted |= query(ui, search);
        ui.horizontal(|ui| actions(ui, &mut submitted, &mut closed));
    } else {
        ui.horizontal(|ui| {
            submitted |= query(ui, search);
            actions(ui, &mut submitted, &mut closed);
        });
    }
    (submitted, closed)
}

fn grouped_controls(ui: &mut egui::Ui, narrow: bool, contents: impl FnOnce(&mut egui::Ui)) {
    if narrow {
        ui.vertical(contents);
    } else {
        ui.horizontal_wrapped(contents);
    }
}

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.workspace_search.open {
        render_tag_edit_dialog(context, state);
        return;
    }
    if state.workspace_search.tag_edit_dialog.is_none()
        && context.input(|input| input.key_pressed(egui::Key::Escape))
    {
        state.workspace_search.open = false;
        return;
    }

    let collections = state
        .workspace
        .as_ref()
        .map(|workspace| {
            workspace
                .collections
                .iter()
                .map(|collection| (collection.id.clone(), collection.name.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut open = state.workspace_search.open;
    let mut run_search = false;
    let mut selected_result = None;
    let mut open_tag_edit = false;
    let mut selected_keys = state.workspace_search.selected_keys.clone();
    let previous_criteria = state.workspace_search.criteria();

    let dialog_id = egui::Id::unique("workspace-search-dialog");
    egui::Modal::new(dialog_id)
        .area(egui::Modal::default_area(dialog_id).anchor(egui::Align2::CENTER_TOP, egui::Vec2::ZERO))
        .frame(
            super::workspace_dialogs::dialog_frame()
                .inner_margin(egui::Margin::symmetric(16, 6)),
        )
        .show(context, |ui| {
            let width = context.content_rect().width();
            let dialog_width = if width < 800.0 { width - 64.0 } else { (width * 0.72).min(1080.0) }.max(160.0);
            ui.set_width(dialog_width);
            ui.spacing_mut().scroll.floating = false;
            let searching = state.workspace_search.pending.is_some()
                && state.workspace_search.response.is_none();
            let (submitted, closed) = search_controls(ui, &mut state.workspace_search, searching, dialog_width);
            run_search |= submitted;
            open &= !closed;
            egui::ScrollArea::vertical()
                .id_salt("workspace-search-content")
                .max_height((context.content_rect().height() - 120.0).max(80.0))
                .min_scrolled_height((context.content_rect().height() - 120.0).clamp(80.0, 500.0))
                .show(ui, |ui| {
            ui.set_max_width(dialog_width);
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let include_content_changed = ui
                    .add_enabled_ui(!searching, |ui| {
                        ui.checkbox(
                            &mut state.workspace_search.include_body_and_scripts,
                            "Include request bodies and scripts",
                        )
                    })
                    .inner
                    .changed();
                if include_content_changed && !state.workspace_search.include_body_and_scripts {
                    state.workspace_search.response = None;
                }
                ui.label(
                    RichText::new("May reveal tokens or other secrets stored in requests.")
                        .small()
                        .color(MUTED),
                );
            });

            egui::CollapsingHeader::new("Filters")
                    .default_open(true)
                .show(ui, |ui| {
                    grouped_controls(ui, dialog_width < 440.0, |ui| {
                        ui.horizontal(|ui| {
                        ui.label("Type");
                        egui::ComboBox::from_id_salt("workspace-search-type")
                            .width(110.0)
                            .selected_text(
                                state
                                    .workspace_search
                                    .entity_type
                                    .map(search_type_label)
                                    .unwrap_or("Any type"),
                            )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut state.workspace_search.entity_type,
                                    None,
                                    "Any type",
                                );
                                for (entity_type, label) in [
                                    (WorkspaceSearchEntityType::Collection, "Collection"),
                                    (WorkspaceSearchEntityType::Folder, "Folder"),
                                    (WorkspaceSearchEntityType::Request, "Request"),
                                    (WorkspaceSearchEntityType::Environment, "Environment"),
                                    (
                                        WorkspaceSearchEntityType::ResponseExample,
                                        "Response example",
                                    ),
                                ] {
                                    ui.selectable_value(
                                        &mut state.workspace_search.entity_type,
                                        Some(entity_type),
                                        label,
                                    );
                                }
                            });
                        });
                        ui.horizontal(|ui| {
                        ui.label("Collection");
                        egui::ComboBox::from_id_salt("workspace-search-collection")
                            .width(140.0)
                            .selected_text(selected_collection_name(
                                &state.workspace_search,
                                &collections,
                            ))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut state.workspace_search.collection_id,
                                    None,
                                    "Any collection",
                                );
                                for (id, name) in &collections {
                                    ui.selectable_value(
                                        &mut state.workspace_search.collection_id,
                                        Some(id.clone()),
                                        name,
                                    );
                                }
                            });
                        });
                        ui.horizontal(|ui| {
                        ui.label("Protocol");
                        egui::ComboBox::from_id_salt("workspace-search-protocol")
                            .width(90.0)
                            .selected_text(
                                state
                                    .workspace_search
                                    .protocol
                                    .as_deref()
                                    .map(protocol_label)
                                    .unwrap_or("Any"),
                            )
                            .show_ui(ui, |ui| {
                                for (value, label) in [
                                    (None, "Any"),
                                    (Some("rest"), "REST"),
                                    (Some("http"), "HTTP"),
                                    (Some("https"), "HTTPS"),
                                ] {
                                    ui.selectable_value(
                                        &mut state.workspace_search.protocol,
                                        value.map(str::to_owned),
                                        label,
                                    );
                                }
                            });
                        });
                    });
                    grouped_controls(ui, dialog_width < 440.0, |ui| {
                        ui.horizontal(|ui| {
                        ui.label("Method");
                        super::super::theme::text_edit(
                            ui,
                            egui::TextEdit::singleline(&mut state.workspace_search.method)
                                .desired_width(110.0)
                                .hint_text("GET"),
                            true,
                        );
                        });
                        ui.horizontal(|ui| {
                        ui.label("Tag");
                        super::super::theme::text_edit(
                            ui,
                            egui::TextEdit::singleline(&mut state.workspace_search.tag)
                                .desired_width(180.0)
                                .hint_text("smoke"),
                            true,
                        );
                        });
                    });
                });

            ui.separator();
            if state.workspace_search.pending.is_some() && state.workspace_search.response.is_none() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Searching current workspace files…");
                });
            }
            if let Some(error) = &state.workspace_search.error {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            if let Some(response) = state.workspace_search.response.clone() {
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        response.results.len(),
                        if response.results.len() == 1 { "result" } else { "results" }
                    ))
                        .small()
                        .color(MUTED),
                );
                ui.horizontal(|ui| {
                    ui.label(format!("{} selected", selected_keys.len()));
                    open_tag_edit = ui
                        .add_enabled(!selected_keys.is_empty(), egui::Button::new("Edit tags…"))
                        .clicked();
                });
                        if response.results.is_empty() {
                            ui.label("No matches");
                        }
                        for result in &response.results {
                            if render_result(ui, state, &mut selected_keys, result) {
                                selected_result = Some(result.clone());
                            }
                        }
                if !response.warnings.is_empty() {
                    egui::CollapsingHeader::new(format!(
                        "{} items could not be searched",
                        response.warnings.len()
                    ))
                    .show(ui, |ui| {
                        for warning in &response.warnings {
                            ui.colored_label(Color32::LIGHT_RED, warning);
                        }
                    });
                }
            } else if state.workspace_search.error.is_none()
                && state.workspace_search.pending.is_none()
            {
                ui.label(
                    RichText::new("Search names, descriptions, saved example metadata, URL hosts, methods, tags, and parameter/header names.")
                        .small()
                        .color(MUTED),
                );
            }
                });
        });

    state.workspace_search.open = open;
    state.workspace_search.selected_keys = selected_keys;
    if run_search {
        state.start_workspace_search();
    } else if previous_criteria != state.workspace_search.criteria() {
        state.schedule_workspace_search();
    }
    if open_tag_edit {
        state.open_workspace_tag_edit();
    }
    if let Some(result) = selected_result {
        state.open_workspace_search_result(&result);
    }
    render_tag_edit_dialog(context, state);
}

fn render_tag_edit_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut dialog) = state.workspace_search.tag_edit_dialog.clone() else {
        return;
    };
    let mut open = true;
    let mut preview = false;
    let mut apply = false;
    egui::Modal::new(egui::Id::unique("workspace-tag-edit-dialog"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width(620.0_f32.min(context.content_rect().width() - 64.0));
            ui.spacing_mut().scroll.floating = false;
            ui.heading("Edit tags");
            egui::ScrollArea::vertical()
                .id_salt("workspace-tag-edit-content")
                .max_height((context.content_rect().height() - 160.0).max(80.0))
                .min_scrolled_height((context.content_rect().height() - 160.0).clamp(80.0, 320.0))
                .show(ui, |ui| {
                    ui.label(format!("Selected entities: {}", dialog.targets.len()));
                    ui.label("Add tags (one per line)");
                    let add_tags = super::super::theme::text_edit(
                        ui,
                        egui::TextEdit::multiline(&mut dialog.add_tags)
                            .id(egui::Id::unique("workspace-tag-edit-add"))
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                        true,
                    );
                    if std::mem::take(&mut dialog.focus_add_tags) {
                        add_tags.request_focus();
                    }
                    if add_tags.changed() {
                        dialog.preview = None;
                    }
                    ui.label("Remove tags (one per line)");
                    if super::super::theme::text_edit(
                        ui,
                        egui::TextEdit::multiline(&mut dialog.remove_tags)
                            .id(egui::Id::unique("workspace-tag-edit-remove"))
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                        true,
                    )
                    .changed()
                    {
                        dialog.preview = None;
                    }
                    if let Some(error) = &dialog.error {
                        ui.colored_label(Color32::LIGHT_RED, error);
                    }
                    if let Some(preview) = &dialog.preview {
                        ui.separator();
                        ui.label(format!("{} entities will change", preview.changes.len()));
                        for change in &preview.changes {
                            ui.label(format!(
                                "{} · {}: {:?} → {:?}",
                                change.name,
                                change.target.collection_id,
                                change.previous_tags,
                                change.updated_tags
                            ));
                        }
                    }
                });
            ui.horizontal_wrapped(|ui| {
                preview = ui.button("Preview changes").clicked();
                apply = ui
                    .add_enabled(
                        dialog
                            .preview
                            .as_ref()
                            .is_some_and(|preview| !preview.changes.is_empty()),
                        egui::Button::new("Apply tag changes"),
                    )
                    .clicked();
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    open = false;
                }
            });
        });
    if !open {
        state.workspace_search.tag_edit_dialog = None;
    } else if preview {
        let root = state
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone());
        match root {
            Some(root) => {
                let add_tags = dialog
                    .add_tags
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                let remove_tags = dialog
                    .remove_tags
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                match pocketfox_core::preview_workspace_tag_edit(
                    root,
                    &dialog.targets,
                    &add_tags,
                    &remove_tags,
                ) {
                    Ok(result) => {
                        dialog.preview = Some(result);
                        dialog.error = None;
                    }
                    Err(error) => {
                        dialog.preview = None;
                        dialog.error = Some(error);
                    }
                }
                state.workspace_search.tag_edit_dialog = Some(dialog);
            }
            None => {
                dialog.error = Some("Workspace is unavailable".into());
                state.workspace_search.tag_edit_dialog = Some(dialog);
            }
        }
    } else if apply {
        let root = state
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone());
        match root {
            Some(root) => match dialog
                .preview
                .as_ref()
                .ok_or_else(|| "preview is missing".to_owned())
                .and_then(|preview| pocketfox_core::apply_workspace_tag_edit(root, preview))
            {
                Ok(_) => {
                    state.workspace_search.tag_edit_dialog = None;
                    state.workspace_search.selected_keys.clear();
                    state.start_workspace_search();
                }
                Err(error) => {
                    dialog.preview = None;
                    dialog.error = Some(error);
                    state.workspace_search.tag_edit_dialog = Some(dialog);
                }
            },
            None => {
                dialog.error = Some("Workspace is unavailable".into());
                state.workspace_search.tag_edit_dialog = Some(dialog);
            }
        }
    } else {
        state.workspace_search.tag_edit_dialog = Some(dialog);
    }
}

fn render_result(
    ui: &mut egui::Ui,
    state: &WorkbenchState,
    selected_keys: &mut std::collections::HashSet<String>,
    result: &WorkspaceSearchResult,
) -> bool {
    let collection_name = result.collection_id.as_deref().and_then(|id| {
        state
            .workspace
            .as_ref()
            .ok()?
            .collections
            .iter()
            .find(|collection| collection.id == id)
            .map(|collection| collection.name.as_str())
    });
    let path = state
        .workspace
        .as_ref()
        .ok()
        .and_then(|workspace| result.path.strip_prefix(&workspace.root).ok())
        .unwrap_or(&result.path);
    let mut open = false;
    ui.horizontal(|ui| {
        let key = super::super::state::search_result_key(result);
        let mut selected = selected_keys.contains(&key);
        if ui
            .add_enabled(
                result.entity_type != WorkspaceSearchEntityType::Environment,
                egui::Checkbox::without_text(&mut selected),
            )
            .changed()
        {
            if selected {
                selected_keys.insert(key.clone());
            } else {
                selected_keys.remove(&key);
            }
        }
        ui.label(
            RichText::new(entity_label(result.entity_type))
                .small()
                .strong()
                .color(BLUE),
        );
        let name_width = (ui.available_width() - 110.0).max(40.0);
        ui.allocate_ui_with_layout(
            egui::vec2(name_width, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                open |= ui
                    .add(
                        egui::Label::new(RichText::new(&result.name).strong())
                            .truncate()
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(&result.name)
                    .clicked();
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            open |= ui.button(result_action(result.entity_type)).clicked();
        });
    });
    if let Some(collection_name) = collection_name.filter(|name| *name != result.name) {
        ui.add(egui::Label::new(RichText::new(collection_name).small().color(MUTED)).truncate())
            .on_hover_text(collection_name);
    }
    ui.add(
        egui::Label::new(
            RichText::new(path.display().to_string())
                .small()
                .color(MUTED),
        )
        .truncate(),
    )
    .on_hover_text(path.display().to_string());
    for matched in result.matches.iter().take(3) {
        if matched.field == "name" && matched.fragment == result.name {
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&matched.field).small().color(MUTED));
            ui.add(
                egui::Label::new(RichText::new(&matched.fragment).small().monospace()).truncate(),
            )
            .on_hover_text(&matched.fragment);
        });
    }
    ui.separator();
    open
}

fn selected_collection_name(
    state: &WorkspaceSearchState,
    collections: &[(String, String)],
) -> String {
    state
        .collection_id
        .as_deref()
        .and_then(|id| {
            collections
                .iter()
                .find(|(collection_id, _)| collection_id == id)
        })
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| "Any collection".into())
}

fn protocol_label(protocol: &str) -> &'static str {
    match protocol {
        "rest" => "REST",
        "http" => "HTTP",
        "https" => "HTTPS",
        _ => "Other",
    }
}

fn search_type_label(entity_type: WorkspaceSearchEntityType) -> &'static str {
    match entity_type {
        WorkspaceSearchEntityType::Collection => "Collection",
        WorkspaceSearchEntityType::Folder => "Folder",
        WorkspaceSearchEntityType::Request => "Request",
        WorkspaceSearchEntityType::Environment => "Environment",
        WorkspaceSearchEntityType::ResponseExample => "Response example",
    }
}

fn entity_label(entity_type: WorkspaceSearchEntityType) -> &'static str {
    match entity_type {
        WorkspaceSearchEntityType::Collection => "COLLECTION",
        WorkspaceSearchEntityType::Folder => "FOLDER",
        WorkspaceSearchEntityType::Request => "REQUEST",
        WorkspaceSearchEntityType::Environment => "ENVIRONMENT",
        WorkspaceSearchEntityType::ResponseExample => "EXAMPLE",
    }
}

fn result_action(entity_type: WorkspaceSearchEntityType) -> &'static str {
    match entity_type {
        WorkspaceSearchEntityType::Request => "Open",
        WorkspaceSearchEntityType::Collection => "Show",
        WorkspaceSearchEntityType::Folder => "Show in sidebar",
        WorkspaceSearchEntityType::Environment => "Show collection",
        WorkspaceSearchEntityType::ResponseExample => "Open request",
    }
}

#[cfg(test)]
mod tests {
    use super::{WorkbenchState, WorkspaceSearchState, render, render_result, search_controls};
    use eframe::egui::{self, Event, Pos2, Vec2};
    use pocketfox_core::{
        Application, WorkspaceSearchEntityType, WorkspaceSearchResponse, WorkspaceSearchResult,
    };

    #[test]
    fn clicking_a_result_name_opens_it() {
        let context = egui::Context::default();
        let state = WorkbenchState::new(Application::new().unwrap());
        let result = WorkspaceSearchResult {
            entity_type: WorkspaceSearchEntityType::Request,
            collection_id: None,
            id: "test".into(),
            owner_request_id: None,
            name: "Example request".into(),
            path: "requests/example.json".into(),
            matches: vec![],
        };
        let mut selected = Default::default();
        let mut frame = |events| {
            let mut opened = false;
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(800.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| opened = render_result(ui, &state, &mut selected, &result),
            );
            let position = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Example request" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
            (opened, position)
        };
        frame(vec![]);
        let pos = frame(vec![]).1.expect("result name");
        frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        assert!(
            frame(vec![Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }])
            .0
        );
    }

    #[test]
    fn narrow_search_keeps_query_above_actions() {
        for width in [320.0, 800.0] {
            let context = egui::Context::default();
            let mut search = WorkspaceSearchState::default();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(width, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    search_controls(ui, &mut search, false, width);
                },
            );
            let position = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos),
                        _ => None,
                    })
                    .expect("visible control")
            };
            let query = position("Search workspace…");
            let button = position("Search");
            assert_eq!(button.y > query.y + 10.0, width == 320.0);
            assert!(button.x < width);
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn search_dialog_controls_stay_inside_narrow_screen() {
        for width in [320.0, 480.0, 800.0] {
            let context = egui::Context::default();
            let mut state = WorkbenchState::new(Application::new().unwrap());
            state.workspace_search.open = true;
            for frame in 0..8 {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            Vec2::new(width, 600.0),
                        )),
                        time: Some(frame as f64 * 0.1),
                        ..Default::default()
                    },
                    |ui| render(ui.ctx(), &mut state),
                );
                if frame == 7 {
                    let mut found = 0;
                    for shape in &output.shapes {
                        if let egui::Shape::Text(text) = &shape.shape
                            && ["Search", "Close", "Any type", "Any collection", "Protocol"]
                                .contains(&text.galley.text())
                        {
                            found += 1;
                            assert!(
                                text.pos.x >= 0.0 && text.pos.x + text.galley.size().x <= width,
                                "control {} outside {width}: {:?}",
                                text.galley.text(),
                                text.pos
                            );
                        }
                    }
                    assert!(found >= 3, "missing controls at {width}");
                }
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn results_scroll_inside_short_search_dialog() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.workspace_search.open = true;
        state.workspace_search.response = Some(WorkspaceSearchResponse {
            results: (0..20)
                .map(|index| WorkspaceSearchResult {
                    entity_type: WorkspaceSearchEntityType::Request,
                    collection_id: None,
                    id: index.to_string(),
                    owner_request_id: None,
                    name: format!("Result {index:02}"),
                    path: format!("requests/{index}.json").into(),
                    matches: vec![],
                })
                .collect(),
            warnings: vec![],
        });
        let mut frame = |events| {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(480.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| render(ui.ctx(), &mut state),
            );
            let top = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Result 00" => Some(text.pos.y),
                _ => None,
            });
            output.drop_without_applying_deltas();
            top
        };
        for _ in 0..10 {
            frame(vec![]);
        }
        let before = frame(vec![]).expect("first result");
        let after = frame(vec![
            Event::PointerMoved(Pos2::new(240.0, 400.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -250.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let next = frame(vec![]);
        assert!(
            [after, next]
                .into_iter()
                .any(|top| top.is_none_or(|top| top < before)),
            "results did not scroll"
        );
    }
}

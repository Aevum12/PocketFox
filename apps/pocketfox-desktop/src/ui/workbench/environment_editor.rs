use eframe::egui;

use crate::ui::state::{EnvironmentAction, WorkbenchState};
use crate::ui::theme::text_input;

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.environment_editor_open || state.postman_import.environment.open {
        return;
    }
    if state.environment_pending_action.is_some() {
        render_discard_confirmation(context, state);
        return;
    }

    let mut close = false;
    let mut import = false;
    let mut create = false;
    let mut save = false;
    let mut delete = false;
    let mut cancel_secret_review = false;
    let collection_path = state.active_collection_path();
    egui::Modal::new(egui::Id::unique("manage-environments"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 760.0));
            ui.spacing_mut().scroll.floating = false;
            ui.horizontal(|ui| {
                ui.heading("Manage environments");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
            if state.environment_pending_action.is_none()
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                close = true;
            }
            egui::ScrollArea::vertical()
                .id_salt("environment-editor-content")
                .max_height((context.content_rect().height() - 140.0).clamp(80.0, 700.0))
                .min_scrolled_height((context.content_rect().height() - 140.0).clamp(80.0, 500.0))
                .show(ui, |ui| {
            if let Some(path) = &collection_path {
                ui.label(format!("Collection: {}", path.file_name().unwrap_or_default().to_string_lossy()));
            } else {
                ui.label("Open a saved request from a collection to manage its environments.");
            }
            ui.label("Environments belong to this collection. Keep passwords and tokens out of tracked values.");
            ui.separator();
            if ui.add_enabled(collection_path.is_some(), egui::Button::new("Import Postman environment JSON")).clicked() {
                import = true;
            }

            ui.horizontal_wrapped(|ui| {
                ui.label("New environment");
                let width = (ui.available_width() - 76.0).clamp(70.0, 240.0);
                text_input(ui, &mut state.new_environment_name, width);
                create = ui
                    .add_enabled(
                        collection_path.is_some() && !state.new_environment_name.trim().is_empty(),
                        egui::Button::new("Create"),
                    )
                    .clicked();
            });

            if let Some(environment) = &mut state.editing_environment {
                ui.separator();
                ui.label("Environment name");
                text_input(ui, &mut environment.profile.name, f32::INFINITY);
                if ui.available_width() < 620.0 {
                    let mut remove = None;
                    for (index, variable) in environment.profile.variables.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut variable.enabled, "Enabled");
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(index);
                                }
                            });
                        });
                        ui.label("Variable");
                        text_input(ui, &mut variable.name, f32::INFINITY);
                        ui.label("Value");
                        text_input(ui, &mut variable.value, f32::INFINITY);
                        ui.label("Description");
                        text_input(ui, &mut variable.description, f32::INFINITY);
                        ui.separator();
                    }
                    if let Some(index) = remove {
                        environment.profile.variables.remove(index);
                    }
                } else {
                egui::ScrollArea::both().id_salt("environment-variable-scroll").max_height(context.content_rect().height() * 0.45).show(ui, |ui| {
                    egui::Grid::new("environment-variable-grid")
                        .striped(true)
                        .min_col_width(80.0)
                        .show(ui, |ui| {
                            ui.label("Enabled");
                            ui.label("Variable");
                            ui.label("Value");
                            ui.label("Description");
                            ui.end_row();
                            let mut remove = None;
                            for (index, variable) in
                                environment.profile.variables.iter_mut().enumerate()
                            {
                                ui.checkbox(&mut variable.enabled, "");
                                text_input(ui, &mut variable.name, 130.0);
                                text_input(ui, &mut variable.value, 200.0);
                                text_input(ui, &mut variable.description, 180.0);
                                if ui.small_button("×").clicked() {
                                    remove = Some(index);
                                }
                                ui.end_row();
                            }
                            if let Some(index) = remove {
                                environment.profile.variables.remove(index);
                            }
                        });
                });
                }
                if ui.button("+ Add variable").clicked() {
                    environment.profile.variables.push(pocketfox_core::NameValue::new("", ""));
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Save changes").clicked() {
                        save = true;
                    }
                    if ui.button("Delete environment").clicked() {
                        state.confirm_environment_delete = true;
                    }
                });
                if let Some(review) = &mut state.environment_secret_review {
                    ui.separator();
                    ui.label("Possible secrets detected in this environment. Matched text is hidden.");
                    for (index, finding) in review.findings.iter().enumerate() {
                        ui.checkbox(
                            &mut review.confirmed_false_positives[index],
                            format!(
                                "Occurrence {} is a false positive: {} · {} (bytes {}–{})",
                                index + 1,
                                finding.rule_id,
                                finding.path,
                                finding.start,
                                finding.end
                            ),
                        );
                    }
                    ui.horizontal(|ui| {
                        let all_confirmed = review.confirmed_false_positives.iter().all(|value| *value);
                        if ui
                            .add_enabled(all_confirmed, egui::Button::new("Confirm false positives and save"))
                            .clicked()
                        {
                            save = true;
                        }
                        if ui.button("Cancel review").clicked() {
                            cancel_secret_review = true;
                        }
                    });
                }
                if state.confirm_environment_delete {
                    ui.horizontal(|ui| {
                        ui.label("Delete this environment and its variables?");
                        if ui.button("Delete permanently").clicked() {
                            delete = true;
                        }
                        if ui.button("Cancel").clicked() {
                            state.confirm_environment_delete = false;
                        }
                    });
                }
            } else if !state.environments.is_empty() {
                ui.label("Select an environment in the request bar, then open this window to edit it.");
            }
            if let Some(error) = &state.workspace_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
                });
        });
    if cancel_secret_review {
        state.environment_secret_review = None;
    }
    if close {
        state.request_environment_action(EnvironmentAction::Close);
    } else if create {
        state.request_environment_action(EnvironmentAction::Create);
    } else if import {
        state.request_environment_action(EnvironmentAction::Import);
    }
    if save {
        state.save_environment_from_editor();
    }
    if delete {
        state.delete_environment_from_editor();
        state.confirm_environment_delete = false;
    }
}

fn render_discard_confirmation(context: &egui::Context, state: &mut WorkbenchState) {
    egui::Modal::new(egui::Id::unique("discard-environment-changes"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.heading("Unsaved environment changes");
            ui.label("Save your changes first, or discard them to continue.");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Discard changes").clicked() {
                    state.discard_environment_changes();
                }
                if ui.button("Keep editing").clicked()
                    || ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    })
                {
                    state.environment_pending_action = None;
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::{EnvironmentAction, WorkbenchState, render};
    use eframe::egui;
    use pocketfox_core::{Application, EnvironmentProfile, NameValue, SavedEnvironmentProfile};

    #[test]
    fn unsaved_environment_changes_are_protected_before_leaving() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let original = EnvironmentProfile {
            id: "local".into(),
            name: "Local".into(),
            variables: vec![NameValue::new("host", "localhost")],
        };
        state.environment_editor_open = true;
        state.environment_original = Some(original.clone());
        state.editing_environment = Some(SavedEnvironmentProfile {
            profile: original.clone(),
            snapshot: "snapshot".into(),
        });
        state.editing_environment.as_mut().unwrap().profile.name = "Edited".into();
        for action in [
            EnvironmentAction::Close,
            EnvironmentAction::Create,
            EnvironmentAction::Import,
        ] {
            state.request_environment_action(action);
            assert_eq!(state.environment_pending_action, Some(action));
            assert!(state.environment_editor_open);
            assert_eq!(
                state.editing_environment.as_ref().unwrap().profile.name,
                "Edited"
            );
            state.environment_pending_action = None;
        }
        state.request_environment_action(EnvironmentAction::Close);
        state.discard_environment_changes();
        assert!(!state.environment_editor_open);
        assert_eq!(
            state.editing_environment.as_ref().unwrap().profile,
            original
        );
        assert!(state.environment_pending_action.is_none());
    }

    #[test]
    fn unchanged_environment_closes_without_confirmation() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let profile = EnvironmentProfile {
            id: "local".into(),
            name: "Local".into(),
            variables: vec![],
        };
        state.environment_editor_open = true;
        state.environment_original = Some(profile.clone());
        state.editing_environment = Some(SavedEnvironmentProfile {
            profile,
            snapshot: String::new(),
        });
        state.request_environment_action(EnvironmentAction::Close);
        assert!(!state.environment_editor_open);
        assert!(state.environment_pending_action.is_none());
    }

    #[test]
    fn discard_confirmation_accepts_keyboard_cancel_and_click() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let original = EnvironmentProfile {
            id: "local".into(),
            name: "Local".into(),
            variables: vec![],
        };
        state.environment_editor_open = true;
        state.environment_original = Some(original.clone());
        state.editing_environment = Some(SavedEnvironmentProfile {
            profile: original,
            snapshot: String::new(),
        });
        state.editing_environment.as_mut().unwrap().profile.name = "Edited".into();
        state.request_environment_action(EnvironmentAction::Close);
        for events in [
            vec![],
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| render(ui.ctx(), &mut state),
                )
                .drop_without_applying_deltas();
        }
        assert!(state.environment_pending_action.is_none());
        assert!(state.environment_editor_open);
        state.request_environment_action(EnvironmentAction::Close);
        let mut target = None;
        for _ in 0..4 {
            let output =
                context.run_ui(egui::RawInput::default(), |ui| render(ui.ctx(), &mut state));
            target = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Discard changes" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
        }
        let pos = target.expect("discard button");
        for pressed in [true, false] {
            context
                .run_ui(
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ui| render(ui.ctx(), &mut state),
                )
                .drop_without_applying_deltas();
        }
        assert!(!state.environment_editor_open);
        assert_eq!(
            state.editing_environment.as_ref().unwrap().profile.name,
            "Local"
        );
    }

    #[test]
    fn narrow_environment_editor_stacks_variable_fields() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.environment_editor_open = true;
        state.editing_environment = Some(SavedEnvironmentProfile {
            profile: EnvironmentProfile {
                id: "local".into(),
                name: "Local".into(),
                variables: vec![NameValue::new("baseUrl", "http://localhost")],
            },
            snapshot: String::new(),
        });
        let mut positions = Vec::new();
        for _ in 0..15 {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| render(ui.ctx(), &mut state),
            );
            positions = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if matches!(text.galley.text(), "Variable" | "Value" | "Description") =>
                    {
                        Some((text.galley.text().to_owned(), text.pos.y))
                    }
                    _ => None,
                })
                .collect();
            output.drop_without_applying_deltas();
        }
        let y = |name: &str| positions.iter().find(|(text, _)| text == name).unwrap().1;
        assert!(y("Variable") < y("Value") && y("Value") < y("Description"));
    }
}

use eframe::egui::{self, Color32, RichText};
use pocketfox_core::VariableScope;

use super::super::state::RequestDocument;
use crate::ui::theme::{MUTED, text_edit};

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let focus_scope = state
        .focused_variable_name
        .as_deref()
        .and_then(|name| definition_scope(&state.variable_scopes(), name));
    ui.strong("Request-local variables");
    ui.label(
        RichText::new("Request-local values are available as {{name}} and through pm.variables.")
            .small()
            .color(MUTED),
    );
    let names = state.script_variables.keys().cloned().collect::<Vec<_>>();
    let mut remove = None;
    let name_width = (ui.available_width() * 0.28).clamp(90.0, 180.0);
    let narrow = ui.available_width() < 420.0;
    for name in names {
        let focus_value = state.variable_focus_pending
            && focus_scope == Some(VariableScope::Local)
            && state.focused_variable_name.as_deref() == Some(name.as_str());
        let row = ui.push_id(&name, |ui| {
            let focused = state.focused_variable_name.as_deref() == Some(name.as_str());
            let label = if focused {
                RichText::new(&name)
                    .monospace()
                    .background_color(Color32::from_rgb(91, 72, 28))
            } else {
                RichText::new(&name).monospace()
            };
            if let Some(value) = state.script_variables.get_mut(&name) {
                let mut removed = false;
                let mut fields = |ui: &mut egui::Ui| {
                    let width = if narrow {
                        ui.available_width()
                    } else {
                        (ui.available_width() - 32.0).max(40.0)
                    };
                    let response = text_edit(
                        ui,
                        egui::TextEdit::singleline(value).desired_width(width),
                        true,
                    );
                    if focus_value {
                        response.request_focus();
                    }
                    if !narrow {
                        removed = ui
                            .small_button("×")
                            .on_hover_text("Remove variable")
                            .clicked();
                    }
                };
                if narrow {
                    ui.add(egui::Label::new(label).truncate())
                        .on_hover_text(&name);
                    ui.horizontal(|ui| fields(ui));
                    removed |= ui.small_button("Remove").clicked();
                } else {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(name_width, 28.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(name_width);
                                ui.add(egui::Label::new(label).truncate())
                                    .on_hover_text(&name);
                            },
                        );
                        fields(ui);
                    });
                }
                if removed {
                    remove = Some(name.clone());
                }
            }
        });
        if state.variable_focus_pending
            && focus_scope == Some(VariableScope::Local)
            && state.focused_variable_name.as_deref() == Some(name.as_str())
        {
            ui.scroll_to_rect(row.response.rect, Some(egui::Align::Center));
            state.variable_focus_pending = false;
        }
    }
    if let Some(name) = remove {
        state.script_variables.remove(&name);
    }

    let mut new_variable_form = |ui: &mut egui::Ui| {
        text_edit(
            ui,
            egui::TextEdit::singleline(&mut state.new_variable_name)
                .desired_width(if narrow {
                    ui.available_width()
                } else {
                    name_width
                })
                .hint_text("Variable name"),
            true,
        );
        let width = if narrow {
            ui.available_width()
        } else {
            (ui.available_width() - 70.0).max(40.0)
        };
        let value = text_edit(
            ui,
            egui::TextEdit::singleline(&mut state.new_variable_value)
                .desired_width(width)
                .hint_text("Value"),
            true,
        );
        if std::mem::take(&mut state.focus_new_variable_value) {
            value.request_focus();
            ui.scroll_to_rect(value.rect, Some(egui::Align::Center));
            state.variable_focus_pending = false;
        }
        let name = state.new_variable_name.trim();
        let can_add = !name.is_empty() && !state.script_variables.contains_key(name);
        if ui.add_enabled(can_add, egui::Button::new("Add")).clicked() {
            state.script_variables.insert(
                name.to_owned(),
                std::mem::take(&mut state.new_variable_value),
            );
            state.new_variable_name.clear();
        }
    };
    if narrow {
        ui.vertical(&mut new_variable_form);
    } else {
        ui.horizontal(&mut new_variable_form);
    }

    ui.separator();
    ui.strong("Saved variables");
    ui.label(
        RichText::new(
            "Workspace values are shared across collections; collection values override them.",
        )
        .small()
        .color(MUTED),
    );
    ui.checkbox(
        &mut state.variable_values_revealed,
        "Show saved and effective variable values",
    );
    render_saved_scope(ui, state, false, focus_scope);
    render_saved_scope(ui, state, true, focus_scope);
    ui.separator();

    let scopes = state.variable_scopes();
    let names = scopes.names();
    ui.separator();
    let open_effective = state.variable_focus_pending
        && matches!(
            focus_scope,
            Some(VariableScope::Environment | VariableScope::Data)
        );
    egui::CollapsingHeader::new(format!("Effective values ({})", names.len()))
        .open(open_effective.then_some(true))
        .show(ui, |ui| {
            ui.scope(|ui| {
                let narrow = ui.available_width() < 620.0;
                if !narrow {
                    effective_row(
                        ui,
                        ["Variable", "Effective value", "Source", "Shadowed scopes"],
                        false,
                        true,
                    );
                }
                let environment = state
                    .selected_environment
                    .as_ref()
                    .map(|env| env.name.as_str());
                for name in names {
                    let focused = state.focused_variable_name.as_deref() == Some(name);
                    let row_start = ui.cursor().top();
                    match scopes.resolve(name) {
                        Ok(Some(resolved)) => {
                            let source = scope_label(resolved.winning_scope, environment);
                            let shadowed = resolved
                                .shadowed
                                .iter()
                                .map(|definition| scope_label(definition.scope, environment))
                                .collect::<Vec<_>>()
                                .join(", ");
                            effective_row(
                                ui,
                                [
                                    name,
                                    display_value(&resolved.value, state.variable_values_revealed),
                                    &source,
                                    if shadowed.is_empty() {
                                        "—"
                                    } else {
                                        &shadowed
                                    },
                                ],
                                focused,
                                false,
                            );
                        }
                        Ok(None) => effective_row(ui, [name, "—", "—", "—"], focused, false),
                        Err(error) => {
                            let source = format!("Resolution error: {error}");
                            effective_row(ui, [name, "—", &source, "—"], focused, false);
                        }
                    }
                    if open_effective && focused {
                        let rect = egui::Rect::from_min_max(
                            egui::pos2(ui.min_rect().left(), row_start),
                            egui::pos2(ui.min_rect().right(), ui.cursor().top()),
                        );
                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        state.variable_focus_pending = false;
                    }
                }
            });
            if scopes.collection.is_empty() && scopes.workspace.is_empty() {
                ui.label(
                    RichText::new("No collection or workspace variables are defined.")
                        .small()
                        .color(MUTED),
                );
            }
        });
}

fn definition_scope(scopes: &pocketfox_core::VariableScopes, name: &str) -> Option<VariableScope> {
    [
        (VariableScope::Local, &scopes.local),
        (VariableScope::Data, &scopes.data),
        (VariableScope::Environment, &scopes.environment),
        (VariableScope::Collection, &scopes.collection),
        (VariableScope::Workspace, &scopes.workspace),
    ]
    .into_iter()
    .find_map(|(scope, values)| values.contains_key(name).then_some(scope))
}

fn effective_row(ui: &mut egui::Ui, values: [&str; 4], focused: bool, heading: bool) {
    let name = if focused {
        RichText::new(values[0])
            .monospace()
            .background_color(Color32::from_rgb(91, 72, 28))
    } else {
        RichText::new(values[0]).monospace()
    };
    if ui.available_width() < 620.0 {
        ui.vertical(|ui| {
            ui.add(egui::Label::new(name).truncate())
                .on_hover_text(values[0]);
            for (label, value) in ["Effective value", "Source", "Shadowed scopes"]
                .into_iter()
                .zip(&values[1..])
            {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{label}: {value}"))
                            .small()
                            .color(MUTED),
                    )
                    .truncate(),
                )
                .on_hover_text(*value);
            }
            ui.separator();
        });
    } else {
        let available = (ui.available_width() - 3.0 * ui.spacing().item_spacing.x).max(0.0);
        let widths = [0.22, 0.27, 0.23, 0.28];
        ui.horizontal(|ui| {
            for (index, (value, fraction)) in values.into_iter().zip(widths).enumerate() {
                let text = if heading {
                    RichText::new(value).strong().color(MUTED)
                } else if index == 0 {
                    name.clone()
                } else {
                    RichText::new(value)
                };
                let width = available * fraction;
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 22.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(width);
                        ui.add(egui::Label::new(text).truncate())
                            .on_hover_text(value);
                    },
                );
            }
        });
    }
}

fn display_value(value: &str, revealed: bool) -> &str {
    if revealed {
        value
    } else {
        "••••••"
    }
}

fn render_saved_scope(
    ui: &mut egui::Ui,
    state: &mut RequestDocument,
    collection: bool,
    focus_scope: Option<VariableScope>,
) {
    let label = if collection {
        "Collection"
    } else {
        "Workspace"
    };
    let mut save_requested = false;
    let scope = if collection {
        VariableScope::Collection
    } else {
        VariableScope::Workspace
    };
    let open = state.variable_focus_pending && focus_scope == Some(scope);
    egui::CollapsingHeader::new(label)
        .open(open.then_some(true))
        .show(ui, |ui| {
            let values = if collection {
                &mut state.collection_variables
            } else {
                &mut state.workspace_variables
            };
            let mut remove = None;
            for (index, variable) in values.iter_mut().enumerate() {
                let focused = open
                    && variable.enabled
                    && state.focused_variable_name.as_deref() == Some(variable.name.as_str());
                let row = ui.push_id(index, |ui| {
                    if saved_variable_row(ui, variable, state.variable_values_revealed, focused) {
                        remove = Some(index);
                    }
                });
                if focused {
                    ui.scroll_to_rect(row.response.rect, Some(egui::Align::Center));
                    state.variable_focus_pending = false;
                }
            }
            if let Some(index) = remove {
                values.remove(index);
                state.variable_reviewed_snapshot = None;
            }
            if ui.button("Add variable").clicked() {
                values.push(pocketfox_core::NameValue::new("", ""));
                state.variable_reviewed_snapshot = None;
            }
            let candidate = scope_fingerprint(collection, values);
            let reviewed = state.variable_reviewed_snapshot.as_deref() == Some(candidate.as_str());
            let button = if reviewed {
                "Save reviewed values"
            } else {
                "Save values"
            };
            let button = if reviewed && !state.variable_values_revealed {
                "Reveal values to review"
            } else {
                button
            };
            if ui.button(button).clicked() {
                save_requested = true;
            }
            if let Some(error) = &state.variable_error {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            if let Some(notice) = &state.variable_notice {
                ui.colored_label(Color32::YELLOW, notice);
            }
            if reviewed {
                ui.label(
                    RichText::new("Review complete. Save again to persist these values.")
                        .small()
                        .color(MUTED),
                );
            }
        });
    if save_requested {
        let values = if collection {
            state.collection_variables.clone()
        } else {
            state.workspace_variables.clone()
        };
        let candidate = scope_fingerprint(collection, &values);
        let reviewed = state.variable_reviewed_snapshot.as_deref() == Some(candidate.as_str());
        if reviewed && !state.variable_values_revealed {
            state.variable_values_revealed = true;
        } else {
            save_scope(state, collection, &values, &candidate, reviewed);
        }
    }
}

fn saved_variable_row(
    ui: &mut egui::Ui,
    variable: &mut pocketfox_core::NameValue,
    revealed: bool,
    focus: bool,
) -> bool {
    let narrow = ui.available_width() < 420.0;
    let mut remove = false;
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.checkbox(&mut variable.enabled, "");
            let width = if narrow {
                (ui.available_width() - 32.0).max(40.0)
            } else {
                150.0
            };
            text_edit(
                ui,
                egui::TextEdit::singleline(&mut variable.name)
                    .desired_width(width)
                    .hint_text("Variable name"),
                true,
            );
            if !narrow {
                let width = (ui.available_width() - 32.0).max(40.0);
                let response = text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut variable.value)
                        .password(!revealed)
                        .desired_width(width)
                        .hint_text("Value"),
                    true,
                );
                if focus {
                    response.request_focus();
                }
            }
            remove = ui
                .small_button("×")
                .on_hover_text("Remove variable")
                .clicked();
        });
        if narrow {
            let response = text_edit(
                ui,
                egui::TextEdit::singleline(&mut variable.value)
                    .password(!revealed)
                    .desired_width(ui.available_width())
                    .hint_text("Value"),
                true,
            );
            if focus {
                response.request_focus();
            }
        }
    });
    remove
}

fn scope_fingerprint(collection: bool, values: &[pocketfox_core::NameValue]) -> String {
    format!(
        "{}:{}",
        if collection {
            "collection"
        } else {
            "workspace"
        },
        serde_json::to_string(
            &values
                .iter()
                .map(|value| {
                    serde_json::json!({
                        "name": value.name,
                        "value": value.value,
                        "enabled": value.enabled,
                    })
                })
                .collect::<Vec<_>>(),
        )
        .unwrap_or_default()
    )
}

fn save_scope(
    state: &mut RequestDocument,
    collection: bool,
    values: &[pocketfox_core::NameValue],
    candidate: &str,
    reviewed: bool,
) {
    let findings = pocketfox_core::scan_secret_leaks(
        &serde_json::json!({
            "variables": values.iter().map(|value| serde_json::json!({
                "name": value.name,
                "value": value.value,
                "enabled": value.enabled,
            })).collect::<Vec<_>>()
        }),
        &[],
    );
    if !findings.is_empty() && !reviewed {
        state.variable_reviewed_snapshot = Some(candidate.to_owned());
        state.variable_notice = Some(format!(
            "{} secret-like value(s) detected. Review them before saving; values remain local to this workspace. Click Save reviewed values to continue.",
            findings.len()
        ));
        return;
    }
    if !findings.is_empty() && !state.variable_values_revealed {
        state.variable_notice = Some("Reveal the values and review them before saving".into());
        return;
    }
    let result = if collection {
        state
            .collection_path
            .as_deref()
            .ok_or_else(|| {
                "Save this request to a collection before editing collection variables".to_owned()
            })
            .and_then(|path| {
                pocketfox_core::save_collection_variable_values(
                    path,
                    values,
                    &state.collection_variable_snapshot,
                )
            })
    } else {
        state
            .workspace_root
            .as_deref()
            .ok_or_else(|| "Workspace is not available".to_owned())
            .and_then(|path| {
                pocketfox_core::save_workspace_variable_values(
                    path,
                    values,
                    &state.workspace_variable_snapshot,
                )
            })
    };
    match result {
        Ok(snapshot) => {
            if collection {
                state.collection_variables = values.to_vec();
                state.collection_variable_snapshot = snapshot;
            } else {
                state.workspace_variables = values.to_vec();
                state.workspace_variable_snapshot = snapshot;
            }
            state.variable_reviewed_snapshot = None;
            state.variable_values_revealed = false;
            state.variable_notice = Some("Saved".into());
            let path = if collection {
                state.collection_path.clone()
            } else {
                state.workspace_root.clone()
            };
            if let Some(path) = path {
                state.pending_variable_scope_update =
                    Some(super::super::state::PersistedVariableScopeUpdate {
                        collection,
                        path,
                        variables: values.to_vec(),
                        snapshot: if collection {
                            state.collection_variable_snapshot.clone()
                        } else {
                            state.workspace_variable_snapshot.clone()
                        },
                    });
            }
        }
        Err(error) => state.variable_error = Some(error),
    }
}

fn scope_label(scope: VariableScope, environment_name: Option<&str>) -> String {
    match scope {
        VariableScope::Local => "Request-local".into(),
        VariableScope::Data => "Iteration data".into(),
        VariableScope::Environment => environment_name
            .map(|name| format!("Environment · {name}"))
            .unwrap_or_else(|| "Environment".into()),
        VariableScope::Collection => "Collection".into(),
        VariableScope::Workspace => "Workspace".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{display_value, save_scope, scope_fingerprint, scope_label};

    #[test]
    fn opening_a_variable_definition_expands_its_scope_and_focuses_the_value() {
        let context = eframe::egui::Context::default();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document
            .workspace_variables
            .push(NameValue::new("base", "workspace"));
        document
            .collection_variables
            .push(NameValue::new("base", "{{missing}}"));
        document.focus_variable_definition("base".into());
        assert_eq!(
            super::definition_scope(&document.variable_scopes(), "base"),
            Some(VariableScope::Collection)
        );
        for _ in 0..4 {
            context
                .run_ui(eframe::egui::RawInput::default(), |context| {
                    eframe::egui::CentralPanel::default().show(context, |ui| {
                        super::render(ui, &mut document);
                    });
                })
                .drop_without_applying_deltas();
        }
        assert!(!document.variable_focus_pending);
        assert!(context.memory(|memory| memory.focused().is_some()));
    }

    #[test]
    fn effective_values_stack_and_truncate_long_fields_on_narrow_panels() {
        use eframe::egui;
        let long = "very_long_variable_name_".repeat(12);
        for width in [320.0, 1000.0] {
            let context = egui::Context::default();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 500.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    super::effective_row(
                        ui,
                        [&long, &long, "Collection", "Workspace"],
                        false,
                        false,
                    )
                },
            );
            let texts = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.visual_bounding_rect()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(texts.len(), 4);
            assert!(texts.iter().all(|rect| rect.right() <= width));
            if width < 620.0 {
                assert!(texts[1].top() > texts[0].bottom());
            } else {
                assert!((texts[1].center().y - texts[0].center().y).abs() < 5.0);
            }
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn saved_variable_fields_stack_when_the_panel_is_narrow() {
        use eframe::egui;
        for (width, stacked) in [(320.0, true), (700.0, false)] {
            let context = egui::Context::default();
            let mut variable = pocketfox_core::NameValue::new("api", "example");
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 400.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    super::saved_variable_row(ui, &mut variable, true, false);
                },
            );
            let bounds = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some(text.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .expect("visible variable field")
            };
            let name = bounds("api");
            let value = bounds("example");
            if stacked {
                assert!(value.top() > name.bottom());
            } else {
                assert!(value.left() > name.right());
            }
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn new_variable_form_belongs_to_request_local_section() {
        let context = eframe::egui::Context::default();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        let mut output = context.run_ui(eframe::egui::RawInput::default(), |context| {
            eframe::egui::CentralPanel::default()
                .show(context, |ui| super::render(ui, &mut document));
        });
        let top = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    eframe::egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().top())
                    }
                    _ => None,
                })
                .expect(label)
        };
        assert!(top("Request-local variables") < top("Variable name"));
        assert!(top("Variable name") < top("Saved variables"));
        output.textures_delta.clear();
    }
    use crate::ui::state::RequestDocument;
    use pocketfox_core::{Application, NameValue, VariableScope};
    use std::{fs, sync::Arc, time::SystemTime};

    #[test]
    fn effective_variable_values_are_masked_until_revealed() {
        assert_eq!(
            display_value("https://internal.example.test", false),
            "••••••"
        );
        assert_eq!(
            display_value("https://internal.example.test", true),
            "https://internal.example.test"
        );
    }

    fn workspace_document() -> (std::path::PathBuf, RequestDocument) {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("pocketfox-variable-ui-{unique}"));
        pocketfox_core::open_or_create_workspace(&root).unwrap();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.workspace_root = Some(root.clone());
        let loaded = pocketfox_core::load_workspace_variable_values(&root).unwrap();
        document.workspace_variable_snapshot = loaded.snapshot;
        (root, document)
    }

    #[test]
    fn source_labels_name_the_selected_environment_and_overrides() {
        assert_eq!(
            scope_label(VariableScope::Environment, Some("Staging")),
            "Environment · Staging"
        );
        assert_eq!(scope_label(VariableScope::Local, None), "Request-local");
        assert_eq!(scope_label(VariableScope::Workspace, None), "Workspace");
    }

    #[test]
    fn workspace_values_save_to_the_workspace_scope() {
        let (root, mut document) = workspace_document();
        let values = vec![NameValue::new("apiUrl", "https://test.example.com")];
        let fingerprint = scope_fingerprint(false, &values);
        save_scope(&mut document, false, &values, &fingerprint, false);

        let saved = pocketfox_core::load_workspace_variable_values(&root).unwrap();
        assert_eq!(saved.variables, values);
        assert!(document.variable_error.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn collection_values_save_to_the_collection_scope() {
        let (root, mut document) = workspace_document();
        let collection = root.join("collections").join("api");
        fs::create_dir_all(&collection).unwrap();
        fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","schema_version":1,"id":"api","name":"API","requests":[]}"#,
        )
        .unwrap();
        document.collection_path = Some(collection.clone());
        document.collection_variable_snapshot =
            pocketfox_core::load_collection_variable_values(&collection)
                .unwrap()
                .snapshot;
        let values = vec![NameValue::new("apiUrl", "https://collection.example.com")];
        let fingerprint = scope_fingerprint(true, &values);
        save_scope(&mut document, true, &values, &fingerprint, false);

        assert_eq!(
            pocketfox_core::load_collection_variable_values(&collection)
                .unwrap()
                .variables,
            values
        );
        assert!(
            pocketfox_core::load_workspace_variable_values(&root)
                .unwrap()
                .variables
                .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn secret_like_values_require_review_before_workspace_write() {
        let (root, mut document) = workspace_document();
        let values = vec![NameValue::new(
            "database",
            "postgres://user:password@example.test/db",
        )];
        let fingerprint = scope_fingerprint(false, &values);
        save_scope(&mut document, false, &values, &fingerprint, false);

        assert!(
            document
                .variable_notice
                .as_deref()
                .unwrap()
                .contains("secret-like")
        );
        assert!(
            pocketfox_core::load_workspace_variable_values(&root)
                .unwrap()
                .variables
                .is_empty()
        );

        save_scope(&mut document, false, &values, &fingerprint, true);
        assert!(
            document
                .variable_notice
                .as_deref()
                .unwrap()
                .contains("Reveal the values")
        );
        assert!(
            pocketfox_core::load_workspace_variable_values(&root)
                .unwrap()
                .variables
                .is_empty()
        );
        document.variable_values_revealed = true;
        save_scope(&mut document, false, &values, &fingerprint, true);
        assert_eq!(
            pocketfox_core::load_workspace_variable_values(&root)
                .unwrap()
                .variables,
            values
        );
        fs::remove_dir_all(root).unwrap();
    }
}

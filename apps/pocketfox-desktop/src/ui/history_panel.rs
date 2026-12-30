use super::state::{RequestDocument, WorkbenchState};
use super::theme::{MUTED, menu_item};
use eframe::egui::{self, Color32, RichText};

pub(super) enum WorkspaceHistoryAction {
    Open(String, String),
    RunCurrent(String, String),
}

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    if state.saved_request_id.is_none() {
        ui.label(RichText::new("Save this request to keep its run history.").color(MUTED));
        return;
    }
    if !state.execution_history_loaded {
        state.refresh_execution_history();
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} runs", state.execution_history.len())).strong());
        if state.saved_request_id.is_some() && ui.button("Refresh").clicked() {
            state.refresh_execution_history();
        }
        if state.saved_request_id.is_some()
            && !state.execution_history.is_empty()
            && ui.button("Clear history…").clicked()
        {
            state.history_clear_confirmation_pending = true;
        }
    });
    if let Some(error) = &state.execution_history_error {
        ui.colored_label(Color32::from_rgb(242, 122, 122), error);
    }
    if state.execution_history.is_empty() && state.execution_history_error.is_none() {
        ui.label("No saved runs for this request yet.");
        return;
    }
    let show_environment = ui.available_width() >= 580.0;
    let show_run_id = ui.available_width() >= 780.0;
    egui::ScrollArea::vertical()
        .id_salt("request-history-scroll")
        .max_height(320.0)
        .show(ui, |ui| {
            egui::Grid::new("request-execution-history")
                .striped(true)
                .min_col_width(45.0)
                .show(ui, |ui| {
                    for heading in ["Executed", "Result", "Status", "Duration", "Size"] {
                        ui.strong(heading);
                    }
                    if show_environment {
                        ui.strong("Environment");
                    }
                    if show_run_id {
                        ui.strong("Run ID");
                    }
                    ui.end_row();
                    for entry in &state.execution_history {
                        let time = entry
                            .executed_at
                            .split('.')
                            .next()
                            .unwrap_or(&entry.executed_at);
                        ui.label(time.replace('T', " "))
                            .on_hover_text(&entry.executed_at);
                        ui.label(result_label(entry.result));
                        ui.label(
                            entry
                                .status_code
                                .map_or_else(|| "—".into(), |code| code.to_string()),
                        );
                        ui.label(
                            entry
                                .duration_ms
                                .map_or_else(|| "—".into(), |ms| format!("{ms} ms")),
                        );
                        ui.label(format!("{} B", entry.size_bytes));
                        if show_environment {
                            let environment = entry.environment_id.as_deref().unwrap_or("—");
                            ui.label(short_label(environment, 16))
                                .on_hover_text(environment);
                        }
                        if show_run_id {
                            ui.label(
                                RichText::new(short_label(&entry.execution_id, 8)).monospace(),
                            )
                            .on_hover_text(&entry.execution_id);
                        }
                        ui.end_row();
                    }
                });
        });
}

fn short_label(value: &str, length: usize) -> String {
    if value.chars().count() <= length {
        value.to_owned()
    } else {
        format!("{}…", value.chars().take(length).collect::<String>())
    }
}

pub(super) fn render_workspace(
    ui: &mut egui::Ui,
    state: &mut WorkbenchState,
) -> Option<WorkspaceHistoryAction> {
    ui.horizontal(|ui| {
        let available = (ui.available_width() - 38.0).max(0.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.workspace_history_search)
                .desired_width(available)
                .hint_text("Search history"),
        );
        ui.menu_button("⋯", |ui| {
            if menu_item(ui, "Refresh", true).clicked() {
                state.refresh_workspace_history();
                ui.close();
            }
            if menu_item(ui, "Retention…", true).clicked() {
                state.open_workspace_history_retention_editor();
                ui.close();
            }
            if menu_item(ui, "Clear all…", !state.workspace_history.is_empty()).clicked() {
                state.workspace_history_clear_confirmation_pending = true;
                ui.close();
            }
        });
    });
    if !state.workspace_history_retention_open
        && let Some(error) = &state.workspace_history_retention_error
    {
        ui.colored_label(Color32::from_rgb(242, 122, 122), error);
    }
    if let Some(error) = &state.workspace_history_error {
        ui.colored_label(Color32::from_rgb(242, 122, 122), error);
    }
    if state.workspace_history.is_empty() && state.workspace_history_error.is_none() {
        ui.label("No saved runs in this workspace yet.");
        return None;
    }
    let mut action = None;
    let mut visible = 0;
    let query = state.workspace_history_search.trim().to_lowercase();
    egui::ScrollArea::vertical()
        .id_salt("workspace-history-scroll")
        .show(ui, |ui| {
            for entry in &state.workspace_history {
                let collection_name = state
                    .workspace
                    .as_ref()
                    .ok()
                    .and_then(|workspace| {
                        workspace
                            .collections
                            .iter()
                            .find(|collection| collection.id == entry.collection_id)
                            .map(|collection| collection.name.as_str())
                    })
                    .unwrap_or("Missing collection");
                let request_name = state
                    .workspace
                    .as_ref()
                    .ok()
                    .and_then(|workspace| {
                        workspace
                            .collections
                            .iter()
                            .find(|collection| collection.id == entry.collection_id)
                            .and_then(|collection| {
                                collection
                                    .requests
                                    .iter()
                                    .find(|request| request.id == entry.request_id)
                            })
                            .map(|request| request.name.as_str())
                    })
                    .unwrap_or(&entry.request_id);
                let label = format!(
                    "{} · {} · {}",
                    request_name,
                    result_label(entry.result),
                    entry
                        .status_code
                        .map_or_else(|| "—".into(), |code| code.to_string()),
                );
                if !history_matches(&query, &[&label, collection_name, &entry.executed_at]) {
                    continue;
                }
                visible += 1;
                ui.horizontal(|ui| {
                    let label_width = (ui.available_width() - 104.0).max(0.0);
                    if ui
                        .add_sized(
                            [label_width, 24.0],
                            egui::Button::new(&label).frame(false).truncate(),
                        )
                        .on_hover_text(format!(
                            "{label}\n{}\n{collection_name} · {}",
                            entry.executed_at, entry.execution_id
                        ))
                        .clicked()
                    {
                        action = Some(WorkspaceHistoryAction::Open(
                            entry.collection_id.clone(),
                            entry.request_id.clone(),
                        ));
                    }
                    if ui.small_button("Run current").clicked() {
                        action = Some(WorkspaceHistoryAction::RunCurrent(
                            entry.collection_id.clone(),
                            entry.request_id.clone(),
                        ));
                    }
                });
            }
        });
    if visible == 0 {
        ui.label("No matching history.");
    }
    action
}

pub(super) fn render_workspace_dialogs(context: &egui::Context, state: &mut WorkbenchState) {
    render_workspace_clear_confirmation(context, state);
    render_workspace_retention_editor(context, state);
}

fn history_matches(query: &str, fields: &[&str]) -> bool {
    query.is_empty()
        || fields
            .iter()
            .any(|field| field.to_lowercase().contains(query))
}

fn render_workspace_retention_editor(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.workspace_history_retention_open {
        return;
    }
    let mut save = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("workspace-history-retention"))
        .frame(super::theme::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 380.0));
            ui.heading("History retention");
            ui.add_space(8.0);
            ui.checkbox(&mut state.workspace_history_enabled, "Record execution history for this workspace");
            ui.add_space(8.0);
            ui.label("Entries per request");
            let entries = super::theme::text_edit(ui,
                egui::TextEdit::singleline(&mut state.workspace_history_max_entries).desired_width(120.0), true);
            super::workbench::workspace_dialogs::focus_dialog_input(context, &entries,
                &state.workspace_history_max_entries, &mut state.workspace_history_retention_focus);
            ui.label("Maximum age in days");
            let age = super::theme::text_edit(ui,
                egui::TextEdit::singleline(&mut state.workspace_history_max_age_days).desired_width(120.0), true);
            ui.label("Total metadata bytes");
            let bytes = super::theme::text_edit(ui,
                egui::TextEdit::singleline(&mut state.workspace_history_max_bytes).desired_width(120.0), true);
            ui.label(RichText::new("Leave age or size blank for unlimited. Saving applies limits now and deletes older entries.").small().color(Color32::from_rgb(255, 185, 85)));
            if let Some(error) = &state.workspace_history_retention_error {
                ui.colored_label(Color32::from_rgb(242, 122, 122), error);
            }
            ui.horizontal_wrapped(|ui| {
                save = ui.button("Save retention").clicked()
                    || ((entries.lost_focus() || age.lost_focus() || bytes.lost_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel = ui.button("Cancel").clicked() || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            });
        });
    if cancel {
        state.workspace_history_retention_open = false;
        state.workspace_history_retention_error = None;
    } else if save {
        state.save_workspace_history_retention();
    }
}

fn render_workspace_clear_confirmation(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.workspace_history_clear_confirmation_pending {
        return;
    }
    let mut confirm = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("clear-workspace-history")).show(context, |ui| {
        ui.heading("Clear workspace history?");
        ui.label(format!(
            "This permanently deletes all {} local history entries in this workspace.",
            state.workspace_history.len()
        ));
        ui.label("Request and response bodies are not stored in this history.");
        ui.horizontal(|ui| {
            confirm = ui.button("Clear all history").clicked();
            cancel =
                ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
    });
    if cancel {
        state.workspace_history_clear_confirmation_pending = false;
    } else if confirm {
        state.clear_workspace_history();
    }
}

pub(super) fn render_clear_confirmation(context: &egui::Context, state: &mut RequestDocument) {
    if !state.history_clear_confirmation_pending {
        return;
    }
    let mut confirm = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("clear-request-history")).show(context, |ui| {
        ui.heading("Clear request history?");
        ui.label(format!(
            "This permanently deletes {} local history entries for this request.",
            state.execution_history.len()
        ));
        ui.label(
            "History contains execution metadata only; request and response bodies are not stored.",
        );
        ui.horizontal(|ui| {
            confirm = ui.button("Clear history").clicked();
            cancel =
                ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
    });
    if cancel {
        state.history_clear_confirmation_pending = false;
    } else if confirm {
        state.clear_saved_request_history();
    }
}

fn result_label(result: pocketfox_core::ExecutionHistoryResult) -> &'static str {
    match result {
        pocketfox_core::ExecutionHistoryResult::Response => "Response",
        pocketfox_core::ExecutionHistoryResult::TransportError => "Transport error",
        pocketfox_core::ExecutionHistoryResult::ValidationError => "Validation error",
        pocketfox_core::ExecutionHistoryResult::ScriptError => "Script error",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unsaved_request_history_explains_the_empty_state() {
        use eframe::egui;
        let context = egui::Context::default();
        let mut document = super::RequestDocument::new(
            1,
            std::sync::Arc::new(pocketfox_core::Application::new().unwrap()),
        );
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            super::render(ui, &mut document);
        });
        let labels = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>();
        output.drop_without_applying_deltas();
        assert_eq!(labels, ["Save this request to keep its run history."]);
        assert!(document.execution_history_error.is_none());
    }
    use super::{history_matches, render_workspace};
    use crate::ui::state::WorkbenchState;
    use eframe::egui;

    #[test]
    fn history_filter_matches_visible_metadata_without_case_sensitivity() {
        assert!(history_matches("", &["Health", "Sample A"]));
        assert!(history_matches("health", &["Health", "Sample A"]));
        assert!(history_matches("sample a", &["Health", "Sample A"]));
        assert!(!history_matches("missing", &["Health", "Sample A"]));
    }

    #[test]
    fn history_controls_stay_at_the_top_of_the_panel() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        let mut bottom = 0.0;
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(300.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                render_workspace(ui, &mut state);
                bottom = ui.cursor().top();
            },
        );
        output.drop_without_applying_deltas();
        assert!(bottom < 100.0, "history controls ended at {bottom}");
    }

    #[test]
    fn retention_dialog_focuses_entries_and_escape_cancels() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.workspace_history_retention_open = true;
        state.workspace_history_retention_focus = true;
        state.workspace_history_max_entries = "100".into();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320.0, 400.0),
            )),
            ..Default::default()
        };
        context
            .run_ui(input.clone(), |ui| {
                super::render_workspace_retention_editor(ui.ctx(), &mut state)
            })
            .drop_without_applying_deltas();
        assert!(context.memory(|memory| memory.focused().is_some()));
        assert!(!state.workspace_history_retention_focus);
        let mut escape = input;
        escape.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        context
            .run_ui(escape, |ui| {
                super::render_workspace_retention_editor(ui.ctx(), &mut state)
            })
            .drop_without_applying_deltas();
        assert!(!state.workspace_history_retention_open);
        assert_eq!(state.workspace_history_max_entries, "100");
    }
}

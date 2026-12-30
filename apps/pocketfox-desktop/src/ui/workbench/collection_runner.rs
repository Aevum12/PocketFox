use super::WorkbenchState;
use crate::ui::theme::MUTED;
use eframe::egui::{self, Color32, RichText};
use pocketfox_core::{CollectionRunFailurePolicy, CollectionRunStatus};

fn report_dialog(
    context: &egui::Context,
    id: &'static str,
    title: String,
    width: f32,
    content: impl FnOnce(&mut egui::Ui),
) {
    super::import_dialog::show(context, id, width, |ui| {
        ui.add(egui::Label::new(RichText::new(&title).heading()).truncate())
            .on_hover_text(&title);
        ui.add_space(8.0);
        content(ui);
    });
}

fn matrix_cell_status(
    output: &pocketfox_core::CollectionEnvironmentMatrixCellOutput,
) -> &CollectionRunStatus {
    match output {
        pocketfox_core::CollectionEnvironmentMatrixCellOutput::Single(result) => &result.status,
        pocketfox_core::CollectionEnvironmentMatrixCellOutput::Data(result) => &result.status,
    }
}

fn render_matrix_cell_result(
    ui: &mut egui::Ui,
    output: &pocketfox_core::CollectionEnvironmentMatrixCellOutput,
    open_request: &mut Option<String>,
) {
    match output {
        pocketfox_core::CollectionEnvironmentMatrixCellOutput::Single(result) => {
            render_matrix_steps(ui, &result.steps, open_request);
        }
        pocketfox_core::CollectionEnvironmentMatrixCellOutput::Data(result) => {
            ui.label(format!(
                "{} of {} selected rows processed",
                result.iterations.len(),
                result.selected_rows
            ));
            for iteration in &result.iterations {
                ui.collapsing(
                    format!("Row {} · {:?}", iteration.index, iteration.result.status),
                    |ui| render_matrix_steps(ui, &iteration.result.steps, open_request),
                );
            }
        }
    }
}

fn render_matrix_steps(
    ui: &mut egui::Ui,
    steps: &[pocketfox_core::CollectionRunStepResult],
    open_request: &mut Option<String>,
) {
    for step in steps {
        ui.horizontal(|ui| {
            step_title(ui, &step.request_name);
            ui.colored_label(
                if step.failed {
                    Color32::LIGHT_RED
                } else {
                    Color32::LIGHT_GREEN
                },
                if step.failed { "Failed" } else { "Passed" },
            );
            match &step.execution {
                Err(error) => {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                Ok(execution) => {
                    if let Ok(response) = &execution.response {
                        ui.label(format!(
                            "HTTP {} · {} ms",
                            response.status,
                            response.elapsed.as_millis()
                        ));
                    }
                }
            }
        });
        render_step_link(ui, step, open_request);
    }
}

fn step_title(ui: &mut egui::Ui, name: &str) {
    let width = (ui.available_width() - 64.0).clamp(60.0, 560.0);
    ui.allocate_ui_with_layout(
        egui::vec2(width, 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.add(egui::Label::new(RichText::new(name).strong()).truncate())
                .on_hover_text(name);
        },
    );
}

fn render_step_diagnostics(ui: &mut egui::Ui, step: &pocketfox_core::CollectionRunStepResult) {
    if let Ok(execution) = &step.execution {
        if let Some(error) = &execution.script_error {
            ui.colored_label(Color32::LIGHT_RED, error.error.to_string());
        }
        for result in [&execution.pre_request, &execution.post_response]
            .into_iter()
            .flatten()
        {
            for test in result.tests.iter().filter(|test| !test.passed) {
                ui.colored_label(Color32::LIGHT_RED, format!("Failed · {}", test.name));
                if let Some(error) = &test.error {
                    ui.label(error);
                }
            }
        }
    }
}

fn render_step_link(
    ui: &mut egui::Ui,
    step: &pocketfox_core::CollectionRunStepResult,
    open_request: &mut Option<String>,
) {
    render_step_diagnostics(ui, step);
    if ui.small_button("Open request").clicked() {
        *open_request = Some(step.request_id.clone());
    }
}

pub(super) fn render_collection_runner(context: &egui::Context, state: &mut WorkbenchState) {
    render_plan_dialog(context, state);
    render_running_dialog(context, state);
    render_report_dialog(context, state);
}

fn render_plan_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut dialog) = state.collection_run_dialog.clone() else {
        return;
    };
    dialog.poll_data_tasks(context);
    let mut start = false;
    let mut cancel = false;
    let mut plan_changed = false;
    egui::Modal::new(egui::Id::unique("collection-run-plan"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width(720.0_f32.min(context.content_rect().width() - 64.0));
            ui.heading(format!(
                "Run {} · {}",
                dialog.scope_name, dialog.collection_name
            ));
            ui.label("Review the selected requests and their run order before starting.");
            ui.horizontal(|ui| {
                ui.label("Environment");
                let selected_environment_label = match dialog.selected_environment_ids.len() {
                    0 => "No environment".to_owned(),
                    1 => dialog
                        .selected_environment_ids
                        .iter()
                        .next()
                        .and_then(|id| {
                            dialog
                                .environments
                                .iter()
                                .find(|environment| &environment.id == id)
                                .map(|environment| environment.name.clone())
                        })
                        .unwrap_or_else(|| "1 environment".into()),
                    count => format!("{count} environments"),
                };
                ui.menu_button(selected_environment_label, |ui| {
                    if ui
                        .selectable_label(
                            dialog.selected_environment_ids.is_empty(),
                            "No environment",
                        )
                        .clicked()
                    {
                        dialog.selected_environment_ids.clear();
                        plan_changed = true;
                        ui.close();
                    }
                    ui.separator();
                    for environment in &dialog.environments {
                        let mut selected =
                            dialog.selected_environment_ids.contains(&environment.id);
                        if ui.checkbox(&mut selected, &environment.name).changed() {
                            if selected {
                                dialog
                                    .selected_environment_ids
                                    .insert(environment.id.clone());
                            } else {
                                dialog.selected_environment_ids.remove(&environment.id);
                            }
                            plan_changed = true;
                        }
                    }
                });
                if dialog.selected_environment_ids.len() > 1 {
                    ui.label(
                        RichText::new("Matrix runs sequentially for each environment")
                            .small()
                            .color(MUTED),
                    );
                }
            });
            ui.horizontal(|ui| {
                ui.label("On error");
                egui::ComboBox::from_id_salt("collection-run-failure-policy")
                    .selected_text(match dialog.failure_policy {
                        CollectionRunFailurePolicy::FailFast => "Stop on first error",
                        CollectionRunFailurePolicy::ContinueOnError => "Continue after errors",
                    })
                    .show_ui(ui, |ui| {
                        plan_changed |= ui
                            .selectable_value(
                                &mut dialog.failure_policy,
                                CollectionRunFailurePolicy::FailFast,
                                "Stop on first error",
                            )
                            .changed();
                        plan_changed |= ui
                            .selectable_value(
                                &mut dialog.failure_policy,
                                CollectionRunFailurePolicy::ContinueOnError,
                                "Continue after errors",
                            )
                            .changed();
                    });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Iteration data");
                if ui.button("Choose CSV / JSON / JSONL…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Iteration data", &["csv", "json", "jsonl", "ndjson"])
                        .pick_file()
                {
                    dialog.choose_data_file(path);
                }
                if dialog.data_file_path.is_some() && ui.button("Clear").clicked() {
                    dialog.clear_data_file();
                }
            });
            if let Some(path) = &dialog.data_file_path {
                ui.label(format!(
                    "{} · {} rows · {} selected",
                    path.display(),
                    dialog.data_row_count(),
                    dialog.selected_data_rows.len()
                ));
                if dialog.data_loading {
                    ui.label("Loading and validating iteration data…");
                } else if dialog.data_preflight_pending {
                    ui.label("Checking selected rows before the run…");
                } else if let Some(error) = &dialog.data_error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                } else {
                    ui.horizontal(|ui| {
                        if ui.small_button("Select all").clicked() {
                            dialog.selected_data_rows = (1..=dialog.data_row_count()).collect();
                            plan_changed = true;
                        }
                        if ui.small_button("Select none").clicked() {
                            dialog.selected_data_rows.clear();
                            plan_changed = true;
                        }
                    });
                    egui::ScrollArea::vertical()
                        .id_salt("run-data-rows")
                        .max_height(120.0)
                        .show_rows(ui, 22.0, dialog.data_row_count(), |ui, rows| {
                            for row_index in rows {
                                let source_index = row_index + 1;
                                let mut selected =
                                    dialog.selected_data_rows.contains(&source_index);
                                ui.horizontal(|ui| {
                                    if ui
                                        .checkbox(&mut selected, format!("Row {source_index}"))
                                        .changed()
                                    {
                                        if selected {
                                            dialog.selected_data_rows.insert(source_index);
                                        } else {
                                            dialog.selected_data_rows.remove(&source_index);
                                        }
                                        plan_changed = true;
                                    }
                                });
                            }
                        });
                }
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("run-request-order")
                .max_height(360.0)
                .show(ui, |ui| {
                    for index in 0..dialog.requests.len() {
                        let row_width = (ui.available_width() - 70.0).max(100.0);
                        ui.horizontal(|ui| {
                            ui.allocate_ui(egui::vec2(row_width, 36.0), |ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        plan_changed |= ui
                                            .checkbox(&mut dialog.requests[index].selected, "")
                                            .changed();
                                        ui.label(
                                            RichText::new(format!("{}.", index + 1))
                                                .small()
                                                .color(MUTED),
                                        );
                                        ui.label(
                                            RichText::new(&dialog.requests[index].method)
                                                .small()
                                                .strong(),
                                        );
                                        ui.add(
                                            egui::Label::new(&dialog.requests[index].name)
                                                .truncate(),
                                        )
                                        .on_hover_text(&dialog.requests[index].name);
                                    });
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&dialog.requests[index].url)
                                                .small()
                                                .monospace()
                                                .color(MUTED),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let down = ui
                                        .add_enabled(
                                            index + 1 < dialog.requests.len(),
                                            egui::Button::new("↓").small(),
                                        )
                                        .clicked();
                                    let up = ui
                                        .add_enabled(index > 0, egui::Button::new("↑").small())
                                        .clicked();
                                    if down && index + 1 < dialog.requests.len() {
                                        dialog.requests.swap(index, index + 1);
                                        plan_changed = true;
                                    }
                                    if up && index > 0 {
                                        dialog.requests.swap(index, index - 1);
                                        plan_changed = true;
                                    }
                                },
                            );
                        });
                    }
                });
            ui.separator();
            ui.label(format!(
                "{} of {} requests selected",
                dialog
                    .requests
                    .iter()
                    .filter(|request| request.selected)
                    .count(),
                dialog.requests.len()
            ));
            if plan_changed {
                dialog.refresh_preflight();
            }
            if !dialog.matrix_preflight.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt("run-matrix-preflight")
                    .max_height(140.0)
                    .show(ui, |ui| {
                        for (index, issue) in dialog.matrix_preflight.iter().enumerate() {
                            ui.push_id(("matrix-preflight", index), |ui| {
                                ui.colored_label(
                                    if issue.issue.deferred {
                                        Color32::YELLOW
                                    } else {
                                        Color32::LIGHT_RED
                                    },
                                    format!(
                                        "{} · {} · {}: {}",
                                        issue.environment_name,
                                        issue.iteration_index.map_or_else(
                                            || "request".to_owned(),
                                            |row| format!("row {row}")
                                        ),
                                        issue.issue.request_name,
                                        issue.issue.message
                                    ),
                                );
                                if let Some(plan) = &issue.issue.partial_request {
                                    ui.collapsing("Partial request", |ui| {
                                        ui.monospace(plan.to_string())
                                    });
                                }
                            });
                        }
                    });
            }
            if dialog.data_file_path.is_some() {
                if let Err(error) = &dialog.preflight {
                    ui.colored_label(Color32::LIGHT_RED, format!("Preflight failed: {error}"));
                }
                for (index, issue) in dialog.data_preflight.iter().enumerate() {
                    ui.push_id(("data-preflight", index), |ui| {
                        ui.colored_label(
                            if issue.issue.deferred {
                                Color32::YELLOW
                            } else {
                                Color32::LIGHT_RED
                            },
                            format!(
                                "Row {} · {}: {}",
                                issue.iteration_index,
                                issue.issue.request_name,
                                issue.issue.message
                            ),
                        );
                        if let Some(plan) = &issue.issue.partial_request {
                            ui.collapsing("Partial request", |ui| ui.monospace(plan.to_string()));
                        }
                    });
                }
                if dialog.data_preflight.is_empty()
                    && dialog.matrix_preflight.is_empty()
                    && dialog.data_error.is_none()
                    && dialog.data_row_count() > 0
                {
                    ui.colored_label(Color32::LIGHT_GREEN, "Preflight passed for all rows");
                }
            } else {
                match &dialog.preflight {
                    Ok(Some(preflight)) if preflight.issues.is_empty() => {
                        ui.colored_label(Color32::LIGHT_GREEN, "Preflight passed");
                    }
                    Ok(Some(preflight)) => {
                        egui::ScrollArea::vertical()
                            .id_salt("run-preflight-issues")
                            .max_height(120.0)
                            .show(ui, |ui| {
                                for (index, issue) in preflight.issues.iter().enumerate() {
                                    ui.push_id(index, |ui| {
                                        ui.colored_label(
                                            if issue.deferred {
                                                Color32::YELLOW
                                            } else {
                                                Color32::LIGHT_RED
                                            },
                                            format!(
                                                "{} · {}: {}",
                                                if issue.deferred {
                                                    "Checked during run"
                                                } else {
                                                    "Fix before run"
                                                },
                                                issue.request_name,
                                                issue.message
                                            ),
                                        );
                                        if let Some(plan) = &issue.partial_request {
                                            ui.collapsing("Partial request", |ui| {
                                                ui.monospace(plan.to_string())
                                            });
                                        }
                                    });
                                }
                            });
                    }
                    Ok(None)
                        if dialog.selected_environment_ids.len() > 1
                            && dialog.matrix_preflight.is_empty() =>
                    {
                        ui.colored_label(
                            Color32::LIGHT_GREEN,
                            "Preflight passed for all environments",
                        );
                    }
                    Ok(None) if dialog.selected_environment_ids.len() > 1 => {}
                    Ok(None) => {
                        ui.label(
                            RichText::new("Select requests to see preflight results")
                                .small()
                                .color(MUTED),
                        );
                    }
                    Err(error) => {
                        ui.colored_label(Color32::LIGHT_RED, format!("Preflight failed: {error}"));
                    }
                }
            }
            for warning in &dialog.large_file_warnings {
                ui.colored_label(Color32::YELLOW, warning.message());
            }
            ui.horizontal(|ui| {
                start = ui
                    .add_enabled(dialog.can_start(), egui::Button::new("Run selected"))
                    .clicked();
                cancel =
                    ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
    if cancel {
        state.collection_run_dialog = None;
    } else if start {
        state.collection_run_dialog = Some(dialog);
        state.start_collection_run();
    } else {
        state.collection_run_dialog = Some(dialog);
    }
}

fn render_running_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.collection_run_running {
        return;
    }
    context.request_repaint_after(std::time::Duration::from_millis(120));
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("collection-run-progress"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.heading("Collection run");
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Running requests in order…");
            });
            cancel = ui.button("Cancel run").clicked()
                || ui
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        });
    if cancel {
        state.cancel_collection_run();
    }
}

fn render_report_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(report) = state.collection_run_report.clone() else {
        return;
    };
    let mut close = false;
    let mut export = false;
    let mut open_request = None;
    if let super::super::state::CollectionRunOutput::Matrix(matrix_result) = &report.result {
        report_dialog(
            context,
            "matrix-run-report",
            format!("Environment matrix · {}", report.collection_name),
            680.0,
            |ui| {
                ui.label(format!(
                    "{} · {} environments · {} blocking preflight issues",
                    match matrix_result.status {
                        CollectionRunStatus::Completed => "Completed",
                        CollectionRunStatus::Failed => "Failed",
                        CollectionRunStatus::Cancelled => "Cancelled · partial results",
                    },
                    matrix_result.cells.len(),
                    matrix_result
                        .preflight_issues
                        .iter()
                        .filter(|issue| !issue.issue.deferred)
                        .count(),
                ));
                for issue in &matrix_result.preflight_issues {
                    ui.colored_label(
                        if issue.issue.deferred {
                            Color32::YELLOW
                        } else {
                            Color32::LIGHT_RED
                        },
                        format!(
                            "{} · {} · {}: {}",
                            issue.environment_name,
                            issue
                                .iteration_index
                                .map_or_else(|| "request".to_owned(), |row| format!("row {row}")),
                            issue.issue.request_name,
                            issue.issue.message
                        ),
                    );
                }
                super::report_policy::render(ui, &mut state.collection_run_report_policy);
                ui.horizontal(|ui| {
                    ui.label("Export format");
                    egui::ComboBox::from_id_salt("collection-matrix-report-format")
                        .selected_text(state.collection_run_report_format.label())
                        .show_ui(ui, |ui| {
                            for format in [
                                super::super::state::CollectionRunReportFormat::Json,
                                super::super::state::CollectionRunReportFormat::Jsonl,
                                super::super::state::CollectionRunReportFormat::Junit,
                                super::super::state::CollectionRunReportFormat::Html,
                            ] {
                                ui.selectable_value(
                                    &mut state.collection_run_report_format,
                                    format,
                                    format.label(),
                                );
                            }
                        });
                    export = ui
                        .add_enabled(
                            !state.collection_run_report_policy.includes_sensitive_data()
                                || state.collection_run_report_policy.reveal_sensitive,
                            egui::Button::new("Export report…"),
                        )
                        .clicked();
                });
                egui::ScrollArea::vertical()
                    .max_height(500.0)
                    .show(ui, |ui| {
                        for cell in &matrix_result.cells {
                            ui.collapsing(
                                format!(
                                    "{} · {:?}",
                                    cell.environment_name,
                                    matrix_cell_status(&cell.result)
                                ),
                                |ui| {
                                    render_matrix_cell_result(ui, &cell.result, &mut open_request);
                                },
                            );
                        }
                    });
                ui.label(
                    RichText::new("Sensitive report data is omitted unless selected above.")
                        .small()
                        .color(MUTED),
                );
                close = ui.button("Close").clicked()
                    || ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    });
            },
        );
        if let Some(request_id) = open_request {
            state.close_collection_run_report();
            state.open_saved_request(&report.collection_id, &request_id);
        } else if close {
            state.close_collection_run_report();
        }
        if export {
            match super::super::report_export::save_collection_run_report(
                &report.result,
                state.collection_run_report_format,
                &state.collection_run_report_policy,
            ) {
                Ok(Some(path)) => {
                    state.save_notice = Some(format!("Exported report to {}", path.display()));
                    state.workspace_error = None;
                }
                Ok(None) => {}
                Err(error) => state.workspace_error = Some(error),
            }
        }
        return;
    }
    if let super::super::state::CollectionRunOutput::Data(data_result) = &report.result {
        report_dialog(
            context,
            "data-run-report",
            format!("Run result · {}", report.collection_name),
            640.0,
            |ui| {
                ui.label(format!(
                    "{} · {} of {} selected rows processed ({} available) · {}",
                    match data_result.status {
                        CollectionRunStatus::Completed => "Completed",
                        CollectionRunStatus::Failed => "Failed",
                        CollectionRunStatus::Cancelled => "Cancelled · partial results",
                    },
                    data_result.iterations.len(),
                    data_result.selected_rows,
                    data_result.total_rows,
                    data_result.source_hash,
                ));
                for issue in &data_result.preflight_issues {
                    ui.colored_label(
                        Color32::LIGHT_RED,
                        format!(
                            "Row {} · {}: {}",
                            issue.iteration_index, issue.issue.request_name, issue.issue.message
                        ),
                    );
                }
                super::report_policy::render(ui, &mut state.collection_run_report_policy);
                ui.horizontal(|ui| {
                    ui.label("Export format");
                    egui::ComboBox::from_id_salt("collection-data-run-report-format")
                        .selected_text(state.collection_run_report_format.label())
                        .show_ui(ui, |ui| {
                            for format in [
                                super::super::state::CollectionRunReportFormat::Json,
                                super::super::state::CollectionRunReportFormat::Jsonl,
                                super::super::state::CollectionRunReportFormat::Junit,
                                super::super::state::CollectionRunReportFormat::Html,
                            ] {
                                ui.selectable_value(
                                    &mut state.collection_run_report_format,
                                    format,
                                    format.label(),
                                );
                            }
                        });
                    export = ui
                        .add_enabled(
                            !state.collection_run_report_policy.includes_sensitive_data()
                                || state.collection_run_report_policy.reveal_sensitive,
                            egui::Button::new("Export report…"),
                        )
                        .clicked();
                });
                egui::ScrollArea::vertical()
                    .max_height(500.0)
                    .show(ui, |ui| {
                        for iteration in &data_result.iterations {
                            ui.collapsing(
                                format!(
                                    "Iteration {} · {:?}",
                                    iteration.index, iteration.result.status
                                ),
                                |ui| {
                                    for step in &iteration.result.steps {
                                        ui.push_id((&iteration.index, &step.request_id), |ui| {
                                            ui.horizontal(|ui| {
                                                step_title(ui, &step.request_name);
                                                ui.colored_label(
                                                    if step.failed {
                                                        Color32::LIGHT_RED
                                                    } else {
                                                        Color32::LIGHT_GREEN
                                                    },
                                                    if step.failed { "Failed" } else { "Passed" },
                                                );
                                            });
                                            match &step.execution {
                                                Err(error) => {
                                                    ui.colored_label(Color32::LIGHT_RED, error);
                                                }
                                                Ok(execution) => {
                                                    if let Ok(response) = &execution.response {
                                                        ui.label(format!(
                                                            "HTTP {} · {} ms",
                                                            response.status,
                                                            response.elapsed.as_millis()
                                                        ));
                                                    }
                                                }
                                            }
                                            render_step_link(ui, step, &mut open_request);
                                        });
                                    }
                                },
                            );
                        }
                    });
                ui.label(
                    RichText::new("Sensitive report data is omitted unless selected above.")
                        .small()
                        .color(MUTED),
                );
                close = ui.button("Close").clicked()
                    || ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    });
            },
        );
        if let Some(request_id) = open_request {
            state.close_collection_run_report();
            state.open_saved_request(&report.collection_id, &request_id);
        } else if close {
            state.close_collection_run_report();
        }
        if export {
            match super::super::report_export::save_collection_run_report(
                &report.result,
                state.collection_run_report_format,
                &state.collection_run_report_policy,
            ) {
                Ok(Some(path)) => {
                    state.save_notice = Some(format!("Exported report to {}", path.display()));
                    state.workspace_error = None;
                }
                Ok(None) => {}
                Err(error) => state.workspace_error = Some(error),
            }
        }
        return;
    }
    let super::super::state::CollectionRunOutput::Single(result) = &report.result else {
        unreachable!()
    };
    report_dialog(
        context,
        "collection-run-report",
        format!("Run result · {}", report.collection_name),
        560.0,
        |ui| {
            let (label, color) = match &result.status {
                CollectionRunStatus::Completed => ("Completed", Color32::LIGHT_GREEN),
                CollectionRunStatus::Failed => ("Failed", Color32::LIGHT_RED),
                CollectionRunStatus::Cancelled => (
                    "Cancelled · partial results",
                    Color32::from_rgb(246, 196, 96),
                ),
            };
            ui.colored_label(color, RichText::new(label).strong());
            for issue in &result.preflight_issues {
                ui.colored_label(
                    if issue.deferred {
                        Color32::YELLOW
                    } else {
                        Color32::LIGHT_RED
                    },
                    format!(
                        "{} · {}: {}",
                        if issue.deferred {
                            "Deferred"
                        } else {
                            "Preflight"
                        },
                        issue.request_name,
                        issue.message
                    ),
                );
                if let Some(plan) = &issue.partial_request {
                    ui.collapsing("Partial request", |ui| ui.monospace(plan.to_string()));
                }
            }
            for warning in &result.history_warnings {
                ui.colored_label(Color32::YELLOW, format!("History: {warning}"));
            }
            super::report_policy::render(ui, &mut state.collection_run_report_policy);
            ui.horizontal(|ui| {
                ui.label("Export format");
                egui::ComboBox::from_id_salt("collection-run-report-format")
                    .selected_text(state.collection_run_report_format.label())
                    .show_ui(ui, |ui| {
                        for format in [
                            super::super::state::CollectionRunReportFormat::Json,
                            super::super::state::CollectionRunReportFormat::Jsonl,
                            super::super::state::CollectionRunReportFormat::Junit,
                            super::super::state::CollectionRunReportFormat::Html,
                        ] {
                            ui.selectable_value(
                                &mut state.collection_run_report_format,
                                format,
                                format.label(),
                            );
                        }
                    });
                export = ui
                    .add_enabled(
                        !state.collection_run_report_policy.includes_sensitive_data()
                            || state.collection_run_report_policy.reveal_sensitive,
                        egui::Button::new("Export report…"),
                    )
                    .clicked();
            });
            ui.label(
                RichText::new("Sensitive report data is omitted unless selected above.")
                    .small()
                    .color(MUTED),
            );
            egui::ScrollArea::vertical()
                .max_height(400.0)
                .show(ui, |ui| {
                    for step in &result.steps {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                step_title(ui, &step.request_name);
                                ui.label(
                                    RichText::new(if step.failed { "Failed" } else { "Passed" })
                                        .color(if step.failed {
                                            Color32::LIGHT_RED
                                        } else {
                                            Color32::LIGHT_GREEN
                                        }),
                                );
                            });
                            ui.label(
                                RichText::new(format!(
                                    "{} · {}",
                                    step.request_id, step.source_revision_hash
                                ))
                                .small()
                                .color(MUTED),
                            );
                            match &step.execution {
                                Err(error) => {
                                    ui.colored_label(Color32::LIGHT_RED, error);
                                }
                                Ok(execution) => {
                                    if let Ok(response) = &execution.response {
                                        ui.label(format!(
                                            "HTTP {} · {} ms",
                                            response.status,
                                            response.elapsed.as_millis()
                                        ));
                                    } else if let Err(error) = &execution.response {
                                        ui.colored_label(Color32::LIGHT_RED, error);
                                    }
                                    ui.label(format!(
                                        "{} execution events",
                                        execution.events.len()
                                    ));
                                }
                            }
                            render_step_link(ui, step, &mut open_request);
                        });
                    }
                });
            close = ui.button("Close").clicked()
                || ui
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        },
    );
    if let Some(request_id) = open_request {
        state.close_collection_run_report();
        state.open_saved_request(&report.collection_id, &request_id);
    } else if close {
        state.close_collection_run_report();
    }
    if export {
        match super::super::report_export::save_collection_run_report(
            &report.result,
            state.collection_run_report_format,
            &state.collection_run_report_policy,
        ) {
            Ok(Some(path)) => {
                state.save_notice = Some(format!("Exported report to {}", path.display()));
                state.workspace_error = None;
            }
            Ok(None) => {}
            Err(error) => state.workspace_error = Some(error),
        }
    }
}

#[cfg(test)]
mod report_tests {
    use super::*;

    #[test]
    fn report_dialog_keeps_short_report_controls_in_the_window() {
        let context = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 360.0));
        let mut close_rect = egui::Rect::NOTHING;
        for _ in 0..10 {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        report_dialog(
                            ui.ctx(),
                            "test-run-report",
                            "Run result · A very long collection name ".repeat(5),
                            560.0,
                            |ui| {
                                ui.label("Completed");
                                close_rect = ui.button("Close").rect;
                            },
                        );
                    },
                )
                .drop_without_applying_deltas();
        }
        assert!(screen.contains_rect(close_rect));
    }

    #[test]
    fn failed_assertion_shows_details_and_opens_its_request() {
        let script = pocketfox_core::execute_script(
            "pm.test('Expected failure', () => { pm.expect(1).to.equal(2); });",
            Default::default(),
            Default::default(),
        )
        .unwrap();
        let step = pocketfox_core::CollectionRunStepResult {
            request_id: "request-1".into(),
            request_name: "Example".into(),
            source_revision_hash: "revision".into(),
            failed: true,
            execution: Ok(pocketfox_core::ScriptedHttpExecution {
                correlation_id: "test".into(),
                events: Vec::new(),
                request: pocketfox_core::HttpRequest::new(
                    pocketfox_core::HttpMethod::Get,
                    "http://localhost",
                ),
                response: Err("test".into()),
                variables: Default::default(),
                variable_scopes: Default::default(),
                pre_request: None,
                post_response: Some(script),
                script_error: None,
            }),
        };
        let context = egui::Context::default();
        let mut open = None;
        let mut frame = |events| {
            let output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    render_step_link(ui, &step, &mut open);
                },
            );
            let mut button = None;
            let mut failure = false;
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape {
                    match text.galley.text() {
                        "Open request" => button = Some(text.visual_bounding_rect().center()),
                        "Failed · Expected failure" => failure = true,
                        _ => {}
                    }
                }
            }
            output.drop_without_applying_deltas();
            (button, failure)
        };
        let (button, failure) = frame(vec![]);
        assert!(failure);
        let pos = button.expect("open request button");
        frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        frame(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(open.as_deref(), Some("request-1"));
    }
}

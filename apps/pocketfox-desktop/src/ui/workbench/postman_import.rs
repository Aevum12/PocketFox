use eframe::egui::{self, RichText};

use super::super::{state::WorkbenchState, theme::MUTED};

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.postman_import.open {
        return;
    }
    let mut open = true;
    super::import_dialog::show(context, "postman-collection-import", 600.0, |ui| {
        ui.heading("Import Postman collection");
        ui.add_space(8.0);
        if let Some((name, requests, folders, variables, issues)) =
            state.postman_import.completed.as_ref().map(|result| {
                (
                    result.collection.name.clone(),
                    result.imported_requests,
                    result.imported_folders,
                    result.imported_collection_variables,
                    result.issues.clone(),
                )
            })
        {
            ui.heading(format!("Imported {name}"));
            ui.label(format!(
                "{} requests · {} folders · {} collection variables",
                requests, folders, variables
            ));
            render_issues(ui, &issues);
            if ui.button("Done").clicked() {
                state.postman_import.open = false;
                state.postman_import.completed = None;
                state.postman_import.preview = None;
                state.postman_import.reviewed_source = None;
                state.postman_import.path = None;
                state.save_notice = Some(format!("Imported {name}"));
            }
            return;
        }

        ui.label(
            "Import a Postman Collection Format v2.1 JSON file into a new workspace collection.",
        );
        ui.horizontal_wrapped(|ui| {
            let label = state
                .postman_import
                .path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "No file selected".into());
            ui.label(RichText::new(label).small().color(MUTED));
            if ui
                .add_enabled(
                    state.postman_import.pending.is_none(),
                    egui::Button::new("Choose JSON file"),
                )
                .clicked()
            {
                state.pick_postman_file(context);
            }
        });

        if let Some(preview) = &state.postman_import.preview {
            ui.separator();
            ui.heading(&preview.name);
            ui.label(format!(
                "Script compatibility profile v{}",
                preview.script_compatibility_profile_version
            ));
            ui.label(format!(
                "{} requests · {} folders · {} collection variables",
                preview.request_count,
                preview.folder_count,
                preview.imported_collection_variable_count
            ));
            if !preview.description.is_empty() {
                ui.label(&preview.description);
            }
            render_issues(ui, &preview.unsupported);
            ui.add_space(8.0);
            let button_text = if preview.unsupported.is_empty() {
                "Import into workspace"
            } else {
                "Import after reviewing findings"
            };
            if ui
                .add_enabled(
                    state.postman_import.pending.is_none(),
                    egui::Button::new(button_text),
                )
                .clicked()
            {
                state.confirm_postman_import(context);
            }
        }

        if state.postman_import.pending.is_some() {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading or importing collection…");
            });
        }
        if let Some(error) = &state.postman_import.error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
        ui.separator();
        if super::import_dialog::cancel(ui, state.postman_import.pending.is_some()) {
            open = false;
        }
    });
    state.postman_import.open = open && state.postman_import.open;
}

pub(super) fn render_environment(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.postman_import.environment.open {
        return;
    }
    let mut open = true;
    super::import_dialog::show(context, "postman-environment-import", 560.0, |ui| {
        ui.heading("Import Postman environment");
        ui.add_space(8.0);
        if let Some((name, count, issues)) = state
            .postman_import
            .environment
            .completed
            .as_ref()
            .map(|result| {
                (
                    result.environment.name.clone(),
                    result.imported_variable_count,
                    result.issues.clone(),
                )
            })
        {
            ui.heading(format!("Imported {name}"));
            ui.label(format!(
                "{} variables added to the active collection",
                count
            ));
            ui.label("Select the imported environment in the request bar when you want to use it.");
            render_issues(ui, &issues);
            if ui.button("Done").clicked() {
                state.postman_import.environment.open = false;
                state.postman_import.environment.completed = None;
                state.postman_import.environment.preview = None;
                state.postman_import.environment.reviewed_source = None;
                state.postman_import.environment.path = None;
                state.save_notice = Some(format!("Imported environment {name}"));
            }
            return;
        }

        ui.label("Import variables into a new environment owned by the active collection.");
        ui.horizontal_wrapped(|ui| {
            let label = state
                .postman_import
                .environment
                .path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "No file selected".into());
            ui.label(RichText::new(label).small().color(MUTED));
            if ui
                .add_enabled(
                    state.postman_import.environment.pending.is_none(),
                    egui::Button::new("Choose JSON file"),
                )
                .clicked()
            {
                state.pick_postman_environment_file(context);
            }
        });

        if let Some(preview) = &state.postman_import.environment.preview {
            ui.separator();
            ui.heading(&preview.name);
            ui.label(format!(
                "{} variables will be imported",
                preview.imported_variable_count
            ));
            render_issues(ui, &preview.unsupported);
            if ui
                .add_enabled(
                    state.postman_import.environment.pending.is_none(),
                    egui::Button::new(if preview.unsupported.is_empty() {
                        "Import environment"
                    } else {
                        "Import after reviewing exclusions"
                    }),
                )
                .clicked()
            {
                state.confirm_postman_environment_import(context);
            }
        }

        if state.postman_import.environment.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading or importing environment…");
            });
        }
        if let Some(error) = &state.postman_import.environment.error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
        ui.separator();
        if super::import_dialog::cancel(ui, state.postman_import.environment.pending.is_some()) {
            open = false;
        }
    });
    state.postman_import.environment.open = open && state.postman_import.environment.open;
}

fn render_issues(ui: &mut egui::Ui, issues: &[pocketfox_core::PostmanImportIssue]) {
    ui.add_space(8.0);
    if issues.is_empty() {
        ui.label(RichText::new("No exclusions were detected.").color(MUTED));
        return;
    }
    ui.label(RichText::new(format!("Review {} notes before importing", issues.len())).strong());
    for issue in issues {
        ui.group(|ui| {
            ui.label(RichText::new(&issue.path).small().color(MUTED));
            ui.label(&issue.message);
        });
    }
}

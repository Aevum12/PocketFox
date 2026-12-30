use crate::ui::{state::WorkbenchState, theme::MUTED};
use eframe::egui::{self, RichText};

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.curl_import.open {
        return;
    }
    let mut open = true;
    super::import_dialog::show(context, "curl-import-dialog", 600.0, |ui| {
        ui.heading("Import cURL command");
        ui.add_space(8.0);
        if let Some((request_name, request_id)) = state
            .curl_import
            .completed
            .as_ref()
            .map(|result| (result.request.name.clone(), result.request.id.clone()))
        {
            ui.heading("Request imported");
            ui.label(format!("{request_name} · {request_id}"));
            if ui.button("Done").clicked() {
                state.curl_import.open = false;
                state.curl_import.completed = None;
                state.curl_import.preview = None;
                state.curl_import.reviewed_source = None;
                state.curl_import.source.clear();
            }
            return;
        }

        ui.label("Paste a cURL command or load it from a text file. The command is parsed locally and is never executed.");
        let source_edit = ui.add(
            egui::TextEdit::multiline(&mut state.curl_import.source)
                .font(egui::TextStyle::Monospace)
                .hint_text("curl https://example.com/api")
                .desired_rows(9)
                .desired_width(f32::INFINITY),
        );
        if source_edit.changed() {
            state.curl_import.error = None;
        }
        ui.horizontal(|ui| {
            if ui.button("Load command file").clicked() {
                state.load_curl_file();
            }
            if ui
                .add_enabled(
                    state.curl_import.pending.is_none()
                        && !state.curl_import.source.trim().is_empty(),
                    egui::Button::new("Preview"),
                )
                .clicked()
            {
                state.preview_curl_source(context);
            }
        });
        if let Some(preview) = state.curl_import.preview.clone() {
            let current = state.curl_import.reviewed_source.as_deref()
                == Some(state.curl_import.source.as_str());
            ui.separator();
            if !current {
                ui.colored_label(
                    egui::Color32::YELLOW,
                    "Command changed. Refresh the preview before importing.",
                );
            }
            ui.heading(&preview.name);
            ui.label(format!(
                "{} {} · {} body · {} local file references",
                preview.method, preview.url, preview.body_kind, preview.file_count
            ));
            if !preview.header_names.is_empty() {
                ui.label(format!("Headers: {}", preview.header_names.join(", ")));
            }
            render_issues(ui, &preview.issues);
            let collections = state
                .workspace
                .as_ref()
                .ok()
                .map_or_else(Vec::new, |workspace| {
                    workspace
                        .collections
                        .iter()
                        .map(|collection| (collection.id.clone(), collection.name.clone()))
                        .collect()
                });
            ui.horizontal(|ui| {
                ui.label("Target collection");
                let selected = collections
                    .iter()
                    .find(|(id, _)| Some(id) == state.curl_import.target_collection_id.as_ref())
                    .map_or("Select collection", |(_, name)| name.as_str());
                egui::ComboBox::from_id_salt("curl-target-collection")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (id, name) in &collections {
                            ui.selectable_value(
                                &mut state.curl_import.target_collection_id,
                                Some(id.clone()),
                                name,
                            );
                        }
                    });
            });
            if collections.is_empty() {
                ui.label("Create a collection before importing.");
            }
            let target_available = collections
                .iter()
                .any(|(id, _)| Some(id) == state.curl_import.target_collection_id.as_ref());
            ui.add_enabled_ui(
                current && target_available && state.curl_import.pending.is_none(),
                |ui| {
                    if ui
                        .button(if preview.issues.is_empty() {
                            "Import into selected collection"
                        } else {
                            "Import after reviewing exclusions"
                        })
                        .clicked()
                    {
                        state.confirm_curl_import(context);
                    }
                },
            );
        }

        if state.curl_import.pending.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Parsing or saving request…");
            });
        }
        if let Some(error) = &state.curl_import.error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
        ui.separator();
        if super::import_dialog::cancel(ui, state.curl_import.pending.is_some()) {
            open = false;
        }
    });
    state.curl_import.open = open && state.curl_import.open;
}

fn render_issues(ui: &mut egui::Ui, issues: &[pocketfox_core::CurlImportIssue]) {
    ui.add_space(8.0);
    if issues.is_empty() {
        ui.label(RichText::new("No excluded options were detected.").color(MUTED));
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

#[cfg(test)]
mod tests {
    use super::{WorkbenchState, render};
    use eframe::egui;

    #[test]
    fn editing_a_reviewed_command_marks_the_preview_stale() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        let source = "curl https://example.com/api";
        state.curl_import.open = true;
        state.curl_import.source = source.into();
        state.curl_import.reviewed_source = Some(source.into());
        state.curl_import.preview = Some(pocketfox_core::preview_curl_import(source).unwrap());
        for changed in [false, true] {
            if changed {
                state.curl_import.source.push_str("/changed");
            }
            let mut warning = false;
            for _ in 0..4 {
                let output = context.run_ui(Default::default(), |ui| render(ui.ctx(), &mut state));
                warning |= output.shapes.iter().any(|shape| {
                    matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text().contains("Refresh the preview"))
                });
                output.drop_without_applying_deltas();
            }
            assert_eq!(warning, changed);
        }
    }
}

use crate::ui::state::WorkbenchState;
use eframe::egui::{self, Color32, RichText};

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(source_file) = state.workspace_assets.add_source_file.clone() else {
        return;
    };
    let collection_name = state
        .workspace
        .as_ref()
        .ok()
        .and_then(|workspace| {
            workspace.collections.iter().find(|collection| {
                Some(collection.id.as_str()) == state.workspace_assets.collection_id.as_deref()
            })
        })
        .map(|collection| collection.name.clone())
        .unwrap_or_else(|| "Selected collection".into());
    egui::Modal::new(egui::Id::unique("add-collection-file"))
        .frame(super::super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 440.0));
            ui.heading("Add file to collection");
            ui.label(format!("Collection: {collection_name}"));
            ui.label(
                RichText::new(format!("Source: {}", source_file.display()))
                    .small()
                    .color(Color32::GRAY),
            );
            ui.add_space(8.0);
            ui.label("Collection-relative destination");
            crate::ui::theme::text_edit(
                ui,
                egui::TextEdit::singleline(&mut state.workspace_assets.add_asset_path)
                    .desired_width(f32::INFINITY),
                true,
            );
            ui.label(
                RichText::new("The file will be copied. The selected source path is not saved.")
                    .small()
                    .color(Color32::GRAY),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let copying = state.workspace_assets.add_pending.is_some();
                if ui
                    .add_enabled(!copying, egui::Button::new("Copy into collection"))
                    .clicked()
                {
                    let size = std::fs::metadata(&source_file)
                        .map(|metadata| metadata.len())
                        .unwrap_or_default();
                    let threshold = state
                        .workspace
                        .as_ref()
                        .ok()
                        .and_then(|workspace| {
                            pocketfox_core::asset_warning_policy(&workspace.root).ok()
                        })
                        .map(|policy| policy.threshold_mib.saturating_mul(1024 * 1024))
                        .unwrap_or(0);
                    let confirm_large = threshold > 0 && size >= threshold;
                    let confirmed = !confirm_large
                        || rfd::MessageDialog::new()
                            .set_title("Large file")
                            .set_description(format!(
                                "This file is {size} bytes. Copy it into the collection anyway?"
                            ))
                            .set_buttons(rfd::MessageButtons::YesNo)
                            .show()
                            == rfd::MessageDialogResult::Yes;
                    if confirmed {
                        state.add_asset(confirm_large);
                    }
                }
                if ui
                    .add_enabled(!copying, egui::Button::new("Cancel"))
                    .clicked()
                    || (!copying && ui.input(|i| i.key_pressed(egui::Key::Escape)))
                {
                    state.workspace_assets.add_source_file = None;
                }
            });
        });
}

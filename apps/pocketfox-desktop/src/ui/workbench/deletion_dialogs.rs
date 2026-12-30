use eframe::egui::{self, Color32, RichText};

use crate::ui::state::WorkbenchState;
use crate::ui::theme::destructive_actions;

pub(super) fn render_request_delete_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(dialog) = state.request_delete_dialog.clone() else {
        return;
    };
    let blocked = state.request_delete_blocker();
    let mut confirm = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("delete-request-dialog"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 480.0));
            ui.heading("Delete request");
            ui.add_space(8.0);
            ui.label(RichText::new(format!("Delete ‘{}’?", dialog.preview.request.name)).strong());
            ui.colored_label(Color32::from_rgb(246, 196, 96), "This also deletes child files no longer used elsewhere, latest response, run history, and saved examples. Files still used by another request are kept.");
            ui.label(format!("{} child items will be deleted.", dialog.preview.child_count()));
            ui.spacing_mut().scroll.floating = false;
            egui::ScrollArea::vertical().id_salt("delete-request-children")
                .max_height((context.content_rect().height() - 260.0).clamp(64.0, 180.0)).show(ui, |ui| {
                for child in &dialog.preview.children {
                    ui.label(format!("{} · {}", child.kind.label(), child.path.display()));
                }
            });
            if blocked {
                ui.colored_label(Color32::LIGHT_RED, "Save or close this request’s open tabs before deleting it.");
            }
            (confirm, cancel) = destructive_actions(ui, "Delete request and child items", !blocked);
            cancel |= ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        });
    if cancel {
        state.request_delete_dialog = None;
    } else if confirm {
        state.delete_request_from_dialog();
    }
}

pub(super) fn render_folder_delete_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(dialog) = state.folder_delete_dialog.clone() else {
        return;
    };
    let blocked = state.folder_delete_blocker();
    let mut confirm = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("delete-folder-dialog"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 480.0));
            ui.heading("Delete folder");
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("Delete ‘{}’ and everything inside?", dialog.preview.folder_name()))
                    .strong(),
            );
            ui.colored_label(
                Color32::from_rgb(246, 196, 96),
                "Saved requests and their unused files, latest responses, run history, and saved examples inside this folder will also be deleted. Files still used outside it are kept.",
            );
            ui.label(format!(
                "{} folders, {} requests, and {} associated items will be deleted.",
                dialog.preview.folder_count(),
                dialog.preview.request_count(),
                dialog.preview.child_count()
            ));
            ui.spacing_mut().scroll.floating = false;
            egui::ScrollArea::vertical().id_salt("delete-folder-children")
                .max_height((context.content_rect().height() - 280.0).clamp(64.0, 220.0)).show(ui, |ui| {
                for folder in dialog.preview.nested_folders() {
                    ui.label(format!("Folder · {folder}"));
                }
                for request in dialog.preview.requests() {
                    ui.label(format!("Request · {}", request.request.name));
                    for child in &request.children {
                        ui.label(format!("  {} · {}", child.kind.label(), child.path.display()));
                    }
                }
                for path in dialog.preview.shared_asset_files() {
                    ui.label(format!(
                        "Request file used inside this folder · {}",
                        path.display()
                    ));
                }
            });
            if blocked {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    "Save or close modified or running request tabs inside this folder before deleting it.",
                );
            }
            (confirm, cancel) = destructive_actions(ui, "Delete folder and contents", !blocked);
            cancel |= ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        });
    if cancel {
        state.folder_delete_dialog = None;
    } else if confirm {
        state.delete_folder_from_dialog();
    }
}

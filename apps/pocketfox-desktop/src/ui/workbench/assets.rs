use crate::ui::{state::WorkbenchState, theme::MUTED};
use eframe::egui::{self, Color32, RichText};
use pocketfox_core::{WorkspaceAsset, WorkspaceAssetKind, WorkspaceAssetStatus};

mod add_dialog;

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.workspace_assets.open {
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
    let visible = state.workspace_assets.assets.as_ref().map(|assets| {
        assets
            .iter()
            .filter(|asset| {
                state
                    .workspace_assets
                    .collection_id
                    .as_ref()
                    .is_none_or(|id| id == &asset.collection_id)
                    && state
                        .workspace_assets
                        .status
                        .as_deref()
                        .is_none_or(|status| status == status_label(asset.status))
            })
            .cloned()
            .collect::<Vec<_>>()
    });
    let mut close = false;
    egui::Modal::new(egui::Id::unique("workspace-assets"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            let width = (context.content_rect().width() - 64.0).clamp(220.0, 1060.0);
            ui.set_width(width);
            ui.heading("Workspace assets");
            let height = (context.content_rect().height() - 145.0).clamp(80.0, 580.0);
            egui::ScrollArea::vertical()
                .id_salt("workspace-assets-content")
                .max_height(height)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Collection files and saved response bodies")
                                .small()
                                .color(MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Refresh").clicked() {
                                state.refresh_workspace_assets();
                            }
                            let can_add = state.workspace_assets.collection_id.is_some();
                            if ui
                                .add_enabled(can_add, egui::Button::new("Add file…"))
                                .on_hover_text(
                                    "Explicitly copy a local file into the selected collection",
                                )
                                .clicked()
                                && let Some(source) = rfd::FileDialog::new().pick_file()
                            {
                                state.start_add_asset(source);
                            }
                        });
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label("Collection");
                        let selected_name = state
                            .workspace_assets
                            .collection_id
                            .as_ref()
                            .and_then(|id| {
                                collections.iter().find(|(candidate, _)| candidate == id)
                            })
                            .map(|(_, name)| name.as_str())
                            .unwrap_or("All collections");
                        egui::ComboBox::from_id_salt("workspace-assets-collection")
                            .selected_text(selected_name)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        state.workspace_assets.collection_id.is_none(),
                                        "All collections",
                                    )
                                    .clicked()
                                {
                                    state.workspace_assets.collection_id = None;
                                }
                                for (id, name) in &collections {
                                    if ui
                                        .selectable_label(
                                            state.workspace_assets.collection_id.as_ref()
                                                == Some(id),
                                            name,
                                        )
                                        .clicked()
                                    {
                                        state.workspace_assets.collection_id = Some(id.clone());
                                    }
                                }
                            });
                        ui.label("State");
                        egui::ComboBox::from_id_salt("workspace-assets-status")
                            .selected_text(
                                state
                                    .workspace_assets
                                    .status
                                    .as_deref()
                                    .unwrap_or("Any state"),
                            )
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        state.workspace_assets.status.is_none(),
                                        "Any state",
                                    )
                                    .clicked()
                                {
                                    state.workspace_assets.status = None;
                                }
                                for label in [
                                    "Available",
                                    "Missing",
                                    "Unsafe",
                                    "Integrity mismatch",
                                    "Unreadable",
                                ] {
                                    if ui
                                        .selectable_label(
                                            state.workspace_assets.status.as_deref() == Some(label),
                                            label,
                                        )
                                        .clicked()
                                    {
                                        state.workspace_assets.status = Some(label.into());
                                    }
                                }
                            });
                    });
                    ui.separator();

                    if let Some(error) = &state.workspace_assets.error {
                        ui.colored_label(Color32::LIGHT_RED, error);
                    } else if let Some(message) = &state.workspace_assets.restore_message {
                        match message {
                            Ok(message) => {
                                ui.label(RichText::new(message).color(egui::Color32::LIGHT_GREEN))
                            }
                            Err(error) => ui.colored_label(Color32::LIGHT_RED, error),
                        };
                    }
                    if state.workspace_assets.restore_pending.is_some() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Restoring selected file into the collection…");
                        });
                    }
                    if state.workspace_assets.error.is_none()
                        && state.workspace_assets.pending.is_some()
                    {
                        ui.spinner();
                        ui.label("Reading collection assets…");
                    } else if let Some(assets) = &visible {
                        ui.label(format!("{} assets", assets.len()));
                        ui.add_space(6.0);
                        if width < 720.0 {
                            egui::ScrollArea::vertical()
                                .id_salt("workspace-assets-list")
                                .max_height(180.0)
                                .show(ui, |ui| render_asset_list(ui, assets, state));
                            ui.separator();
                            render_asset_details(ui, assets, state);
                        } else {
                            ui.columns(2, |columns| {
                                egui::ScrollArea::vertical()
                                    .id_salt("workspace-assets-list")
                                    .max_height(height * 0.7)
                                    .show(&mut columns[0], |ui| {
                                        render_asset_list(ui, assets, state)
                                    });
                                columns[0].separator();
                                render_asset_details(&mut columns[1], assets, state);
                            });
                        }
                    }
                });
            ui.separator();
            close = ui.button("Close").clicked()
                || (state.workspace_assets.add_source_file.is_none()
                    && ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    }));
        });
    state.workspace_assets.open = !close;
    add_dialog::render(context, state);
}

fn render_asset_list(ui: &mut egui::Ui, assets: &[WorkspaceAsset], state: &mut WorkbenchState) {
    for asset in assets {
        let selected = state.workspace_assets.selected_path.as_deref() == Some(asset.path.as_str())
            && state.workspace_assets.selected_collection_id.as_deref()
                == Some(asset.collection_id.as_str());
        let label = format!(
            "{}  ·  {}\n{}",
            status_symbol(asset.status),
            asset.path,
            asset.collection_name
        );
        if ui.selectable_label(selected, label).clicked() {
            state.workspace_assets.selected_path = Some(asset.path.clone());
            state.workspace_assets.selected_collection_id = Some(asset.collection_id.clone());
            state.workspace_assets.move_destination.clear();
        }
    }
    if assets.is_empty() {
        ui.label(RichText::new("No assets match these filters.").color(MUTED));
    }
}

fn render_asset_details(ui: &mut egui::Ui, assets: &[WorkspaceAsset], state: &mut WorkbenchState) {
    let Some(asset) = assets
        .iter()
        .find(|asset| {
            Some(asset.path.as_str()) == state.workspace_assets.selected_path.as_deref()
                && Some(asset.collection_id.as_str())
                    == state.workspace_assets.selected_collection_id.as_deref()
        })
        .cloned()
    else {
        ui.label(RichText::new("Select an asset to inspect its details.").color(MUTED));
        return;
    };
    ui.heading(&asset.path);
    ui.label(format!(
        "{} · {} · {}",
        asset.collection_name,
        kind_label(asset.kind),
        status_label(asset.status)
    ));
    ui.add_space(12.0);
    ui.label(format!(
        "Size: {}",
        asset
            .size_bytes
            .map(format_bytes)
            .unwrap_or_else(|| "Unavailable".into())
    ));
    ui.label("SHA-256");
    ui.monospace(asset.sha256.as_deref().unwrap_or("Unavailable"));
    ui.add_space(16.0);
    ui.heading("Known uses");
    if asset.usages.is_empty() {
        ui.label(RichText::new("No saved request references this file.").color(MUTED));
    } else {
        for usage in &asset.usages {
            ui.label(RichText::new(&usage.request_name).strong());
            ui.label(RichText::new(&usage.description).small().color(MUTED));
        }
    }
    ui.add_space(16.0);
    if asset.status == WorkspaceAssetStatus::Missing {
        let restoring = state.workspace_assets.restore_pending.is_some();
        if ui
            .add_enabled(!restoring, egui::Button::new("Locate file…"))
            .clicked()
            && let Some(source) = rfd::FileDialog::new().pick_file()
        {
            let size = std::fs::metadata(&source)
                .map(|metadata| metadata.len())
                .unwrap_or_default();
            let threshold = state
                .workspace
                .as_ref()
                .ok()
                .and_then(|workspace| pocketfox_core::asset_warning_policy(&workspace.root).ok())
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
                state.restore_missing_asset(
                    asset.collection_id.clone(),
                    asset.path.clone(),
                    source,
                    confirm_large,
                );
            }
        }
        ui.label(
            RichText::new("The selected file will be copied to this collection-relative path.")
                .small()
                .color(MUTED),
        );
    } else {
        ui.label(RichText::new("Move within this collection").strong());
        crate::ui::theme::text_edit(
            ui,
            egui::TextEdit::singleline(&mut state.workspace_assets.move_destination)
                .hint_text("request-files/new-name.bin")
                .desired_width(f32::INFINITY),
            true,
        );
        let moving = state.workspace_assets.move_pending.is_some();
        if ui
            .add_enabled(
                !moving && !asset.usages.is_empty(),
                egui::Button::new("Move and update requests"),
            )
            .clicked()
        {
            let usages = asset
                .usages
                .iter()
                .map(|usage| usage.request_name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let confirmed = rfd::MessageDialog::new()
                .set_title("Move collection asset")
                .set_description(format!(
                    "Move this file inside {} and update references in: {usages}?",
                    asset.collection_name
                ))
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes;
            if confirmed {
                state.move_asset(asset.collection_id.clone(), asset.path.clone());
            }
        }
        if moving {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Updating request references…");
            });
        }
        ui.label(
            RichText::new(if asset.kind == WorkspaceAssetKind::ResponseExampleBody {
                "Response bodies must stay inside their existing example directory."
            } else {
                "Moving to another collection is not supported."
            })
            .small()
            .color(MUTED),
        );
    }
}

fn kind_label(kind: WorkspaceAssetKind) -> &'static str {
    match kind {
        WorkspaceAssetKind::RequestFile => "Request file",
        WorkspaceAssetKind::ResponseExampleBody => "Response example body",
    }
}

fn status_label(status: WorkspaceAssetStatus) -> &'static str {
    match status {
        WorkspaceAssetStatus::Available => "Available",
        WorkspaceAssetStatus::Missing => "Missing",
        WorkspaceAssetStatus::Unsafe => "Unsafe",
        WorkspaceAssetStatus::IntegrityMismatch => "Integrity mismatch",
        WorkspaceAssetStatus::Unreadable => "Unreadable",
    }
}

fn status_symbol(status: WorkspaceAssetStatus) -> &'static str {
    match status {
        WorkspaceAssetStatus::Available => "●",
        WorkspaceAssetStatus::Missing => "!",
        WorkspaceAssetStatus::Unsafe => "×",
        WorkspaceAssetStatus::IntegrityMismatch => "≠",
        WorkspaceAssetStatus::Unreadable => "?",
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_the_add_dialog_before_workspace_assets() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.workspace_assets.open = true;
        state.workspace_assets.assets = Some(Vec::new());
        state.workspace_assets.add_source_file = Some("fixture.txt".into());
        for expected_open in [true, false] {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480.0, 360.0),
                        )),
                        events: vec![egui::Event::Key {
                            key: egui::Key::Escape,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    },
                    |ui| render(ui.ctx(), &mut state),
                )
                .drop_without_applying_deltas();
            assert!(state.workspace_assets.add_source_file.is_none());
            assert_eq!(state.workspace_assets.open, expected_open);
        }
    }
}

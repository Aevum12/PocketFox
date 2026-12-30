use eframe::egui;

use super::super::{state::WorkbenchState, theme::text_edit};

pub(super) use super::super::theme::dialog_frame;

pub(in crate::ui) fn focus_dialog_input(
    context: &egui::Context,
    input: &egui::Response,
    name: &str,
    focus: &mut bool,
) {
    if !std::mem::take(focus) {
        return;
    }
    input.request_focus();
    if let Some(mut edit_state) = egui::TextEdit::load_state(context, input.id) {
        edit_state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::end_of_str(name),
            )));
        edit_state.store(context, input.id);
    }
}

pub(super) fn render_collection_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut name) = state.collection_dialog.clone() else {
        return;
    };
    let renaming = state.collection_rename_id.is_some();
    let mut submit = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("collection-name-dialog"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 360.0));
            ui.heading(if renaming {
                "Rename collection"
            } else {
                "New collection"
            });
            ui.add_space(12.0);
            ui.label("Collection name");
            let input = text_edit(
                ui,
                egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY),
                true,
            );
            focus_dialog_input(context, &input, &name, &mut state.dialog_input_focus);
            ui.horizontal(|ui| {
                submit = ui
                    .button(if renaming { "Save" } else { "Create" })
                    .clicked()
                    || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel =
                    ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
    if cancel {
        state.collection_dialog = None;
        state.collection_rename_id = None;
    } else if submit {
        state.collection_dialog = Some(name);
        if renaming {
            state.rename_collection_from_dialog();
        } else {
            state.create_collection_from_dialog();
        }
    } else {
        state.collection_dialog = Some(name);
    }
}

pub(super) fn render_secret_leak_review(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(review) = state.secret_leak_review.as_mut() else {
        return;
    };
    let mut confirm = false;
    let mut cancel = false;
    let all_confirmed = review
        .confirmed_false_positives
        .iter()
        .all(|confirmed| *confirmed);
    egui::Modal::new(egui::Id::unique("secret-leak-review"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 560.0));
            ui.heading("Possible secrets in request");
            ui.label("Review every occurrence. Matched text is hidden.");
            egui::ScrollArea::vertical()
                .max_height((context.content_rect().height() - 190.0).clamp(64.0, 300.0))
                .show(ui, |ui| {
                    for (index, finding) in review.findings.iter().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(
                                &mut review.confirmed_false_positives[index],
                                format!(
                                    "I confirm occurrence {} is a false positive: {} · {} (bytes {}–{})",
                                    index + 1,
                                    finding.rule_id,
                                    finding.path,
                                    finding.start,
                                    finding.end
                                ),
                            );
                        });
                    }
                });
            if let Some(error) = &state.workspace_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.horizontal(|ui| {
                confirm = ui
                    .add_enabled(all_confirmed, egui::Button::new("Save after review"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
    if cancel {
        state.secret_leak_review = None;
        state.workspace_error = None;
    } else if confirm {
        state.confirm_secret_leak_review();
    }
}

pub(super) fn render_request_rename_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut dialog) = state.request_rename_dialog.clone() else {
        return;
    };
    let mut submit = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("rename-request-dialog"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 360.0));
            ui.heading("Rename request");
            ui.add_space(12.0);
            ui.label("Request name");
            let input = text_edit(
                ui,
                egui::TextEdit::singleline(&mut dialog.name).desired_width(f32::INFINITY),
                true,
            );
            focus_dialog_input(context, &input, &dialog.name, &mut state.dialog_input_focus);
            ui.horizontal(|ui| {
                submit = ui.button("Save").clicked()
                    || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel =
                    ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
    if cancel {
        state.request_rename_dialog = None;
    } else if submit {
        state.request_rename_dialog = Some(dialog);
        state.rename_request_from_dialog();
    } else {
        state.request_rename_dialog = Some(dialog);
    }
}

pub(super) fn render_folder_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut dialog) = state.collection_folder_dialog.clone() else {
        return;
    };
    let renaming = dialog.folder_id.is_some();
    let mut submit = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("folder-name-dialog"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 360.0));
            ui.heading(if renaming {
                "Rename folder"
            } else {
                "New folder"
            });
            ui.add_space(12.0);
            ui.label("Folder name");
            let response = text_edit(
                ui,
                egui::TextEdit::singleline(&mut dialog.name).desired_width(f32::INFINITY),
                true,
            );
            focus_dialog_input(
                context,
                &response,
                &dialog.name,
                &mut state.dialog_input_focus,
            );
            ui.horizontal(|ui| {
                submit = ui
                    .button(if renaming { "Save" } else { "Create" })
                    .clicked()
                    || (response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter)));
                cancel =
                    ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
    if cancel {
        state.collection_folder_dialog = None;
    } else if submit {
        state.collection_folder_dialog = Some(dialog);
        state.save_folder_dialog();
    } else {
        state.collection_folder_dialog = Some(dialog);
    }
}

pub(super) fn render_scripts_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut dialog) = state.collection_scripts_dialog.clone() else {
        return;
    };
    let mut submit = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("collection-scripts-editor"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 680.0));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("Scripts · {}", dialog.target_name)).heading(),
                )
                .truncate(),
            )
            .on_hover_text(&dialog.target_name);
            ui.spacing_mut().scroll.floating = false;
            let rows = ((context.content_rect().height() - 220.0) / 32.0).clamp(3.0, 12.0) as usize;
            egui::ScrollArea::vertical()
                .id_salt("collection-scripts-content")
                .max_height((context.content_rect().height() - 170.0).clamp(80.0, 580.0))
                .show(ui, |ui| {
                    ui.label("Pre-request");
                    let input = text_edit(
                        ui,
                        egui::TextEdit::multiline(&mut dialog.pre_request)
                            .code_editor()
                            .desired_rows(rows)
                            .desired_width(f32::INFINITY),
                        true,
                    );
                    if std::mem::take(&mut state.dialog_input_focus) {
                        input.request_focus();
                    }
                    ui.add_space(10.0);
                    ui.label("Post-response");
                    text_edit(
                        ui,
                        egui::TextEdit::multiline(&mut dialog.post_response)
                            .code_editor()
                            .desired_rows(rows)
                            .desired_width(f32::INFINITY),
                        true,
                    );
                });
            if let Some(error) = &state.workspace_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                submit = ui.button("Save scripts").clicked();
                cancel = ui.button("Cancel").clicked()
                    || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            });
        });
    if cancel {
        state.collection_scripts_dialog = None;
        state.workspace_error = None;
    } else if submit {
        state.save_scripts_editor(&dialog);
    } else {
        state.collection_scripts_dialog = Some(dialog);
    }
}

pub(super) fn render_metadata_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut dialog) = state.collection_metadata_dialog.clone() else {
        return;
    };
    let mut save = false;
    let mut cancel = false;
    let mut cancel_secret_review = false;
    egui::Modal::new(egui::Id::unique("collection-documentation-editor"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 560.0));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("Documentation · {}", dialog.target_name))
                        .heading(),
                )
                .truncate(),
            )
            .on_hover_text(&dialog.target_name);
            ui.spacing_mut().scroll.floating = false;
            let description_rows =
                ((context.content_rect().height() - 280.0) / 16.0).clamp(3.0, 12.0) as usize;
            egui::ScrollArea::vertical()
                .id_salt("collection-documentation-content")
                .max_height((context.content_rect().height() - 170.0).clamp(80.0, 580.0))
                .show(ui, |ui| {
                    ui.label("Description (Markdown)");
                    let input = text_edit(
                        ui,
                        egui::TextEdit::multiline(&mut dialog.description)
                            .desired_rows(description_rows)
                            .desired_width(f32::INFINITY),
                        true,
                    );
                    if std::mem::take(&mut state.dialog_input_focus) {
                        input.request_focus();
                    }
                    ui.add_space(8.0);
                    ui.label("Tags (one per line)");
                    text_edit(
                        ui,
                        egui::TextEdit::multiline(&mut dialog.tags)
                            .desired_rows(if context.content_rect().height() < 500.0 {
                                2
                            } else {
                                4
                            })
                            .desired_width(f32::INFINITY),
                        true,
                    );
                    if let Some(review) = &mut state.collection_metadata_secret_review {
                        ui.separator();
                        ui.label("Possible secrets detected. Matched text is hidden.");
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
                            let all_confirmed =
                                review.confirmed_false_positives.iter().all(|value| *value);
                            if ui
                                .add_enabled(
                                    all_confirmed,
                                    egui::Button::new("Confirm false positives and save"),
                                )
                                .clicked()
                            {
                                save = true;
                            }
                            if ui.button("Cancel review").clicked() {
                                cancel_secret_review = true;
                            }
                        });
                    }
                });
            if let Some(error) = &state.workspace_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.horizontal_wrapped(|ui| {
                save = ui.button("Save documentation").clicked() || save;
                cancel = ui.button("Cancel").clicked()
                    || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            });
        });
    if cancel {
        state.collection_metadata_dialog = None;
        state.collection_metadata_secret_review = None;
        state.workspace_error = None;
    } else if cancel_secret_review {
        state.collection_metadata_secret_review = None;
        state.collection_metadata_dialog = Some(dialog);
    } else if save {
        state.save_collection_metadata_editor(&dialog);
    } else {
        state.collection_metadata_dialog = Some(dialog);
    }
}

pub(super) fn render_link_collection_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut path) = state.link_collection_dialog.clone() else {
        return;
    };
    let mut submit = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("link-collection-dialog"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 420.0));
            ui.heading("Link existing collection");
            ui.add_space(8.0);
            ui.label("Path to the collection folder");
            let input = text_edit(
                ui,
                egui::TextEdit::singleline(&mut path)
                    .desired_width(f32::INFINITY)
                    .hint_text("/path/to/collection"),
                true,
            );
            focus_dialog_input(context, &input, &path, &mut state.dialog_input_focus);
            ui.horizontal(|ui| {
                submit = ui.button("Link").clicked()
                    || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel =
                    ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
    if cancel {
        state.link_collection_dialog = None;
    } else {
        state.link_collection_dialog = Some(path);
        if submit {
            state.link_collection_from_dialog();
        }
    }
}

pub(super) fn render_save_dialog(context: &egui::Context, state: &mut WorkbenchState) {
    let Some(mut dialog) = state.save_dialog.clone() else {
        return;
    };
    if dialog.focus_name && dialog.return_focus.is_none() {
        dialog.return_focus = context.memory(|memory| memory.focused());
    }
    let collections = state
        .workspace
        .as_ref()
        .ok()
        .map(|workspace| workspace.collections.as_slice())
        .unwrap_or_default();
    let mut save = false;
    let mut cancel = false;
    let mut create_collection = false;
    let width = (context.content_rect().width() - 64.0).clamp(240.0, 600.0);
    let reserved_height = if dialog.show_description {
        390.0
    } else {
        310.0
    };
    let list_height = (context.content_rect().height() - reserved_height).clamp(32.0, 520.0);
    egui::Modal::new(egui::Id::unique("save-request-dialog"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_min_width(width);
            ui.set_max_width(width);
            ui.label(egui::RichText::new("SAVE REQUEST").strong().size(16.0));
            ui.add_space(12.0);
            ui.label("Request name");
            let name = text_edit(
                ui,
                egui::TextEdit::singleline(&mut dialog.name).min_size(egui::vec2(width, 32.0)),
                true,
            );
            focus_dialog_input(context, &name, &dialog.name, &mut dialog.focus_name);
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(if dialog.show_description {
                            "Hide description"
                        } else {
                            "Add description"
                        })
                        .weak()
                        .underline(),
                    )
                    .frame(false),
                )
                .clicked()
            {
                dialog.show_description = !dialog.show_description;
            }
            if dialog.show_description {
                ui.add_sized(
                    [width, 64.0],
                    egui::TextEdit::multiline(&mut dialog.description).hint_text("Description"),
                );
            }
            ui.add_space(10.0);
            ui.label("Save to");
            ui.label(egui::RichText::new("Select a collection or folder").weak());
            text_edit(
                ui,
                egui::TextEdit::singleline(&mut dialog.search)
                    .min_size(egui::vec2(width, 30.0))
                    .hint_text("Search for collection or folder"),
                true,
            );
            let query = dialog.search.trim().to_lowercase();
            ui.allocate_ui_with_layout(
                egui::vec2(width, list_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("save-destinations")
                        .auto_shrink([false, false])
                        .max_height(list_height)
                        .show(ui, |ui| {
                            for collection in collections {
                                save_collection_row(ui, collection, &mut dialog, &query);
                            }
                            if collections.is_empty() {
                                ui.weak("No collections yet");
                            }
                        });
                },
            );
            if let Some(error) = &state.workspace_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.add_space(12.0);
            let mut cancel_new_collection = false;
            if let Some(name) = &mut dialog.new_collection_name {
                ui.horizontal(|ui| {
                    super::super::theme::text_input(ui, name, 180.0);
                    create_collection = ui
                        .add_enabled(!name.trim().is_empty(), egui::Button::new("Create"))
                        .clicked();
                    cancel_new_collection = ui.button("Cancel").clicked();
                });
            }
            if cancel_new_collection {
                dialog.new_collection_name = None;
            }
            ui.horizontal(|ui| {
                if ui.button("New Collection").clicked() {
                    dialog.new_collection_name = Some(String::new());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    cancel = ui.button("Cancel").clicked();
                    save = ui
                        .add_enabled(
                            !dialog.collection_id.is_empty() && !dialog.name.trim().is_empty(),
                            egui::Button::new("Save").fill(super::super::theme::ORANGE),
                        )
                        .clicked();
                });
            });
        });
    if cancel || context.input(|input| input.key_pressed(egui::Key::Escape)) {
        state.save_dialog = None;
        state.close_after_save = None;
        state.workspace_error = None;
        state.pending_focus = dialog.return_focus;
        context.request_repaint();
    } else if create_collection {
        let name = dialog.new_collection_name.clone().unwrap_or_default();
        state.save_dialog = Some(dialog);
        state.create_collection_for_save(&name);
    } else if save {
        state.save_dialog = Some(dialog);
        state.save_as_new();
    } else {
        state.save_dialog = Some(dialog);
    }
}

fn save_collection_row(
    ui: &mut egui::Ui,
    collection: &pocketfox_core::CollectionSummary,
    dialog: &mut super::super::state::SaveDialog,
    query: &str,
) {
    use pocketfox_core::CollectionAvailability;
    let matches_collection = query.is_empty() || collection.name.to_lowercase().contains(query);
    if !matches_collection && !save_folders_match(&collection.items, query) {
        return;
    }
    ui.push_id(("save-collection", &collection.id), |ui| {
        let key = format!("collection:{}", collection.id);
        let expanded = !query.is_empty() || dialog.expanded.contains(&key);
        ui.horizontal(|ui| {
            if ui.small_button(if expanded { "▾" } else { "▸" }).clicked()
                && !dialog.expanded.remove(&key)
            {
                dialog.expanded.insert(key);
            }
            let selected = dialog.collection_id == collection.id && dialog.folder_id.is_none();
            if ui
                .add_enabled_ui(
                    collection.availability == CollectionAvailability::Available,
                    |ui| ui.selectable_label(selected, &collection.name).clicked(),
                )
                .inner
            {
                dialog.collection_id = collection.id.clone();
                dialog.folder_id = None;
            }
        });
        if expanded {
            save_folder_rows(
                ui,
                &collection.items,
                &collection.id,
                dialog,
                if matches_collection { "" } else { query },
                1,
            );
        }
    });
}

fn save_folders_match(items: &[pocketfox_core::CollectionItemSummary], query: &str) -> bool {
    items.iter().any(|item| match item {
        pocketfox_core::CollectionItemSummary::Folder(folder) => {
            folder.name.to_lowercase().contains(query) || save_folders_match(&folder.items, query)
        }
        _ => false,
    })
}

fn save_folder_rows(
    ui: &mut egui::Ui,
    items: &[pocketfox_core::CollectionItemSummary],
    collection_id: &str,
    dialog: &mut super::super::state::SaveDialog,
    query: &str,
    depth: usize,
) {
    for item in items {
        let pocketfox_core::CollectionItemSummary::Folder(folder) = item else {
            continue;
        };
        let matches = query.is_empty() || folder.name.to_lowercase().contains(query);
        if !matches && !save_folders_match(&folder.items, query) {
            continue;
        }
        ui.push_id(("save-folder", &folder.id), |ui| {
            let key = format!("folder:{collection_id}:{}", folder.id);
            let expanded = !query.is_empty() || dialog.expanded.contains(&key);
            ui.horizontal(|ui| {
                ui.add_space(depth as f32 * 18.0);
                if ui.small_button(if expanded { "▾" } else { "▸" }).clicked()
                    && !dialog.expanded.remove(&key)
                {
                    dialog.expanded.insert(key);
                }
                let selected = dialog.collection_id == collection_id
                    && dialog.folder_id.as_deref() == Some(&folder.id);
                if ui.selectable_label(selected, &folder.name).clicked() {
                    dialog.collection_id = collection_id.to_owned();
                    dialog.folder_id = Some(folder.id.clone());
                }
            });
            if expanded {
                save_folder_rows(
                    ui,
                    &folder.items,
                    collection_id,
                    dialog,
                    if matches { "" } else { query },
                    depth + 1,
                );
            }
        });
    }
}

#[cfg(test)]
mod layout_tests {
    use super::{render_metadata_dialog, render_save_dialog, render_scripts_dialog};
    use crate::ui::state::{
        CollectionMetadataDialog, CollectionScriptsDialog, SaveDialog, WorkbenchState,
    };
    use eframe::egui;
    use pocketfox_core::Application;

    #[test]
    fn save_actions_remain_visible_in_short_windows() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let context = egui::Context::default();
        for show_description in [false, true] {
            state.save_dialog = Some(SaveDialog {
                collection_id: String::new(),
                folder_id: None,
                name: "Request".into(),
                focus_name: false,
                return_focus: None,
                description: String::new(),
                show_description,
                search: String::new(),
                expanded: Default::default(),
                new_collection_name: None,
            });
            let mut actions = Vec::new();
            for _ in 0..10 {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480.0, 360.0),
                        )),
                        ..Default::default()
                    },
                    |ui| render_save_dialog(ui.ctx(), &mut state),
                );
                actions = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if matches!(text.galley.text(), "Save" | "Cancel") =>
                        {
                            Some(text.pos)
                        }
                        _ => None,
                    })
                    .collect();
                output.drop_without_applying_deltas();
            }
            assert_eq!(actions.len(), 2, "{actions:?}");
            assert!(
                actions
                    .iter()
                    .all(|p| p.x >= 0.0 && p.x < 480.0 && p.y >= 0.0 && p.y < 360.0),
                "{actions:?}"
            );
        }
    }

    #[test]
    fn editor_actions_remain_visible_in_short_windows() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let context = egui::Context::default();
        state.collection_scripts_dialog = Some(CollectionScriptsDialog {
            collection_id: "collection".into(),
            folder_id: None,
            target_name: "Example".into(),
            pre_request: "console.log('before');".into(),
            post_response: "console.log('after');".into(),
        });
        state.collection_metadata_dialog = Some(CollectionMetadataDialog {
            collection_id: "collection".into(),
            folder_id: None,
            target_name: "Example".into(),
            description: "Description".into(),
            tags: "test".into(),
        });
        for scripts in [true, false] {
            let mut actions = Vec::new();
            for _ in 0..10 {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480.0, 360.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        if scripts {
                            render_scripts_dialog(ui.ctx(), &mut state);
                        } else {
                            render_metadata_dialog(ui.ctx(), &mut state);
                        }
                    },
                );
                actions = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if matches!(
                                text.galley.text(),
                                "Save scripts" | "Save documentation" | "Cancel"
                            ) =>
                        {
                            Some((text.galley.text().to_owned(), text.pos))
                        }
                        _ => None,
                    })
                    .collect();
                output.drop_without_applying_deltas();
            }
            assert_eq!(actions.len(), 2, "{actions:?}");
            assert!(
                actions
                    .iter()
                    .all(|(_, pos)| pos.x >= 0.0 && pos.x < 480.0 && pos.y >= 0.0 && pos.y < 360.0),
                "{actions:?}"
            );
        }
    }
}

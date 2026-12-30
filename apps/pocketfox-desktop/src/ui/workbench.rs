use eframe::egui::{self, Color32, RichText, Stroke, Vec2};
use pocketfox_core::CollectionSummary;

mod app_bar;
mod assets;
mod collection_runner;
mod collection_tree;
mod command_palette;
mod cookie_manager;
mod curl_import;
mod deletion_dialogs;
mod document_tabs;
mod environment_editor;
mod import_dialog;
mod postman_import;
mod report_policy;
mod shortcut_settings;
mod tab_search;
pub(super) mod workspace_dialogs;
mod workspace_search;

use collection_runner::render_collection_runner;
use command_palette::is_palette_shortcut;
use deletion_dialogs::{render_folder_delete_dialog, render_request_delete_dialog};
use document_tabs::render_document_tabs;

use super::{
    network_console, request_editor, response_panel,
    state::{SidebarSection, WorkbenchState},
    theme::{BLUE, BORDER, MUTED, PANEL_DARK, focus_outline},
};

const SIDEBAR_MIN_WIDTH: f32 = 340.0;
const SIDEBAR_MAX_WIDTH: f32 = 520.0;
const SIDEBAR_RAIL_WIDTH: f32 = 80.0;
const SIDEBAR_HEADER_HEIGHT: f32 = 40.0;
const CONTENT_MIN_WIDTH: f32 = 480.0;
const SIDEBAR_DIVIDER_WIDTH: f32 = 6.0;
const EDITOR_MIN_HEIGHT: f32 = 150.0;
const RESPONSE_MIN_HEIGHT: f32 = 170.0;
const EDITOR_RESPONSE_DIVIDER_HEIGHT: f32 = 8.0;
const EDITOR_RESPONSE_GAP: f32 = 12.0;
const SHORT_WORKBENCH_HEIGHT: f32 = 560.0;
const WORKBENCH_SCROLL_THRESHOLD: f32 = 440.0;
const SHORT_RESPONSE_MIN_HEIGHT: f32 = 100.0;

fn restore_pending_focus(context: &egui::Context, focus: Option<egui::Id>) {
    if let Some(id) = focus {
        context.memory_mut(|memory| memory.request_focus(id));
    }
}

pub(super) fn render(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    let focus_to_restore = state.pending_focus.take();
    state.poll_cookie_task(ui.ctx());
    state.poll_postman_import_task(ui.ctx());
    state.poll_postman_environment_import_task(ui.ctx());
    state.poll_curl_import_task(ui.ctx());
    let selected_request_id = state.active_document_mut().saved_request_id.clone();
    let selected_collection_id = state.active_document_mut().saved_collection_id.clone();
    ui.painter().rect_filled(
        ui.available_rect_before_wrap(),
        egui::CornerRadius::ZERO,
        super::theme::BG,
    );
    app_bar::render(ui, state);

    let close_confirmation_open = state.close_confirmation_pending();
    let request_modal_open = {
        let document = state.active_document_mut();
        document.confirm_external_reload || document.external_comparison.is_some()
    };
    let modal_blocks_workbench = close_confirmation_open
        || request_modal_open
        || state.save_dialog.is_some()
        || state.custom_method_dialog_open
        || !ui.memory(|memory| memory.allows_interaction(ui.layer_id()));
    let palette_shortcut = !modal_blocks_workbench
        && ui
            .input(|input| input.key_pressed(egui::Key::P) && is_palette_shortcut(input.modifiers));
    if palette_shortcut {
        if state.command_palette.open {
            state.command_palette.open = false;
        } else {
            state.open_command_palette();
        }
    }
    let was_capturing_shortcut = state.shortcut_settings.capture.is_some();
    if !close_confirmation_open {
        shortcut_settings::capture_key(state, ui.ctx());
    }
    let shortcut_enabled = !modal_blocks_workbench
        && !was_capturing_shortcut
        && !state.shortcut_settings.open
        && !state.command_palette.open
        && state.request_delete_dialog.is_none()
        && state.folder_delete_dialog.is_none();
    let tab_search_shortcut = ui.input(|input| {
        input.key_pressed(egui::Key::A) && tab_search::is_search_shortcut(input.modifiers)
    });
    if shortcut_enabled && tab_search_shortcut {
        state.tab_search_open = !state.tab_search_open;
        if state.tab_search_open {
            state.tab_search_query.clear();
            state.tab_search_focus_query = true;
        }
    }
    if shortcut_enabled && is_command_shortcut(ui, state, super::state::Command::NewRequest) {
        state.new_document();
    }
    if shortcut_enabled && is_command_shortcut(ui, state, super::state::Command::SaveRequest) {
        let focused = ui.memory(|memory| memory.focused());
        state.save_active();
        if let Some(dialog) = &mut state.save_dialog {
            dialog.return_focus = focused;
        }
    }
    if shortcut_enabled && is_command_shortcut(ui, state, super::state::Command::DryRun) {
        let document = state.active_document_mut();
        document.dry_run_open = true;
        document.dry_run_reveal = false;
    }
    if shortcut_enabled && is_command_shortcut(ui, state, super::state::Command::NetworkConsole) {
        state.run_command(super::state::Command::NetworkConsole);
    }
    if shortcut_enabled
        && state.can_cancel_request()
        && is_command_shortcut(ui, state, super::state::Command::CancelRequest)
    {
        state.cancel_request();
    }
    if shortcut_enabled && is_command_shortcut(ui, state, super::state::Command::PreviousRequestTab)
    {
        state.select_adjacent_document(-1);
    }
    if shortcut_enabled && is_command_shortcut(ui, state, super::state::Command::NextRequestTab) {
        state.select_adjacent_document(1);
    }
    let close_active_tab =
        shortcut_enabled && is_command_shortcut(ui, state, super::state::Command::CloseRequestTab);
    if close_active_tab
        && state.save_dialog.is_none()
        && state.collection_dialog.is_none()
        && state.collection_folder_dialog.is_none()
        && state.folder_delete_dialog.is_none()
        && state.link_collection_dialog.is_none()
        && !state.close_confirmation_pending()
    {
        state.request_close_document(state.id);
    }
    let open_search =
        shortcut_enabled && is_command_shortcut(ui, state, super::state::Command::SearchWorkspace);
    if open_search
        && !state.command_palette.open
        && state.save_dialog.is_none()
        && state.collection_dialog.is_none()
        && state.collection_folder_dialog.is_none()
        && state.folder_delete_dialog.is_none()
        && state.link_collection_dialog.is_none()
        && !state.environment_editor_open
    {
        state.open_workspace_search();
    }

    let compact =
        ui.available_width() < SIDEBAR_MIN_WIDTH + CONTENT_MIN_WIDTH + SIDEBAR_DIVIDER_WIDTH;
    if compact {
        egui::Frame::new()
            .fill(PANEL_DARK)
            .inner_margin(egui::Margin::symmetric(12, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let label = if state.compact_sidebar_open {
                    "← Back to request"
                } else {
                    "▤ Workspace"
                };
                if ui.button(label).clicked() {
                    state.compact_sidebar_open = !state.compact_sidebar_open;
                }
            });
    }
    let root_area = ui.available_rect_before_wrap();
    let console_height = if state.network_console_open {
        state
            .network_console_height
            .clamp(150.0, (root_area.height() - 220.0).max(150.0))
    } else {
        0.0
    };
    let console_divider_height = if state.network_console_open { 7.0 } else { 0.0 };
    let console_rect = egui::Rect::from_min_max(
        egui::pos2(root_area.min.x, root_area.max.y - console_height),
        root_area.max,
    );
    let mut area = root_area;
    area.max.y -= console_height + console_divider_height;
    let sidebar_visible = !compact || state.compact_sidebar_open;
    let divider_width = if compact { 0.0 } else { SIDEBAR_DIVIDER_WIDTH };
    let initial_width = if compact {
        if sidebar_visible { area.width() } else { 0.0 }
    } else {
        clamped_sidebar_width(state.sidebar_width, area.width())
    };
    let divider_rect = egui::Rect::from_min_size(
        egui::pos2(area.min.x + initial_width, area.min.y),
        Vec2::new(divider_width, area.height()),
    );
    let divider_id = ui.make_persistent_id("workbench-sidebar-divider");
    let divider_response = ui.interact(divider_rect, divider_id, egui::Sense::drag());
    if !compact
        && divider_response.dragged()
        && let Some(pointer) = ui.ctx().pointer_interact_pos()
    {
        state.sidebar_width = pointer.x - area.min.x;
    }
    let sidebar_width = if compact {
        initial_width
    } else {
        clamped_sidebar_width(state.sidebar_width, area.width())
    };
    let sidebar_rect =
        egui::Rect::from_min_max(area.min, egui::pos2(area.min.x + sidebar_width, area.max.y));
    let sidebar_header_rect = egui::Rect::from_min_size(
        sidebar_rect.min,
        Vec2::new(sidebar_width, SIDEBAR_HEADER_HEIGHT),
    );
    let sidebar_body_top = sidebar_header_rect.bottom();
    let sidebar_rail_rect = egui::Rect::from_min_max(
        egui::pos2(sidebar_rect.left(), sidebar_body_top),
        egui::pos2(sidebar_rect.min.x + SIDEBAR_RAIL_WIDTH, sidebar_rect.max.y),
    );
    let sidebar_content_rect = egui::Rect::from_min_max(
        egui::pos2(sidebar_rail_rect.max.x, sidebar_body_top),
        sidebar_rect.max,
    );
    ui.painter()
        .rect_filled(sidebar_rect, egui::CornerRadius::ZERO, PANEL_DARK);
    let divider_rect = egui::Rect::from_min_size(
        egui::pos2(area.min.x + sidebar_width, area.min.y),
        Vec2::new(divider_width, area.height()),
    );
    let code_panel_width = code_panel_width(
        area.width(),
        clamped_sidebar_width(state.sidebar_width, area.width()),
        state.active_document_mut().code_generation_open,
    );
    let content_rect = egui::Rect::from_min_max(
        egui::pos2(divider_rect.max.x, area.min.y),
        egui::pos2(area.max.x - code_panel_width, area.max.y),
    );
    if code_panel_width > 0.0 {
        let edge = content_rect.right();
        ui.painter().rect_filled(
            egui::Rect::from_min_max(egui::pos2(edge, area.top()), area.max),
            egui::CornerRadius::ZERO,
            PANEL_DARK,
        );
        ui.painter().line_segment(
            [
                egui::pos2(edge, area.top()),
                egui::pos2(edge, area.bottom()),
            ],
            Stroke::new(1.0, BORDER),
        );
    }

    let mut open_history_request = None;
    if sidebar_visible {
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(sidebar_header_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| render_sidebar_header(ui, state, sidebar_width),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(sidebar_rail_rect)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                egui::Frame::new()
                    .fill(PANEL_DARK)
                    .inner_margin(egui::Margin::symmetric(4, 4))
                    .show(ui, |ui| {
                        ui.set_width(SIDEBAR_RAIL_WIDTH - 8.0);
                        let collections_selected =
                            state.sidebar_section == super::state::SidebarSection::Collections;
                        if render_sidebar_rail_button(
                            ui,
                            SidebarSection::Collections,
                            collections_selected,
                        ) {
                            state.sidebar_section = super::state::SidebarSection::Collections;
                        }
                        ui.add_space(6.0);
                        let history_selected =
                            state.sidebar_section == super::state::SidebarSection::History;
                        if render_sidebar_rail_button(ui, SidebarSection::History, history_selected)
                        {
                            state.sidebar_section = super::state::SidebarSection::History;
                            state.refresh_workspace_history();
                        }
                    });
                ui.painter().line_segment(
                    [
                        sidebar_rail_rect.right_top(),
                        sidebar_rail_rect.right_bottom(),
                    ],
                    Stroke::new(1.0, BORDER),
                );
            },
        );
        ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(sidebar_content_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            egui::Frame::new()
                .fill(PANEL_DARK)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    let sidebar_content_width = sidebar_width - SIDEBAR_RAIL_WIDTH - 28.0;
                    ui.set_width(sidebar_content_width);
                    if state.sidebar_section == super::state::SidebarSection::History {
                        open_history_request = super::history_panel::render_workspace(ui, state);
                    } else {
                    let mut collection_menu_actions = Vec::new();
                    let mut tree_actions: Vec<(String, collection_tree::TreeAction)> = Vec::new();
                    ui.horizontal(|ui| {
                        if ui.button("+").on_hover_text("Create collection").clicked() {
                            state.open_collection_dialog();
                        }
                        let width = ui.available_width();
                        super::theme::search_input(
                            ui,
                            &mut state.sidebar_search,
                            width,
                            28.0,
                            "Filter collections and requests",
                        );
                    });
                    let filtering = !state.sidebar_search.trim().is_empty();
                    let reveal_selection = std::mem::take(&mut state.sidebar_reveal_selection)
                        || (state.sidebar_filter_was_active && !filtering);
                    state.sidebar_filter_was_active = filtering;
                    ui.add_space(6.0);
                    render_sidebar_notices(ui, state);
                    egui::ScrollArea::vertical()
                        .id_salt("collection-navigation")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                    let tree_right_edge = ui.max_rect().right();
                    match &state.workspace {
                        Ok(workspace) => {
                            let filter = state.sidebar_search.trim();
                            let mut visible_collection_count = 0;
                            for collection in &workspace.collections {
                                if !collection_matches_filter(collection, filter) {
                                    continue;
                                }
                                let item_filter = if matches_filter(&collection.name, filter) {
                                    ""
                                } else {
                                    filter
                                };
                                visible_collection_count += 1;
                                let unavailable_label = match collection.availability {
                                    pocketfox_core::CollectionAvailability::Available => None,
                                    pocketfox_core::CollectionAvailability::Missing => Some("Missing"),
                                    pocketfox_core::CollectionAvailability::Invalid => Some("Invalid"),
                                };
                                if !filter.is_empty() {
                                    let label = match unavailable_label {
                                        Some(status) => RichText::new(format!("{} · {status}", collection.name)).color(Color32::LIGHT_RED),
                                        None => RichText::new(&collection.name),
                                    };
                                    let header = ui.horizontal(|ui| {
                                        let header = ui.label(label);
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.menu_button("⋯", |ui| {
                                                if let Some(action) = collection_menu(ui, state.collection_run_running) {
                                                    collection_menu_actions.push((collection.id.clone(), collection.name.clone(), action));
                                                }
                                            }).response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Collection options");
                                        });
                                        header
                                    }).inner;
                                    header.context_menu(|ui| {
 if let Some(action) = collection_menu(ui, state.collection_run_running) { collection_menu_actions.push((collection.id.clone(), collection.name.clone(), action)); }
 });
                                    tree_actions.extend(
                                        collection_tree::render(
                                            ui, collection, workspace, item_filter,
                                            selected_request_in_collection(
                                                selected_collection_id.as_deref(),
                                                selected_request_id.as_deref(),
                                                &collection.id,
                                            ),
                                            tree_right_edge,
                                            reveal_selection,
                                        ).into_iter().map(|action| (collection.id.clone(), action)),
                                    );
                                    continue;
                                }
                                ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.menu_button("⋯", |ui| {
 if let Some(action) = collection_menu(ui, state.collection_run_running) { collection_menu_actions.push((collection.id.clone(), collection.name.clone(), action)); }
 })
                                            .response
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Collection options");
                                            let collection_label = if let Some(status) = unavailable_label {
                                                RichText::new(format!("{} · {status}", collection.name))
                                                    .color(Color32::LIGHT_RED)
                                            } else {
                                                RichText::new(&collection.name)
                                            };
                                            let row = egui::CollapsingHeader::new(collection_label.clone())
                                                .id_salt(&collection.id)
                                                .open((reveal_selection && selected_collection_id.as_deref() == Some(collection.id.as_str())).then_some(true))
                                                .show(ui, |ui| {
                                                tree_actions.extend(
                                                    collection_tree::render(
                                                        ui,
                                                        collection,
                                                        workspace,
                                                        item_filter,
                                                        selected_request_in_collection(
                                                            selected_collection_id.as_deref(),
                                                            selected_request_id.as_deref(),
                                                            &collection.id,
                                                        ),
                                                        tree_right_edge,
                                                        reveal_selection,
                                                    )
                                                    .into_iter()
                                                    .map(|action| {
                                                        (collection.id.clone(), action)
                                                    }),
                                                );
                                            });
                                            row.header_response.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
                                            row.header_response.context_menu(|ui| {
 if let Some(action) = collection_menu(ui, state.collection_run_running) { collection_menu_actions.push((collection.id.clone(), collection.name.clone(), action)); }
 });
                                        },
                                    );
                                });
                            }
                            if visible_collection_count == 0 {
                                ui.label(
                                    RichText::new(if filter.trim().is_empty() {
                                        "No collections"
                                    } else {
                                        "No matching collections or requests"
                                    })
                                    .small()
                                    .color(MUTED),
                                );
                            }
                        }
                        Err(error) => {
                            ui.label(RichText::new("Workspace unavailable").strong());
                            ui.label(RichText::new(error).small().color(MUTED));
                        }
                    }
                    });
                    for (id, name, action) in collection_menu_actions {
                        match action {
                            CollectionMenuAction::Request => state.create_request_in_collection(&id, None),
                            CollectionMenuAction::Folder => state.open_create_folder_dialog(&id, None),
                            CollectionMenuAction::Run => state.open_collection_run_dialog(&id),
                            CollectionMenuAction::Rename => state.open_collection_rename_dialog(&id, &name),
                            CollectionMenuAction::Scripts => state.open_scripts_editor(&id, None, &name),
                            CollectionMenuAction::Documentation => state.open_collection_metadata_editor(&id, None, &name),
                        }
                    }
                    for (collection_id, action) in tree_actions {
                        match action {
                            collection_tree::TreeAction::CreateRequest(parent) => {
                                state.create_request_in_collection(&collection_id, parent.as_deref());
                                if compact {
                                    state.compact_sidebar_open = false;
                                }
                            }
                            collection_tree::TreeAction::OpenRequest(request_id) => {
                                state.open_saved_request(&collection_id, &request_id);
                                if compact {
                                    state.compact_sidebar_open = false;
                                }
                            }
                            collection_tree::TreeAction::CreateFolder(parent) => {
                                state.open_create_folder_dialog(
                                    &collection_id,
                                    parent.as_deref(),
                                );
                            }
                            collection_tree::TreeAction::RenameFolder(folder_id, name) => {
                                state.open_rename_folder_dialog(&collection_id, &folder_id, &name);
                            }
                            collection_tree::TreeAction::DuplicateFolder(folder_id) => {
                                state.duplicate_folder_from_sidebar(&collection_id, &folder_id);
                            }
                            collection_tree::TreeAction::DeleteFolder(folder_id) => {
                                state.open_folder_delete_dialog(&collection_id, &folder_id);
                            }
                            collection_tree::TreeAction::RunFolder(folder_id) => {
                                state.open_folder_collection_run_dialog(&collection_id, &folder_id);
                            }
                            collection_tree::TreeAction::EditScripts(folder_id, folder_name) => {
                                state.open_scripts_editor(&collection_id, Some(&folder_id), &folder_name);
                            }
                            collection_tree::TreeAction::EditMetadata(folder_id, folder_name) => {
                                state.open_collection_metadata_editor(&collection_id, Some(&folder_id), &folder_name);
                            }
                            collection_tree::TreeAction::MoveFolder(folder_id, parent_id) => {
                                state.move_folder(&collection_id, &folder_id, parent_id.as_deref());
                            }
                            collection_tree::TreeAction::RenameRequest(request_id, name) => {
                                state.open_request_rename_dialog(&collection_id, &request_id, &name);
                            }
                            collection_tree::TreeAction::DuplicateRequest(request_id, name) => {
                                state.duplicate_request_from_sidebar(&collection_id, &request_id, &name);
                            }
                            collection_tree::TreeAction::MoveRequestToCollection(request_id, target_id) => {
                                state.move_request_to_collection(&collection_id, &request_id, &target_id);
                            }
                            collection_tree::TreeAction::MoveRequestToFolder(request_id, folder_id) => {
                                state.move_request_to_folder(&collection_id, &request_id, folder_id.as_deref());
                            }
                            collection_tree::TreeAction::ReorderItem(parent_id, item_id, position) => {
                                state.reorder_collection_tree_item(
                                    &collection_id,
                                    parent_id.as_deref(),
                                    &item_id,
                                    position,
                                );
                            }
                            collection_tree::TreeAction::DeleteRequest(request_id) => {
                                state.open_request_delete_dialog(&collection_id, &request_id);
                            }
                        }
                    }
                    }
                });
        },
    );
        if let Some(action) = open_history_request {
            match action {
                super::history_panel::WorkspaceHistoryAction::Open(collection_id, request_id) => {
                    state.open_saved_request(&collection_id, &request_id);
                    if compact {
                        state.compact_sidebar_open = false;
                    }
                }
                super::history_panel::WorkspaceHistoryAction::RunCurrent(
                    collection_id,
                    request_id,
                ) => {
                    state.run_current_saved_request_from_history(&collection_id, &request_id);
                }
            }
        }
    }

    if !sidebar_visible || !compact {
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    content_rect.min,
                    egui::pos2(content_rect.right(), content_rect.top() + 28.0),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(content_rect));
                render_document_tabs(ui, state);
            },
        );

        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_max(
                    egui::pos2(content_rect.left() + 14.0, content_rect.top() + 28.0),
                    egui::pos2(content_rect.right() - 14.0, content_rect.bottom()),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(content_rect));
                let constrained = ui.available_height() < SHORT_WORKBENCH_HEIGHT;
                let needs_workbench_scroll = ui.available_height() < WORKBENCH_SCROLL_THRESHOLD;
                let mut render_content = |ui: &mut egui::Ui| {
                    ui.separator();
                    ui.add_space(7.0);
                    request_editor::toolbar::render(ui, state);
                    request_editor::render_external_change_banner(ui, state);
                    ui.add_space(12.0);

                    let editor_top = ui.cursor().top();
                    let editor_height = if constrained {
                        short_editor_height(state.editor_panel_height, ui.available_height())
                    } else {
                        clamped_editor_height(state.editor_panel_height, ui.available_height())
                    };
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(8, 8))
                        .show(ui, |ui| {
                            ui.set_min_height((editor_height - 20.0).max(0.0));
                            ui.set_max_height((editor_height - 20.0).max(0.0));
                            request_editor::render_editor(ui, state);
                        });
                    let (divider_rect, divider_response) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), EDITOR_RESPONSE_DIVIDER_HEIGHT),
                        egui::Sense::drag(),
                    );
                    if divider_response.dragged()
                        && let Some(pointer) = ui.ctx().pointer_interact_pos()
                    {
                        state.editor_panel_height = pointer.y - editor_top;
                    }
                    let divider_color = if divider_response.hovered() || divider_response.dragged()
                    {
                        BLUE
                    } else {
                        BORDER
                    };
                    ui.painter().line_segment(
                        [
                            egui::pos2(divider_rect.min.x, divider_rect.center().y),
                            egui::pos2(divider_rect.max.x, divider_rect.center().y),
                        ],
                        Stroke::new(2.0, divider_color),
                    );
                    if divider_response.hovered() || divider_response.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    }
                    ui.add_space(EDITOR_RESPONSE_GAP);
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(8, 8))
                        .show(ui, |ui| {
                            if constrained {
                                egui::ScrollArea::vertical()
                                    .id_salt("short-response-content")
                                    .max_height(ui.available_height().max(0.0))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| response_panel::render(ui, state));
                            } else {
                                ui.set_min_height(ui.available_height());
                                response_panel::render(ui, state);
                            }
                        });
                };
                if needs_workbench_scroll {
                    ui.scope(|ui| {
                        ui.spacing_mut().scroll.floating = false;
                        egui::ScrollArea::vertical()
                            .id_salt("short-workbench-content")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_height(650.0);
                                render_content(ui);
                            });
                    });
                } else {
                    render_content(ui);
                }
            },
        );
    }
    if state.network_console_open {
        let divider_rect = egui::Rect::from_min_max(
            egui::pos2(root_area.min.x, console_rect.min.y - console_divider_height),
            egui::pos2(root_area.max.x, console_rect.min.y),
        );
        let response = ui.interact(
            divider_rect,
            ui.make_persistent_id("network-console-divider"),
            egui::Sense::drag(),
        );
        if response.dragged()
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
        {
            state.network_console_height =
                (root_area.max.y - pointer.y).clamp(150.0, (root_area.height() - 220.0).max(150.0));
        }
        let color = if response.hovered() || response.dragged() {
            BLUE
        } else {
            BORDER
        };
        ui.painter().line_segment(
            [divider_rect.left_center(), divider_rect.right_center()],
            Stroke::new(2.0, color),
        );
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        ui.painter()
            .rect_filled(console_rect, egui::CornerRadius::ZERO, PANEL_DARK);
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(console_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                egui::Frame::new()
                    .fill(PANEL_DARK)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_min_size(
                            (console_rect.size() - Vec2::new(24.0, 16.0)).max(Vec2::ZERO),
                        );
                        network_console::render(ui, state);
                    });
            },
        );
    }
    workspace_dialogs::render_save_dialog(ui.ctx(), state);
    workspace_dialogs::render_secret_leak_review(ui.ctx(), state);
    workspace_dialogs::render_collection_dialog(ui.ctx(), state);
    workspace_dialogs::render_folder_dialog(ui.ctx(), state);
    workspace_dialogs::render_scripts_dialog(ui.ctx(), state);
    workspace_dialogs::render_metadata_dialog(ui.ctx(), state);
    workspace_dialogs::render_request_rename_dialog(ui.ctx(), state);
    render_request_delete_dialog(ui.ctx(), state);
    render_folder_delete_dialog(ui.ctx(), state);
    render_collection_runner(ui.ctx(), state);
    workspace_dialogs::render_link_collection_dialog(ui.ctx(), state);
    cookie_manager::render(ui.ctx(), state);
    request_editor::render_external_dialogs(ui.ctx(), state);
    request_editor::render_dry_run(ui.ctx(), state);
    request_editor::render_code_generation(ui.ctx(), state);
    super::history_panel::render_workspace_dialogs(ui.ctx(), state);
    postman_import::render(ui.ctx(), state);
    postman_import::render_environment(ui.ctx(), state);
    curl_import::render(ui.ctx(), state);
    environment_editor::render(ui.ctx(), state);
    workspace_search::render(ui.ctx(), state);
    assets::render(ui.ctx(), state);
    command_palette::render(ui.ctx(), state);
    shortcut_settings::render(ui.ctx(), state);
    let divider_color = if divider_response.hovered() || divider_response.dragged() {
        BLUE
    } else {
        BORDER
    };
    if !compact {
        ui.painter().line_segment(
            [divider_rect.left_top(), divider_rect.left_bottom()],
            Stroke::new(2.0, divider_color),
        );
        if divider_response.hovered() || divider_response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }
    restore_pending_focus(ui.ctx(), focus_to_restore);
}

fn render_sidebar_header(ui: &mut egui::Ui, state: &mut WorkbenchState, width: f32) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, 5))
        .show(ui, |ui| {
            ui.set_width((width - 24.0).max(0.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("Import", |ui| {
                    if super::theme::menu_item(ui, "Postman collection (JSON)", true).clicked() {
                        state.open_postman_import();
                        ui.close();
                    }
                    if super::theme::menu_item(ui, "cURL command", true).clicked() {
                        state.open_curl_import();
                        ui.close();
                    }
                });
                ui.menu_button("New", |ui| {
                    if super::theme::menu_item(ui, "New collection", true).clicked() {
                        state.open_collection_dialog();
                        ui.close();
                    }
                    if super::theme::menu_item(ui, "Link existing collection", true).clicked() {
                        state.open_link_collection_dialog();
                        ui.close();
                    }
                });
                let name = state
                    .workspace
                    .as_ref()
                    .map(|workspace| workspace.name.as_str())
                    .unwrap_or("Workspace unavailable");
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(name).strong()).truncate())
                        .on_hover_text(name);
                });
            });
        });
    let rect = ui.max_rect();
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, BORDER),
    );
}

fn render_sidebar_rail_button(ui: &mut egui::Ui, section: SidebarSection, selected: bool) -> bool {
    let label = match section {
        SidebarSection::Collections => "Collections",
        SidebarSection::History => "History",
    };
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(SIDEBAR_RAIL_WIDTH - 8.0, 48.0),
        egui::Sense::click(),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label)
    });
    let visuals = if selected {
        ui.visuals().widgets.active
    } else if response.hovered() {
        ui.visuals().widgets.hovered
    } else {
        ui.visuals().widgets.inactive
    };
    let icon_rect = egui::Rect::from_min_max(
        rect.min + egui::vec2(2.0, 1.0),
        egui::pos2(rect.right() - 2.0, rect.top() + 28.0),
    );
    let background = if selected {
        ui.visuals().widgets.active.bg_fill
    } else if response.hovered() || response.is_pointer_button_down_on() {
        visuals.bg_fill
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect, visuals.corner_radius, background);
    if response.hovered() {
        ui.painter().rect_stroke(
            rect,
            visuals.corner_radius,
            ui.visuals().widgets.hovered.bg_stroke,
            egui::StrokeKind::Inside,
        );
    }
    let center_x = rect.center().x;
    paint_sidebar_icon(ui, icon_rect.center(), section, visuals.fg_stroke.color);
    ui.painter().text(
        egui::pos2(center_x, rect.top() + 38.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(11.0),
        if selected || response.hovered() {
            visuals.fg_stroke.color
        } else {
            MUTED
        },
    );
    focus_outline(ui, &response, rect, 4);
    response.clicked()
}

fn paint_sidebar_icon(ui: &egui::Ui, center: egui::Pos2, section: SidebarSection, color: Color32) {
    let painter = ui.painter();
    let point = |x, y| center + egui::vec2(x, y);
    let stroke = Stroke::new(1.5, color);
    match section {
        SidebarSection::Collections => {
            painter.line_segment([point(-8.0, -7.0), point(8.0, -7.0)], stroke);
            painter.add(egui::Shape::line(
                vec![
                    point(-8.0, -4.0),
                    point(8.0, -4.0),
                    point(6.0, 8.0),
                    point(-6.0, 8.0),
                    point(-8.0, -4.0),
                ],
                stroke,
            ));
        }
        SidebarSection::History => {
            painter.circle_stroke(center, 8.0, stroke);
            painter.line_segment([point(0.0, -5.0), center], stroke);
            painter.line_segment([center, point(4.5, 2.5)], stroke);
        }
    }
}

fn render_sidebar_notices(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    if state.workspace_error.is_none()
        && state.save_notice.is_none()
        && state.recovery_notice.is_none()
    {
        return;
    }

    ui.set_width(ui.available_width());
    if let Some(error) = &state.workspace_error {
        ui.add(egui::Label::new(RichText::new(error).color(Color32::LIGHT_RED)).wrap());
    }
    if let Some(notice) = &state.save_notice {
        ui.add(egui::Label::new(RichText::new(notice).color(Color32::LIGHT_GREEN)).truncate())
            .on_hover_text(notice);
    }
    if let Some(notice) = &state.recovery_notice {
        let mut dismiss = false;
        let details_id = egui::Id::unique(("sidebar-recovery-details", notice));
        let mut expanded = ui
            .data(|data| data.get_temp::<bool>(details_id))
            .unwrap_or(false);
        ui.horizontal_top(|ui| {
            if ui
                .small_button(if expanded { "▾" } else { "▸" })
                .on_hover_text(if expanded {
                    "Hide session details"
                } else {
                    "Show session details"
                })
                .clicked()
            {
                expanded = !expanded;
                ui.data_mut(|data| data.insert_temp(details_id, expanded));
            }
            let summary = if notice.contains("Some source requests changed on disk") {
                "Recovery · source files changed"
            } else {
                notice
                    .split_once(". ")
                    .map(|(summary, _)| summary)
                    .or_else(|| notice.split_once(": ").map(|(summary, _)| summary))
                    .unwrap_or(notice)
            };
            let width = (ui.available_width() - 26.0).max(0.0);
            ui.add_sized(
                [width, 0.0],
                egui::Label::new(RichText::new(summary).color(Color32::from_rgb(246, 196, 96)))
                    .truncate(),
            )
            .on_hover_text(notice);
            dismiss = ui
                .small_button("×")
                .on_hover_text("Dismiss notice")
                .clicked();
        });
        if expanded {
            egui::ScrollArea::vertical()
                .id_salt(details_id)
                .max_height(120.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(notice).color(Color32::from_rgb(246, 196, 96)),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
        }
        if dismiss {
            ui.data_mut(|data| data.remove::<bool>(details_id));
            state.recovery_notice = None;
        }
    }
    ui.add_space(4.0);
}

fn is_command_shortcut(
    ui: &egui::Ui,
    state: &WorkbenchState,
    command: super::state::Command,
) -> bool {
    state.shortcuts.binding(command).is_some_and(|binding| {
        ui.input(|input| {
            input.key_pressed(binding.key) && binding.matches(binding.key, input.modifiers)
        })
    })
}

fn selected_request_in_collection<'a>(
    selected_collection: Option<&str>,
    selected_request: Option<&'a str>,
    collection: &str,
) -> Option<&'a str> {
    selected_request.filter(|_| selected_collection == Some(collection))
}

fn code_panel_width(window_width: f32, sidebar_width: f32, open: bool) -> f32 {
    const WIDTH: f32 = 420.0;
    if open && window_width >= sidebar_width + CONTENT_MIN_WIDTH + WIDTH + SIDEBAR_DIVIDER_WIDTH {
        WIDTH
    } else {
        0.0
    }
}

fn clamped_sidebar_width(preferred: f32, available_width: f32) -> f32 {
    let maximum =
        (available_width - CONTENT_MIN_WIDTH - SIDEBAR_DIVIDER_WIDTH).clamp(0.0, SIDEBAR_MAX_WIDTH);
    preferred.clamp(SIDEBAR_MIN_WIDTH.min(maximum), maximum)
}

fn clamped_editor_height(preferred: f32, available_height: f32) -> f32 {
    let maximum = (available_height
        - RESPONSE_MIN_HEIGHT
        - EDITOR_RESPONSE_DIVIDER_HEIGHT
        - EDITOR_RESPONSE_GAP * 2.0)
        .max(0.0);
    preferred.clamp(EDITOR_MIN_HEIGHT.min(maximum), maximum)
}

fn short_editor_height(preferred: f32, available_height: f32) -> f32 {
    let maximum = (available_height
        - EDITOR_RESPONSE_DIVIDER_HEIGHT
        - EDITOR_RESPONSE_GAP
        - SHORT_RESPONSE_MIN_HEIGHT)
        .max(0.0);
    preferred.clamp(80.0_f32.min(maximum), maximum)
}

fn collection_matches_filter(collection: &CollectionSummary, filter: &str) -> bool {
    filter.trim().is_empty()
        || matches_filter(&collection.name, filter)
        || collection.items.iter().any(|item| match item {
            pocketfox_core::CollectionItemSummary::Request(request) => {
                matches_filter(&request.name, filter)
                    || request
                        .method
                        .as_deref()
                        .is_some_and(|method| matches_filter(method, filter))
            }
            pocketfox_core::CollectionItemSummary::Folder(folder) => {
                folder_matches_filter(folder, filter)
            }
        })
}

fn folder_matches_filter(folder: &pocketfox_core::CollectionFolderSummary, filter: &str) -> bool {
    matches_filter(&folder.name, filter)
        || folder.items.iter().any(|item| match item {
            pocketfox_core::CollectionItemSummary::Request(request) => {
                matches_filter(&request.name, filter)
                    || request
                        .method
                        .as_deref()
                        .is_some_and(|method| matches_filter(method, filter))
            }
            pocketfox_core::CollectionItemSummary::Folder(child) => {
                folder_matches_filter(child, filter)
            }
        })
}

fn matches_filter(value: &str, filter: &str) -> bool {
    value.to_lowercase().contains(&filter.trim().to_lowercase())
}

#[cfg(test)]
mod tests {
    #[test]
    fn code_panel_preserves_editor_width() {
        assert_eq!(super::code_panel_width(1512.0, 390.0, true), 420.0);
        assert_eq!(super::code_panel_width(1280.0, 520.0, true), 0.0);
        assert_eq!(super::code_panel_width(1512.0, 390.0, false), 0.0);
    }

    #[test]
    fn code_panel_keeps_send_inside_editor() {
        let context = eframe::egui::Context::default();
        let mut state = super::WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.active_document_mut().code_generation_open = true;
        let mut send_right = None;
        for _ in 0..6 {
            let output = context.run_ui(
                eframe::egui::RawInput {
                    screen_rect: Some(eframe::egui::Rect::from_min_size(
                        eframe::egui::Pos2::ZERO,
                        eframe::egui::vec2(1512.0, 948.0),
                    )),
                    ..Default::default()
                },
                |ui| super::render(ui, &mut state),
            );
            send_right = output.shapes.iter().find_map(|shape| match &shape.shape {
                eframe::egui::Shape::Text(text) if text.galley.text() == "Send" => {
                    Some(text.pos.x + text.galley.size().x)
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
        }
        assert!(
            send_right.is_some_and(|right| right < 1092.0),
            "{send_right:?}"
        );
    }
    use super::*;
    use eframe::egui::Vec2;
    use eframe::egui::{Pos2, Rect};
    use pocketfox_core::Application;
    use pocketfox_core::RequestSummary;
    use std::path::PathBuf;

    #[test]
    fn collection_menu_keeps_actions_and_disables_only_running_collection() {
        use CollectionMenuAction::*;
        let idle = collection_menu_items(false);
        let running = collection_menu_items(true);
        assert_eq!(
            idle.map(|(_, action, _)| action),
            [Request, Folder, Run, Rename, Scripts, Documentation]
        );
        assert!(idle.iter().all(|(_, _, enabled)| *enabled));
        for ((label, action, _), (other_label, other_action, enabled)) in idle.iter().zip(running) {
            assert_eq!((*label, *action), (other_label, other_action));
            assert_eq!(enabled, *action != Run);
        }
    }

    #[test]
    fn save_modal_blocks_workbench_shortcuts() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.save_dialog = Some(super::super::state::SaveDialog {
            collection_id: String::new(),
            folder_id: None,
            name: "Request".into(),
            focus_name: true,
            return_focus: None,
            description: String::new(),
            show_description: false,
            search: String::new(),
            expanded: Default::default(),
            new_collection_name: None,
        });
        let count = state.document_tabs().len();
        let frame = |state: &mut WorkbenchState, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                events,
                ..Default::default()
            };
            context
                .run_ui(input, |ui| render(ui, state))
                .drop_without_applying_deltas();
        };
        frame(&mut state, vec![]);
        frame(
            &mut state,
            vec![egui::Event::Key {
                key: egui::Key::N,
                physical_key: Some(egui::Key::N),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
        );
        assert_eq!(state.document_tabs().len(), count);
        assert!(state.save_dialog.is_some());
    }

    #[test]
    fn save_modal_selects_name_once_and_allows_keyboard_navigation() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.save_dialog = Some(super::super::state::SaveDialog {
            collection_id: String::new(),
            folder_id: None,
            name: "Request".into(),
            focus_name: true,
            return_focus: None,
            description: String::new(),
            show_description: false,
            search: String::new(),
            expanded: Default::default(),
            new_collection_name: None,
        });
        let frame = |state: &mut WorkbenchState, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                events,
                ..Default::default()
            };
            context
                .run_ui(input, |ui| render(ui, state))
                .drop_without_applying_deltas();
        };
        frame(&mut state, vec![]);
        let name_focus = context.memory(|memory| memory.focused());
        assert!(name_focus.is_some());
        frame(&mut state, vec![egui::Event::Text("Renamed".into())]);
        assert_eq!(state.save_dialog.as_ref().unwrap().name, "Renamed");
        frame(
            &mut state,
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: Some(egui::Key::Tab),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(&mut state, vec![]);
        assert_ne!(context.memory(|memory| memory.focused()), name_focus);
    }

    #[test]
    fn text_dialogs_select_initial_value_and_allow_tab_navigation() {
        for dialog in 0..6 {
            let context = egui::Context::default();
            let mut state = WorkbenchState::new(Application::new().unwrap());
            match dialog {
                0 => state.open_collection_dialog(),
                1 => state.open_collection_rename_dialog("collection", "Original"),
                2 => state.open_create_folder_dialog("collection", None),
                3 => state.open_rename_folder_dialog("collection", "folder", "Original"),
                4 => state.open_request_rename_dialog("collection", "request", "Original"),
                _ => state.open_link_collection_dialog(),
            }
            let frame = |state: &mut WorkbenchState, events| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                    events,
                    ..Default::default()
                };
                context
                    .run_ui(input, |ui| render(ui, state))
                    .drop_without_applying_deltas();
            };
            frame(&mut state, vec![]);
            let name_focus = context.memory(|memory| memory.focused());
            assert!(name_focus.is_some());
            frame(&mut state, vec![egui::Event::Text("Edited".into())]);
            let name = match dialog {
                0 | 1 => state.collection_dialog.as_deref(),
                2 | 3 => state
                    .collection_folder_dialog
                    .as_ref()
                    .map(|dialog| dialog.name.as_str()),
                4 => state
                    .request_rename_dialog
                    .as_ref()
                    .map(|dialog| dialog.name.as_str()),
                _ => state.link_collection_dialog.as_deref(),
            };
            assert_eq!(name, Some("Edited"));
            frame(
                &mut state,
                vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: Some(egui::Key::Tab),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            frame(&mut state, vec![]);
            assert_ne!(context.memory(|memory| memory.focused()), name_focus);
        }
    }

    #[test]
    fn tag_editor_focuses_add_then_allows_tab_to_remove() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let result = pocketfox_core::WorkspaceSearchResult {
            entity_type: pocketfox_core::WorkspaceSearchEntityType::Collection,
            collection_id: Some("demo".into()),
            id: "demo".into(),
            owner_request_id: None,
            name: "Demo".into(),
            path: PathBuf::from("collection.json"),
            matches: Vec::new(),
        };
        state
            .workspace_search
            .selected_keys
            .insert(super::super::state::search_result_key(&result));
        state.workspace_search.response = Some(pocketfox_core::WorkspaceSearchResponse {
            results: vec![result],
            warnings: Vec::new(),
        });
        state.open_workspace_tag_edit();
        let frame = |state: &mut WorkbenchState, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                events,
                ..Default::default()
            };
            context
                .run_ui(input, |ui| render(ui, state))
                .drop_without_applying_deltas();
        };
        frame(&mut state, vec![]);
        assert_eq!(
            context.memory(|memory| memory.focused()),
            Some(egui::Id::unique("workspace-tag-edit-add"))
        );
        frame(&mut state, vec![egui::Event::Text("release".into())]);
        assert_eq!(
            state
                .workspace_search
                .tag_edit_dialog
                .as_ref()
                .unwrap()
                .add_tags,
            "release"
        );
        frame(
            &mut state,
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: Some(egui::Key::Tab),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(&mut state, vec![]);
        assert_ne!(
            context.memory(|memory| memory.focused()),
            Some(egui::Id::unique("workspace-tag-edit-add"))
        );
    }

    #[test]
    fn canceling_save_returns_focus_to_the_previous_field() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let previous = egui::Id::unique("previous-field");
        let mut value = String::new();
        let mut frame = |state: &mut WorkbenchState, events, focus_previous| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                events,
                ..Default::default()
            };
            context
                .run_ui(input, |ui| {
                    let focus_to_restore = state.pending_focus.take();
                    let field = ui.add(egui::TextEdit::singleline(&mut value).id(previous));
                    if focus_previous {
                        field.request_focus();
                    }
                    workspace_dialogs::render_save_dialog(ui.ctx(), state);
                    restore_pending_focus(ui.ctx(), focus_to_restore);
                })
                .drop_without_applying_deltas();
        };
        frame(&mut state, vec![], true);
        assert_eq!(context.memory(|memory| memory.focused()), Some(previous));
        state.save_dialog = Some(super::super::state::SaveDialog {
            collection_id: String::new(),
            folder_id: None,
            name: "Request".into(),
            focus_name: true,
            return_focus: Some(previous),
            description: String::new(),
            show_description: false,
            search: String::new(),
            expanded: Default::default(),
            new_collection_name: None,
        });
        frame(&mut state, vec![], false);
        assert_ne!(context.memory(|memory| memory.focused()), Some(previous));
        frame(
            &mut state,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            false,
        );
        assert!(state.save_dialog.is_none());
        frame(&mut state, vec![], false);
        assert_eq!(context.memory(|memory| memory.focused()), Some(previous));
    }

    #[test]
    fn canceling_save_restores_the_request_url_focus() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let url_id = egui::Id::unique(("request-url-input", state.active_document_mut().id));
        let frame = |state: &mut WorkbenchState, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                events,
                ..Default::default()
            };
            context
                .run_ui(input, |ui| render(ui, state))
                .drop_without_applying_deltas();
        };
        frame(&mut state, vec![]);
        context.memory_mut(|memory| memory.request_focus(url_id));
        frame(&mut state, vec![]);
        assert_eq!(context.memory(|memory| memory.focused()), Some(url_id));
        state.save_dialog = Some(super::super::state::SaveDialog {
            collection_id: String::new(),
            folder_id: None,
            name: "Request".into(),
            focus_name: true,
            return_focus: Some(url_id),
            description: String::new(),
            show_description: false,
            search: String::new(),
            expanded: Default::default(),
            new_collection_name: None,
        });
        frame(&mut state, vec![]);
        frame(
            &mut state,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(&mut state, vec![]);
        frame(&mut state, vec![]);
        assert_eq!(context.memory(|memory| memory.focused()), Some(url_id));
    }

    #[test]
    fn default_shortcut_map_preserves_keyboard_actions() {
        use super::super::state::{Command, ShortcutMap};
        let shortcuts = ShortcutMap::default();
        assert_eq!(shortcuts.label(Command::NewRequest), "⌘N");
        assert_eq!(shortcuts.label(Command::SearchWorkspace), "⌘K");
        assert_eq!(shortcuts.label(Command::SendRequest), "⌘↵");
        assert_eq!(shortcuts.label(Command::DryRun), "⌘Shift+R");
        assert_eq!(shortcuts.label(Command::CancelRequest), "⌘Shift+X");
        assert_eq!(shortcuts.label(Command::NetworkConsole), "⌘Shift+C");
        assert_eq!(shortcuts.label(Command::PreviousRequestTab), "⌘Alt+←");
        assert_eq!(shortcuts.label(Command::NextRequestTab), "⌘Alt+→");
    }

    #[test]
    fn app_bar_separator_does_not_consume_a_full_interaction_row() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let mut gap = 0.0;
        let mut app_bar_height = 0.0;
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                let app_bar = app_bar::render(ui, &mut state);
                app_bar_height = app_bar.height();
                gap = ui.cursor().top() - app_bar.bottom();
            },
        );
        output.drop_without_applying_deltas();

        assert!(gap < 16.0, "app-bar gap was {gap} points");
        assert!(
            app_bar_height <= 50.0,
            "app bar is taller than the reference header: {app_bar_height} points"
        );
    }

    #[test]
    fn long_success_notice_does_not_push_the_tree_down() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.save_notice = Some(format!("Moved request {}", "длинное имя ".repeat(50)));
        let mut height = 0.0;
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(220.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    let top = ui.cursor().top();
                    render_sidebar_notices(ui, &mut state);
                    height = ui.cursor().top() - top;
                },
            )
            .drop_without_applying_deltas();
        assert!(height < 32.0, "notice occupied {height} points");
    }

    #[test]
    fn recovery_notice_keeps_tree_visible_and_reveals_details_on_click() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let notice = format!(
            "Recovered 12 request tab(s) from the local session. Some source requests changed on disk; recovered drafts were kept separate: {}",
            "long request name ".repeat(40)
        );
        state.recovery_notice = Some(notice.clone());
        let origin = std::cell::Cell::new(Pos2::ZERO);
        let height = std::cell::Cell::new(0.0);
        let frame = |state: &mut WorkbenchState, events| {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(240.0, 600.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(220.0);
                        origin.set(ui.cursor().min);
                        let top = ui.cursor().top();
                        render_sidebar_notices(ui, state);
                        height.set(ui.cursor().top() - top);
                    },
                )
                .drop_without_applying_deltas();
        };
        frame(&mut state, vec![]);
        assert!(height.get() < 36.0);
        let pointer = origin.get() + egui::vec2(9.0, 10.0);
        frame(&mut state, vec![egui::Event::PointerMoved(pointer)]);
        for pressed in [true, false] {
            frame(
                &mut state,
                vec![egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        assert_eq!(
            context.data(|data| data
                .get_temp::<bool>(egui::Id::unique(("sidebar-recovery-details", &notice)))),
            Some(true)
        );
        assert!(height.get() > 40.0);
    }

    #[test]
    fn compact_navigation_switches_between_workspace_and_request() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let frame = |state: &mut WorkbenchState, events| {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(480.0, 600.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| render(ui, state),
                )
                .drop_without_applying_deltas();
        };
        frame(&mut state, vec![]);
        let pointer = Pos2::new(45.0, 60.0);
        for expected in [true, false] {
            frame(&mut state, vec![egui::Event::PointerMoved(pointer)]);
            for pressed in [true, false] {
                frame(
                    &mut state,
                    vec![egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            assert_eq!(state.compact_sidebar_open, expected);
        }
    }

    #[test]
    fn sidebar_navigation_icon_and_label_share_the_click_target() {
        for y_offset in [14.0, 38.0] {
            let context = egui::Context::default();
            let origin = std::cell::Cell::new(Pos2::ZERO);
            let mut clicked = false;
            let mut frame = |events| {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        origin.set(ui.cursor().min);
                        clicked |=
                            render_sidebar_rail_button(ui, SidebarSection::Collections, false);
                    },
                );
                output.drop_without_applying_deltas();
            };
            frame(vec![]);
            let pointer = origin.get() + Vec2::new(36.0, y_offset);
            frame(vec![egui::Event::PointerMoved(pointer)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert!(clicked, "navigation target at y={y_offset} did not click");
        }
    }

    fn collection() -> CollectionSummary {
        CollectionSummary {
            id: "demo".into(),
            name: "Demo APIs".into(),
            description: String::new(),
            tags: Vec::new(),
            path: PathBuf::from("collections/demo.pfox"),
            requests: vec![
                RequestSummary {
                    id: "users".into(),
                    name: "List Users".into(),
                    method: Some("GET".into()),
                },
                RequestSummary {
                    id: "health".into(),
                    name: "Health Check".into(),
                    method: Some("HEAD".into()),
                },
            ],
            items: vec![
                pocketfox_core::CollectionItemSummary::Request(RequestSummary {
                    id: "users".into(),
                    name: "List Users".into(),
                    method: Some("GET".into()),
                }),
                pocketfox_core::CollectionItemSummary::Request(RequestSummary {
                    id: "health".into(),
                    name: "Health Check".into(),
                    method: Some("HEAD".into()),
                }),
            ],
            availability: pocketfox_core::CollectionAvailability::Available,
            error: None,
        }
    }

    #[test]
    fn sidebar_selection_is_scoped_to_the_collection() {
        assert_eq!(
            selected_request_in_collection(Some("one"), Some("shared"), "one"),
            Some("shared")
        );
        assert_eq!(
            selected_request_in_collection(Some("one"), Some("shared"), "two"),
            None
        );
        assert_eq!(
            selected_request_in_collection(None, Some("shared"), "one"),
            None
        );
    }

    #[test]
    fn sidebar_filter_matches_collection_or_request_names_case_insensitively() {
        let collection = collection();
        assert!(collection_matches_filter(&collection, "demo"));
        assert!(collection_matches_filter(&collection, "users"));
        assert!(!collection_matches_filter(&collection, "missing"));
    }

    #[test]
    fn sidebar_filter_matches_http_methods_case_insensitively() {
        let collection = collection();
        assert!(collection_matches_filter(&collection, "head"));
        assert!(collection_matches_filter(&collection, "get"));
    }

    #[test]
    fn empty_sidebar_filter_keeps_all_requests_visible() {
        let collection = collection();
        assert!(collection_matches_filter(&collection, ""));
        assert!(collection_matches_filter(&collection, "  "));
    }

    #[test]
    fn sidebar_width_stays_within_bounds_and_preserves_editor_space() {
        assert_eq!(clamped_sidebar_width(80.0, 1200.0), SIDEBAR_MIN_WIDTH);
        assert_eq!(clamped_sidebar_width(900.0, 1200.0), SIDEBAR_MAX_WIDTH);
        assert_eq!(clamped_sidebar_width(500.0, 850.0), 364.0);
        assert_eq!(clamped_sidebar_width(520.0, 1000.0), 514.0);
    }

    #[test]
    fn collection_tree_scrolls_and_reverses_for_wheel_and_trackpad() {
        for source in [
            egui::MouseWheelSource::Wheel,
            egui::MouseWheelSource::Trackpad,
        ] {
            let context = egui::Context::default();
            let mut state = WorkbenchState::new(Application::new().unwrap());
            let mut collection = collection();
            collection.requests = (0..100)
                .map(|index| RequestSummary {
                    id: index.to_string(),
                    name: format!("Request {index:02}"),
                    method: Some("GET".into()),
                })
                .collect();
            collection.items = collection
                .requests
                .iter()
                .cloned()
                .map(pocketfox_core::CollectionItemSummary::Request)
                .collect();
            state.workspace = Ok(pocketfox_core::WorkspaceSummary {
                root: PathBuf::from("/test"),
                name: "Test".into(),
                collections: vec![collection],
            });
            state.sidebar_search = "Demo APIs".into();
            let mut frame = |events| {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            Pos2::ZERO,
                            Vec2::new(1200.0, 600.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| render(ui, &mut state),
                );
                let position = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Request 00" => {
                        Some(text.visual_bounding_rect().top())
                    }
                    _ => None,
                });
                output.drop_without_applying_deltas();
                position
            };
            for _ in 0..5 {
                frame(vec![]);
            }
            let before = frame(vec![]).expect("first request");
            frame(vec![egui::Event::PointerMoved(Pos2::new(240.0, 350.0))]);
            let wheel = |delta, source| egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, delta),
                phase: egui::TouchPhase::Move,
                source,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![wheel(-180.0, source)]);
            let down = frame(vec![]).unwrap_or(f32::NEG_INFINITY);
            assert!(
                down < before,
                "{source:?} did not scroll down: {before} -> {down}"
            );
            frame(vec![wheel(360.0, source)]);
            let mut up = None;
            for _ in 0..20 {
                up = frame(vec![]).or(up);
            }
            assert!(
                up.is_some_and(|up| up > down),
                "{source:?} did not reverse: {down} -> {up:?}"
            );
        }
    }

    #[test]
    fn editor_splitter_preserves_response_space_and_fits_short_windows() {
        assert_eq!(clamped_editor_height(90.0, 900.0), EDITOR_MIN_HEIGHT);
        assert_eq!(clamped_editor_height(500.0, 900.0), 500.0);
        assert_eq!(clamped_editor_height(900.0, 700.0), 498.0);
        assert_eq!(clamped_editor_height(500.0, 200.0), 0.0);
    }

    #[test]
    fn short_window_with_console_keeps_editor_tabs_and_content_separate() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.network_console_open = true;
        state.active_document_mut().request_tab = super::super::state::RequestTab::Params;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(480.0, 600.0))),
            ..Default::default()
        };
        let output = context.run_ui(input, |ui| render(ui, &mut state));
        let text_bounds = |name: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == name => {
                    Some((text.visual_bounding_rect(), shape.clip_rect))
                }
                _ => None,
            })
        };
        let bounds = (
            text_bounds("Params"),
            text_bounds("Query Params"),
            text_bounds("Network Console"),
        );
        output.drop_without_applying_deltas();
        let (tab, _) = bounds.0.expect("Params tab");
        let (content, clip) = bounds.1.expect("Query Params content");
        let (console, _) = bounds.2.expect("Console header");
        assert!(tab.bottom() <= content.top());
        assert!(clip.contains(content.center()));
        assert!(content.bottom() < console.top());
    }

    #[test]
    fn short_window_reserves_space_for_the_scrollbar() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let mut send_clip = None;
        for _ in 0..5 {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(720.0, 500.0))),
                    ..Default::default()
                },
                |ui| render(ui, &mut state),
            );
            send_clip = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Send" => Some(shape.clip_rect),
                _ => None,
            });
            output.drop_without_applying_deltas();
        }
        assert!(send_clip.expect("Send button").right() <= 710.0);
    }

    #[test]
    fn short_window_keeps_editor_and_response_controls_visible() {
        for width in [480.0, 800.0] {
            let context = egui::Context::default();
            let mut state = WorkbenchState::new(Application::new().unwrap());
            state.compact_sidebar_open = false;
            state.active_document_mut().params = (0..60)
                .map(|i| pocketfox_core::NameValue::new(format!("key{i}"), "value"))
                .collect();
            let mut visible = Vec::new();
            for _ in 0..4 {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))),
                        ..Default::default()
                    },
                    |ui| render(ui, &mut state),
                );
                visible = ["Params", "Response"]
                    .into_iter()
                    .map(|label| {
                        output.shapes.iter().any(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == label => shape
                                .clip_rect
                                .contains(text.visual_bounding_rect().center()),
                            _ => false,
                        })
                    })
                    .collect();
                output.drop_without_applying_deltas();
            }
            assert_eq!(visible, [true, true], "width {width}");
            for frame in 0..8 {
                let events = if frame == 0 {
                    vec![
                        egui::Event::PointerMoved(Pos2::new(200.0, 390.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: Vec2::new(0.0, -250.0),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Wheel,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                } else {
                    vec![]
                };
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| render(ui, &mut state),
                );
                for label in ["Send", "Response"] {
                    assert!(
                        output.shapes.iter().any(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == label => {
                                shape
                                    .clip_rect
                                    .contains(text.visual_bounding_rect().center())
                            }
                            _ => false,
                        }),
                        "{label} hidden at width {width}"
                    );
                }
                output.drop_without_applying_deltas();
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CollectionMenuAction {
    Request,
    Folder,
    Run,
    Rename,
    Scripts,
    Documentation,
}

fn collection_menu_items(running: bool) -> [(&'static str, CollectionMenuAction, bool); 6] {
    use CollectionMenuAction::*;
    [
        ("New request", Request, true),
        ("New folder", Folder, true),
        ("Run collection…", Run, !running),
        ("Rename collection", Rename, true),
        ("Edit scripts…", Scripts, true),
        ("Edit documentation…", Documentation, true),
    ]
}

fn collection_menu(ui: &mut egui::Ui, running: bool) -> Option<CollectionMenuAction> {
    use CollectionMenuAction::*;
    let mut action = None;
    for (label, item, enabled) in collection_menu_items(running) {
        if matches!(item, Run | Rename) {
            ui.separator();
        }
        if super::theme::menu_item(ui, label, enabled).clicked() {
            action = Some(item);
            ui.close();
        }
    }
    action
}

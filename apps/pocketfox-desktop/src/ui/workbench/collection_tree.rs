use super::super::{
    request_editor,
    theme::{MUTED, menu_item, submenu},
};
use eframe::egui::{self, RichText};
use pocketfox_core::{
    CollectionFolderSummary, CollectionItemSummary, CollectionSummary, RequestSummary,
    WorkspaceSummary,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TreeAction {
    OpenRequest(String),
    CreateRequest(Option<String>),
    CreateFolder(Option<String>),
    RenameFolder(String, String),
    DuplicateFolder(String),
    DeleteFolder(String),
    RunFolder(String),
    EditScripts(String, String),
    EditMetadata(String, String),
    MoveFolder(String, Option<String>),
    RenameRequest(String, String),
    DuplicateRequest(String, String),
    MoveRequestToCollection(String, String),
    MoveRequestToFolder(String, Option<String>),
    ReorderItem(Option<String>, String, usize),
    DeleteRequest(String),
}

pub(super) fn render(
    ui: &mut egui::Ui,
    collection: &CollectionSummary,
    workspace: &WorkspaceSummary,
    filter: &str,
    selected_request_id: Option<&str>,
    right_edge: f32,
    reveal_selection: bool,
) -> Vec<TreeAction> {
    let mut actions = Vec::new();
    if let Some(error) = &collection.error {
        ui.colored_label(egui::Color32::LIGHT_RED, error);
        return actions;
    }
    if collection.items.is_empty() {
        ui.label(RichText::new("No requests or folders").small().color(MUTED));
    }
    let folders = all_folders(workspace, &collection.id);
    let mut context = TreeRenderContext {
        workspace,
        collection_id: &collection.id,
        right_edge,
        filter,
        selected_request_id,
        reveal_selection,
        folders: &folders,
        actions: &mut actions,
    };
    render_items(ui, &collection.items, None, &mut context);
    actions
}

struct TreeRenderContext<'a> {
    workspace: &'a WorkspaceSummary,
    collection_id: &'a str,
    right_edge: f32,
    filter: &'a str,
    selected_request_id: Option<&'a str>,
    reveal_selection: bool,
    folders: &'a [FolderChoice],
    actions: &'a mut Vec<TreeAction>,
}

fn render_items(
    ui: &mut egui::Ui,
    items: &[CollectionItemSummary],
    parent_folder_id: Option<&str>,
    context: &mut TreeRenderContext<'_>,
) {
    ui.set_width((context.right_edge - ui.cursor().left()).max(0.0));
    for (index, item) in items.iter().enumerate() {
        match item {
            CollectionItemSummary::Request(request) => {
                if !request_matches(request, context.filter) {
                    continue;
                }
                render_request(ui, request, parent_folder_id, index, items.len(), context);
            }
            CollectionItemSummary::Folder(folder) => {
                if !folder_matches(folder, context.filter) {
                    continue;
                }
                render_folder(ui, folder, parent_folder_id, index, items.len(), context);
            }
        }
    }
}

fn render_folder(
    ui: &mut egui::Ui,
    folder: &CollectionFolderSummary,
    parent_folder_id: Option<&str>,
    index: usize,
    siblings: usize,
    context: &mut TreeRenderContext<'_>,
) {
    let id = ui.make_persistent_id(&folder.id);
    let mut collapse = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        !context.filter.trim().is_empty(),
    );
    if context.reveal_selection
        && context
            .selected_request_id
            .is_some_and(|request_id| folder_contains_request(folder, request_id))
    {
        collapse.set_open(true);
    }
    let mut toggle_folder = false;
    let (_, header, _) = collapse
        .show_header(ui, |ui| {
            let label_width = (ui.available_width() - 38.0).max(0.0);
            toggle_folder = ui
                .allocate_ui_with_layout(
                    egui::vec2(label_width, ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(format!("▰ {}", folder.name)))
                                .truncate()
                                .sense(egui::Sense::click()),
                        )
                    },
                )
                .inner
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(&folder.name)
                .clicked();
            ui.menu_button("⋯", |ui| {
                render_folder_menu(ui, folder, parent_folder_id, index, siblings, context);
            })
            .response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Folder actions");
        })
        .body(|ui| {
            if folder.items.is_empty() {
                ui.label(RichText::new("Empty folder").small().color(MUTED));
            } else {
                render_items(ui, &folder.items, Some(&folder.id), context);
            }
        });
    if toggle_folder {
        let mut collapse =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        collapse.toggle(ui);
        collapse.store(ui.ctx());
    }
    header
        .response
        .clone()
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    header.response.context_menu(|ui| {
        render_folder_menu(ui, folder, parent_folder_id, index, siblings, context);
    });
}

fn folder_contains_request(folder: &CollectionFolderSummary, request_id: &str) -> bool {
    folder.items.iter().any(|item| match item {
        CollectionItemSummary::Request(request) => request.id == request_id,
        CollectionItemSummary::Folder(child) => folder_contains_request(child, request_id),
    })
}

fn render_folder_menu(
    ui: &mut egui::Ui,
    folder: &CollectionFolderSummary,
    parent_folder_id: Option<&str>,
    index: usize,
    siblings: usize,
    context: &mut TreeRenderContext<'_>,
) {
    let mut focus_first = tree_menu_needs_focus(ui);
    if tree_menu_item(ui, "New request", true, &mut focus_first).clicked() {
        context
            .actions
            .push(TreeAction::CreateRequest(Some(folder.id.clone())));
        ui.close();
    }
    if menu_item(ui, "New folder inside", true).clicked() {
        context
            .actions
            .push(TreeAction::CreateFolder(Some(folder.id.clone())));
        ui.close();
    }
    ui.separator();
    if menu_item(ui, "Move up", index > 0).clicked() {
        context.actions.push(TreeAction::ReorderItem(
            parent_folder_id.map(str::to_owned),
            folder.id.clone(),
            index - 1,
        ));
        ui.close();
    }
    if menu_item(ui, "Move down", index + 1 < siblings).clicked() {
        context.actions.push(TreeAction::ReorderItem(
            parent_folder_id.map(str::to_owned),
            folder.id.clone(),
            index + 1,
        ));
        ui.close();
    }
    if menu_item(ui, "Rename folder", true).clicked() {
        context.actions.push(TreeAction::RenameFolder(
            folder.id.clone(),
            folder.name.clone(),
        ));
        ui.close();
    }
    if menu_item(ui, "Duplicate folder", true).clicked() {
        context
            .actions
            .push(TreeAction::DuplicateFolder(folder.id.clone()));
        ui.close();
    }
    let can_move = parent_folder_id.is_some()
        || context.folders.iter().any(|destination| {
            destination.id != folder.id
                && !folder_contains(folder, &destination.id)
                && Some(destination.id.as_str()) != parent_folder_id
        });
    submenu(ui, "Move folder to", can_move, |ui| {
        if parent_folder_id.is_some() && menu_item(ui, "Collection root", true).clicked() {
            context
                .actions
                .push(TreeAction::MoveFolder(folder.id.clone(), None));
            ui.close();
        }
        for destination in context.folders {
            if destination.id != folder.id
                && !folder_contains(folder, &destination.id)
                && Some(destination.id.as_str()) != parent_folder_id
                && menu_item(ui, &destination.path, true).clicked()
            {
                context.actions.push(TreeAction::MoveFolder(
                    folder.id.clone(),
                    Some(destination.id.clone()),
                ));
                ui.close();
            }
        }
    });
    if menu_item(ui, "Run folder…", true).clicked() {
        context
            .actions
            .push(TreeAction::RunFolder(folder.id.clone()));
        ui.close();
    }
    if menu_item(ui, "Edit scripts…", true).clicked() {
        context.actions.push(TreeAction::EditScripts(
            folder.id.clone(),
            folder.name.clone(),
        ));
        ui.close();
    }
    if menu_item(ui, "Edit documentation…", true).clicked() {
        context.actions.push(TreeAction::EditMetadata(
            folder.id.clone(),
            folder.name.clone(),
        ));
        ui.close();
    }
    if menu_item(ui, "Delete folder…", true).clicked() {
        context
            .actions
            .push(TreeAction::DeleteFolder(folder.id.clone()));
        ui.close();
    }
}

fn folder_contains(folder: &CollectionFolderSummary, folder_id: &str) -> bool {
    folder.items.iter().any(|item| match item {
        CollectionItemSummary::Request(_) => false,
        CollectionItemSummary::Folder(child) => {
            child.id == folder_id || folder_contains(child, folder_id)
        }
    })
}

fn render_request(
    ui: &mut egui::Ui,
    request: &RequestSummary,
    parent_folder_id: Option<&str>,
    index: usize,
    siblings: usize,
    context: &mut TreeRenderContext<'_>,
) {
    ui.horizontal(|ui| {
        const ROW_HEIGHT: f32 = 24.0;
        const MENU_WIDTH: f32 = 30.0;
        const METHOD_WIDTH: f32 = 46.0;
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().interact_size.y = ROW_HEIGHT;
        let selected = request_row_is_selected(request, context.selected_request_id);
        let row_rect = egui::Rect::from_min_size(
            ui.cursor().min,
            egui::vec2(
                (context.right_edge - ui.cursor().left()).max(0.0),
                ROW_HEIGHT,
            ),
        );
        let row_hovered = ui.rect_contains_pointer(row_rect);
        if selected || row_hovered {
            let fill = if selected {
                ui.visuals().selection.bg_fill
            } else {
                ui.visuals().widgets.hovered.weak_bg_fill
            };
            ui.painter().rect_filled(row_rect, 2, fill);
        }
        let width = (ui.available_width() - MENU_WIDTH).max(0.0);
        let button = egui::Button::new("").frame(false);
        let row = ui.add_sized([width, ROW_HEIGHT], button);
        row.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &request.name)
        });
        let text_color = if selected {
            egui::Color32::WHITE
        } else {
            ui.style().interact(&row).fg_stroke.color
        };
        let center_y = row.rect.center().y;
        if let Some(method) = &request.method {
            let mut label = egui::text::LayoutJob::simple_singleline(
                method.clone(),
                egui::FontId::proportional(11.0),
                request_editor::method_color(method),
            );
            label.wrap.max_width = METHOD_WIDTH - 10.0;
            label.wrap.max_rows = 1;
            let galley = ui.painter().layout_job(label);
            ui.painter().galley(
                egui::pos2(row.rect.left() + 6.0, center_y - galley.size().y / 2.0),
                galley,
                request_editor::method_color(method),
            );
        }
        let mut title = egui::text::LayoutJob::simple_singleline(
            request.name.clone(),
            egui::TextStyle::Body.resolve(ui.style()),
            text_color,
        );
        title.wrap.max_width = (row.rect.width() - METHOD_WIDTH - 8.0).max(0.0);
        title.wrap.max_rows = 1;
        let galley = ui.painter().layout_job(title);
        ui.painter().galley(
            egui::pos2(
                row.rect.left() + METHOD_WIDTH,
                center_y - galley.size().y / 2.0,
            ),
            galley,
            text_color,
        );
        let row = row
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{}{}",
                request
                    .method
                    .as_deref()
                    .map_or(String::new(), |method| format!("{method} ")),
                request.name,
            ));
        if row.clicked() {
            context
                .actions
                .push(TreeAction::OpenRequest(request.id.clone()));
        }
        row.context_menu(|ui| {
            render_request_menu(ui, request, parent_folder_id, index, siblings, context);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let inactive = &mut ui.visuals_mut().widgets.inactive;
            inactive.bg_fill = egui::Color32::TRANSPARENT;
            inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
            inactive.bg_stroke = egui::Stroke::NONE;
            ui.menu_button("⋯", |ui| {
                render_request_menu(ui, request, parent_folder_id, index, siblings, context);
            })
            .response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Request actions");
        });
    });
}

fn render_request_menu(
    ui: &mut egui::Ui,
    request: &RequestSummary,
    parent_folder_id: Option<&str>,
    index: usize,
    siblings: usize,
    context: &mut TreeRenderContext<'_>,
) {
    let mut focus_first = tree_menu_needs_focus(ui);
    if tree_menu_item(ui, "Move up", index > 0, &mut focus_first).clicked() {
        context.actions.push(TreeAction::ReorderItem(
            parent_folder_id.map(str::to_owned),
            request.id.clone(),
            index - 1,
        ));
        ui.close();
    }
    if tree_menu_item(ui, "Move down", index + 1 < siblings, &mut focus_first).clicked() {
        context.actions.push(TreeAction::ReorderItem(
            parent_folder_id.map(str::to_owned),
            request.id.clone(),
            index + 1,
        ));
        ui.close();
    }
    let can_move_to_folder = parent_folder_id.is_some()
        || context
            .folders
            .iter()
            .any(|folder| Some(folder.id.as_str()) != parent_folder_id);
    let response = submenu(ui, "Move to folder", can_move_to_folder, |ui| {
        if parent_folder_id.is_some() && menu_item(ui, "Collection root", true).clicked() {
            context
                .actions
                .push(TreeAction::MoveRequestToFolder(request.id.clone(), None));
            ui.close();
        }
        for folder in context.folders {
            if Some(folder.id.as_str()) != parent_folder_id
                && menu_item(ui, &folder.path, true).clicked()
            {
                context.actions.push(TreeAction::MoveRequestToFolder(
                    request.id.clone(),
                    Some(folder.id.clone()),
                ));
                ui.close();
            }
        }
    });
    focus_first_enabled(&response, can_move_to_folder, &mut focus_first);
    let can_move_to_collection = context
        .workspace
        .collections
        .iter()
        .any(|target| target.id != context.collection_id && target.error.is_none());
    let response = submenu(ui, "Move to collection", can_move_to_collection, |ui| {
        for target in &context.workspace.collections {
            if target.id != context.collection_id
                && target.error.is_none()
                && menu_item(ui, &target.name, true).clicked()
            {
                context.actions.push(TreeAction::MoveRequestToCollection(
                    request.id.clone(),
                    target.id.clone(),
                ));
                ui.close();
            }
        }
    });
    focus_first_enabled(&response, can_move_to_collection, &mut focus_first);
    if tree_menu_item(ui, "Duplicate request", true, &mut focus_first).clicked() {
        context.actions.push(TreeAction::DuplicateRequest(
            request.id.clone(),
            format!("{} copy", request.name),
        ));
        ui.close();
    }
    if menu_item(ui, "Rename request", true).clicked() {
        context.actions.push(TreeAction::RenameRequest(
            request.id.clone(),
            request.name.clone(),
        ));
        ui.close();
    }
    if menu_item(ui, "Delete request…", true).clicked() {
        context
            .actions
            .push(TreeAction::DeleteRequest(request.id.clone()));
        ui.close();
    }
}

fn tree_menu_needs_focus(ui: &egui::Ui) -> bool {
    if ui.is_sizing_pass() {
        return false;
    }
    let id = ui.scope_id().with("tree-menu-last-pass");
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx().data_mut(|data| {
        let previous = data.get_temp::<u64>(id);
        data.insert_temp(id, pass);
        previous.is_none_or(|previous| pass > previous + 1)
    })
}

fn focus_first_enabled(response: &egui::Response, enabled: bool, pending: &mut bool) {
    if *pending && enabled {
        response.request_focus();
        *pending = false;
    }
}

fn tree_menu_item(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    focus_first: &mut bool,
) -> egui::Response {
    let response = menu_item(ui, label, enabled);
    focus_first_enabled(&response, enabled, focus_first);
    response
}

fn request_matches(request: &RequestSummary, filter: &str) -> bool {
    filter.trim().is_empty()
        || request
            .name
            .to_lowercase()
            .contains(&filter.trim().to_lowercase())
        || request.method.as_deref().is_some_and(|method| {
            method
                .to_lowercase()
                .contains(&filter.trim().to_lowercase())
        })
}

fn request_row_is_selected(request: &RequestSummary, selected_request_id: Option<&str>) -> bool {
    selected_request_id == Some(request.id.as_str())
}

fn folder_matches(folder: &CollectionFolderSummary, filter: &str) -> bool {
    filter.trim().is_empty()
        || folder
            .name
            .to_lowercase()
            .contains(&filter.trim().to_lowercase())
        || folder.items.iter().any(|item| match item {
            CollectionItemSummary::Request(request) => request_matches(request, filter),
            CollectionItemSummary::Folder(child) => folder_matches(child, filter),
        })
}

struct FolderChoice {
    id: String,
    path: String,
}

fn all_folders(workspace: &WorkspaceSummary, collection_id: &str) -> Vec<FolderChoice> {
    let Some(collection) = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
    else {
        return Vec::new();
    };
    let mut folders = Vec::new();
    collect_folders(&collection.items, "", &mut folders);
    folders
}

fn collect_folders(items: &[CollectionItemSummary], parent: &str, folders: &mut Vec<FolderChoice>) {
    for item in items {
        if let CollectionItemSummary::Folder(folder) = item {
            let path = if parent.is_empty() {
                folder.name.clone()
            } else {
                format!("{parent} / {}", folder.name)
            };
            folders.push(FolderChoice {
                id: folder.id.clone(),
                path: path.clone(),
            });
            collect_folders(&folder.items, &path, folders);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_menu_focus_stays_in_popup_and_enters_submenu() {
        let context = egui::Context::default();
        let mut first = None;
        let mut parent = None;
        let mut child = None;
        let mut anchor = egui::Rect::NOTHING;
        let mut frame = |events| {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let menu = ui.menu_button("Actions", |ui| {
                            let mut pending = tree_menu_needs_focus(ui);
                            first = Some(tree_menu_item(ui, "First", true, &mut pending).id);
                            let response = submenu(ui, "Move", true, |ui| {
                                child = Some(menu_item(ui, "Destination", true).id);
                            });
                            focus_first_enabled(&response, true, &mut pending);
                            parent = Some(response.id);
                        });
                        anchor = menu.response.rect;
                    },
                )
                .drop_without_applying_deltas();
            (anchor, first, parent, child)
        };
        let pos = frame(vec![]).0.center();
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let (_, first, _, _) = frame(vec![]);
        assert!(first.is_some());
        assert_eq!(context.memory(|m| m.focused()), first);
        let key = |key| {
            [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect()
        };
        frame(key(egui::Key::ArrowDown));
        let (_, _, parent, _) = frame(vec![]);
        assert_eq!(context.memory(|m| m.focused()), parent);
        frame(key(egui::Key::ArrowRight));
        frame(vec![]);
        let (_, _, _, child) = frame(vec![]);
        assert!(child.is_some());
        assert_eq!(context.memory(|m| m.focused()), child);
    }

    #[test]
    fn folder_name_is_left_aligned_and_toggles_without_using_the_menu() {
        use super::*;

        let ctx = egui::Context::default();
        let workspace = WorkspaceSummary {
            root: Default::default(),
            name: String::new(),
            collections: Vec::new(),
        };
        let folder = CollectionFolderSummary {
            id: "folder".into(),
            name: "Folder name".into(),
            description: String::new(),
            tags: Vec::new(),
            items: Vec::new(),
        };
        let mut folder_id = egui::Id::NULL;
        let mut frame = |events| {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    folder_id = ui.make_persistent_id(&folder.id);
                    let mut actions = Vec::new();
                    let mut tree = TreeRenderContext {
                        workspace: &workspace,
                        collection_id: "collection",
                        right_edge: ui.cursor().left() + 300.0,
                        filter: "",
                        selected_request_id: None,
                        reveal_selection: false,
                        folders: &[],
                        actions: &mut actions,
                    };
                    render_folder(ui, &folder, None, 0, 1, &mut tree);
                },
            );
            let label = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().contains("Folder name") => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
            label
        };
        frame(vec![]);
        let label = frame(vec![]).expect("folder label");
        assert!(label.left() < 60.0, "{label:?}");
        let pos = label.center();
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let state = egui::collapsing_header::CollapsingState::load(&ctx, folder_id).unwrap();
        assert!(state.is_open());
    }

    use super::{
        TreeAction, TreeRenderContext, folder_contains, folder_contains_request, folder_matches,
        render_request, request_matches, request_row_is_selected,
    };
    use eframe::egui;
    use pocketfox_core::{
        CollectionFolderSummary, CollectionItemSummary, RequestSummary, WorkspaceSummary,
    };

    #[test]
    fn selected_request_background_reaches_the_menu_edge() {
        let context = egui::Context::default();
        let workspace = WorkspaceSummary {
            root: Default::default(),
            name: "Workspace".into(),
            collections: Vec::new(),
        };
        let request = RequestSummary {
            id: "request".into(),
            name: "Example".into(),
            method: Some("GET".into()),
        };
        let edge = std::cell::Cell::new(0.0);
        let selection = std::cell::Cell::new(egui::Color32::TRANSPARENT);
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            selection.set(ui.visuals().selection.bg_fill);
            ui.set_width(300.0);
            let right_edge = ui.cursor().left() + 300.0;
            edge.set(right_edge);
            let mut actions = Vec::new();
            let mut tree = TreeRenderContext {
                workspace: &workspace,
                collection_id: "collection",
                right_edge,
                filter: "",
                selected_request_id: Some("request"),
                reveal_selection: false,
                folders: &[],
                actions: &mut actions,
            };
            render_request(ui, &request, None, 0, 1, &mut tree);
        });
        assert!(output.shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Rect(rect) =>
                (rect.rect.right() - edge.get()).abs() < 0.5
                    && rect.rect.height() == 24.0
                    && rect.fill == selection.get(),
            _ => false,
        }));
        output.drop_without_applying_deltas();
    }

    #[test]
    fn request_row_uses_pointer_on_method_name_and_menu() {
        let context = egui::Context::default();
        let workspace = WorkspaceSummary {
            root: Default::default(),
            name: "Workspace".into(),
            collections: Vec::new(),
        };
        let request = RequestSummary {
            id: "request".into(),
            name: "Example request".into(),
            method: Some("GET".into()),
        };
        let origin = std::cell::Cell::new(egui::Pos2::ZERO);
        let opens = std::cell::Cell::new(0);
        let frame = |events| {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(300.0);
                    origin.set(ui.cursor().min);
                    let mut actions = Vec::new();
                    let mut tree = TreeRenderContext {
                        workspace: &workspace,
                        collection_id: "collection",
                        right_edge: ui.cursor().left() + 300.0,
                        filter: "",
                        selected_request_id: None,
                        reveal_selection: false,
                        folders: &[],
                        actions: &mut actions,
                    };
                    render_request(ui, &request, None, 0, 1, &mut tree);
                    opens.set(
                        actions
                            .iter()
                            .filter(|action| matches!(action, TreeAction::OpenRequest(_)))
                            .count(),
                    );
                },
            );
            let cursor = output.platform_output.cursor_icon;
            output.drop_without_applying_deltas();
            cursor
        };
        frame(vec![]);
        for x in [18.0, 90.0, 285.0] {
            let pointer = origin.get() + egui::vec2(x, 10.0);
            frame(vec![egui::Event::PointerMoved(pointer)]);
            assert_eq!(frame(vec![]), egui::CursorIcon::PointingHand, "x={x}");
        }
        for (x, expected) in [(18.0, 1), (90.0, 1), (285.0, 0)] {
            let pos = origin.get() + egui::vec2(x, 10.0);
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert_eq!(opens.get(), expected, "x={x}");
        }
    }

    #[test]
    fn sidebar_filter_matches_nested_folder_and_request_names() {
        let folder = CollectionFolderSummary {
            id: "auth".into(),
            name: "Authentication".into(),
            description: String::new(),
            tags: Vec::new(),
            items: vec![CollectionItemSummary::Folder(CollectionFolderSummary {
                id: "tokens".into(),
                name: "Tokens".into(),
                description: String::new(),
                tags: Vec::new(),
                items: vec![CollectionItemSummary::Request(RequestSummary {
                    id: "refresh".into(),
                    name: "Refresh token".into(),
                    method: Some("POST".into()),
                })],
            })],
        };

        assert!(folder_matches(&folder, "tokens"));
        assert!(folder_matches(&folder, "refresh"));
        assert!(!folder_matches(&folder, "billing"));
        assert!(folder_contains(&folder, "tokens"));
        assert!(!folder_contains(&folder, "missing"));
        assert!(folder_contains_request(&folder, "refresh"));
        assert!(!folder_contains_request(&folder, "missing"));
    }

    #[test]
    fn request_filter_matches_method_and_trims_input() {
        let request = RequestSummary {
            id: "refresh".into(),
            name: "Refresh token".into(),
            method: Some("POST".into()),
        };

        assert!(request_matches(&request, "  post "));
        assert!(request_matches(&request, "   "));
    }

    #[test]
    fn active_saved_request_is_selected_in_the_tree() {
        let request = RequestSummary {
            id: "refresh".into(),
            name: "Refresh token".into(),
            method: Some("POST".into()),
        };

        assert!(request_row_is_selected(&request, Some("refresh")));
        assert!(!request_row_is_selected(&request, Some("create")));
        assert!(!request_row_is_selected(&request, None));
    }
}

use crate::ui::{
    request_editor::method_color,
    state::WorkbenchState,
    theme::{MUTED, ORANGE},
};
use eframe::egui::{self, FontId, RichText, Vec2};

const POPUP_WIDTH: f32 = 310.0;
const SEARCH_FIELD_HEIGHT: f32 = 32.0;
const RESULT_ROW_HEIGHT: f32 = 28.0;
const RESULT_LIST_HEIGHT: f32 = 380.0;
const SEARCH_FIELD_INSET: f32 = 18.0;
const RESULT_TEXT_INSET: f32 = 22.0;
const RESULT_METHOD_WIDTH: f32 = 30.0;
const RESULT_CLOSE_INSET: f32 = 8.0;

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState, anchor: &egui::Response) {
    let mut open = state.tab_search_open;
    let mut selected_tab = None;
    let mut close_tab = None;
    egui::Popup::from_response(anchor)
        .id(anchor.id.with("tab-search-popup"))
        .open_bool(&mut open)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .align(egui::emath::RectAlign::BOTTOM_END)
        .align_alternatives(&[])
        .gap(3.0)
        .width(POPUP_WIDTH)
        .frame(
            egui::Frame::popup(&context.style_of(egui::Theme::Dark))
                .inner_margin(egui::Margin::same(7))
                .corner_radius(6),
        )
        .show(|ui| {
            let query_changed = search_field(ui, state);
            if query_changed {
                context.data_mut(|data| data.insert_temp(anchor.id.with("selection"), 0_usize));
            }

            ui.separator();
            let tabs = state.document_tabs();
            let query = state.tab_search_query.trim().to_owned();
            let filtered = tabs
                .iter()
                .filter(|(_, title, method, _, _, _)| matches(&query, method, title))
                .collect::<Vec<_>>();
            let selection_id = anchor.id.with("selection");
            let mut selected_index = context
                .data(|data| data.get_temp::<usize>(selection_id))
                .unwrap_or(0)
                .min(filtered.len().saturating_sub(1));
            let direction = ui.input(|input| {
                if input.key_pressed(egui::Key::ArrowDown) {
                    1
                } else if input.key_pressed(egui::Key::ArrowUp) {
                    -1
                } else {
                    0
                }
            });
            if direction != 0 && !filtered.is_empty() {
                selected_index = (selected_index as isize + direction)
                    .rem_euclid(filtered.len() as isize) as usize;
                context.data_mut(|data| data.insert_temp(selection_id, selected_index));
            }

            let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter));
            if enter_pressed {
                selected_tab = filtered.get(selected_index).map(|tab| tab.0);
            }

            egui::ScrollArea::vertical()
                .max_height(RESULT_LIST_HEIGHT)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (index, (id, title, method, active, running, dirty)) in
                        filtered.iter().enumerate()
                    {
                        match request_row(
                            ui,
                            *id,
                            title,
                            method,
                            RowState {
                                active: *active,
                                running: *running,
                                dirty: *dirty,
                                keyboard_selected: index == selected_index,
                                reveal_keyboard_selection: direction != 0
                                    && index == selected_index,
                            },
                        ) {
                            RowAction::Activate => selected_tab = Some(*id),
                            RowAction::Close => {
                                close_tab = Some(*id);
                                break;
                            }
                            RowAction::None => {}
                        }
                    }
                    if filtered.is_empty() {
                        ui.add_space(7.0);
                        ui.label(
                            RichText::new(if query.is_empty() {
                                "No open request tabs"
                            } else {
                                "No matching tabs"
                            })
                            .small()
                            .color(MUTED),
                        );
                        ui.add_space(7.0);
                    }
                });
        });
    state.tab_search_open = open;
    if let Some(id) = close_tab {
        state.request_close_document(id);
        state.tab_search_open = false;
    } else if let Some(id) = selected_tab {
        state.select_document(id);
        state.tab_search_open = false;
    }
}

fn search_field(ui: &mut egui::Ui, state: &mut WorkbenchState) -> bool {
    let mut query_changed = false;
    ui.horizontal(|ui| {
        ui.add_space(SEARCH_FIELD_INSET);
        let clear_width = if state.tab_search_query.is_empty() {
            48.0
        } else {
            25.0
        };
        let field_width = (ui.available_width() - clear_width - 4.0).max(90.0);
        let input = ui.add_sized(
            Vec2::new(field_width, SEARCH_FIELD_HEIGHT),
            egui::TextEdit::singleline(&mut state.tab_search_query)
                .frame(egui::Frame::NONE)
                .hint_text("Search tabs"),
        );
        query_changed = input.changed();
        if state.tab_search_focus_query {
            input.request_focus();
            state.tab_search_focus_query = false;
        }
        if state.tab_search_query.is_empty() {
            ui.label(RichText::new(search_shortcut_label()).small().color(MUTED));
        } else if ui
            .add_sized(
                [22.0, SEARCH_FIELD_HEIGHT],
                egui::Button::new("×").frame(false),
            )
            .on_hover_text("Clear search")
            .clicked()
        {
            state.tab_search_query.clear();
            state.tab_search_focus_query = true;
            query_changed = true;
        }
    });
    query_changed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowAction {
    None,
    Activate,
    Close,
}

#[derive(Default)]
struct RowState {
    active: bool,
    running: bool,
    dirty: bool,
    keyboard_selected: bool,
    reveal_keyboard_selection: bool,
}

fn request_row(
    ui: &mut egui::Ui,
    tab_id: u64,
    title: &str,
    method: &str,
    state: RowState,
) -> RowAction {
    let (rect, row_response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), RESULT_ROW_HEIGHT),
        egui::Sense::click(),
    );
    if state.reveal_keyboard_selection {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
    let row_response = row_response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let close_size = Vec2::splat(22.0);
    let close_rect = egui::Rect::from_min_size(
        egui::pos2(
            rect.right() - RESULT_CLOSE_INSET - close_size.x,
            rect.center().y - close_size.y / 2.0,
        ),
        close_size,
    );
    let close_response = ui
        .interact(
            close_rect,
            ui.make_persistent_id(("tab-search-close", tab_id)),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Close request tab");
    close_response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Close request tab")
    });
    let pointer_over_row = row_is_hovered(
        rect,
        ui.input(|input| input.pointer.hover_pos()),
        row_response.hovered(),
        close_response.hovered(),
    );
    let highlighted = state.active || state.keyboard_selected || pointer_over_row;
    if highlighted {
        let (fill, stroke) = if pointer_over_row {
            (
                ui.visuals().widgets.hovered.bg_fill,
                ui.visuals().widgets.hovered.bg_stroke,
            )
        } else {
            (ui.visuals().widgets.active.weak_bg_fill, egui::Stroke::NONE)
        };
        ui.painter()
            .rect(rect, 4, fill, stroke, egui::StrokeKind::Inside);
    }

    if close_response.clicked() {
        return RowAction::Close;
    }
    if pointer_over_row || close_response.has_focus() {
        let visuals = ui.style().interact(&close_response);
        ui.painter().rect(
            close_rect,
            4,
            visuals.bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            close_rect.center(),
            egui::Align2::CENTER_CENTER,
            "×",
            FontId::proportional(14.0),
            visuals.fg_stroke.color,
        );
    } else if state.dirty {
        ui.painter().circle_filled(close_rect.center(), 3.0, ORANGE);
    }

    let text_left = rect.left() + RESULT_TEXT_INSET;
    ui.painter().text(
        egui::pos2(text_left, rect.center().y),
        egui::Align2::LEFT_CENTER,
        method,
        FontId::proportional(10.0),
        method_color(method),
    );
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(text_left + RESULT_METHOD_WIDTH, rect.top()),
        egui::pos2(close_rect.left() - 4.0, rect.bottom()),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            let label = if state.running {
                format!("{title} · Running…")
            } else {
                title.to_owned()
            };
            ui.add(
                egui::Label::new(RichText::new(label).size(11.0))
                    .truncate()
                    .selectable(false),
            )
        },
    );

    if row_response.clicked() {
        RowAction::Activate
    } else {
        RowAction::None
    }
}

fn matches(query: &str, method: &str, title: &str) -> bool {
    let query = query.to_lowercase();
    query.is_empty()
        || method.to_lowercase().contains(&query)
        || title.to_lowercase().contains(&query)
}

fn row_is_hovered(
    rect: egui::Rect,
    pointer_position: Option<egui::Pos2>,
    row_response_hovered: bool,
    close_button_hovered: bool,
) -> bool {
    row_response_hovered
        || close_button_hovered
        || pointer_position.is_some_and(|position| rect.contains(position))
}

pub(super) fn is_search_shortcut(modifiers: egui::Modifiers) -> bool {
    (modifiers.command || modifiers.ctrl) && modifiers.shift && !modifiers.alt
}

pub(super) fn search_shortcut_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⇧⌘A"
    } else {
        "Ctrl+Shift+A"
    }
}

#[cfg(test)]
mod tests {
    use super::{RowAction, is_search_shortcut, matches, request_row, row_is_hovered};
    use crate::ui::state::WorkbenchState;
    use eframe::egui::Modifiers;
    use pocketfox_core::Application;

    #[test]
    fn focused_close_button_closes_without_activating_the_row() {
        use eframe::egui::{self, Event, Key, RawInput};

        let context = egui::Context::default();
        let mut action = RowAction::None;
        let mut close_id = egui::Id::NULL;
        for step in 0..3 {
            let events = if step == 2 {
                vec![Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]
            } else {
                vec![]
            };
            context
                .run_ui(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        close_id = ui.make_persistent_id(("tab-search-close", 1_u64));
                        action = request_row(ui, 1, "Example", "GET", Default::default());
                    },
                )
                .drop_without_applying_deltas();
            if step == 0 {
                context.memory_mut(|memory| memory.request_focus(close_id));
            }
        }
        assert_eq!(action, RowAction::Close);
    }

    #[test]
    fn clicking_result_title_activates_it_and_close_stays_separate() {
        use eframe::egui::{self, Event, PointerButton, Pos2, RawInput};

        fn click_row(close: bool) -> RowAction {
            let context = egui::Context::default();
            let mut position = Pos2::ZERO;
            let mut action = RowAction::None;
            for step in 0..4 {
                let events = match step {
                    0 => vec![],
                    1 => vec![Event::PointerMoved(position)],
                    _ => vec![Event::PointerButton {
                        pos: position,
                        button: PointerButton::Primary,
                        pressed: step == 2,
                        modifiers: Modifiers::default(),
                    }],
                };
                let mut output = context.run_ui(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let origin = ui.cursor().min;
                        if step == 0 {
                            position = egui::pos2(
                                if close {
                                    origin.x + ui.available_width() - 19.0
                                } else {
                                    origin.x + 60.0
                                },
                                origin.y + super::RESULT_ROW_HEIGHT / 2.0,
                            );
                        }
                        action = request_row(
                            ui,
                            1,
                            "Example request",
                            "GET",
                            super::RowState {
                                dirty: true,
                                ..Default::default()
                            },
                        );
                    },
                );
                output.textures_delta.clear();
            }
            action
        }

        assert_eq!(click_row(false), RowAction::Activate);
        assert_eq!(click_row(true), RowAction::Close);
    }

    #[test]
    fn tab_search_matches_method_or_title_case_insensitively() {
        assert!(matches("post", "POST", "Create token"));
        assert!(matches("TOKEN", "POST", "Create token"));
        assert!(!matches("health", "POST", "Create token"));
        assert!(matches("", "POST", "Create token"));
    }

    #[test]
    fn search_shortcut_requires_command_or_control_and_shift() {
        assert!(is_search_shortcut(Modifiers {
            command: true,
            shift: true,
            ..Modifiers::default()
        }));
        assert!(is_search_shortcut(Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::default()
        }));
        assert!(!is_search_shortcut(Modifiers {
            command: true,
            ..Modifiers::default()
        }));
        assert!(!is_search_shortcut(Modifiers {
            command: true,
            shift: true,
            alt: true,
            ..Modifiers::default()
        }));
    }

    #[test]
    fn hovering_close_button_keeps_the_request_row_hovered() {
        let row = eframe::egui::Rect::from_min_size(
            eframe::egui::pos2(0.0, 0.0),
            eframe::egui::vec2(250.0, 28.0),
        );

        assert!(row_is_hovered(row, None, false, true));
        assert!(row_is_hovered(row, None, true, false));
        assert!(!row_is_hovered(row, None, false, false));
    }

    #[test]
    fn selecting_a_search_result_preserves_each_open_request_draft() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.active_document_mut().url = "https://first.example.test".into();
        let first_tab_id = state.document_tabs()[0].0;

        state.new_document();
        state.active_document_mut().url = "https://second.example.test".into();
        state.select_document(first_tab_id);

        assert_eq!(
            state.active_document_mut().url,
            "https://first.example.test"
        );
        assert_eq!(state.document_tabs().len(), 2);
        assert!(state.document_tabs()[0].3);
        assert_eq!(state.document_tabs()[1].1, "New Request");
    }
}

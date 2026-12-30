use crate::ui::{
    state::{WorkbenchState, filter_commands, move_selection},
    theme::{MUTED, focus_outline, text_edit},
};
use eframe::egui::{self, Color32, RichText};

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.command_palette.open {
        return;
    }
    let mut selected = None;
    let mut close_requested = false;
    egui::Modal::new(egui::Id::unique("command-palette"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width(560.0_f32.min(context.content_rect().width() - 64.0));
            ui.heading("Command palette");
            ui.add_space(8.0);
            let width = ui.available_width();
            let input = text_edit(
                ui,
                egui::TextEdit::singleline(&mut state.command_palette.query)
                    .min_size(egui::vec2(width, 34.0))
                    .hint_text("Type a command…"),
                true,
            );
            if input.changed() {
                state.command_palette.selected_index = 0;
            }
            if state.command_palette.focus_query {
                input.request_focus();
                state.command_palette.focus_query = false;
            }
            if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                close_requested = true;
            }
            let commands = filter_commands(&state.command_palette.query, &state.shortcuts);
            let no_commands = commands.is_empty();
            let move_up = ui.input(|input| input.key_pressed(egui::Key::ArrowUp));
            let move_down = ui.input(|input| input.key_pressed(egui::Key::ArrowDown));
            if move_up {
                state.command_palette.selected_index =
                    move_selection(state.command_palette.selected_index, commands.len(), -1);
            } else if move_down {
                state.command_palette.selected_index =
                    move_selection(state.command_palette.selected_index, commands.len(), 1);
            }
            let submit =
                input.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if submit {
                selected = commands
                    .get(state.command_palette.selected_index)
                    .map(|item| item.command);
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(360.0_f32.min((context.content_rect().height() - 180.0).max(80.0)))
                .show(ui, |ui| {
                    for (index, item) in commands.into_iter().enumerate() {
                        let shortcut = state.shortcuts.label(item.command);
                        let row = ui
                            .add(
                                egui::Button::selectable(
                                    index == state.command_palette.selected_index,
                                    item.title,
                                )
                                .right_text(RichText::new(shortcut).small().color(MUTED))
                                .min_size(egui::vec2(ui.available_width(), 28.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        focus_outline(ui, &row, row.rect, 4);
                        if row.hovered()
                            && ui.input(|input| input.pointer.delta().length_sq() > 0.0)
                        {
                            state.command_palette.selected_index = index;
                        }
                        if index == state.command_palette.selected_index
                            && (move_up || move_down || input.changed())
                        {
                            ui.scroll_to_rect(row.rect, Some(egui::Align::Center));
                        }
                        if row.clicked() {
                            selected = Some(item.command);
                        }
                    }
                    if no_commands {
                        ui.colored_label(Color32::GRAY, "No matching commands");
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Run with Enter · close with Esc")
                        .small()
                        .color(MUTED),
                );
                close_requested |= ui.button("Close").clicked();
            });
        });
    if close_requested {
        state.command_palette.open = false;
    }
    if let Some(command) = selected {
        state.command_palette.open = false;
        state.run_command(command);
    }
}

pub(super) fn is_palette_shortcut(modifiers: egui::Modifiers) -> bool {
    (modifiers.command || modifiers.ctrl) && modifiers.shift && !modifiers.alt
}

#[cfg(test)]
mod tests {
    use super::is_palette_shortcut;
    use eframe::egui::Modifiers;

    #[test]
    fn clicking_the_shortcut_area_runs_the_command() {
        use super::{WorkbenchState, render};
        use eframe::egui;
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.open_command_palette();
        let initial_tabs = state.document_tabs().len();
        let mut frame = |events| {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| render(ui.ctx(), &mut state),
            );
            let position = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "New request" => Some(egui::pos2(
                    text.visual_bounding_rect().right() + 80.0,
                    text.visual_bounding_rect().center().y,
                )),
                _ => None,
            });
            output.drop_without_applying_deltas();
            position
        };
        frame(vec![]);
        let pos = frame(vec![]).expect("new request command");
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(state.document_tabs().len(), initial_tabs + 1);
        assert!(!state.command_palette.open);
    }

    #[test]
    fn keyboard_selection_is_revealed_in_short_palette() {
        use super::{WorkbenchState, render};
        use eframe::egui::{self, Event, RawInput};
        use pocketfox_core::Application;

        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.open_command_palette();
        let mut last_visible = false;
        for frame in 0..60 {
            let events = if frame == 5 {
                vec![Event::Key {
                    key: egui::Key::ArrowUp,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::default(),
                }]
            } else {
                vec![]
            };
            let mut output = context.run_ui(
                RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 360.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| render(ui.ctx(), &mut state),
            );
            if frame == 59 {
                last_visible = output.shapes.iter().any(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        text.galley.job.text == "Network Console"
                            && shape.clip_rect.contains(text.pos + egui::vec2(1.0, 5.0))
                    } else {
                        false
                    }
                });
            }
            output.textures_delta.clear();
        }
        assert!(state.command_palette.selected_index > 0);
        assert!(
            last_visible,
            "selected command must be inside the visible list"
        );
    }

    #[test]
    fn palette_shortcut_requires_command_or_control_and_shift() {
        assert!(is_palette_shortcut(Modifiers {
            command: true,
            shift: true,
            ..Modifiers::default()
        }));
        assert!(is_palette_shortcut(Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::default()
        }));
        assert!(!is_palette_shortcut(Modifiers {
            command: true,
            ..Modifiers::default()
        }));
        assert!(!is_palette_shortcut(Modifiers {
            command: true,
            shift: true,
            alt: true,
            ..Modifiers::default()
        }));
    }
}

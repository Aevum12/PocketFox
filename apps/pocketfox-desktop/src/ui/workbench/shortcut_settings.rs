use crate::ui::{
    state::{Command, ShortcutBinding, WorkbenchState, command_definitions},
    theme::{MUTED, dialog_frame},
};
use eframe::egui::{self, Color32, Key, RichText};

pub(super) fn render(context: &egui::Context, state: &mut WorkbenchState) {
    if !state.shortcut_settings.open {
        return;
    }

    let mut close_requested = false;
    let width = (context.content_rect().width() - 64.0).clamp(220.0, 480.0);
    egui::Modal::new(egui::Id::unique("keyboard-shortcut-settings"))
        .frame(dialog_frame())
        .show(context, |ui| {
            ui.set_width(width);
            ui.heading("Keyboard shortcuts");
            ui.label("Shortcuts use Cmd on macOS and Ctrl on other platforms.");
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .max_height((context.content_rect().height() - 160.0).clamp(80.0, 420.0))
                .show(ui, |ui| {
                    for command in command_definitions() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(command.title);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Change").clicked() {
                                        state.shortcut_settings.capture = Some(command.command);
                                        state.shortcut_settings.error = None;
                                    }
                                    let label = state.shortcuts.label(command.command);
                                    ui.label(
                                        RichText::new(if label.is_empty() {
                                            "Not set"
                                        } else {
                                            &label
                                        })
                                        .small()
                                        .color(MUTED),
                                    );
                                },
                            );
                        });
                    }
                });
            if let Some(command) = state.shortcut_settings.capture {
                ui.separator();
                ui.label(format!(
                    "Press Cmd/Ctrl + a key for {}. Esc cancels.",
                    command_title(command)
                ));
            }
            if let Some(error) = state.shortcut_settings.error.as_deref() {
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Reset defaults").clicked() {
                    state.shortcuts = Default::default();
                    state.shortcut_settings.capture = None;
                    state.shortcut_settings.error = None;
                }
                ui.label(RichText::new("Esc closes this window").small().color(MUTED));
                if ui.button("Close").clicked() {
                    state.shortcut_settings.capture = None;
                    close_requested = true;
                }
            });
            if ui.input(|input| input.key_pressed(Key::Escape)) {
                state.shortcut_settings.capture = None;
                close_requested = true;
            }
        });
    state.shortcut_settings.open = !close_requested;
}

pub(super) fn capture_key(state: &mut WorkbenchState, context: &egui::Context) {
    let Some(command) = state.shortcut_settings.capture else {
        return;
    };
    if context.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        state.shortcut_settings.capture = None;
        state.shortcut_settings.error = None;
        return;
    }
    let captured = context.input(|input| {
        let key = supported_keys()
            .into_iter()
            .find(|key| input.key_pressed(*key))?;
        let modifiers = input.modifiers;
        (modifiers.command || modifiers.ctrl).then_some(ShortcutBinding {
            key,
            shift: modifiers.shift,
            alt: modifiers.alt,
        })
    });
    let Some(binding) = captured else {
        return;
    };
    if let Some(conflict) = state.shortcuts.conflict(command, binding) {
        state.shortcut_settings.error = Some(format!(
            "That shortcut is already assigned to {}.",
            command_title(conflict)
        ));
        return;
    }
    state.shortcuts.set(command, binding);
    state.shortcut_settings.capture = None;
    state.shortcut_settings.error = None;
}

fn supported_keys() -> [Key; 30] {
    [
        Key::A,
        Key::B,
        Key::C,
        Key::D,
        Key::E,
        Key::F,
        Key::G,
        Key::H,
        Key::I,
        Key::J,
        Key::K,
        Key::L,
        Key::M,
        Key::N,
        Key::O,
        Key::P,
        Key::Q,
        Key::R,
        Key::S,
        Key::T,
        Key::U,
        Key::V,
        Key::W,
        Key::X,
        Key::Y,
        Key::Z,
        Key::Enter,
        Key::Space,
        Key::ArrowLeft,
        Key::ArrowRight,
    ]
}

fn command_title(command: Command) -> &'static str {
    command_definitions()
        .iter()
        .find(|item| item.command == command)
        .map(|item| item.title)
        .unwrap_or("another command")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_cancels_capture_before_closing_settings() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.shortcut_settings.open = true;
        state.shortcut_settings.capture = Some(Command::NewRequest);
        for expected_open in [true, false] {
            context
                .run_ui(
                    egui::RawInput {
                        events: vec![egui::Event::Key {
                            key: Key::Escape,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    },
                    |ui| {
                        capture_key(&mut state, ui.ctx());
                        render(ui.ctx(), &mut state);
                    },
                )
                .drop_without_applying_deltas();
            assert!(state.shortcut_settings.capture.is_none());
            assert_eq!(state.shortcut_settings.open, expected_open);
        }
    }
}

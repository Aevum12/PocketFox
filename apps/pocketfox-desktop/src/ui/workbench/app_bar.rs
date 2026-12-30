use eframe::egui::{self, RichText, Stroke};

use super::super::{
    state::WorkbenchState,
    theme::{BORDER, PANEL_DARK, menu_item, submenu, workspace_search_button},
};

pub(super) fn render(ui: &mut egui::Ui, state: &mut WorkbenchState) -> egui::Rect {
    let mut drag_left = 0.0;
    let mut controls_left = f32::INFINITY;
    let mut search_rect = None;
    let mut stacked_search = false;
    let app_bar = egui::Frame::new()
        .fill(PANEL_DARK)
        .inner_margin(egui::Margin::symmetric(18, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let centered_search = ui.available_width() >= 650.0;
            stacked_search = ui.available_width() < 400.0;
            let show_wordmark = wordmark_fits(ui.available_width(), cfg!(target_os = "macos"));
            let row_left = ui.cursor().left();
            let row_width = ui.available_width();
            drag_left = row_left + if cfg!(target_os = "macos") { 72.0 } else { 0.0 };
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 28.0;
                #[cfg(target_os = "macos")]
                ui.add_space(72.0);
                super::super::icon::header_icon(ui).on_hover_text("PocketFox");
                if show_wordmark {
                    ui.label(RichText::new("PocketFox").strong());
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !centered_search && !stacked_search {
                        let search = ui
                            .add_sized([150.0, 28.0], egui::Button::new(""))
                            .on_hover_text(
                                "Search collections, folders, and requests in this workspace · ⌘K / Ctrl+K",
                            );
                        workspace_search_button(ui, &search, None);
                        controls_left = controls_left.min(search.rect.left());
                        if search.clicked() {
                            state.open_workspace_search();
                        }
                    }
                    let tools = ui.menu_button("Tools", |ui| {
                        if menu_item(ui, "Console", true).clicked() {
                            state.network_console_open = !state.network_console_open;
                            ui.close();
                        }
                        if menu_item(ui, "Workspace assets", true).clicked() {
                            state.open_workspace_assets();
                            ui.close();
                        }
                        if menu_item(ui, "Cookies", true).clicked() {
                            state.open_cookie_manager();
                            ui.close();
                        }
                        ui.separator();
                        submenu(ui, "Settings", true, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Draft autosave (seconds)");
                                ui.add(egui::DragValue::new(&mut state.autosave_interval_secs)
                                    .range(1..=3600));
                            });
                            ui.checkbox(
                                &mut state.always_discard_unsaved_tabs,
                                "Always discard unsaved changes when closing a tab",
                            );
                        });
                        if menu_item(ui, "Large file warnings", true).clicked() {
                            open_large_file_settings(state);
                            ui.close();
                        }
                    });
                    controls_left = controls_left.min(tools.response.rect.left());
                });
            });
            if stacked_search {
                ui.add_space(4.0);
                let search = ui
                    .add_sized([ui.available_width(), 28.0], egui::Button::new(""))
                    .on_hover_text("Search collections, folders, and requests in this workspace");
                workspace_search_button(ui, &search, None);
                if search.clicked() {
                    state.open_workspace_search();
                }
            }
            if centered_search {
                let center = egui::pos2(row_left + row_width / 2.0, ui.cursor().top() - ui.spacing().item_spacing.y - 14.0);
                let rect = egui::Rect::from_center_size(center, egui::vec2(220.0, 28.0));
                search_rect = Some(rect);
                let search = ui.put(rect, egui::Button::new(""))
                    .on_hover_text("Search collections, folders, and requests in this workspace");
                workspace_search_button(ui, &search, Some(if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" }));
                if search.clicked() {
                    state.open_workspace_search();
                }
            }
        });
    if cfg!(target_os = "macos") {
        let mut bar = app_bar.response.rect;
        if stacked_search {
            bar.max.y = bar.top() + 46.0;
        }
        let ranges = title_drag_ranges(drag_left, search_rect, controls_left);
        for (index, (left, right)) in ranges.into_iter().enumerate() {
            if right <= left {
                continue;
            }
            let rect = egui::Rect::from_min_max(
                egui::pos2(left, bar.top()),
                egui::pos2(right, bar.bottom()),
            );
            let drag = ui.interact(
                rect,
                ui.scope_id().with(("title-drag", index)),
                egui::Sense::click_and_drag(),
            );
            if drag.double_clicked() {
                let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
        }
    }
    let separator_rect = ui.available_rect_before_wrap();
    ui.painter().line_segment(
        [separator_rect.left_top(), separator_rect.right_top()],
        Stroke::new(1.0, BORDER),
    );
    ui.add_space(1.0);

    if state.asset_warning_settings_open {
        render_large_file_settings(ui.ctx(), state);
    }
    app_bar.response.rect
}

fn open_large_file_settings(state: &mut WorkbenchState) {
    let policy = state
        .workspace
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|workspace| pocketfox_core::asset_warning_policy(&workspace.root));
    state.asset_warning_original = policy.as_ref().ok().map(|policy| policy.threshold_mib);
    state.asset_warning_threshold_mib = state.asset_warning_original.unwrap_or(10).to_string();
    state.asset_warning_settings_error = policy.err();
    state.asset_warning_focus = true;
    state.asset_warning_settings_open = true;
}

fn render_large_file_settings(context: &egui::Context, state: &mut WorkbenchState) {
    let mut save = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("large-file-warnings"))
        .frame(super::workspace_dialogs::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 380.0));
            ui.heading("Large file warnings");
            ui.add_space(12.0);
            ui.label("Warn before sending or adding files at this size. Set 0 to disable.");
            ui.label("Threshold (MiB)");
            let input = super::super::theme::text_edit(
                ui,
                egui::TextEdit::singleline(&mut state.asset_warning_threshold_mib)
                    .desired_width(120.0),
                true,
            );
            super::workspace_dialogs::focus_dialog_input(
                context,
                &input,
                &state.asset_warning_threshold_mib,
                &mut state.asset_warning_focus,
            );
            ui.horizontal_wrapped(|ui| {
                save = ui.button("Save").clicked()
                    || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel = ui.button("Cancel").clicked()
                    || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            });
            if let Some(error) = &state.asset_warning_settings_error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
        });
    if cancel {
        state.asset_warning_settings_open = false;
    } else if save {
        let result = state
            .asset_warning_threshold_mib
            .trim()
            .parse::<u64>()
            .map_err(|_| "Threshold must be a whole number".to_owned())
            .and_then(|threshold| {
                if state.asset_warning_original == Some(threshold) {
                    return Ok(());
                }
                let workspace = state.workspace.as_ref().map_err(Clone::clone)?;
                pocketfox_core::set_asset_warning_threshold(&workspace.root, threshold).map(|_| ())
            });
        match result {
            Ok(()) => {
                state.asset_warning_settings_error = None;
                state.asset_warning_settings_open = false;
            }
            Err(error) => state.asset_warning_settings_error = Some(error),
        }
    }
}

fn title_drag_ranges(
    drag_left: f32,
    search: Option<egui::Rect>,
    controls_left: f32,
) -> [(f32, f32); 2] {
    match search {
        Some(search) => [
            (drag_left, search.left().min(controls_left)),
            (search.right().max(drag_left), controls_left),
        ],
        None => [(drag_left, controls_left), (0.0, 0.0)],
    }
}

fn wordmark_fits(width: f32, macos: bool) -> bool {
    // Reserve space for the window controls, logo, wordmark, and Tools.
    width >= if macos { 250.0 } else { 178.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wordmark_yields_space_to_window_controls_and_tools() {
        assert!(!wordmark_fits(204.0, true));
        assert!(wordmark_fits(284.0, true));
        assert!(wordmark_fits(204.0, false));
    }

    #[test]
    fn large_file_threshold_validates_and_cancel_preserves_settings() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.asset_warning_settings_open = true;
        state.asset_warning_threshold_mib = "10".into();
        state.asset_warning_original = Some(10);
        state.asset_warning_focus = true;
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![egui::Event::Text("invalid".into())],
            vec![key(egui::Key::Enter)],
        ] {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        render_large_file_settings(ui.ctx(), &mut state);
                    },
                )
                .drop_without_applying_deltas();
        }
        assert_eq!(state.asset_warning_threshold_mib, "invalid");
        assert!(state.asset_warning_settings_error.is_some());
        assert!(state.asset_warning_settings_open);
        context
            .run_ui(
                egui::RawInput {
                    events: vec![key(egui::Key::Escape)],
                    ..Default::default()
                },
                |ui| {
                    render_large_file_settings(ui.ctx(), &mut state);
                },
            )
            .drop_without_applying_deltas();
        assert!(!state.asset_warning_settings_open);
        assert_eq!(state.asset_warning_original, Some(10));
    }

    #[test]
    fn unchanged_large_file_threshold_does_not_write() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.workspace = Err("workspace unavailable".into());
        state.asset_warning_settings_open = true;
        state.asset_warning_threshold_mib = "10".into();
        state.asset_warning_original = Some(10);
        state.asset_warning_focus = true;
        for events in [
            vec![],
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        render_large_file_settings(ui.ctx(), &mut state);
                    },
                )
                .drop_without_applying_deltas();
        }
        assert!(!state.asset_warning_settings_open);
        assert!(state.asset_warning_settings_error.is_none());
    }

    #[test]
    fn large_file_threshold_saves_to_the_selected_workspace() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-threshold-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let workspace = pocketfox_core::open_or_create_workspace(&root).unwrap();
        let mut state = WorkbenchState::with_workspace(
            pocketfox_core::Application::new().unwrap(),
            pocketfox_core::open_workspace(&workspace.root),
        );
        let context = egui::Context::default();
        for threshold in ["25", "0"] {
            open_large_file_settings(&mut state);
            for events in [
                vec![],
                vec![egui::Event::Text(threshold.into())],
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            ] {
                context
                    .run_ui(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            render_large_file_settings(ui.ctx(), &mut state);
                        },
                    )
                    .drop_without_applying_deltas();
            }
            assert!(!state.asset_warning_settings_open);
            assert_eq!(
                pocketfox_core::asset_warning_policy(&root)
                    .unwrap()
                    .threshold_mib,
                threshold.parse::<u64>().unwrap()
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn title_drag_ranges_exclude_search_and_controls() {
        let search = egui::Rect::from_min_max(egui::pos2(400.0, 0.0), egui::pos2(620.0, 28.0));
        assert_eq!(
            title_drag_ranges(180.0, Some(search), 900.0),
            [(180.0, 400.0), (620.0, 900.0)]
        );
    }

    #[test]
    fn title_drag_ranges_leave_narrow_controls_available() {
        assert_eq!(
            title_drag_ranges(180.0, None, 220.0),
            [(180.0, 220.0), (0.0, 0.0)]
        );
    }

    #[test]
    fn narrow_header_keeps_search_available_below_title() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 400.0));
        let mut bar = egui::Rect::NOTHING;
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(egui::pos2(150.0, 60.0))],
            vec![egui::Event::PointerButton {
                pos: egui::pos2(150.0, 60.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::PointerButton {
                pos: egui::pos2(150.0, 60.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        bar = render(ui, &mut state);
                    },
                )
                .drop_without_applying_deltas();
        }
        assert!(bar.right() <= screen.right());
        assert!(bar.height() > 60.0);
        assert!(state.workspace_search.open);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn double_clicking_title_space_toggles_maximized() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        let position = egui::pos2(300.0, 20.0);
        let mut commands = Vec::new();
        for (time, pressed) in [
            (0.0, None),
            (0.1, Some(true)),
            (0.2, Some(false)),
            (0.3, Some(true)),
            (0.4, Some(false)),
        ] {
            let events = pressed.map_or_else(Vec::new, |pressed| {
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            });
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 600.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    render(ui, &mut state);
                },
            );
            commands.extend(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .clone(),
            );
            output.drop_without_applying_deltas();
        }
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Maximized(true)))
        );
    }
}

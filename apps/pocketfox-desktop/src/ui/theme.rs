use eframe::egui::{self, Color32, Stroke, Vec2};

pub(super) const BG: Color32 = Color32::from_rgb(31, 32, 35);
pub(super) const PANEL: Color32 = Color32::from_rgb(39, 40, 44);
pub(super) const PANEL_DARK: Color32 = Color32::from_rgb(35, 36, 40);
pub(super) const BORDER: Color32 = Color32::from_rgb(58, 60, 65);
pub(super) const MUTED: Color32 = Color32::from_rgb(162, 165, 172);
pub(super) const BLUE: Color32 = Color32::from_rgb(40, 112, 214);
pub(super) const ORANGE: Color32 = Color32::from_rgb(255, 108, 55);
pub(super) const DANGER: Color32 = Color32::from_rgb(170, 52, 52);

pub(super) fn switch(ui: &mut egui::Ui, value: &mut bool, label: &str) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(66.0, 26.0), egui::Sense::click());
    if ui.is_enabled() {
        response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    response = response.on_hover_text(label);
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *value, label)
    });
    let track = egui::Rect::from_center_size(
        rect.left_center() + egui::vec2(16.0, 0.0),
        egui::vec2(32.0, 18.0),
    );
    let progress = ui
        .ctx()
        .animate_bool_with_time(response.id.with("position"), *value, 0.14);
    let fill = if !ui.is_enabled() {
        BORDER
    } else if response.is_pointer_button_down_on() {
        Color32::from_rgb(29, 88, 173)
    } else if *value {
        if response.hovered() {
            Color32::from_rgb(62, 136, 246)
        } else {
            BLUE
        }
    } else if response.hovered() {
        Color32::from_rgb(83, 86, 94)
    } else {
        Color32::from_rgb(63, 65, 70)
    };
    ui.painter().rect_filled(track, 9, fill);
    let knob = track.left_center() + egui::vec2(9.0 + progress * 14.0, 0.0);
    ui.painter().circle_filled(
        knob,
        6.0,
        if ui.is_enabled() {
            Color32::WHITE
        } else {
            MUTED
        },
    );
    ui.painter().text(
        rect.left_center() + egui::vec2(39.0, 0.0),
        egui::Align2::LEFT_CENTER,
        if *value { "ON" } else { "OFF" },
        egui::FontId::proportional(12.0),
        MUTED,
    );
    focus_outline(ui, &response, rect, 4);
    response
}
const BODY_SIZE: f32 = 13.0;
const CAPTION_SIZE: f32 = 11.0;
const HEADING_SIZE: f32 = 18.0;
const SECTION_TAB_HEIGHT: f32 = 34.0;

pub(super) fn paint_search_icon(painter: &egui::Painter, center: egui::Pos2, stroke: Stroke) {
    painter.circle_stroke(center, 4.4, stroke);
    painter.line_segment(
        [center + egui::vec2(3.2, 3.2), center + egui::vec2(6.4, 6.4)],
        stroke,
    );
}

pub(super) fn search_input(
    ui: &mut egui::Ui,
    value: &mut String,
    width: f32,
    height: f32,
    hint: &str,
) -> egui::Response {
    let has_text = !value.is_empty();
    let mut response = text_edit(
        ui,
        egui::TextEdit::singleline(value)
            .desired_width(width)
            .min_size(egui::vec2(0.0, height))
            .margin(egui::Margin {
                left: 28,
                right: if has_text { 26 } else { 8 },
                top: 4,
                bottom: 4,
            })
            .hint_text(hint),
        true,
    );
    paint_search_icon(
        ui.painter(),
        response.rect.left_center() + egui::vec2(13.0, -1.0),
        Stroke::new(1.3, MUTED),
    );
    if has_text && response.rect.width() >= 60.0 {
        let rect = egui::Rect::from_center_size(
            response.rect.right_center() - egui::vec2(13.0, 0.0),
            egui::vec2(22.0, 22.0),
        );
        let clear = ui
            .interact(rect, response.id.with("clear-search"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Clear search");
        if clear.hovered() || clear.is_pointer_button_down_on() {
            ui.painter()
                .rect_filled(rect, 4, ui.style().interact(&clear).bg_fill);
        }
        let center = rect.center();
        let stroke = Stroke::new(1.4, MUTED);
        ui.painter().line_segment(
            [center - egui::vec2(3.5, 3.5), center + egui::vec2(3.5, 3.5)],
            stroke,
        );
        ui.painter().line_segment(
            [
                center + egui::vec2(-3.5, 3.5),
                center + egui::vec2(3.5, -3.5),
            ],
            stroke,
        );
        clear.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear search"));
        if clear.clicked() {
            value.clear();
            response.mark_changed();
            response.request_focus();
        }
    }
    response
}

pub(super) fn workspace_search_button(
    ui: &egui::Ui,
    response: &egui::Response,
    shortcut: Option<&str>,
) {
    let rect = response.rect;
    let color = ui.style().interact(response).fg_stroke.color;
    paint_search_icon(
        ui.painter(),
        egui::pos2(rect.left() + 15.0, rect.center().y - 1.0),
        Stroke::new(1.3, color),
    );
    ui.painter().text(
        egui::pos2(rect.left() + 29.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Search workspace",
        egui::FontId::proportional(BODY_SIZE),
        color,
    );
    if let Some(shortcut) = shortcut {
        ui.painter().text(
            egui::pos2(rect.right() - 9.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            shortcut,
            egui::FontId::proportional(CAPTION_SIZE),
            MUTED,
        );
    }
    focus_outline(ui, response, rect, 4);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Search workspace")
    });
}

pub(super) fn section_tab(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    dot: Option<bool>,
) -> egui::Response {
    let label = if dot.is_some() {
        format!("{label}  ")
    } else {
        label.to_owned()
    };
    let text = if selected {
        egui::RichText::new(label).strong().color(Color32::WHITE)
    } else {
        egui::RichText::new(label).color(MUTED)
    };
    let mut button = egui::Button::new(text)
        .min_size(Vec2::new(
            if dot.is_some() { 58.0 } else { 0.0 },
            SECTION_TAB_HEIGHT,
        ))
        .frame_when_inactive(selected)
        .stroke(Stroke::NONE);
    if selected {
        button = button.fill(Color32::from_rgb(47, 49, 54));
    }
    let response = ui.add(button);
    if dot == Some(true) {
        ui.painter().circle_filled(
            egui::pos2(response.rect.right() - 8.0, response.rect.center().y),
            3.0,
            Color32::from_rgb(82, 190, 135),
        );
    }
    if selected {
        ui.painter().line_segment(
            [response.rect.left_bottom(), response.rect.right_bottom()],
            Stroke::new(2.0, ORANGE),
        );
    }
    focus_outline(ui, &response, response.rect, 4);
    response
}

pub(super) fn destructive_actions(ui: &mut egui::Ui, label: &str, enabled: bool) -> (bool, bool) {
    let wide = ui.available_width() >= 340.0;
    let layout = if wide {
        egui::Layout::right_to_left(egui::Align::Center)
    } else {
        egui::Layout::top_down(egui::Align::RIGHT)
    };
    ui.with_layout(layout, |ui| {
        let confirm_button = egui::Button::new(label).fill(DANGER);
        if wide {
            let confirm = ui.add_enabled(enabled, confirm_button).clicked();
            let cancel = ui.button("Cancel").clicked();
            (confirm, cancel)
        } else {
            let cancel = ui.button("Cancel").clicked();
            let confirm = ui.add_enabled(enabled, confirm_button).clicked();
            (confirm, cancel)
        }
    })
    .inner
}

pub(super) fn focus_outline(
    ui: &egui::Ui,
    response: &egui::Response,
    rect: egui::Rect,
    radius: u8,
) {
    // Keep the indication visible while the native window is inactive too.
    if response.enabled() && ui.memory(|memory| memory.has_focus(response.id)) {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, BLUE),
            egui::StrokeKind::Inside,
        );
    }
}

pub(super) fn dialog_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .inner_margin(egui::Margin::same(24))
        .corner_radius(8)
}

pub(super) fn text_input(ui: &mut egui::Ui, value: &mut String, width: f32) -> egui::Response {
    text_edit(
        ui,
        egui::TextEdit::singleline(value).desired_width(width),
        true,
    )
}

pub(super) fn text_edit(
    ui: &mut egui::Ui,
    edit: egui::TextEdit<'_>,
    enabled: bool,
) -> egui::Response {
    let response = ui.add_enabled(enabled, edit);
    focus_outline(ui, &response, response.rect, 4);
    response
}

/// A menu command shares its hover, focus and disabled states across popups.
pub(super) fn menu_item(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    menu_command(ui, label, enabled, None)
}

pub(super) fn menu_choice(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    menu_command(ui, label, true, Some(selected))
}

pub(super) fn menu_choices(
    ui: &mut egui::Ui,
    choices: &[(&str, bool)],
    focus_id: egui::Id,
) -> Option<usize> {
    if choices.is_empty() {
        return None;
    }
    let mut index = ui
        .ctx()
        .data(|data| data.get_temp::<usize>(focus_id))
        .unwrap_or_else(|| {
            choices
                .iter()
                .position(|(_, selected)| *selected)
                .unwrap_or(0)
        })
        .min(choices.len() - 1);
    let activate = ui.input_mut(|input| {
        let backward = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
            || input.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab);
        let forward = input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
            || input.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
        if backward {
            index = (index + choices.len() - 1) % choices.len();
        } else if forward {
            index = (index + 1) % choices.len();
        }
        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
            || input.consume_key(egui::Modifiers::NONE, egui::Key::Space)
    });
    ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    ui.ctx().data_mut(|data| data.insert_temp(focus_id, index));
    let mut clicked = activate.then_some(index);
    for (position, (label, selected)) in choices.iter().enumerate() {
        let response = menu_choice(ui, label, *selected);
        if position == index {
            response.request_focus();
        }
        if response.clicked() {
            clicked = Some(position);
        }
    }
    clicked
}

fn menu_command(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    selected: Option<bool>,
) -> egui::Response {
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(label)
            .right_text(if selected == Some(true) { "✓" } else { "" })
            .min_size(Vec2::new(144.0, 0.0))
            .frame_when_inactive(false),
    );
    focus_outline(ui, &response, response.rect, 4);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub(super) fn submenu(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    contents: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    use egui::containers::menu::SubMenuButton;
    let button = egui::Button::new(label)
        .right_text(SubMenuButton::arrow_atom(None))
        .min_size(Vec2::new(144.0, 0.0))
        .frame_when_inactive(false);
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            SubMenuButton::from_button(button).ui(ui, contents).0
        })
        .inner;
    focus_outline(ui, &response, response.rect, 4);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub(super) fn apply(context: &egui::Context) {
    let mut style = (*context.style_of(egui::Theme::Dark)).clone();
    for (role, font) in [
        (
            egui::TextStyle::Small,
            egui::FontId::proportional(CAPTION_SIZE),
        ),
        (egui::TextStyle::Body, egui::FontId::proportional(BODY_SIZE)),
        (
            egui::TextStyle::Button,
            egui::FontId::proportional(BODY_SIZE),
        ),
        (
            egui::TextStyle::Heading,
            egui::FontId::proportional(HEADING_SIZE),
        ),
        (
            egui::TextStyle::Monospace,
            egui::FontId::monospace(BODY_SIZE),
        ),
    ] {
        style.text_styles.insert(role, font);
    }
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = PANEL_DARK;
    style.visuals.faint_bg_color = PANEL;
    style.visuals.widgets.noninteractive.bg_fill = PANEL;
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(43, 44, 48);
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(57, 59, 64);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(77, 80, 87));
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(66, 68, 73);
    style.visuals.selection.bg_fill = Color32::from_rgb(43, 83, 132);
    style.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(224, 225, 228);
    style.visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(212, 213, 216);
    style.visuals.widgets.active.fg_stroke.color = Color32::WHITE;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    style.visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    style.spacing.item_spacing = Vec2::new(7.0, 5.0);
    style.spacing.button_padding = Vec2::new(9.0, 5.0);
    style.visuals.override_text_color = Some(Color32::from_rgb(227, 228, 231));
    context.set_theme(egui::Theme::Dark);
    context.set_style_of(egui::Theme::Dark, style);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_supports_pointer_keyboard_and_disabled_states() {
        let context = egui::Context::default();
        let mut value = false;
        let enabled = std::cell::Cell::new(true);
        let mut rect = egui::Rect::NOTHING;
        let mut id = egui::Id::NULL;
        let mut frame = |events| {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.add_enabled_ui(enabled.get(), |ui| {
                            let response = switch(ui, &mut value, "Follow redirects");
                            rect = response.rect;
                            id = response.id;
                        });
                    },
                )
                .drop_without_applying_deltas();
            (value, rect, id)
        };
        let (_, rect, id) = frame(vec![]);
        let click = |pressed| {
            vec![egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        frame(click(true));
        assert!(frame(click(false)).0);
        context.memory_mut(|memory| memory.request_focus(id));
        frame(vec![]);
        assert!(
            !frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }])
            .0
        );
        enabled.set(false);
        frame(click(true));
        assert!(!frame(click(false)).0);
    }

    #[test]
    fn search_clear_keeps_field_width_and_returns_focus() {
        let context = egui::Context::default();
        let mut value = "health".to_owned();
        let focused = std::cell::Cell::new(false);
        let frame = |value: &mut String, events| {
            let mut rect = egui::Rect::NOTHING;
            context
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(400.0, 200.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let response = search_input(ui, value, 240.0, 28.0, "Search");
                        rect = response.rect;
                        focused.set(response.has_focus());
                    },
                )
                .drop_without_applying_deltas();
            rect
        };
        let filled = frame(&mut value, vec![]);
        let pointer = filled.right_center() - egui::vec2(13.0, 0.0);
        frame(&mut value, vec![egui::Event::PointerMoved(pointer)]);
        for pressed in [true, false] {
            frame(
                &mut value,
                vec![egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        let empty = frame(&mut value, vec![]);
        assert!(value.is_empty());
        assert_eq!(filled.size(), empty.size());
        assert!(focused.get());
    }

    #[test]
    fn password_field_keeps_focus_outline_and_masks_text() {
        let context = egui::Context::default();
        let mut value = "private-value".to_owned();
        context
            .run_ui(egui::RawInput::default(), |ui| {
                text_edit(
                    ui,
                    egui::TextEdit::singleline(&mut value).password(true),
                    true,
                )
                .request_focus();
            })
            .drop_without_applying_deltas();
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            let _ = text_edit(
                ui,
                egui::TextEdit::singleline(&mut value).password(true),
                true,
            );
        });
        let mut outline = false;
        for shape in &output.shapes {
            match &shape.shape {
                egui::Shape::Rect(rect) => outline |= rect.stroke.color == BLUE,
                egui::Shape::Text(text) => assert!(!text.galley.text().contains("private-value")),
                _ => {}
            }
        }
        output.drop_without_applying_deltas();
        assert!(outline);
    }

    #[test]
    fn menu_choices_keep_tab_and_arrow_navigation_inside_the_menu() {
        let context = egui::Context::default();
        let mut chosen = None;
        let mut frame = |events| {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let _ = ui.button("Outside");
                        chosen = menu_choices(
                            ui,
                            &[("Docs", false), ("Params", true), ("Body", false)],
                            egui::Id::unique("menu-focus-test"),
                        );
                    },
                )
                .drop_without_applying_deltas();
            chosen
        };
        let key = |key, modifiers| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]
        };
        frame(vec![]);
        frame(key(egui::Key::Tab, egui::Modifiers::NONE));
        frame(key(egui::Key::ArrowDown, egui::Modifiers::NONE));
        assert_eq!(frame(key(egui::Key::Enter, egui::Modifiers::NONE)), Some(0));
    }

    #[test]
    fn workspace_search_accepts_clicks_on_icon_and_label() {
        for offset in [15.0, 70.0] {
            let context = egui::Context::default();
            let mut clicked = false;
            let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(220.0, 28.0));
            let mut frame = |events| {
                context
                    .run_ui(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let response = ui.put(rect, egui::Button::new(""));
                            workspace_search_button(ui, &response, Some("⌘K"));
                            clicked |= response.clicked();
                        },
                    )
                    .drop_without_applying_deltas();
            };
            frame(vec![]);
            let pos = egui::pos2(rect.left() + offset, rect.center().y);
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert!(clicked, "search should be clickable at offset {offset}");
        }
    }

    #[test]
    fn section_tabs_keep_height_and_dot_space_across_states() {
        let context = egui::Context::default();
        let mut rects = Vec::new();
        context
            .run_ui(egui::RawInput::default(), |ui| {
                for selected in [false, true] {
                    for dot in [None, Some(false), Some(true)] {
                        rects.push(section_tab(ui, "Body", selected, dot).rect);
                    }
                }
            })
            .drop_without_applying_deltas();
        assert!(rects.iter().all(|rect| rect.height() >= 34.0));
        assert_eq!(rects[1].width(), rects[2].width());
        assert_eq!(rects[4].width(), rects[5].width());
    }

    #[test]
    fn destructive_confirmation_respects_disabled_state_at_both_widths() {
        for width in [280.0, 480.0] {
            let context = egui::Context::default();
            let mut confirmed = false;
            let mut frame = |events, enabled| {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(600.0, 300.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(width);
                        confirmed |= destructive_actions(ui, "Delete request", enabled).0;
                    },
                );
                let rect = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == DANGER => Some(rect.rect),
                    _ => None,
                });
                output.drop_without_applying_deltas();
                rect
            };
            let pos = frame(vec![], true).expect("confirmation button").center();
            frame(vec![egui::Event::PointerMoved(pos)], false);
            for pressed in [true, false] {
                frame(
                    vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    false,
                );
            }
            assert!(!confirmed);
        }
    }

    #[test]
    fn standard_buttons_show_a_pointer_on_hover() {
        let context = egui::Context::default();
        apply(&context);
        let mut rect = egui::Rect::NOTHING;
        context
            .run_ui(egui::RawInput::default(), |ui| {
                rect = ui.button("Action").rect;
            })
            .drop_without_applying_deltas();
        let output = context.run_ui(
            egui::RawInput {
                events: vec![egui::Event::PointerMoved(rect.center())],
                ..Default::default()
            },
            |ui| {
                let _ = ui.button("Action");
            },
        );
        assert_eq!(
            output.platform_output.cursor_icon,
            egui::CursorIcon::PointingHand
        );
        output.drop_without_applying_deltas();
    }

    #[test]
    fn focused_menu_item_draws_an_outline() {
        let context = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(400.0, 200.0),
            )),
            ..Default::default()
        };
        context
            .run_ui(input(), |ui| menu_item(ui, "Move up", true).request_focus())
            .drop_without_applying_deltas();
        let output = context.run_ui(input(), |ui| {
            assert!(menu_item(ui, "Move up", true).has_focus());
        });
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Rect(rect) if rect.stroke.color == BLUE
        )));
        output.drop_without_applying_deltas();
    }

    #[test]
    fn menu_item_accepts_clicks_only_when_enabled() {
        for enabled in [false, true] {
            let context = egui::Context::default();
            let mut rect = egui::Rect::NOTHING;
            let mut clicked = false;
            let mut frame = |events| {
                context
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                Vec2::new(400.0, 200.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let response = menu_item(ui, "Move up", enabled);
                            rect = response.rect;
                            clicked |= response.clicked();
                        },
                    )
                    .drop_without_applying_deltas();
                rect
            };
            let rect = frame(vec![]);
            assert!(rect.width() >= 144.0);
            let pointer = egui::pos2(rect.right() - 3.0, rect.center().y);
            frame(vec![egui::Event::PointerMoved(pointer)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert_eq!(clicked, enabled);
        }
    }
}

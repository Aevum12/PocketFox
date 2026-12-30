use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

use super::super::{
    request_editor::method_color,
    state::WorkbenchState,
    theme::{BORDER, MUTED, ORANGE, PANEL_DARK, paint_search_icon},
};

const TAB_STRIP_HEIGHT: f32 = 28.0;
const TAB_NAVIGATION_WIDTH: f32 = 36.0;
const TAB_SEARCH_BUTTON_WIDTH: f32 = 32.0;
const TAB_BUTTON_HEIGHT: f32 = TAB_STRIP_HEIGHT;
const TAB_CONTENT_HEIGHT: f32 = TAB_STRIP_HEIGHT - 8.0;
const TAB_CONTENT_HORIZONTAL_INSET: f32 = 7.5;
const TAB_CLOSE_BUTTON_WIDTH: f32 = 18.0;
const TAB_METHOD_TITLE_GAP: f32 = 3.5;
const TAB_METHOD_FONT_SIZE: f32 = 10.0;
const TAB_TITLE_FONT_SIZE: f32 = 11.0;

pub(super) fn render_document_tabs(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    let tabs = state.document_tabs();
    let active_document_id = state.active_document_mut().id;
    let selection_changed = active_tab_changed(ui.ctx(), active_document_id);
    let environment_controls_width = 180.0;
    let new_tab_width = TAB_NAVIGATION_WIDTH;
    let controls_width = TAB_SEARCH_BUTTON_WIDTH + environment_controls_width;
    let row_width = (ui.clip_rect().right() - ui.cursor().left()).max(0.0);
    let max_tabs_width = (row_width - controls_width - new_tab_width).max(0.0);
    let painter = ui.painter();
    let tabs_content_width = tabs
        .iter()
        .map(|(_, title, method, _, running, _)| tab_width(painter, title, method, *running))
        .sum::<f32>();
    let overflow = tabs_content_width > max_tabs_width;
    let navigation_width = if overflow {
        TAB_NAVIGATION_WIDTH * 2.0
    } else {
        0.0
    };
    let tabs_width = (max_tabs_width - navigation_width).max(0.0);
    let scroll_id = ui.make_persistent_id("request-tabs");
    let viewport_changed = ui.ctx().data_mut(|data| {
        let width_id = scroll_id.with("viewport-width");
        let previous = data.get_temp::<f32>(width_id);
        data.insert_temp(width_id, tabs_width);
        previous.is_some_and(|width| (width - tabs_width).abs() > 1.0)
    });
    let pending_id = scroll_id.with("requested-offset");
    let max_scroll_offset = (tabs_content_width - tabs_width).max(0.0);
    let offset = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(scroll_id.with("offset")))
        .unwrap_or(0.0);
    if (selection_changed || viewport_changed) && tabs_width > 0.0 {
        let mut tab_start = 0.0;
        for (_, title, method, selected, running, _) in &tabs {
            let width = tab_width(painter, title, method, *running);
            if *selected {
                let target = selected_tab_scroll_target(
                    offset,
                    tab_start,
                    width,
                    tabs_width,
                    max_scroll_offset,
                );
                ui.ctx().data_mut(|data| {
                    if (target - offset).abs() > 1.0 {
                        data.insert_temp(pending_id, target);
                    } else {
                        data.remove_temp::<f32>(pending_id);
                    }
                });
                break;
            }
            tab_start += width;
        }
    }
    let requested_offset = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(pending_id))
        .unwrap_or(offset);
    let row_rect = ui
        .allocate_exact_size(Vec2::new(row_width, TAB_STRIP_HEIGHT), egui::Sense::hover())
        .0;
    ui.painter().rect_filled(row_rect, 4.0, PANEL_DARK);
    ui.painter().rect_stroke(
        row_rect,
        4.0,
        Stroke::new(1.0, BORDER),
        egui::StrokeKind::Inside,
    );
    let mut x = row_rect.left();
    if overflow {
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, row_rect.top()),
            Vec2::new(TAB_NAVIGATION_WIDTH, row_rect.height()),
        );
        let can_scroll_left = requested_offset > 1.0;
        let left_clicked = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Center)),
                |ui| {
                    style_tab_control(ui);
                    ui.add_enabled_ui(can_scroll_left, |ui| {
                        ui.add_sized(
                            rect.size(),
                            egui::Button::new(RichText::new("‹").size(20.0)),
                        )
                    })
                    .inner
                    .on_hover_text("Scroll tabs left")
                    .clicked()
                },
            )
            .inner;
        if left_clicked {
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    pending_id,
                    stepped_scroll_target(requested_offset, -160.0, max_scroll_offset),
                );
            });
            ui.ctx().request_repaint();
        }
        paint_tab_separator(ui, rect.right(), row_rect);
        x += TAB_NAVIGATION_WIDTH;
    }
    let tabs_rect = egui::Rect::from_min_size(
        egui::pos2(x, row_rect.top()),
        Vec2::new(tabs_width, row_rect.height()),
    );
    if tabs_width > 0.0 {
        let pointer_over_tabs = ui
            .input(|input| input.pointer.hover_pos())
            .is_some_and(|pointer| tabs_rect.contains(pointer));
        let line_scroll_speed = ui
            .ctx()
            .options(|options| options.input_options.line_scroll_speed);
        let (wheel_delta, trackpad_scrolled) = ui.input(|input| {
            input
                .raw
                .events
                .iter()
                .fold((0.0, false), |(total, trackpad), event| {
                    let egui::Event::MouseWheel {
                        unit,
                        delta,
                        source,
                        ..
                    } = event
                    else {
                        return (total, trackpad);
                    };
                    let delta =
                        tab_wheel_delta(*unit, *delta, tabs_rect.width(), line_scroll_speed);
                    (total + delta, trackpad || is_trackpad_scroll(*source))
                })
        });
        if pointer_over_tabs && wheel_delta.abs() > 0.0 {
            let current_target = ui
                .ctx()
                .data(|data| data.get_temp::<f32>(pending_id))
                .unwrap_or(offset);
            let max_offset = (tabs_content_width - tabs_width).max(0.0);
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    pending_id,
                    wheel_target_offset(current_target, wheel_delta, max_offset),
                );
            });
        }
        let target_offset = ui
            .ctx()
            .data(|data| data.get_temp::<f32>(pending_id))
            .unwrap_or(offset);
        let wheel_scrolled = pointer_over_tabs && wheel_delta.abs() > 0.0;
        let mut scroll = egui::ScrollArea::horizontal()
            .id_salt("request-tabs")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .scroll_source(egui::containers::scroll_area::ScrollSource {
                scroll_bar: false,
                drag: egui::containers::scroll_area::DragScroll::Always,
                mouse_wheel: false,
            })
            .auto_shrink([false, false])
            .min_scrolled_height(row_rect.height())
            .max_height(row_rect.height());
        if trackpad_scrolled && wheel_scrolled {
            scroll = scroll.horizontal_scroll_offset(target_offset);
        } else if target_offset != offset {
            let animated_offset = ui.ctx().animate_value_with_time(
                scroll_id.with("offset-animation"),
                target_offset,
                if wheel_scrolled { 0.10 } else { 0.18 },
            );
            scroll = scroll.horizontal_scroll_offset(animated_offset);
        }
        let output = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(tabs_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    scroll.show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.set_min_height(row_rect.height());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for (id, title, method, selected, running, dirty) in tabs {
                                let color = if running {
                                    Color32::from_rgb(246, 196, 96)
                                } else if selected {
                                    Color32::WHITE
                                } else {
                                    MUTED
                                };
                                let tab_id = egui::Id::unique(("request-tab", id));
                                let (rect, _) = ui.allocate_exact_size(
                                    Vec2::new(
                                        tab_width(ui.painter(), &title, &method, running),
                                        row_rect.height(),
                                    ),
                                    egui::Sense::hover(),
                                );
                                let tab_response = ui
                                    .interact(rect, tab_id, egui::Sense::click())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                tab_response.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::Button,
                                        ui.is_enabled(),
                                        selected,
                                        &title,
                                    )
                                });
                                let pointer_position = ui.input(|input| input.pointer.hover_pos());
                                let hovered = tab_is_hovered(pointer_position, tabs_rect, rect);
                                let hover_amount = ui.ctx().animate_bool_with_time(
                                    tab_id.with("hover"),
                                    hovered,
                                    0.11,
                                );
                                if hover_amount > 0.0 {
                                    ui.painter().rect_filled(
                                        rect.shrink(1.0),
                                        4.0,
                                        Color32::from_rgba_unmultiplied(
                                            62,
                                            65,
                                            71,
                                            (hover_amount * 210.0) as u8,
                                        ),
                                    );
                                }
                                let label = tab_label(&title, running);
                                let method_label = tab_method_label(&method);
                                let close_visible = hovered || (selected && !dirty);
                                let close_rect = tab_close_button_rect(rect);
                                let content_rect = egui::Rect::from_min_max(
                                    rect.left_top() + Vec2::new(TAB_CONTENT_HORIZONTAL_INSET, 0.0),
                                    egui::pos2(close_rect.left(), rect.bottom()),
                                );
                                let mut tab_ui = ui.new_child(
                                    egui::UiBuilder::new()
                                        .id_salt(tab_id)
                                        .max_rect(content_rect)
                                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                );
                                tab_ui.spacing_mut().interact_size.y = TAB_CONTENT_HEIGHT;
                                tab_ui.spacing_mut().item_spacing.x = 0.0;
                                tab_ui.add(egui::Label::new(
                                    RichText::new(method_label)
                                        .size(TAB_METHOD_FONT_SIZE)
                                        .strong()
                                        .color(method_color(method_label)),
                                ));
                                tab_ui.add_space(TAB_METHOD_TITLE_GAP);
                                let label_width = tab_title_width(ui.painter(), &label)
                                    .min(tab_ui.available_width().max(0.0));
                                tab_ui
                                    .allocate_ui_with_layout(
                                        Vec2::new(label_width, TAB_CONTENT_HEIGHT),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(label)
                                                        .size(TAB_TITLE_FONT_SIZE)
                                                        .color(color),
                                                )
                                                .truncate()
                                                .selectable(false),
                                            )
                                        },
                                    )
                                    .inner
                                    .on_hover_text(if running {
                                        "Request is running"
                                    } else if dirty {
                                        "Unsaved changes"
                                    } else {
                                        "Select request tab"
                                    });
                                if dirty && !hovered {
                                    ui.painter().circle_filled(close_rect.center(), 3.0, ORANGE);
                                }
                                let close_response = ui
                                    .interact(
                                        close_rect,
                                        tab_id.with("close"),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Close request tab");
                                close_response.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        ui.is_enabled(),
                                        "Close request tab",
                                    )
                                });
                                if close_response.hovered()
                                    || close_response.is_pointer_button_down_on()
                                {
                                    let fill = if close_response.is_pointer_button_down_on() {
                                        Color32::from_rgb(104, 110, 122)
                                    } else {
                                        Color32::from_rgb(83, 88, 98)
                                    };
                                    ui.painter().rect(
                                        close_rect,
                                        4,
                                        fill,
                                        Stroke::new(1.0, Color32::from_rgb(155, 161, 174)),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if close_visible || close_response.has_focus() {
                                    ui.painter().text(
                                        close_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "×",
                                        egui::FontId::proportional(14.0),
                                        Color32::WHITE,
                                    );
                                }
                                super::super::theme::focus_outline(ui, &tab_response, rect, 4);
                                super::super::theme::focus_outline(
                                    ui,
                                    &close_response,
                                    close_rect,
                                    4,
                                );
                                let close = close_response.clicked();
                                let clicked = tab_response.clicked();
                                if selected {
                                    ui.painter().line_segment(
                                        [rect.left_bottom(), rect.right_bottom()],
                                        Stroke::new(2.0, ORANGE),
                                    );
                                }
                                paint_tab_separator(ui, rect.right(), row_rect);
                                if clicked && !close {
                                    state.select_document(id);
                                }
                                if close {
                                    state.request_close_document(id);
                                }
                            }
                        });
                    })
                },
            )
            .inner;
        let offset = output.state.clamped_offset().x;
        let max_offset = (output.content_size.x - output.inner_rect.width()).max(0.0);
        ui.ctx()
            .data_mut(|data| data.insert_temp(scroll_id.with("offset"), offset));
        ui.ctx().data_mut(|data| {
            if scroll_target_reached(offset, target_offset, max_offset) {
                data.remove_temp::<f32>(pending_id);
            }
        });
    }
    x += tabs_width;
    if overflow {
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, row_rect.top()),
            Vec2::new(TAB_NAVIGATION_WIDTH, row_rect.height()),
        );
        let can_scroll_right = requested_offset < max_scroll_offset - 1.0;
        if ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Center)),
                |ui| {
                    style_tab_control(ui);
                    ui.add_enabled_ui(can_scroll_right, |ui| {
                        ui.add_sized(
                            rect.size(),
                            egui::Button::new(RichText::new("›").size(20.0)),
                        )
                    })
                    .inner
                    .on_hover_text("Scroll tabs right")
                    .clicked()
                },
            )
            .inner
        {
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    pending_id,
                    stepped_scroll_target(requested_offset, 160.0, max_scroll_offset),
                );
            });
            ui.ctx().request_repaint();
        }
        paint_tab_separator(ui, rect.right(), row_rect);
        x += TAB_NAVIGATION_WIDTH;
    }
    let new_tab_rect = egui::Rect::from_min_size(
        egui::pos2(x, row_rect.top()),
        Vec2::new(new_tab_width, row_rect.height()),
    );
    if ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(new_tab_rect)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                style_tab_control(ui);
                ui.add_sized(
                    new_tab_rect.size(),
                    egui::Button::new(RichText::new("+").size(20.0)),
                )
                .on_hover_text("New request tab")
                .clicked()
            },
        )
        .inner
    {
        state.new_document();
    }
    paint_tab_separator(ui, new_tab_rect.right(), row_rect);
    x += new_tab_width;
    let controls_rect = egui::Rect::from_min_size(
        egui::pos2(x, row_rect.top()),
        Vec2::new(controls_width, row_rect.height()),
    );
    let search_response = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(controls_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                style_tab_control(ui);
                ui.spacing_mut().item_spacing.x = 0.0;
                let response = search_tabs_button(ui, state.tab_search_open);
                if response.clicked() {
                    state.tab_search_open = !state.tab_search_open;
                    if state.tab_search_open {
                        state.tab_search_query.clear();
                        state.tab_search_focus_query = true;
                    }
                }
                paint_tab_separator(ui, x + TAB_SEARCH_BUTTON_WIDTH, row_rect);
                render_environment_selector(ui, state);
                response
            },
        )
        .inner;
    super::tab_search::render(ui.ctx(), state, &search_response);

    if state.close_confirmation_pending() {
        let request_title = state
            .close_confirmation_title()
            .unwrap_or("request")
            .to_owned();
        let display_title = confirmation_title(&request_title);
        let request_is_sending = state.close_confirmation_is_sending();
        let mut save_changes = false;
        let mut discard_changes = false;
        let mut cancel = false;
        let initial_focus = egui::Id::unique("close-request-initial-focus");
        egui::Modal::new(egui::Id::unique("close-request-confirmation"))
            .frame(super::workspace_dialogs::dialog_frame())
            .show(ui.ctx(), |ui| {
                ui.set_width((ui.ctx().content_rect().width() - 64.0).clamp(220.0, 430.0));
                let mut close_response = None;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("DO YOU WANT TO SAVE?").strong().size(14.0));
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            close_response = Some(
                                ui.add_sized(
                                    [24.0, 24.0],
                                    egui::Button::new(RichText::new("×").size(20.0)).frame(false),
                                )
                                .on_hover_text("Cancel closing this tab"),
                            );
                        },
                    );
                });
                ui.add_space(24.0);
                let mut message = egui::text::LayoutJob::default();
                let normal = egui::TextFormat::simple(
                    egui::FontId::proportional(13.0), ui.visuals().text_color(),
                );
                let mut title = normal.clone();
                title.color = Color32::WHITE;
                message.append("This tab ", 0.0, normal.clone());
                message.append(&display_title, 0.0, title);
                message.append(
                    if request_is_sending {
                        " is still running. Closing it will cancel the request."
                    } else {
                        " has unsaved changes which will be lost if you choose to close it. Save these changes to avoid losing your work."
                    },
                    0.0, normal,
                );
                message.wrap.max_width = ui.available_width();
                ui.label(message).on_hover_text(&request_title);
                ui.add_space(18.0);
                ui.checkbox(
                    &mut state.always_discard_unsaved_tabs,
                    "Always discard unsaved changes when closing a tab",
                );
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("You'll no longer be prompted to save changes when closing a tab. You can change this anytime from your Settings.")
                                .color(MUTED)
                                .size(13.0),
                        )
                        .wrap(),
                    );
                });
                if let Some(error) = &state.workspace_error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                ui.add_space(22.0);
                let mut discard_response = None;
                let mut cancel_response = None;
                let action_gap = (ui.available_width() - 308.0 - ui.spacing().item_spacing.x * 3.0)
                    .max(0.0);
                let save_response = ui
                    .horizontal_wrapped(|ui| {
                        discard_response = Some(ui.add_sized(
                            [100.0, 40.0],
                            egui::Button::new("Don't save"),
                        ));
                        if action_gap > 0.0 {
                            ui.add_space(action_gap);
                        }
                        cancel_response = Some(ui.add_sized(
                            [100.0, 40.0],
                            egui::Button::new("Cancel"),
                        ));
                        ui.add_sized(
                            [108.0, 40.0],
                            egui::Button::new("Save Changes")
                                .fill(ORANGE)
                                .stroke(Stroke::new(1.0, ORANGE)),
                        )
                    })
                    .inner;
                if !ui.ctx().data(|data| data.get_temp::<bool>(initial_focus).unwrap_or(false)) {
                    save_response.request_focus();
                    ui.ctx().data_mut(|data| data.insert_temp(initial_focus, true));
                }
                super::super::theme::focus_outline(ui, &save_response, save_response.rect, 5);
                discard_changes = discard_response
                    .as_ref()
                    .is_some_and(|response| response.clicked());
                cancel = cancel_response
                    .as_ref()
                    .is_some_and(|response| response.clicked())
                    || ui.input(|input| input.key_pressed(egui::Key::Escape))
                    || close_response
                        .as_ref()
                        .is_some_and(|response| response.clicked());
                save_changes = save_response.clicked();
            });
        if cancel || discard_changes || save_changes {
            ui.ctx().data_mut(|data| data.remove::<bool>(initial_focus));
        }
        if cancel {
            state.cancel_close_document();
        } else if discard_changes {
            state.discard_close_document();
        } else if save_changes {
            state.save_and_close_document();
        }
    }
}

fn confirmation_title(title: &str) -> String {
    const MAX_TITLE_CHARS: usize = 64;
    if title.chars().count() <= MAX_TITLE_CHARS {
        return title.to_owned();
    }
    let mut shortened: String = title.chars().take(MAX_TITLE_CHARS).collect();
    shortened.push('…');
    shortened
}

fn style_tab_control(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size.y = TAB_STRIP_HEIGHT;
    ui.spacing_mut().button_padding = Vec2::new(3.0, 1.0);
    let widgets = &mut ui.style_mut().visuals.widgets;
    widgets.inactive.bg_fill = PANEL_DARK;
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    widgets.hovered.bg_fill = Color32::from_rgb(55, 58, 64);
    widgets.hovered.weak_bg_fill = Color32::from_rgb(55, 58, 64);
    widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(94, 98, 105));
    widgets.active.bg_fill = Color32::from_rgb(66, 70, 77);
    widgets.active.weak_bg_fill = Color32::from_rgb(66, 70, 77);
    widgets.active.bg_stroke = Stroke::new(1.0, Color32::from_rgb(107, 111, 119));
    widgets.inactive.corner_radius = egui::CornerRadius::same(4);
    widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    widgets.active.corner_radius = egui::CornerRadius::same(4);
}

fn search_tabs_button(ui: &mut egui::Ui, open: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(TAB_SEARCH_BUTTON_WIDTH, TAB_BUTTON_HEIGHT),
        egui::Sense::click(),
    );
    let response = response.on_hover_text(format!(
        "Search tabs  {}",
        super::tab_search::search_shortcut_label()
    ));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Search tabs")
    });
    let visuals = if open && !response.hovered() {
        &ui.visuals().widgets.hovered
    } else {
        ui.style().interact(&response)
    };
    ui.painter().rect(
        rect,
        visuals.corner_radius,
        visuals.bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let center = rect.center() + egui::vec2(-1.0, -1.0);
    let icon_stroke = visuals.fg_stroke;
    paint_search_icon(ui.painter(), center, icon_stroke);
    response
}

fn tab_title_width(painter: &egui::Painter, title: &str) -> f32 {
    painter
        .layout_no_wrap(
            title.to_owned(),
            egui::FontId::proportional(TAB_TITLE_FONT_SIZE),
            Color32::WHITE,
        )
        .size()
        .x
        .min(150.0)
}

fn tab_method_width(method: &str) -> f32 {
    tab_method_label(method).chars().count() as f32 * 7.2
}

fn tab_method_label(method: &str) -> &str {
    method.trim()
}

fn tab_width(painter: &egui::Painter, title: &str, method: &str, running: bool) -> f32 {
    let title_width = tab_title_width(painter, &tab_label(title, running));
    (title_width
        + tab_method_width(method)
        + TAB_METHOD_TITLE_GAP
        + TAB_CLOSE_BUTTON_WIDTH
        + 2.0 * TAB_CONTENT_HORIZONTAL_INSET)
        .clamp(120.0, 226.0)
}

fn tab_is_hovered(pointer: Option<egui::Pos2>, viewport: egui::Rect, tab: egui::Rect) -> bool {
    pointer.is_some_and(|pointer| viewport.contains(pointer) && tab.contains(pointer))
}

fn tab_close_button_rect(tab: egui::Rect) -> egui::Rect {
    let right = tab.right() - TAB_CONTENT_HORIZONTAL_INSET;
    egui::Rect::from_min_size(
        egui::pos2(
            right - TAB_CLOSE_BUTTON_WIDTH,
            tab.center().y - TAB_CONTENT_HEIGHT / 2.0,
        ),
        Vec2::new(TAB_CLOSE_BUTTON_WIDTH, TAB_CONTENT_HEIGHT),
    )
}

fn tab_wheel_delta(
    unit: egui::MouseWheelUnit,
    delta: Vec2,
    viewport_width: f32,
    line_scroll_speed: f32,
) -> f32 {
    let delta = delta.x + delta.y;
    match unit {
        egui::MouseWheelUnit::Point => delta,
        egui::MouseWheelUnit::Line => delta * line_scroll_speed,
        egui::MouseWheelUnit::Page => delta * viewport_width,
    }
}

fn is_trackpad_scroll(source: egui::MouseWheelSource) -> bool {
    matches!(
        source,
        egui::MouseWheelSource::Trackpad | egui::MouseWheelSource::Momentum
    )
}

fn wheel_target_offset(current_target: f32, delta: f32, max_offset: f32) -> f32 {
    (current_target - delta).clamp(0.0, max_offset)
}

fn stepped_scroll_target(current_target: f32, step: f32, max_offset: f32) -> f32 {
    (current_target + step).clamp(0.0, max_offset)
}

fn scroll_target_reached(offset: f32, target: f32, max_offset: f32) -> bool {
    (offset - target.clamp(0.0, max_offset)).abs() < 1.0
}

fn paint_tab_separator(ui: &egui::Ui, x: f32, row_rect: egui::Rect) {
    ui.painter().line_segment(
        [
            egui::pos2(x, row_rect.top() + 5.0),
            egui::pos2(x, row_rect.bottom() - 5.0),
        ],
        Stroke::new(1.0, BORDER),
    );
}

fn active_tab_changed(context: &egui::Context, active_document_id: u64) -> bool {
    let memory_id = egui::Id::unique("request-tabs-active-document");
    context.data_mut(|data| {
        if data.get_temp::<u64>(memory_id) == Some(active_document_id) {
            false
        } else {
            data.insert_temp(memory_id, active_document_id);
            true
        }
    })
}

fn selected_tab_scroll_target(
    current_offset: f32,
    tab_start: f32,
    tab_width: f32,
    viewport_width: f32,
    max_offset: f32,
) -> f32 {
    let visible_start = current_offset;
    let visible_end = current_offset + viewport_width;
    let target = if tab_width >= viewport_width || tab_start < visible_start {
        tab_start
    } else if tab_start + tab_width > visible_end {
        tab_start + tab_width - viewport_width
    } else {
        current_offset
    };
    target.clamp(0.0, max_offset)
}

fn tab_label(title: &str, running: bool) -> String {
    match running {
        true => format!("{title} · Running…"),
        false => title.to_owned(),
    }
}

fn render_environment_selector(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    let selected_environment = state
        .selected_environment
        .as_ref()
        .map(|environment| environment.id.clone());
    let selected_name = state
        .selected_environment
        .as_ref()
        .map(|environment| environment.name.clone())
        .unwrap_or_else(|| "No environment".into());
    let mut chosen = None;
    let mut manage = false;
    let search_focus = egui::Id::unique(("environment-search-focus", state.id));
    ui.horizontal(|ui| {
        let selector = egui::ComboBox::from_id_salt(("request-environment", state.id))
            .width(180.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .selected_text(selected_name)
            .show_ui(ui, |ui| {
                ui.set_min_width(200.0);
                ui.spacing_mut().interact_size.y = 28.0;
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 34.0).max(80.0);
                    let search = super::super::theme::search_input(
                        ui,
                        &mut state.environment_search,
                        width,
                        28.0,
                        "Search environments",
                    );
                    if ui
                        .ctx()
                        .data(|data| data.get_temp::<bool>(search_focus))
                        .unwrap_or(false)
                    {
                        search.request_focus();
                        ui.ctx()
                            .data_mut(|data| data.remove_temp::<bool>(search_focus));
                    }
                    if ui
                        .add_enabled(state.saved_collection_id.is_some(), egui::Button::new("+"))
                        .on_hover_text("Create environment for this collection")
                        .clicked()
                    {
                        manage = true;
                        ui.close();
                    }
                });
                ui.separator();
                let query = state.environment_search.trim().to_lowercase();
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        let mut matches = 0;
                        if "no environment".contains(&query) {
                            matches += 1;
                            if ui
                                .selectable_label(
                                    false,
                                    if selected_environment.is_none() {
                                        "✓  No environment"
                                    } else {
                                        "    No environment"
                                    },
                                )
                                .clicked()
                            {
                                chosen = Some(None);
                                ui.close();
                            }
                        }
                        for environment in &state.environments {
                            if !environment.name.to_lowercase().contains(&query) {
                                continue;
                            }
                            matches += 1;
                            let mark = if selected_environment.as_deref()
                                == Some(environment.id.as_str())
                            {
                                "✓  "
                            } else {
                                "    "
                            };
                            if ui
                                .selectable_label(false, format!("{mark}{}", environment.name))
                                .clicked()
                            {
                                chosen = Some(Some(environment.id.clone()));
                                ui.close();
                            }
                        }
                        if matches == 0 {
                            ui.label(RichText::new("No matching environments").color(MUTED));
                        }
                    });
                ui.separator();
                if ui.button("Manage environments…").clicked() {
                    manage = true;
                    ui.close();
                }
            });
        if selector.response.clicked() {
            state.environment_search.clear();
            ui.ctx()
                .data_mut(|data| data.insert_temp(search_focus, true));
        }
    });
    if let Some(environment) = chosen {
        state.environment_search.clear();
        state.select_environment(environment.as_deref());
    }
    if manage {
        state.open_environment_editor();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        TAB_CLOSE_BUTTON_WIDTH, TAB_CONTENT_HEIGHT, TAB_CONTENT_HORIZONTAL_INSET,
        TAB_METHOD_FONT_SIZE, TAB_METHOD_TITLE_GAP, TAB_TITLE_FONT_SIZE, active_tab_changed,
        confirmation_title, is_trackpad_scroll, scroll_target_reached, selected_tab_scroll_target,
        stepped_scroll_target, tab_close_button_rect, tab_is_hovered, tab_label, tab_method_label,
        tab_method_width, tab_title_width, tab_wheel_delta, tab_width, wheel_target_offset,
    };
    use eframe::egui::{self, Pos2, Rect, Vec2};

    #[test]
    fn keyboard_activates_the_focused_request_tab() {
        let context = egui::Context::default();
        let mut state = super::WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        let first_id = state.active_document_mut().id;
        state.new_document();
        let second_id = state.active_document_mut().id;
        state.select_document(first_id);
        for step in 0..3 {
            let events = if step == 2 {
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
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
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        super::render_document_tabs(ui, &mut state);
                    },
                )
                .drop_without_applying_deltas();
            if step == 0 {
                context.memory_mut(|memory| {
                    memory.request_focus(egui::Id::unique(("request-tab", second_id)));
                });
            }
        }
        assert_eq!(state.active_document_mut().id, second_id);
    }

    #[test]
    fn confirmation_title_limits_long_unicode_names() {
        assert_eq!(confirmation_title("Request"), "Request");
        let title = confirmation_title(&"я".repeat(200));
        assert_eq!(title.chars().count(), 65);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn close_confirmation_can_be_canceled_with_escape_in_a_narrow_window() {
        let context = egui::Context::default();
        let mut state = super::WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.new_document();
        let id = state.active_document_mut().id;
        state.request_close_document(id);
        assert!(state.close_confirmation_pending());
        context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 360.0))),
                    events: vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| super::render_document_tabs(ui, &mut state),
            )
            .drop_without_applying_deltas();
        assert!(!state.close_confirmation_pending());
        assert_eq!(state.active_document_mut().id, id);
    }

    #[test]
    fn scrolling_away_from_the_right_edge_keeps_the_pending_target() {
        assert!(!scroll_target_reached(700.0, 100.0, 700.0));
        assert!(!scroll_target_reached(350.0, 100.0, 700.0));
        assert!(scroll_target_reached(100.0, 100.0, 700.0));
        assert!(scroll_target_reached(700.0, 800.0, 700.0));
    }

    #[test]
    fn active_tab_is_revealed_once_when_selection_changes() {
        let context = egui::Context::default();

        assert!(active_tab_changed(&context, 7));
        assert!(!active_tab_changed(&context, 7));
        assert!(active_tab_changed(&context, 8));
        assert!(active_tab_changed(&context, 7));
        assert!(active_tab_changed(&context, 8));
        assert!(!active_tab_changed(&context, 8));
    }

    #[test]
    fn selecting_tabs_on_both_sides_reveals_them_repeatedly() {
        let viewport_width = 300.0;
        let max_offset = 700.0;
        let right_tab = selected_tab_scroll_target(0.0, 800.0, 180.0, viewport_width, max_offset);
        assert_eq!(right_tab, 680.0);

        let left_tab =
            selected_tab_scroll_target(right_tab, 100.0, 150.0, viewport_width, max_offset);
        assert_eq!(left_tab, 100.0);

        let visible_tab =
            selected_tab_scroll_target(left_tab, 200.0, 100.0, viewport_width, max_offset);
        assert_eq!(visible_tab, left_tab);
    }

    #[test]
    fn oversized_tab_aligns_its_start_in_a_narrow_viewport() {
        assert_eq!(
            selected_tab_scroll_target(120.0, 200.0, 240.0, 100.0, 700.0),
            200.0
        );
    }

    #[test]
    fn selected_tabs_on_both_sides_scroll_into_view() {
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 100.0))),
            ..Default::default()
        };
        let mut horizontal_offset = 0.0;
        let mut rightward_offset = 0.0;

        for frame in 0..5 {
            let output = context.run_ui(input.clone(), |ui| {
                let mut scroll_area = egui::ScrollArea::horizontal().id_salt("request-tabs-test");
                if frame == 2 {
                    scroll_area = scroll_area.horizontal_scroll_offset(700.0);
                }
                let scroll = scroll_area.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for document_id in 0..10 {
                            let (rect, _) = ui
                                .allocate_exact_size(Vec2::new(100.0, 40.0), egui::Sense::hover());
                            let selected_document = if frame < 3 { 9 } else { 0 };
                            if document_id == selected_document
                                && active_tab_changed(ui.ctx(), selected_document)
                            {
                                ui.scroll_to_rect_animation(
                                    rect,
                                    None,
                                    egui::style::ScrollAnimation::none(),
                                );
                            }
                        }
                    });
                });
                horizontal_offset = scroll.state.clamped_offset().x;
                if frame == 1 {
                    rightward_offset = horizontal_offset;
                }
            });
            output.drop_without_applying_deltas();
        }

        assert!(rightward_offset > 0.0);
        assert_eq!(horizontal_offset, 0.0);
    }

    #[test]
    fn tab_label_shows_running_state_without_dirty_marker_text() {
        assert_eq!(tab_label("Users", false), "Users");
        assert_eq!(tab_label("Users", true), "Users · Running…");
    }

    #[test]
    fn tab_title_has_no_minimum_and_has_a_maximum_width() {
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 80.0))),
            ..Default::default()
        };
        let mut widths = None;

        let output = context.run_ui(input, |ui| {
            let painter = ui.painter();
            widths = Some((
                tab_title_width(painter, "A"),
                tab_title_width(painter, "New Request"),
                tab_title_width(painter, &"A".repeat(100)),
            ));
        });
        output.drop_without_applying_deltas();

        let (single_character, ordinary_title, capped_title) = widths.unwrap();
        assert!(single_character > 0.0);
        assert!(single_character < ordinary_title);
        assert_eq!(capped_title, 150.0);
    }

    #[test]
    fn tab_container_keeps_its_minimum_and_caps_the_title_width() {
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 80.0))),
            ..Default::default()
        };
        let mut widths = None;

        let output = context.run_ui(input, |ui| {
            let painter = ui.painter();
            widths = Some((
                tab_width(painter, "", "GET", false),
                tab_width(painter, &"A".repeat(100), "OPTIONS", false),
            ));
        });
        output.drop_without_applying_deltas();

        assert_eq!(widths, Some((120.0, 226.0)));
    }

    #[test]
    fn each_method_uses_its_own_fixed_label_width() {
        assert_eq!(tab_method_width("GET"), 3.0 * 7.2);
        assert_eq!(tab_method_width("POST"), 4.0 * 7.2);
        assert_eq!(tab_method_width("OPTIONS"), 7.0 * 7.2);
        assert_eq!(tab_method_label(" GET "), "GET");
        assert_eq!(tab_method_width("GET "), tab_method_width("GET"));
    }

    #[test]
    fn method_label_starts_at_the_left_and_keeps_the_exact_title_gap() {
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 80.0))),
            ..Default::default()
        };
        let mut method_widths = Vec::new();
        let mut method_title_gaps = Vec::new();

        let output = context.run_ui(input, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for method_text in ["GET", "GET ", " GET "] {
                    let method = ui.add(egui::Label::new(
                        egui::RichText::new(tab_method_label(method_text))
                            .size(TAB_METHOD_FONT_SIZE)
                            .strong(),
                    ));
                    ui.add_space(TAB_METHOD_TITLE_GAP);
                    let title = ui.add(egui::Label::new(
                        egui::RichText::new("Untitled").size(TAB_TITLE_FONT_SIZE),
                    ));
                    method_widths.push(method.rect.width());
                    method_title_gaps.push(title.rect.left() - method.rect.right());
                }
            });
        });
        output.drop_without_applying_deltas();

        assert!(method_widths.iter().all(|width| *width == method_widths[0]));
        assert!(
            method_title_gaps
                .iter()
                .all(|gap| *gap == TAB_METHOD_TITLE_GAP)
        );
    }

    #[test]
    fn title_starts_at_the_same_left_edge_for_short_and_long_names() {
        let context = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 80.0))),
            ..Default::default()
        };
        let mut title_offsets = Vec::new();

        let output = context.run_ui(input, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for label in ["New Request", "Untitled Request4 баб"] {
                    let slot_width = tab_title_width(ui.painter(), label).min(180.0);
                    let slot_left = ui.cursor().left();
                    let title = ui
                        .allocate_ui_with_layout(
                            Vec2::new(slot_width, TAB_CONTENT_HEIGHT),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| ui.add(egui::Label::new(label).truncate()),
                        )
                        .inner;
                    title_offsets.push(title.rect.left() - slot_left);
                }
            });
        });
        output.drop_without_applying_deltas();

        assert_eq!(title_offsets, [0.0, 0.0]);
    }

    #[test]
    fn tab_hover_stays_inside_the_visible_tabs_viewport() {
        let viewport = Rect::from_min_max(Pos2::new(100.0, 20.0), Pos2::new(300.0, 48.0));
        let partially_clipped_tab =
            Rect::from_min_max(Pos2::new(260.0, 20.0), Pos2::new(360.0, 48.0));

        assert!(tab_is_hovered(
            Some(Pos2::new(299.0, 30.0)),
            viewport,
            partially_clipped_tab
        ));
        assert!(!tab_is_hovered(
            Some(Pos2::new(310.0, 30.0)),
            viewport,
            partially_clipped_tab
        ));
        assert!(!tab_is_hovered(
            Some(Pos2::new(310.0, 30.0)),
            viewport,
            Rect::from_min_max(Pos2::new(310.0, 20.0), Pos2::new(360.0, 48.0))
        ));
    }

    #[test]
    fn close_button_is_right_aligned_and_vertically_centered_in_its_tab() {
        let tab = Rect::from_min_max(Pos2::new(120.0, 20.0), Pos2::new(320.0, 48.0));
        let close = tab_close_button_rect(tab);

        assert_eq!(close.width(), TAB_CLOSE_BUTTON_WIDTH);
        assert_eq!(close.height(), TAB_CONTENT_HEIGHT);
        assert_eq!(close.right(), tab.right() - TAB_CONTENT_HORIZONTAL_INSET);
        assert_eq!(close.center().y, tab.center().y);
    }

    #[test]
    fn trackpad_and_mouse_wheel_deltas_keep_their_units_and_sources() {
        assert_eq!(
            tab_wheel_delta(
                egui::MouseWheelUnit::Point,
                Vec2::new(3.0, 7.0),
                300.0,
                40.0
            ),
            10.0
        );
        assert_eq!(
            tab_wheel_delta(egui::MouseWheelUnit::Line, Vec2::new(0.0, 2.0), 300.0, 40.0),
            80.0
        );
        assert_eq!(
            tab_wheel_delta(
                egui::MouseWheelUnit::Page,
                Vec2::new(-1.0, 0.0),
                300.0,
                40.0
            ),
            -300.0
        );
        assert!(is_trackpad_scroll(egui::MouseWheelSource::Trackpad));
        assert!(is_trackpad_scroll(egui::MouseWheelSource::Momentum));
        assert!(!is_trackpad_scroll(egui::MouseWheelSource::Wheel));
        assert_eq!(wheel_target_offset(90.0, 40.0, 250.0), 50.0);
        assert_eq!(wheel_target_offset(20.0, -40.0, 250.0), 60.0);
        assert_eq!(wheel_target_offset(20.0, 100.0, 250.0), 0.0);
    }

    #[test]
    fn arrow_steps_start_from_latest_requested_offset_and_clamp() {
        assert_eq!(stepped_scroll_target(220.0, -160.0, 300.0), 60.0);
        assert_eq!(stepped_scroll_target(40.0, 160.0, 300.0), 200.0);
        assert_eq!(stepped_scroll_target(260.0, 160.0, 300.0), 300.0);
    }
}

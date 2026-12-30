use eframe::egui::{self, Color32, RichText, Vec2, class::HasClasses};
use pocketfox_core::{parse_url_path_parameters, parse_url_query};

use super::super::{
    state::{Command, WorkbenchState},
    theme::{BLUE, BORDER, MUTED, dialog_frame, menu_item, text_edit},
};
use super::{fields::merge_parsed_parameters, merge_path_parameters, method_color};

const REQUEST_TITLE_HEIGHT: f32 = 32.0;
const REQUEST_HEADER_HEIGHT: f32 = 36.0;
const REQUEST_ACTIONS_WIDTH: f32 = 100.0;
const HTTP_METHODS: [&str; 8] = [
    "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE",
];

pub(in crate::ui) fn render(ui: &mut egui::Ui, state: &mut WorkbenchState) -> egui::Rect {
    render_request_header(ui, state);
    ui.add_space(8.0);
    let response = render_request_line(ui, state);
    render_custom_method_dialog(ui.ctx(), state);
    response
}

fn render_request_header(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    let dirty = {
        let document = state.active_document_mut();
        document.is_dirty()
    };
    let (header, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), REQUEST_HEADER_HEIGHT),
        egui::Sense::hover(),
    );
    let actions_width = REQUEST_ACTIONS_WIDTH.min(header.width() * 0.4);
    let (title_area, actions_area) = request_header_regions(header, actions_width);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(title_area)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            paint_http_icon(ui);
            render_request_title(ui, state, dirty);
            if dirty {
                ui.label(RichText::new("Unsaved").small().color(MUTED));
            }
        },
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(actions_area)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            if ui
                .add_enabled(dirty, egui::Button::new("Save"))
                .on_hover_text("Save this request")
                .clicked()
            {
                state.save_active();
            }
            ui.menu_button("⋯", |ui| {
                if menu_item(ui, "Dry Run", true).clicked() {
                    let document = state.active_document_mut();
                    document.dry_run_open = true;
                    document.dry_run_reveal = false;
                    ui.close();
                }
                if menu_item(ui, "Generate code", true).clicked() {
                    let document = state.active_document_mut();
                    document.code_generation_open = true;
                    document.code_generation_reveal = false;
                    ui.close();
                }
                if menu_item(ui, "Save as new", true).clicked() {
                    state.open_save_dialog();
                    ui.close();
                }
            })
            .response
            .on_hover_text("More request actions");
        },
    );
}

fn request_header_regions(header: egui::Rect, actions_width: f32) -> (egui::Rect, egui::Rect) {
    let split = header.right() - actions_width;
    (
        egui::Rect::from_min_max(header.min, egui::pos2(split, header.bottom())),
        egui::Rect::from_min_max(egui::pos2(split, header.top()), header.max),
    )
}

fn paint_http_icon(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    let cyan = Color32::from_rgb(65, 195, 210);
    painter.rect(
        rect,
        5,
        Color32::from_rgb(42, 43, 46),
        egui::Stroke::new(1.0, BORDER),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "HTTP",
        egui::FontId::monospace(9.0),
        cyan,
    );
    let left = rect.left() + 5.0;
    let right = rect.right() - 5.0;
    let stroke = egui::Stroke::new(1.0, cyan);
    painter.line_segment(
        [
            egui::pos2(left, rect.top() + 6.0),
            egui::pos2(right, rect.top() + 6.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(left, rect.bottom() - 6.0),
            egui::pos2(right, rect.bottom() - 6.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(right - 3.0, rect.top() + 3.5),
            egui::pos2(right, rect.top() + 6.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(left + 3.0, rect.bottom() - 3.5),
            egui::pos2(left, rect.bottom() - 6.0),
        ],
        stroke,
    );
}

fn render_request_title(ui: &mut egui::Ui, state: &mut WorkbenchState, dirty: bool) {
    let document_id = state.active_document_mut().id;
    let title = state.active_document_mut().title.clone();
    let edit_id = ui.make_persistent_id(("request-title-edit", document_id));
    let editing_id = edit_id.with("editing");
    let original_title_id = edit_id.with("original-title");
    let title_width = title_width(ui, &title, dirty);
    let mut editing = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(editing_id).unwrap_or(false));
    let mut just_started_editing = false;

    if !editing {
        let response = ui
            .add_sized(
                Vec2::new(title_width, REQUEST_TITLE_HEIGHT),
                egui::Button::new(
                    RichText::new(&title)
                        .size(14.0)
                        .strong()
                        .color(Color32::WHITE),
                )
                .frame(false)
                .truncate()
                .sense(egui::Sense::click()),
            )
            .on_hover_text(&title);
        if response.clicked() {
            ui.ctx().data_mut(|data| {
                data.insert_temp(editing_id, true);
                data.insert_temp(original_title_id, title);
            });
            editing = true;
            just_started_editing = true;
            ui.ctx().request_repaint();
        }
        if !editing {
            return;
        }
    }

    let document = state.active_document_mut();
    let title = &mut document.title;
    let field_is_focused = just_started_editing || ui.memory(|memory| memory.has_focus(edit_id));
    let enter_requested = ui.input(|input| input.key_pressed(egui::Key::Enter));
    let escape_requested = ui.input(|input| input.key_pressed(egui::Key::Escape));
    let frame_stroke = if field_is_focused {
        egui::Stroke::new(1.5, BLUE)
    } else {
        ui.visuals().widgets.inactive.bg_stroke
    };
    let frame = egui::Frame::NONE
        .fill(ui.visuals().text_edit_bg_color())
        .stroke(frame_stroke)
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .inner_margin(egui::Margin {
            left: 5,
            right: 5,
            top: 6,
            bottom: -2,
        });
    let mut output = egui::TextEdit::singleline(title)
        .id(edit_id)
        .font(egui::FontId::proportional(14.0))
        .desired_width(title_width)
        .min_size(Vec2::new(0.0, REQUEST_TITLE_HEIGHT))
        .frame(frame)
        .show(ui);

    if just_started_editing {
        output.response.request_focus();
    }
    let select_title = just_started_editing || output.response.gained_focus();
    if select_title {
        let all = egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::end_of_str(&document.title),
        );
        output.state.cursor.set_char_range(Some(all));
        output.state.store(ui.ctx(), edit_id);
    }

    let enter_pressed = editing
        && (field_is_focused || output.response.has_focus() || output.response.lost_focus())
        && enter_requested;
    let escape_pressed = editing
        && (field_is_focused || output.response.has_focus() || output.response.lost_focus())
        && escape_requested;
    let lost_focus = editing && !select_title && output.response.lost_focus();

    if escape_pressed
        && let Some(original_title) = ui
            .ctx()
            .data_mut(|data| data.remove_temp::<String>(original_title_id))
    {
        state.active_document_mut().title = original_title;
    }
    if enter_pressed || escape_pressed || lost_focus {
        ui.ctx().data_mut(|data| {
            data.insert_temp(editing_id, false);
            data.remove_temp::<String>(original_title_id);
        });
        if enter_pressed || escape_pressed {
            output.response.surrender_focus();
        }
    }
}

fn title_width(ui: &egui::Ui, title: &str, has_unsaved_indicator: bool) -> f32 {
    let text_width = ui
        .painter()
        .layout_no_wrap(
            title.to_owned(),
            egui::FontId::proportional(14.0),
            ui.visuals().text_color(),
        )
        .size()
        .x;
    let reserved_width = 8.0 + if has_unsaved_indicator { 58.0 } else { 0.0 };
    let max_width = (ui.available_width() - reserved_width)
        .max(48.0)
        .min(ui.available_width());
    (text_width + 16.0)
        .min(max_width)
        .max(48.0_f32.min(max_width))
}

fn render_request_line(ui: &mut egui::Ui, state: &mut WorkbenchState) -> egui::Rect {
    let send_shortcut = state
        .shortcuts
        .binding(Command::SendRequest)
        .is_some_and(|binding| {
            ui.input(|input| {
                input.key_pressed(binding.key) && binding.matches(binding.key, input.modifiers)
            })
        });
    if send_shortcut
        && ui.memory(|memory| memory.allows_interaction(ui.layer_id()))
        && !state.is_sending()
        && state.save_dialog.is_none()
        && state.collection_dialog.is_none()
        && state.collection_folder_dialog.is_none()
        && state.folder_delete_dialog.is_none()
        && state.link_collection_dialog.is_none()
        && !state.command_palette.open
        && !state.custom_method_dialog_open
        && !state.close_confirmation_pending()
    {
        state.send();
    }

    let mut url_rect = egui::Rect::NOTHING;
    let row_width = (ui.clip_rect().right() - ui.cursor().left() - 24.0).max(0.0);
    let row_height = 42.0;
    let spacing = ui.spacing().item_spacing.x;
    let stacked = row_width < 380.0;
    let mut open_custom_method_dialog = false;
    ui.allocate_ui_with_layout(
        Vec2::new(
            row_width,
            if stacked {
                row_height * 2.0 + spacing
            } else {
                row_height
            },
        ),
        if stacked {
            egui::Layout::top_down(egui::Align::Min)
        } else {
            egui::Layout::left_to_right(egui::Align::Min).with_cross_align(egui::Align::Center)
        },
        |ui| {
            let document = state.active_document_mut();
            let confirm_invalid = document.invalid_json_confirmation_pending;
            let confirm_large_file = !document.pending_large_file_warnings.is_empty();
            let send_width = if confirm_invalid || confirm_large_file {
                172.0
            } else {
                100.0
            };
            let request_width = if stacked {
                row_width
            } else {
                (row_width - send_width - spacing).max(200.0)
            };
            let method_selector_width = 100.0;
            let split_method = request_width < 260.0;
            let url_width = if split_method {
                (request_width - 24.0).max(1.0)
            } else {
                request_width - method_selector_width - 25.0
            };
            let field_height = if split_method {
                row_height * 2.0 + spacing
            } else {
                row_height
            };
            let mut url_focused = false;
            let request_frame = egui::Frame::new()
                .fill(ui.visuals().text_edit_bg_color())
                .stroke(ui.visuals().widgets.inactive.bg_stroke)
                .corner_radius(ui.visuals().widgets.inactive.corner_radius)
                .inner_margin(egui::Margin::ZERO)
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(request_width, field_height),
                        if split_method {
                            egui::Layout::top_down(egui::Align::Min)
                        } else {
                            egui::Layout::left_to_right(egui::Align::Min)
                                .with_cross_align(egui::Align::Center)
                        },
                        |ui| {
                            ui.scope(|ui| {
                                ui.spacing_mut().interact_size.y = row_height;
                                let keyboard_id = ui.scope_id().with("http-method-keyboard");
                                let combo = egui::ComboBox::from_id_salt("http-method")
                                    .selected_text(
                                        RichText::new(&document.method)
                                            .strong()
                                            .color(method_color(&document.method)),
                                    )
                                    .with_class(egui::Button::CLASS_HIDE_FRAME_WHEN_INACTIVE)
                                    .width(method_selector_width)
                                    .height(320.0)
                                    .show_ui(ui, |ui| {
                                        ui.set_min_width(141.0);
                                        ui.visuals_mut().selection.bg_fill =
                                            Color32::from_rgb(57, 59, 64);
                                        ui.spacing_mut().interact_size.y = 20.0;
                                        let initial = HTTP_METHODS
                                            .iter()
                                            .position(|method| *method == document.method)
                                            .unwrap_or(0);
                                        let mut index = ui
                                            .ctx()
                                            .data(|data| data.get_temp::<usize>(keyboard_id))
                                            .unwrap_or(initial);
                                        let (up, down, enter) = ui.input_mut(|input| {
                                            (
                                                input.consume_key(
                                                    egui::Modifiers::NONE,
                                                    egui::Key::ArrowUp,
                                                ),
                                                input.consume_key(
                                                    egui::Modifiers::NONE,
                                                    egui::Key::ArrowDown,
                                                ),
                                                input.consume_key(
                                                    egui::Modifiers::NONE,
                                                    egui::Key::Enter,
                                                ),
                                            )
                                        });
                                        if up {
                                            index = (index + HTTP_METHODS.len() - 1)
                                                % HTTP_METHODS.len();
                                        }
                                        if down {
                                            index = (index + 1) % HTTP_METHODS.len();
                                        }
                                        ui.ctx()
                                            .data_mut(|data| data.insert_temp(keyboard_id, index));
                                        for (position, candidate) in HTTP_METHODS.iter().enumerate()
                                        {
                                            if ui
                                                .selectable_label(
                                                    position == index,
                                                    RichText::new(*candidate)
                                                        .color(method_color(candidate)),
                                                )
                                                .clicked()
                                            {
                                                document.method = (*candidate).to_owned();
                                                ui.close();
                                            }
                                        }
                                        if enter {
                                            document.method = HTTP_METHODS[index].to_owned();
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button("Custom method…").clicked() {
                                            open_custom_method_dialog = true;
                                            ui.close();
                                        }
                                    });
                                if combo.inner.is_none() {
                                    ui.ctx().data_mut(|data| data.remove::<usize>(keyboard_id));
                                }
                            });
                            if split_method {
                                ui.add_space(spacing);
                            } else {
                                ui.add_space(4.0);
                                let (separator, _) = ui.allocate_exact_size(
                                    Vec2::new(1.0, row_height),
                                    egui::Sense::hover(),
                                );
                                ui.painter().line_segment(
                                    [
                                        separator.center_top() + Vec2::new(0.0, 8.0),
                                        separator.center_bottom() - Vec2::new(0.0, 8.0),
                                    ],
                                    egui::Stroke::new(1.0, BORDER),
                                );
                                ui.add_space(4.0);
                            }
                            let mut url_layout =
                                |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _: f32| {
                                    let mut job = url_highlight_job(
                                        buffer.as_str(),
                                        egui::TextStyle::Body.resolve(ui.style()),
                                        ui.visuals().text_color(),
                                    );
                                    job.wrap.max_width = f32::INFINITY;
                                    ui.fonts_mut(|fonts| fonts.layout_job(job))
                                };
                            let url_edit = egui::TextEdit::singleline(&mut document.url_input)
                                .layouter(&mut url_layout)
                                .hint_text("Enter URL or paste text")
                                .frame(egui::Frame::NONE)
                                .align(egui::Align2::LEFT_CENTER)
                                .margin(egui::Margin {
                                    left: 4,
                                    right: if document.url_required { 28 } else { 4 },
                                    top: 0,
                                    bottom: 0,
                                })
                                .id(egui::Id::unique(("request-url-input", document.id)));
                            let url_response = if split_method {
                                ui.horizontal(|ui| {
                                    ui.add_space(8.0);
                                    ui.add_sized([url_width, row_height], url_edit)
                                })
                                .inner
                            } else {
                                ui.add_sized([url_width, row_height], url_edit)
                            };
                            url_rect = url_response.rect;
                            if url_response.changed() && !document.url_input.trim().is_empty() {
                                document.url_required = false;
                            }
                            url_focused = ui.memory(|memory| memory.has_focus(url_response.id));
                            let url_changed = url_response.changed();
                            if url_changed
                                && let Ok((base, parsed)) =
                                    parse_url_query(document.url_input.trim())
                            {
                                document.params = merge_parsed_parameters(parsed, &document.params);
                                if document.params_bulk_edit {
                                    document.params_bulk_text =
                                        super::fields::format_bulk_edit(&document.params);
                                }
                                if let Ok(path_params) = parse_url_path_parameters(&base) {
                                    document.path_params =
                                        merge_path_parameters(path_params, &document.path_params);
                                }
                                document.url = base;
                            }
                        },
                    );
                });
            if document.url_required {
                let error = Color32::from_rgb(255, 143, 143);
                let frame = request_frame.response.rect;
                let error_rect = egui::Rect::from_min_max(
                    egui::pos2(url_rect.left() - 12.0, frame.top()),
                    frame.right_bottom(),
                );
                ui.painter().rect_stroke(
                    error_rect,
                    egui::CornerRadius {
                        ne: 5,
                        se: 5,
                        ..Default::default()
                    },
                    egui::Stroke::new(1.5, error),
                    egui::StrokeKind::Inside,
                );
                let center = error_rect.right_center() - egui::vec2(14.0, 0.0);
                ui.painter()
                    .circle_stroke(center, 7.0, egui::Stroke::new(1.4, error));
                ui.painter().text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    "!",
                    egui::FontId::proportional(11.0),
                    error,
                );
                ui.interact(
                    egui::Rect::from_center_size(center, egui::vec2(18.0, 22.0)),
                    egui::Id::unique(("request-url-required", document.id)),
                    egui::Sense::hover(),
                )
                .on_hover_text("Enter a URL");
            } else if url_focused {
                ui.painter().rect_stroke(
                    request_frame.response.rect,
                    ui.visuals().widgets.inactive.corner_radius,
                    egui::Stroke::new(1.5, BLUE),
                    egui::StrokeKind::Inside,
                );
            }

            ui.add_space(spacing);

            let sending = document.is_sending();
            let can_cancel = document.can_cancel_request();
            let method_is_valid = is_http_method_token(&document.method);
            let send_enabled = if sending { can_cancel } else { method_is_valid };
            let download_enabled = !sending && method_is_valid;
            let label = if sending {
                if can_cancel { "Cancel" } else { "Canceling…" }
            } else if confirm_invalid {
                "Send invalid body"
            } else if confirm_large_file {
                "Send large file"
            } else {
                "Send"
            };
            let send_button = |ui: &mut egui::Ui| {
                render_send_button(
                    ui,
                    send_width.min(row_width),
                    row_height,
                    label,
                    send_enabled,
                    download_enabled,
                )
            };
            let (send_clicked, download_clicked) = if stacked {
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    send_button,
                )
                .inner
            } else {
                send_button(ui)
            };
            if download_clicked {
                document.send_and_download();
            } else if send_clicked {
                if sending {
                    document.cancel_request();
                } else {
                    document.send();
                }
            }
        },
    );
    if open_custom_method_dialog {
        let current_method = state.active_document_mut().method.clone();
        state.custom_method_dialog_value = custom_method_dialog_initial_value(
            state.last_custom_method.as_deref(),
            &current_method,
        );
        state.custom_method_dialog_open = true;
        state.custom_method_dialog_focus = true;
    }
    url_rect
}

fn url_highlight_job(source: &str, font: egui::FontId, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let normal = egui::TextFormat::simple(font.clone(), color);
    let variable = egui::TextFormat {
        font_id: font,
        color: Color32::from_rgb(132, 187, 239),
        background: Color32::from_rgb(37, 49, 62),
        ..Default::default()
    };
    let mut rest = source;
    while let Some(start) = rest.find("{{") {
        let Some(end) = rest[start + 2..].find("}}") else {
            break;
        };
        let end = start + 2 + end + 2;
        job.append(&rest[..start], 0.0, normal.clone());
        job.append(&rest[start..end], 0.0, variable.clone());
        rest = &rest[end..];
    }
    job.append(rest, 0.0, normal);
    job
}

fn render_custom_method_dialog(ctx: &egui::Context, state: &mut WorkbenchState) {
    if !state.custom_method_dialog_open {
        return;
    }

    let mut apply = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("custom-http-method-dialog"))
        .frame(dialog_frame())
        .show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 64.0).clamp(220.0, 420.0));
            ui.heading("Custom HTTP method");
            ui.add_space(12.0);
            ui.label("Enter an HTTP method.");
            let validation_id = ui.make_persistent_id("custom-http-method-invalid-input");
            let previous_value = state.custom_method_dialog_value.clone();
            let input = text_edit(
                ui,
                egui::TextEdit::singleline(&mut state.custom_method_dialog_value)
                    .desired_width(f32::INFINITY)
                    .id(ui.make_persistent_id("custom-http-method-dialog-input")),
                true,
            );
            if input.changed() {
                let invalid = !is_valid_http_method_input(&state.custom_method_dialog_value);
                if invalid {
                    state.custom_method_dialog_value = previous_value;
                }
                ui.ctx()
                    .data_mut(|data| data.insert_temp(validation_id, invalid));
            }
            let should_focus = state.custom_method_dialog_focus;
            if should_focus {
                input.request_focus();
                state.custom_method_dialog_focus = false;
                ui.ctx()
                    .data_mut(|data| data.remove_temp::<bool>(validation_id));
            }
            let submit_on_enter = input.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && is_http_method_token(&state.custom_method_dialog_value);
            input.on_hover_text(
                "Allowed: A–Z, a–z, 0–9 and !#$%&'*+-.^_`|~. No spaces or other characters.",
            );
            let invalid = ui
                .ctx()
                .data(|data| data.get_temp::<bool>(validation_id).unwrap_or(false));
            ui.label(
                RichText::new("Use A–Z, a–z, 0–9 or !#$%&'*+-.^_`|~. Spaces are not allowed.")
                    .small()
                    .color(if invalid {
                        Color32::LIGHT_RED
                    } else {
                        ui.visuals().weak_text_color()
                    }),
            );
            if submit_on_enter {
                apply = true;
            }
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        is_http_method_token(&state.custom_method_dialog_value),
                        egui::Button::new("Apply"),
                    )
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });

    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        cancel = true;
    }
    if apply {
        let method = state.custom_method_dialog_value.clone();
        if is_http_method_token(&method) {
            state.active_document_mut().method = method.clone();
            state.last_custom_method = Some(method);
            state.custom_method_dialog_open = false;
        }
    } else if cancel {
        state.custom_method_dialog_open = false;
    }
}

fn is_standard_http_method(method: &str) -> bool {
    matches!(
        method.to_ascii_uppercase().as_str(),
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS" | "TRACE"
    )
}

fn custom_method_dialog_initial_value(
    last_custom_method: Option<&str>,
    current_method: &str,
) -> String {
    last_custom_method
        .map(str::to_owned)
        .or_else(|| (!is_standard_http_method(current_method)).then(|| current_method.to_owned()))
        .unwrap_or_default()
}

fn is_http_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

fn is_http_method_token(method: &str) -> bool {
    !method.is_empty() && method.bytes().all(is_http_token_byte)
}

fn is_valid_http_method_input(method: &str) -> bool {
    method.is_empty() || method.bytes().all(is_http_token_byte)
}

#[cfg(test)]
mod method_tests {
    use super::{
        custom_method_dialog_initial_value, is_http_method_token, is_standard_http_method,
        is_valid_http_method_input,
    };

    #[test]
    fn accepts_http_token_characters_and_rejects_invalid_method_names() {
        assert!(is_http_method_token("X-Trace_2!#$%&'*+-.^`|~"));
        assert!(!is_http_method_token(""));
        assert!(!is_http_method_token("WITH SPACE"));
        assert!(!is_http_method_token("bad/name"));
        assert!(!is_http_method_token("метод"));
        assert!(is_valid_http_method_input(""));
        assert!(!is_valid_http_method_input("with space"));
    }

    #[test]
    fn recognizes_standard_methods_case_insensitively() {
        assert!(is_standard_http_method("get"));
        assert!(!is_standard_http_method("X-GET"));
    }

    #[test]
    fn custom_method_dialog_prefills_last_applied_method() {
        assert_eq!(
            custom_method_dialog_initial_value(Some("PROPFIND"), "GET"),
            "PROPFIND"
        );
        assert_eq!(
            custom_method_dialog_initial_value(None, "X-CUSTOM"),
            "X-CUSTOM"
        );
        assert_eq!(custom_method_dialog_initial_value(None, "GET"), "");
    }
}

fn render_send_button(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    label: &str,
    send_enabled: bool,
    download_enabled: bool,
) -> (bool, bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let split_width = 30.0_f32.min(width * 0.35);
    let main_rect = egui::Rect::from_min_max(
        rect.min,
        egui::pos2(rect.right() - split_width, rect.bottom()),
    );
    let menu_rect = egui::Rect::from_min_max(main_rect.right_top(), rect.max);
    let id = ui.make_persistent_id("request-send-button");
    let main_sense = if send_enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let menu_sense = if download_enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let mut main_response = ui.interact(main_rect, id.with("send"), main_sense);
    if send_enabled {
        main_response = main_response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let main_response = main_response.on_hover_text("Send request");
    let mut menu_response = ui.interact(menu_rect, id.with("menu"), menu_sense);
    if download_enabled {
        menu_response = menu_response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let menu_response = menu_response.on_hover_text("More send options");
    let mut download_clicked = false;
    egui::Popup::menu(&menu_response).show(|ui| {
        ui.set_min_width(176.0);
        if menu_item(ui, "Send and Download", download_enabled).clicked() {
            download_clicked = true;
            ui.close();
        }
    });

    let hovered = main_response.hovered() || menu_response.hovered();
    let fill = |response: &egui::Response, enabled: bool| {
        if !enabled {
            Color32::from_rgb(53, 92, 148)
        } else if response.is_pointer_button_down_on() {
            Color32::from_rgb(29, 88, 173)
        } else if response.hovered() {
            Color32::from_rgb(62, 136, 246)
        } else {
            BLUE
        }
    };
    ui.painter().rect_filled(
        main_rect,
        egui::CornerRadius {
            nw: 5,
            sw: 5,
            ..Default::default()
        },
        fill(&main_response, send_enabled),
    );
    ui.painter().rect_filled(
        menu_rect,
        egui::CornerRadius {
            ne: 5,
            se: 5,
            ..Default::default()
        },
        fill(&menu_response, download_enabled),
    );
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(5),
        egui::Stroke::new(
            1.0,
            Color32::from_white_alpha(if hovered { 90 } else { 32 }),
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().line_segment(
        [
            menu_rect.left_top() + Vec2::new(0.0, 9.0),
            menu_rect.left_bottom() - Vec2::new(0.0, 9.0),
        ],
        egui::Stroke::new(1.0, Color32::from_white_alpha(92)),
    );
    let text_color = if send_enabled {
        Color32::WHITE
    } else {
        Color32::from_white_alpha(175)
    };
    ui.painter().text(
        main_rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(14.0),
        text_color,
    );
    let center = menu_rect.center();
    let arrow_color = if download_enabled {
        Color32::WHITE
    } else {
        Color32::from_white_alpha(175)
    };
    ui.painter().line_segment(
        [center + Vec2::new(-3.0, -1.0), center + Vec2::new(0.0, 2.0)],
        egui::Stroke::new(1.5, arrow_color),
    );
    ui.painter().line_segment(
        [center + Vec2::new(0.0, 2.0), center + Vec2::new(3.0, -1.0)],
        egui::Stroke::new(1.5, arrow_color),
    );
    super::super::theme::focus_outline(ui, &main_response, main_rect, 4);
    super::super::theme::focus_outline(ui, &menu_response, menu_rect, 4);

    (main_response.clicked(), download_clicked)
}

#[cfg(test)]
mod tests {
    use super::{
        render, render_request_line, render_send_button, request_header_regions, url_highlight_job,
    };
    use crate::ui::state::WorkbenchState;
    use eframe::egui::{self, Pos2, Rect, Vec2};
    use pocketfox_core::Application;

    #[test]
    fn method_menu_selects_with_arrow_keys_and_enter() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let mut origin = Pos2::ZERO;
        let mut frame = |events| {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        origin = ui.cursor().min;
                        render_request_line(ui, &mut state);
                    },
                )
                .drop_without_applying_deltas();
            origin
        };
        let pos = frame(vec![]) + Vec2::new(40.0, 21.0);
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let key = |key| {
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        frame(key(egui::Key::ArrowDown));
        frame(key(egui::Key::Enter));
        assert_eq!(state.active_document_mut().method, "POST");
    }

    #[test]
    fn narrow_request_line_keeps_send_below_url_within_window() {
        for width in [200.0, 240.0, 280.0, 320.0, 480.0, 800.0] {
            for confirm in [false, true] {
                let context = egui::Context::default();
                let mut state = WorkbenchState::new(Application::new().unwrap());
                state
                    .active_document_mut()
                    .invalid_json_confirmation_pending = confirm;
                let mut url = Rect::NOTHING;
                let mut bottom = 0.0;
                context
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                Pos2::ZERO,
                                Vec2::new(width, 600.0),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            url = render_request_line(ui, &mut state);
                            bottom = ui.cursor().top();
                        },
                    )
                    .drop_without_applying_deltas();
                assert!(
                    url.right() <= width,
                    "URL outside window at {width}: {url:?}"
                );
                if width <= 320.0 {
                    assert!(bottom - url.bottom() >= 44.0, "Send row missing at {width}");
                } else {
                    assert!(
                        bottom - url.bottom() < 30.0,
                        "Unexpected second row at {width}"
                    );
                }
            }
        }
    }

    #[test]
    fn send_and_menu_have_separate_click_targets() {
        for (x, expected_send) in [(30.0, true), (85.0, false)] {
            let context = egui::Context::default();
            let mut origin = Pos2::ZERO;
            let mut sent = false;
            let mut frame = |events| {
                context
                    .run_ui(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            origin = ui.cursor().min;
                            sent |= render_send_button(ui, 100.0, 36.0, "Send", true, true).0;
                        },
                    )
                    .drop_without_applying_deltas();
                origin
            };
            let pos = frame(vec![]) + Vec2::new(x, 18.0);
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert_eq!(sent, expected_send);
        }
    }

    #[test]
    fn send_and_menu_highlight_only_the_hovered_part() {
        let context = egui::Context::default();
        let mut origin = Pos2::ZERO;
        let mut frame = |events, enabled| {
            let output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    origin = ui.cursor().min;
                    render_send_button(ui, 100.0, 36.0, "Send", enabled, enabled);
                },
            );
            let cursor = output.platform_output.cursor_icon;
            let fills: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) => Some((rect.rect, rect.fill)),
                    _ => None,
                })
                .collect();
            output.drop_without_applying_deltas();
            (origin, cursor, fills)
        };
        let (origin, _, _) = frame(vec![], true);
        let hover = egui::Color32::from_rgb(62, 136, 246);
        for x in [30.0, 85.0] {
            let pos = origin + egui::vec2(x, 18.0);
            frame(vec![egui::Event::PointerMoved(pos)], true);
            let (_, cursor, fills) = frame(vec![], true);
            assert_eq!(cursor, egui::CursorIcon::PointingHand);
            let highlighted: Vec<_> = fills
                .iter()
                .filter(|(_, fill)| *fill == hover)
                .map(|(rect, _)| *rect)
                .collect();
            assert_eq!(highlighted.len(), 1);
            assert!(highlighted[0].contains(pos));
            assert!(!highlighted[0].contains(origin + egui::vec2(115.0 - x, 18.0)));
        }
        let pos = origin + egui::vec2(30.0, 18.0);
        frame(vec![egui::Event::PointerMoved(pos)], false);
        let (_, cursor, fills) = frame(vec![], false);
        assert_ne!(cursor, egui::CursorIcon::PointingHand);
        assert!(!fills.iter().any(|(_, fill)| *fill == hover));
    }

    #[test]
    fn send_and_menu_can_be_activated_with_keyboard() {
        let context = egui::Context::default();
        let mut button_id = egui::Id::NULL;
        let mut sent = false;
        let mut frame = |events, focus: Option<&str>| {
            let output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    button_id = ui.make_persistent_id("request-send-button");
                    sent |= render_send_button(ui, 100.0, 36.0, "Send", true, true).0;
                    if let Some(part) = focus {
                        ui.memory_mut(|memory| memory.request_focus(button_id.with(part)));
                    }
                },
            );
            output.drop_without_applying_deltas();
            sent
        };
        let enter = || {
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        frame(vec![], Some("send"));
        assert!(frame(enter(), None));
        frame(vec![], Some("menu"));
        frame(enter(), None);
        assert!(egui::Popup::is_any_open(&context));
    }

    #[test]
    fn tab_moves_between_send_and_menu() {
        let context = egui::Context::default();
        let mut button_id = egui::Id::NULL;
        let mut frame = |events| {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        button_id = ui.make_persistent_id("request-send-button");
                        render_send_button(ui, 100.0, 36.0, "Send", true, true);
                    },
                )
                .drop_without_applying_deltas();
            button_id
        };
        frame(vec![]);
        let tab = || {
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        let id = frame(tab());
        frame(vec![]);
        assert_eq!(
            context.memory(|memory| memory.focused()),
            Some(id.with("send"))
        );
        frame(tab());
        frame(vec![]);
        assert_eq!(
            context.memory(|memory| memory.focused()),
            Some(id.with("menu"))
        );
    }

    #[test]
    fn url_highlighting_preserves_text_and_marks_complete_variables() {
        let source = "{{host}}/путь/{{id}}/{{unfinished";
        let job = url_highlight_job(
            source,
            egui::FontId::proportional(14.0),
            egui::Color32::WHITE,
        );
        assert_eq!(job.text, source);
        let highlighted: Vec<_> = job
            .sections
            .iter()
            .filter(|section| section.format.background != egui::Color32::TRANSPARENT)
            .map(|section| &job.text[section.byte_range.start.0..section.byte_range.end.0])
            .collect();
        assert_eq!(highlighted, ["{{host}}", "{{id}}"]);
    }

    #[test]
    fn request_header_keeps_actions_separate_from_long_titles() {
        for width in [320.0, 800.0, 1600.0] {
            let header = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(width, 36.0));
            let (title, actions) = request_header_regions(header, 100.0);
            assert_eq!(title.left(), header.left());
            assert_eq!(title.right(), actions.left());
            assert_eq!(actions.right(), header.right());
            assert_eq!(actions.width(), 100.0);
            assert_eq!(title.height(), actions.height());
        }
    }

    #[test]
    fn send_shortcut_is_blocked_by_custom_method_dialog() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.active_document_mut().url_input = "http://{{missing}}/".into();
        state.active_document_mut().url = "http://{{missing}}/".into();
        state.custom_method_dialog_open = true;
        let shortcut = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
            events: vec![
                egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: Some(egui::Key::Enter),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
            ],
            ..Default::default()
        };
        let output = context.run_ui(shortcut(), |ui| {
            render(ui, &mut state);
        });
        output.drop_without_applying_deltas();
        assert!(state.active_document_mut().result.is_none());
        assert!(!state.is_sending());

        state.custom_method_dialog_open = false;
        for _ in 0..2 {
            context
                .run_ui(egui::RawInput::default(), |ui| {
                    render(ui, &mut state);
                })
                .drop_without_applying_deltas();
        }
        let output = context.run_ui(shortcut(), |ui| {
            render(ui, &mut state);
        });
        output.drop_without_applying_deltas();
        assert!(state.active_document_mut().result.is_some() || state.is_sending());
    }

    #[test]
    fn request_title_can_be_edited_and_committed_with_the_keyboard() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let pointer = Pos2::new(100.0, 14.0);
        let mut time = 0.0;
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            time += 0.05;
            let output = context.run_ui(input, |ui| {
                render(ui, &mut state);
            });
            output.drop_without_applying_deltas();
        };

        frame(vec![egui::Event::PointerMoved(pointer)]);
        frame(vec![egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![egui::Event::Text("Renamed".to_owned())]);
        frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);

        assert_eq!(state.active_document_mut().title, "Renamed");
    }

    #[test]
    fn request_title_edit_can_be_cancelled_with_escape() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let pointer = Pos2::new(100.0, 14.0);
        let mut time = 0.0;
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            time += 0.05;
            let output = context.run_ui(input, |ui| {
                render(ui, &mut state);
            });
            output.drop_without_applying_deltas();
        };

        frame(vec![egui::Event::PointerMoved(pointer)]);
        frame(vec![egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        frame(vec![egui::Event::Text(
            "A much longer request title".to_owned(),
        )]);
        frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);

        assert_eq!(state.active_document_mut().title, "New Request");
    }

    #[test]
    fn overflowing_title_keeps_request_line_geometry_when_editing_and_committing() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let mut time = 0.0;
        let mut frame = |events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            time += 0.05;
            let mut line = Rect::NOTHING;
            let output = context.run_ui(input, |ui| {
                line = render(ui, &mut state);
            });
            output.drop_without_applying_deltas();
            line
        };

        let initial = frame(vec![]);
        let pointer = Pos2::new(100.0, 14.0);
        frame(vec![egui::Event::PointerMoved(pointer)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: pointer,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        let editing = frame(vec![egui::Event::Text(
            "Очень длинное имя запроса ".repeat(30),
        )]);
        let committed = frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let settled = frame(vec![]);

        for line in [editing, committed, settled] {
            assert_eq!(line.top(), initial.top());
            assert_eq!(line.height(), initial.height());
            assert_eq!(line.width(), initial.width());
        }
    }

    #[test]
    fn request_url_gets_primary_row_width_at_fullscreen_size() {
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0))),
            ..Default::default()
        };
        let mut url_rect = Rect::NOTHING;

        let output = context.run_ui(input, |ui| {
            url_rect = render(ui, &mut state);
        });
        output.drop_without_applying_deltas();

        assert!(
            url_rect.width() > 900.0,
            "URL width was {}",
            url_rect.width()
        );
        assert_eq!(url_rect.height(), 42.0);
    }
}

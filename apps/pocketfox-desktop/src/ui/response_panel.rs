use eframe::egui::{self, Color32, RichText};

mod body_view;
mod examples;
mod find_highlight;
mod json_tree;
pub(super) mod media_preview;
mod script_results;
mod search;
pub(super) mod syntax;
mod text_view;

use super::{
    history_panel, response_cookies,
    state::{RequestDocument, ResponseBodyView, ResponseTab, WorkbenchState},
    theme::MUTED,
};
use body_view::{
    RESPONSE_PREVIEW_BYTES, json_format_error_decoded, response_body_preview_decoded,
    response_body_text_decoded,
};
use pocketfox_core::HttpHeader;
use script_results::{render as render_script_results, script_test_counts};

pub(in crate::ui) fn render_request_body_editor(
    ui: &mut egui::Ui,
    text: &mut String,
    view: ResponseBodyView,
    hint: &str,
) -> egui::Response {
    syntax::render_editable(ui, text, view, hint)
}

pub(super) fn render(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    let mut save_feedback = None;
    render_active(ui, state.active_document_mut(), &mut save_feedback);
    if let Some(feedback) = save_feedback {
        state.save_notice = Some(feedback);
    }
}

fn render_header_line(ui: &mut egui::Ui, name: &str, value: &[u8]) {
    let name_width = 220.0_f32.min(ui.available_width() * 0.32);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(name_width, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(name_width);
                ui.add(
                    egui::Label::new(RichText::new(name).color(Color32::from_rgb(121, 175, 230)))
                        .wrap(),
                );
            },
        );
        ui.add(egui::Label::new(String::from_utf8_lossy(value)).wrap());
    });
}

fn render_active(
    ui: &mut egui::Ui,
    state: &mut RequestDocument,
    save_feedback: &mut Option<String>,
) {
    if state.response_tab == ResponseTab::History {
        state.response_tab = ResponseTab::Body;
    }
    if state.download_response_ready {
        state.download_response_ready = false;
        if let Some(Ok(response)) = state.result.as_ref() {
            match super::response_save::save_response(&response.body, &response.headers) {
                Ok(Some(path)) => {
                    *save_feedback = Some(format!("Response saved to {}", path.display()));
                }
                Ok(None) => {}
                Err(error) => *save_feedback = Some(error),
            }
        }
    }

    let cookie_count = state
        .result
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map(|response| response_cookie_headers(&response.headers).len())
        .unwrap_or_default();
    let cookie_tab_label = if cookie_count > 0 {
        format!("Cookies ({cookie_count})")
    } else {
        "Cookies".to_owned()
    };
    let script_results_available =
        state.script_result.is_some() || state.script_execution.is_some();
    let (passed_tests, total_tests) = script_test_counts(state);
    let test_tab_label = if total_tests > 0 {
        format!("Tests ({passed_tests}/{total_tests})")
    } else {
        "Tests".to_owned()
    };
    let summary = |ui: &mut egui::Ui, state: &mut RequestDocument, reversed: bool| {
        if let Some(Ok(response)) = &state.result {
            for index in if reversed { [2, 1, 0] } else { [0, 1, 2] } {
                match index {
                    0 => {
                        let color = status_color(response.status);
                        egui::Frame::new()
                            .fill(color.gamma_multiply(0.15))
                            .corner_radius(3)
                            .inner_margin(egui::Margin::symmetric(5, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        response.status,
                                        response
                                            .reason
                                            .as_deref()
                                            .unwrap_or_else(|| status_text(response.status))
                                    ))
                                    .strong()
                                    .color(color),
                                )
                                .on_hover_text(&response.version);
                            });
                    }
                    1 => {
                        ui.label(
                            RichText::new(format!(
                                "{:.0} ms",
                                response.elapsed.as_secs_f64() * 1000.0
                            ))
                            .small()
                            .color(MUTED),
                        )
                        .on_hover_text(format!(
                            "Response headers: {:.1} ms\nBody download: {:.1} ms",
                            response.timing.response_headers.as_secs_f64() * 1000.0,
                            response.timing.body_download.as_secs_f64() * 1000.0,
                        ));
                    }
                    _ => {
                        ui.label(
                            RichText::new(format_bytes(
                                usize::try_from(response.body.len()).unwrap_or(usize::MAX),
                            ))
                            .small()
                            .color(MUTED),
                        );
                    }
                }
            }
        } else {
            ui.label(RichText::new("Response").strong().size(14.0));
            if state.is_sending() {
                ui.label(RichText::new("Sending request…").small().color(MUTED));
            }
        }
    };
    let tabs = |ui: &mut egui::Ui, state: &mut RequestDocument| {
        let has_response = matches!(state.result.as_ref(), Some(Ok(_)));
        if has_response {
            tab_button(ui, "Body", state.response_tab == ResponseTab::Body, || {
                state.response_tab = ResponseTab::Body
            });
            tab_button(
                ui,
                &cookie_tab_label,
                state.response_tab == ResponseTab::Cookies,
                || state.response_tab = ResponseTab::Cookies,
            );
            tab_button(
                ui,
                "Headers",
                state.response_tab == ResponseTab::Headers,
                || {
                    state.response_tab = ResponseTab::Headers;
                },
            );
        }
        if has_response || script_results_available {
            tab_button(
                ui,
                &test_tab_label,
                state.response_tab == ResponseTab::Tests,
                || state.response_tab = ResponseTab::Tests,
            );
        }
        if state.saved_request_id.is_some() && ui.button("Examples").clicked() {
            state.response_example_dialog_open = true;
            state.response_example_error = None;
            state.response_example_preview = None;
            state.response_example_delete_pending = None;
            state.response_example_update_target = None;
            state.response_example_metadata_edit = false;
            state.response_example_secret_review = None;
            state.response_example_metadata_secret_review = None;
            state.response_example_manual = Default::default();
            state.response_example_manual.active = !matches!(state.result.as_ref(), Some(Ok(_)));
            state.response_example_environment_id = state
                .selected_environment
                .as_ref()
                .map(|environment| environment.id.clone());
            state.response_examples = match (
                state.collection_path.as_deref(),
                state.saved_request_id.as_deref(),
            ) {
                (Some(path), Some(request_id)) => {
                    match pocketfox_core::list_response_examples(path, request_id) {
                        Ok(examples) => examples,
                        Err(error) => {
                            state.response_example_error = Some(error);
                            Vec::new()
                        }
                    }
                }
                _ => Vec::new(),
            };
            state.response_example_name = format!(
                "{} {}",
                state.title,
                if matches!(state.result.as_ref(), Some(Ok(_))) {
                    "response"
                } else {
                    "example"
                }
            );
            state.response_example_description.clear();
            state.response_example_tags.clear();
            state.response_example_is_error = false;
            state.response_example_make_default = state.response_examples.is_empty();
            state.response_example_secret_reviewed = false;
        }
        history_button(ui, state);
    };
    let has_response = matches!(state.result.as_ref(), Some(Ok(_)));
    if ui.available_width() < 720.0 {
        if has_response {
            ui.horizontal_wrapped(|ui| tabs(ui, state));
            ui.horizontal_wrapped(|ui| summary(ui, state, false));
        } else {
            ui.horizontal_wrapped(|ui| summary(ui, state, false));
            ui.horizontal_wrapped(|ui| tabs(ui, state));
        }
    } else {
        ui.horizontal_wrapped(|ui| {
            if has_response {
                tabs(ui, state);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    summary(ui, state, true);
                });
            } else {
                summary(ui, state, false);
                tabs(ui, state);
            }
        });
    }
    if let Some(Ok(response)) = &state.result {
        for warning in &response.warnings {
            ui.colored_label(Color32::from_rgb(255, 185, 85), warning);
        }
    }
    history_panel::render_clear_confirmation(ui.ctx(), state);
    examples::render(ui.ctx(), state, save_feedback);
    if let Some(Ok(response)) = &state.result
        && response.redirect_chain.len() > 1
    {
        egui::CollapsingHeader::new(format!("Redirects ({})", response.redirect_chain.len() - 1))
            .default_open(false)
            .show(ui, |ui| {
                ui.label(RichText::new("Final URL").small().color(MUTED));
                ui.label(RichText::new(&response.final_url).monospace());
                ui.add_space(4.0);
                for (index, url) in response.redirect_chain.iter().enumerate() {
                    ui.label(RichText::new(format!("{}. {url}", index + 1)).monospace());
                }
            });
    }
    if let Some(warning) = &state.last_request_warning {
        ui.colored_label(
            Color32::from_rgb(242, 174, 82),
            format!("Request warning: {warning}"),
        );
    }
    ui.add_space(6.0);
    if state.response_tab == ResponseTab::Tests {
        if !script_results_available {
            ui.label(RichText::new("No tests were run for this response.").color(MUTED));
            return;
        }
        if let Some((stage, line)) = render_script_results(ui, state) {
            state.request_tab = super::state::RequestTab::Scripts;
            state.script_stage = match stage {
                pocketfox_core::ScriptStage::PreRequest => super::state::ScriptStage::PreRequest,
                pocketfox_core::ScriptStage::PostResponse => {
                    super::state::ScriptStage::PostResponse
                }
            };
            state.pending_script_line = Some(line);
        }
        return;
    }
    if matches!(state.response_tab, ResponseTab::Body | ResponseTab::Headers)
        && matches!(state.result.as_ref(), Some(Ok(_)))
    {
        if ui.input(|input| is_find_shortcut(input.modifiers, egui::Key::F)) {
            state.response_find_open = true;
            state.response_find_focus = true;
        }
        if state.response_find_open {
            search::render(ui, state);
        }
    }
    match &state.result {
        None if !state.is_sending() => empty_response(ui),
        None => {
            ui.spinner();
        }
        Some(Err(error)) if error == "request canceled" => {
            ui.colored_label(Color32::from_rgb(242, 174, 82), "Request canceled");
        }
        Some(Err(error)) => {
            ui.colored_label(Color32::from_rgb(242, 122, 122), "Request failed");
            ui.label(error);
            let mut focus_variable = None;
            if !state.variable_diagnostics.is_empty() {
                ui.separator();
                ui.strong("Variable resolution");
                for diagnostic in &state.variable_diagnostics {
                    if let Some(entity_path) = &diagnostic.entity_path {
                        ui.label(RichText::new(entity_path).monospace().small().color(MUTED));
                    }
                    ui.label(
                        RichText::new(&diagnostic.field_path)
                            .monospace()
                            .color(MUTED),
                    );
                    ui.label(diagnostic.error.to_string());
                    for name in variable_navigation_names(&diagnostic.error) {
                        if ui.button(format!("Open {name} in Variables")).clicked() {
                            focus_variable = Some(name);
                        }
                    }
                }
            }
            if let Some(name) = focus_variable {
                state.focus_variable_definition(name);
            }
        }
        Some(Ok(response)) => match state.response_tab {
            ResponseTab::Headers => {
                egui::ScrollArea::vertical()
                    .id_salt(("response-headers", state.id))
                    .show(ui, |ui| {
                        ui.label(RichText::new("Request headers").strong());
                        if response.request_headers.is_empty() {
                            ui.label(
                                RichText::new("No request headers recorded.")
                                    .small()
                                    .color(MUTED),
                            );
                        }
                        for header in &response.request_headers {
                            render_header_line(ui, &header.name, &header.value);
                        }
                        ui.add_space(10.0);
                        ui.label(RichText::new("Response headers").strong());
                        for header in &response.headers {
                            render_header_line(ui, &header.name, &header.value);
                        }
                    });
            }
            ResponseTab::Cookies => {
                response_cookies::render(ui, response, &mut state.cookie_values_visible);
            }
            ResponseTab::Body => {
                let body_detection = response.body.read_prefix(512).unwrap_or_default();
                if state.last_sent_body_mode == Some(pocketfox_core::RequestBodyMode::Graphql) {
                    render_graphql_response_errors(ui, &body_detection);
                }
                let body_view = effective_response_body_view(
                    state.response_body_view,
                    &response.headers,
                    &body_detection,
                );
                let decode_limit = if body_view == ResponseBodyView::Tree {
                    json_tree::MAX_TREE_BODY_BYTES
                } else {
                    RESPONSE_PREVIEW_BYTES
                };
                let decode_bytes = response.body.read_prefix(decode_limit).unwrap_or_default();
                let charset_override = (state.response_charset_override != "auto")
                    .then(|| state.response_charset_override.clone());
                let decoded = pocketfox_core::decode_response_text(
                    &decode_bytes,
                    &response.headers,
                    charset_override.as_deref(),
                );
                let fallback_text = String::from_utf8_lossy(&decode_bytes).into_owned();
                let decoded_text = decoded
                    .as_ref()
                    .map(|text| text.text.as_str())
                    .unwrap_or(&fallback_text);
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt(("response-body-view", state.id))
                        .selected_text(if state.response_body_view == ResponseBodyView::Auto {
                            format!("Auto · {}", response_body_view_label(body_view))
                        } else {
                            response_body_view_label(state.response_body_view).to_owned()
                        })
                        .show_ui(ui, |ui| {
                            for view in [
                                ResponseBodyView::Auto,
                                ResponseBodyView::Pretty,
                                ResponseBodyView::Compact,
                                ResponseBodyView::Tree,
                                ResponseBodyView::XmlPretty,
                                ResponseBodyView::XmlCompact,
                                ResponseBodyView::HtmlPretty,
                                ResponseBodyView::Text,
                                ResponseBodyView::HtmlSource,
                                ResponseBodyView::Raw,
                                ResponseBodyView::Bytes,
                                ResponseBodyView::Image,
                            ] {
                                if ui.selectable_value(
                                    &mut state.response_body_view,
                                    view,
                                    response_body_view_label(view),
                                ).changed() {
                                    state.response_find_open = false;
                                }
                            }
                        });
                    if response_view_has_text(body_view) {
                    let charset_label = decoded.as_ref().map_or_else(
                        |_| "Unsupported charset".to_owned(),
                        |value| {
                            format!("{} · {}", value.charset, value.source.label())
                        },
                    );
                    egui::ComboBox::from_id_salt(("response-charset", state.id))
                        .selected_text(if state.response_charset_override == "auto" {
                            decoded.as_ref().map_or_else(|_| "Encoding".to_owned(), |value| value.charset.clone())
                        } else {
                            state.response_charset_override.clone()
                        })
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .show_ui(ui, |ui| {
                            for (value, label) in [
                                ("auto", "Auto (BOM / Content-Type)"),
                                ("utf-8", "UTF-8"),
                                ("windows-1252", "Windows-1252"),
                                ("iso-8859-1", "ISO-8859-1"),
                                ("shift_jis", "Shift_JIS"),
                                ("utf-16le", "UTF-16LE"),
                                ("utf-16be", "UTF-16BE"),
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut state.response_charset_override,
                                        value.to_owned(),
                                        label,
                                    )
                                    .changed()
                                {
                                    state.response_search_result = None;
                                    state.pending_response_search = None;
                                    state.response_query_result = None;
                                    state.pending_response_query = None;
                                }
                            }
                        }).response.on_hover_text(format!("Response encoding: {charset_label}"));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("⋯", |ui| {
                            for (label, open_after_save) in [("Save raw", false), ("Save & open", true)] {
                            if ui.button(label).clicked() {
                            ui.close();
                            match super::response_save::save_response(
                                &response.body,
                                &response.headers,
                            ) {
                                Ok(Some(path)) if open_after_save => {
                                    match super::response_save::open_response_file(&path) {
                                        Ok(()) => {
                                            *save_feedback = Some(format!(
                                                "Response saved and opened: {}",
                                                path.display()
                                            ));
                                        }
                                        Err(error) => {
                                            *save_feedback = Some(format!(
                                                "Response saved to {}, but could not open it: {error}",
                                                path.display()
                                            ));
                                        }
                                    }
                                }
                                Ok(Some(path)) => {
                                    *save_feedback =
                                        Some(format!("Response saved to {}", path.display()));
                                }
                                Ok(None) => {}
                                Err(error) => *save_feedback = Some(error),
                            }
                        }
                            }
                        });
                        if response_view_has_text(body_view) {
                            if response_tool_button(ui, false).on_hover_text("Copy the full selected representation").clicked() {
                                let full_body = response.body.read_all().unwrap_or_default();
                                let full_decode = pocketfox_core::decode_response_text(
                                    &full_body, &response.headers, charset_override.as_deref(),
                                );
                                let full_fallback = String::from_utf8_lossy(&full_body).into_owned();
                                let full_text = full_decode.as_ref().map(|text| text.text.as_str()).unwrap_or(&full_fallback);
                                ui.ctx().copy_text(response_body_text_decoded(&full_body, full_text, body_view));
                            }
                            if response_tool_button(ui, true).on_hover_text("Find in response (Ctrl/⌘+F)").clicked() {
                                state.response_find_open = !state.response_find_open;
                                state.response_find_focus = state.response_find_open;
                            }
                        }
                    });
                });
                if response_view_has_text(body_view)
                    && body_view != ResponseBodyView::Raw
                    && response.body.len() <= decode_limit as u64
                {
                    if let Some(error) = decoded.as_ref().err() {
                        ui.colored_label(
                                Color32::from_rgb(242, 122, 122),
                                format!("Could not decode response charset: {error}. Showing UTF-8 replacement text; Raw and Bytes remain available."),
                            );
                    } else if let Ok(decoded) = decoded.as_ref()
                        && decoded.had_errors
                    {
                        ui.colored_label(
                            Color32::from_rgb(242, 174, 82),
                            format!(
                                "Some bytes are invalid for {}; replacement characters are shown.",
                                decoded.charset
                            ),
                        );
                    }
                }
                if body_view == ResponseBodyView::Tree {
                    egui::ScrollArea::both()
                        .id_salt(("response-json-tree", state.id))
                        .show(ui, |ui| {
                            json_tree::render(
                                ui,
                                decoded_text,
                                usize::try_from(response.body.len()).unwrap_or(usize::MAX),
                                state.id,
                            );
                        });
                    return;
                }
                if body_view == ResponseBodyView::Image {
                    media_preview::render(ui, &response.body, &mut state.image_preview_cache);
                    return;
                }
                let mut preview =
                    response_body_preview_decoded(&decode_bytes, decoded_text, body_view);
                if let Some(error) =
                    json_format_error_decoded(decode_bytes.len(), decoded_text, body_view)
                {
                    ui.colored_label(
                        Color32::from_rgb(242, 122, 122),
                        format!("Invalid JSON: {error}. Raw response remains available."),
                    );
                }
                if body_view == ResponseBodyView::Text {
                    text_view::render(ui, &preview.text);
                    if preview.truncated {
                        ui.label(
                            RichText::new(format!(
                                "Showing first {} of {} response bytes",
                                preview.source_units,
                                response.body.len()
                            ))
                            .small()
                            .color(MUTED),
                        );
                    }
                    return;
                }
                if matches!(
                    body_view,
                    ResponseBodyView::XmlPretty | ResponseBodyView::XmlCompact
                ) {
                    if preview.formatting_skipped {
                        ui.label(
                            RichText::new(format!(
                                "Response exceeds {} KiB; XML formatting skipped. Showing raw prefix.",
                                RESPONSE_PREVIEW_BYTES / 1024
                            ))
                            .small()
                            .color(MUTED),
                        );
                    } else if let Err(error) = pocketfox_core::format_xml(
                        decoded_text,
                        if body_view == ResponseBodyView::XmlPretty {
                            pocketfox_core::XmlFormat::Pretty
                        } else {
                            pocketfox_core::XmlFormat::Compact
                        },
                    ) {
                        ui.colored_label(
                            Color32::from_rgb(242, 122, 122),
                            format!("Invalid XML: {error}. Raw response remains available."),
                        );
                    }
                }
                if body_view == ResponseBodyView::HtmlPretty && preview.formatting_skipped {
                    ui.label(
                        RichText::new(format!(
                            "Response exceeds {} KiB; HTML formatting skipped. Showing raw prefix.",
                            RESPONSE_PREVIEW_BYTES / 1024
                        ))
                        .small()
                        .color(MUTED),
                    );
                }
                if preview.truncated {
                    let message = match body_view {
                        ResponseBodyView::Auto => format!(
                            "Showing first {} of {} response bytes",
                            preview.source_units,
                            response.body.len()
                        ),
                        ResponseBodyView::Bytes => format!(
                            "Showing first {} of {} response bytes",
                            preview.source_units,
                            response.body.len()
                        ),
                        ResponseBodyView::Compact => format!(
                            "Showing first {} characters of the compact response",
                            preview.source_units
                        ),
                        ResponseBodyView::Tree => String::new(),
                        ResponseBodyView::Image => String::new(),
                        ResponseBodyView::Text => format!(
                            "Showing first {} of {} response bytes",
                            preview.source_units,
                            response.body.len()
                        ),
                        ResponseBodyView::HtmlSource => format!(
                            "Showing first {} of {} response bytes",
                            preview.source_units,
                            response.body.len()
                        ),
                        ResponseBodyView::HtmlPretty => format!(
                            "Showing first {} characters of the formatted HTML response",
                            preview.source_units
                        ),
                        ResponseBodyView::XmlPretty | ResponseBodyView::XmlCompact => format!(
                            "Showing first {} characters of the formatted XML response",
                            preview.source_units
                        ),
                        ResponseBodyView::Raw => format!(
                            "Showing first {} of {} response bytes",
                            preview.source_units,
                            response.body.len()
                        ),
                        ResponseBodyView::Pretty if preview.formatting_skipped => format!(
                            "Response exceeds {} KiB; JSON formatting skipped. Showing first {} bytes.",
                            RESPONSE_PREVIEW_BYTES / 1024,
                            preview.source_units
                        ),
                        ResponseBodyView::Pretty => format!(
                            "Showing first {} characters of the formatted response",
                            preview.source_units
                        ),
                    };
                    ui.label(RichText::new(message).small().color(MUTED));
                }
                egui::ScrollArea::both()
                    .id_salt(("response-body", state.id))
                    .show(ui, |ui| {
                        let find = (state.response_find_open
                            && state.response_query_mode
                                == super::response_search::QueryMode::Text
                            && state.response_search_target
                                == super::response_search::SearchTarget::Body)
                            .then(|| {
                                state
                                    .response_search_result
                                    .as_ref()
                                    .and_then(|result| result.as_ref().ok())
                            })
                            .flatten()
                            .map(|result| {
                                (
                                    pocketfox_core::ResponseSearchOptions {
                                        query: state.response_search_query.clone(),
                                        case_sensitive: state.response_search_case_sensitive,
                                        regular_expression: state.response_search_regex,
                                    },
                                    state.response_search_index,
                                    result.matches.len(),
                                )
                            });
                        syntax::render(ui, &mut preview.text, body_view, state.id, find.as_ref());
                    });
            }
            ResponseTab::Tests => unreachable!("test tab is rendered before response matching"),
            ResponseTab::History => {
                unreachable!("history tab is rendered before response matching")
            }
        },
    }
}

fn variable_navigation_names(error: &pocketfox_core::VariableResolutionError) -> Vec<String> {
    fn collect(error: &pocketfox_core::VariableResolutionError, names: &mut Vec<String>) {
        use pocketfox_core::VariableResolutionError;
        match error {
            VariableResolutionError::Unresolved(name) => names.push(name.clone()),
            VariableResolutionError::Cycle(chain) => names.extend(chain.iter().cloned()),
            VariableResolutionError::Multiple(errors) => {
                for error in errors {
                    collect(error, names);
                }
            }
            VariableResolutionError::Context {
                error,
                source_chain,
                ..
            } => {
                names.extend(source_chain.iter().map(|(name, _, _)| name.clone()));
                collect(error, names);
            }
        }
    }

    let mut names = Vec::new();
    collect(error, &mut names);
    names.sort();
    names.dedup();
    names
}

fn render_graphql_response_errors(ui: &mut egui::Ui, body: &[u8]) {
    match pocketfox_core::graphql_response_errors(body) {
        Ok(errors) if errors.is_empty() => {}
        Ok(errors) => {
            ui.label(
                RichText::new(format!("GraphQL errors ({})", errors.len()))
                    .strong()
                    .color(Color32::from_rgb(242, 122, 122)),
            );
            for error in errors {
                ui.colored_label(Color32::from_rgb(242, 122, 122), error.message);
                if let Some(path) = error.path {
                    ui.label(
                        RichText::new(format!(
                            "Path: {}",
                            path.iter()
                                .map(serde_json::Value::to_string)
                                .collect::<Vec<_>>()
                                .join(" → ")
                        ))
                        .small()
                        .color(MUTED),
                    );
                }
            }
            ui.separator();
        }
        Err(error) => {
            ui.colored_label(
                Color32::from_rgb(242, 174, 82),
                format!("Could not inspect GraphQL errors: {error}"),
            );
        }
    }
}

fn unique_response_example_copy_name(source_name: &str, existing_names: &[&str]) -> String {
    let base = format!("{} copy", source_name.trim());
    let name_exists = |name: &str| {
        existing_names
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name))
    };
    if !name_exists(&base) {
        return base;
    }
    let mut suffix = 2;
    loop {
        let candidate = format!("{base} {suffix}");
        if !name_exists(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

fn response_body_view_label(view: ResponseBodyView) -> &'static str {
    match view {
        ResponseBodyView::Auto => "Auto",
        ResponseBodyView::Pretty => "JSON Pretty",
        ResponseBodyView::Compact => "JSON Compact",
        ResponseBodyView::Tree => "JSON Tree",
        ResponseBodyView::XmlPretty => "XML Pretty",
        ResponseBodyView::XmlCompact => "XML Compact",
        ResponseBodyView::HtmlPretty => "HTML Pretty",
        ResponseBodyView::Text => "Text",
        ResponseBodyView::HtmlSource => "HTML Source",
        ResponseBodyView::Raw => "Raw",
        ResponseBodyView::Bytes => "Bytes",
        ResponseBodyView::Image => "Image preview",
    }
}

fn response_view_has_text(view: ResponseBodyView) -> bool {
    !matches!(view, ResponseBodyView::Bytes | ResponseBodyView::Image)
}

fn effective_response_body_view(
    preferred: ResponseBodyView,
    headers: &[HttpHeader],
    body: &[u8],
) -> ResponseBodyView {
    if preferred != ResponseBodyView::Auto {
        return preferred;
    }
    let content_type = headers
        .iter()
        .rev()
        .find(|header| header.name.eq_ignore_ascii_case("content-type"))
        .map(|header| String::from_utf8_lossy(&header.value).to_ascii_lowercase())
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned()
        });
    match content_type.as_deref() {
        Some("application/json" | "text/json") => ResponseBodyView::Pretty,
        Some(value) if value.ends_with("+json") => ResponseBodyView::Pretty,
        Some("text/html" | "application/xhtml+xml") => ResponseBodyView::HtmlPretty,
        Some(value) if value.starts_with("image/") => ResponseBodyView::Image,
        Some("application/xml" | "text/xml") => ResponseBodyView::XmlPretty,
        Some(value) if value.ends_with("+xml") => ResponseBodyView::XmlPretty,
        Some(value)
            if value.starts_with("audio/")
                || value.starts_with("video/")
                || matches!(
                    value,
                    "application/octet-stream"
                        | "application/pdf"
                        | "application/zip"
                        | "application/gzip"
                        | "application/x-tar"
                ) =>
        {
            ResponseBodyView::Bytes
        }
        Some(value) if value.starts_with("text/") => ResponseBodyView::Text,
        None if std::str::from_utf8(body).is_err() => ResponseBodyView::Bytes,
        _ => ResponseBodyView::Text,
    }
}

fn is_find_shortcut(modifiers: egui::Modifiers, key: egui::Key) -> bool {
    modifiers.command && key == egui::Key::F
}

fn response_cookie_headers(headers: &[HttpHeader]) -> Vec<String> {
    headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case("set-cookie"))
        .map(|header| String::from_utf8_lossy(&header.value).into_owned())
        .collect()
}

fn tab_button(ui: &mut egui::Ui, label: &str, selected: bool, clicked: impl FnOnce()) {
    let response = super::theme::section_tab(ui, label, selected, None);
    if response.clicked() {
        clicked();
    }
}

fn response_tool_button(ui: &mut egui::Ui, find: bool) -> egui::Response {
    let response = ui.add_sized([28.0, 24.0], egui::Button::new(""));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            if find { "Find" } else { "Copy" },
        )
    });
    let center = response.rect.center();
    let stroke = egui::Stroke::new(1.3, ui.style().interact(&response).fg_stroke.color);
    if find {
        super::theme::paint_search_icon(ui.painter(), center - egui::vec2(1.0, 1.0), stroke);
    } else {
        ui.painter().rect_stroke(
            egui::Rect::from_center_size(center - egui::vec2(2.0, 2.0), egui::vec2(9.0, 10.0)),
            1.0,
            stroke,
            egui::StrokeKind::Inside,
        );
        ui.painter().rect_stroke(
            egui::Rect::from_center_size(center + egui::vec2(2.0, 2.0), egui::vec2(9.0, 10.0)),
            1.0,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    response
}

fn history_button(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let response = if matches!(state.result.as_ref(), Some(Ok(_))) {
        ui.button("◷").on_hover_text("Request history")
    } else {
        ui.button("◷ History  ▾")
    };
    if response.clicked() && state.saved_request_id.is_some() {
        state.refresh_execution_history();
    }
    egui::Popup::from_toggle_button_response(&response).show(|ui| {
        let empty = state.execution_history.is_empty() && state.execution_history_error.is_none();
        let width: f32 = if empty { 232.0 } else { 480.0 };
        ui.set_width(width.min((ui.ctx().content_rect().width() - 32.0).max(120.0)));
        if empty {
            ui.vertical_centered(|ui| {
                ui.add_space(32.0);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(56.0, 56.0), egui::Sense::hover());
                let center = rect.center();
                let painter = ui.painter();
                painter.circle_filled(center, 28.0, Color32::from_rgb(47, 49, 51));
                let stroke = egui::Stroke::new(1.5, MUTED);
                painter.circle_stroke(center, 9.0, stroke);
                painter.line_segment([center, center + egui::vec2(0.0, -5.0)], stroke);
                painter.line_segment([center, center + egui::vec2(4.0, 3.0)], stroke);
                ui.add_space(8.0);
                ui.label(RichText::new("No request history").strong());
                ui.label(
                    RichText::new("Send the request and browse through its history.")
                        .small()
                        .color(MUTED),
                );
                ui.add_space(32.0);
            });
        } else {
            history_panel::render(ui, state);
        }
    });
}

fn empty_response(ui: &mut egui::Ui) {
    let available_height = ui.available_height();
    let show_illustration =
        available_height.is_finite() && available_height >= 180.0 && ui.available_width() >= 180.0;
    let content_height = if show_illustration { 140.0 } else { 40.0 };
    let top_space = if available_height.is_finite() {
        ((available_height - content_height) * 0.5).clamp(8.0, 120.0)
    } else {
        16.0
    };
    ui.vertical_centered(|ui| {
        ui.add_space(top_space);
        if show_illustration {
            response_placeholder_illustration(ui);
            ui.add_space(8.0);
        }
        ui.label(
            RichText::new("No response yet")
                .strong()
                .color(Color32::from_rgb(194, 197, 203)),
        );
        ui.label(
            RichText::new("Send a request to inspect its response")
                .small()
                .color(MUTED),
        );
    });
}

fn response_placeholder_illustration(ui: &mut egui::Ui) {
    let scale = 1.4;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(76.0, 62.0) * scale, egui::Sense::hover());
    let painter = ui.painter();
    let point = |x, y| rect.min + egui::vec2(x, y) * scale;
    let outline = egui::Stroke::new(1.7, Color32::from_rgb(91, 96, 104));
    let accent = egui::Stroke::new(1.7, Color32::from_rgb(72, 153, 200));
    painter.add(egui::Shape::line(
        vec![
            point(21.0, 39.0),
            point(21.0, 9.0),
            point(45.0, 9.0),
            point(55.0, 19.0),
            point(55.0, 39.0),
        ],
        outline,
    ));
    painter.add(egui::Shape::line(
        vec![point(45.0, 9.0), point(45.0, 19.0), point(55.0, 19.0)],
        outline,
    ));
    for y in [24.0, 30.0, 36.0] {
        painter.line_segment([point(28.0, y), point(46.0, y)], outline);
    }
    painter.add(egui::Shape::line(
        vec![
            point(8.0, 39.0),
            point(20.0, 39.0),
            point(25.0, 47.0),
            point(51.0, 47.0),
            point(56.0, 39.0),
            point(68.0, 39.0),
            point(64.0, 55.0),
            point(12.0, 55.0),
            point(8.0, 39.0),
        ],
        outline,
    ));
    painter.line_segment([point(3.0, 15.0), point(10.0, 15.0)], accent);
    painter.line_segment([point(6.5, 11.5), point(6.5, 18.5)], accent);
    painter.circle_stroke(point(68.0, 24.0), 2.5, accent);
}

fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}

fn status_color(status: u16) -> Color32 {
    match status / 100 {
        1 => Color32::from_rgb(121, 175, 230),
        2 => Color32::from_rgb(82, 190, 135),
        3 => Color32::from_rgb(235, 174, 77),
        4 | 5 => Color32::from_rgb(242, 122, 122),
        _ => MUTED,
    }
}

fn format_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ResponseBodyView, body_view::RESPONSE_PREVIEW_BYTES, body_view::format_hex_dump,
        body_view::json_format_error, body_view::response_body_preview,
        body_view::response_body_text, effective_response_body_view, is_find_shortcut,
        response_cookie_headers, script_results::test_counts, status_color,
        unique_response_example_copy_name, variable_navigation_names,
    };
    use eframe::egui;
    use pocketfox_core::{HttpHeader, ScriptTestResult, VariableResolutionError, VariableScope};

    #[test]
    fn response_summary_and_tabs_use_separate_rows_on_narrow_panels() {
        for (width, split) in [(480.0, true), (1000.0, false)] {
            let context = egui::Context::default();
            let mut state = super::super::state::WorkbenchState::new(
                pocketfox_core::Application::new().unwrap(),
            );
            state.active_document_mut().result = Some(Ok(pocketfox_core::HttpResponse {
                status: 200,
                reason: Some("OK".into()),
                version: "HTTP/1.1".into(),
                headers: Vec::new(),
                request_headers: Vec::new(),
                body: b"{}".to_vec().into(),
                elapsed: std::time::Duration::ZERO,
                timing: Default::default(),
                final_url: "https://example.test/".into(),
                redirect_chain: Vec::new(),
                warnings: Vec::new(),
            }));
            let output = context.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(width);
                super::render_active(ui, state.active_document_mut(), &mut None);
            });
            let text_y = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos.y),
                        _ => None,
                    })
                    .expect("visible label")
            };
            let summary_y = text_y("200 OK");
            let tabs_y = text_y("Headers");
            assert_eq!(summary_y > tabs_y + 10.0, split);
            assert!((tabs_y - text_y("Body")).abs() < 2.0);
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn empty_response_centers_its_content_when_space_allows() {
        let mut label_positions = Vec::new();
        for height in [100.0, 400.0] {
            let context = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, height),
                )),
                ..Default::default()
            };
            let output = context.run_ui(input, |ui| {
                ui.set_height(height - 16.0);
                super::empty_response(ui);
            });
            let position = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "No response yet" => {
                    Some(text.pos.y)
                }
                _ => None,
            });
            label_positions.push(position.expect("empty response label"));
            output.drop_without_applying_deltas();
        }
        assert!(label_positions[1] > label_positions[0] + 50.0);
    }

    #[test]
    fn empty_response_shows_history_without_unavailable_tabs() {
        let context = egui::Context::default();
        let mut state =
            super::super::state::WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            super::render_active(ui, state.active_document_mut(), &mut None);
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        output.drop_without_applying_deltas();
        assert!(labels.iter().any(|label| label.contains("History")));
        assert!(labels.iter().any(|label| label == "Response"));
        assert!(labels.iter().any(|label| label == "No response yet"));
        for label in ["Headers", "Cookies", "Body"] {
            assert!(!labels.iter().any(|text| text == label));
        }
    }

    #[test]
    fn history_popup_toggles_without_replacing_the_response_tab() {
        let context = egui::Context::default();
        let mut state =
            super::super::state::WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.active_document_mut().response_tab = super::ResponseTab::Headers;
        let mut frame = |events| {
            context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    super::history_button(ui, state.active_document_mut());
                },
            )
        };
        let output = frame(vec![]);
        let pointer = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().contains("History") => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("history button");
        output.drop_without_applying_deltas();
        let button = |pressed| egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(pointer)],
            vec![button(true)],
            vec![button(false)],
        ] {
            frame(events).drop_without_applying_deltas();
        }
        let has_empty = |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "No request history")
        })
        };
        let output = frame(vec![]);
        assert!(has_empty(&output));
        output.drop_without_applying_deltas();
        frame(vec![button(true)]).drop_without_applying_deltas();
        frame(vec![button(false)]).drop_without_applying_deltas();
        let output = frame(vec![]);
        assert!(!has_empty(&output));
        output.drop_without_applying_deltas();
        assert_eq!(
            state.active_document_mut().response_tab,
            super::ResponseTab::Headers
        );
    }

    #[test]
    fn binary_views_do_not_offer_text_controls() {
        assert!(!super::response_view_has_text(ResponseBodyView::Image));
        assert!(!super::response_view_has_text(ResponseBodyView::Bytes));
        assert!(super::response_view_has_text(ResponseBodyView::Pretty));
    }

    #[test]
    fn variable_error_navigation_targets_definition_chain_and_missing_name() {
        let error = VariableResolutionError::Context {
            error: Box::new(VariableResolutionError::Unresolved("token".into())),
            expression: "{{token}}".into(),
            source_chain: vec![(
                "base_url".into(),
                VariableScope::Environment,
                Some("Test".into()),
            )],
        };

        assert_eq!(variable_navigation_names(&error), ["base_url", "token"]);
    }

    #[test]
    fn copy_name_suggestion_is_unique_without_case_sensitive_collisions() {
        assert_eq!(
            unique_response_example_copy_name(" Staging ", &["Staging"]),
            "Staging copy"
        );
        assert_eq!(
            unique_response_example_copy_name("Staging", &["staging COPY", "Staging copy 2"]),
            "Staging copy 3"
        );
    }

    #[test]
    fn status_badge_colors_match_http_status_classes() {
        assert_eq!(status_color(100), egui::Color32::from_rgb(121, 175, 230));
        assert_eq!(status_color(200), egui::Color32::from_rgb(82, 190, 135));
        assert_eq!(status_color(302), egui::Color32::from_rgb(235, 174, 77));
        assert_eq!(status_color(404), egui::Color32::from_rgb(242, 122, 122));
        assert_eq!(status_color(503), egui::Color32::from_rgb(242, 122, 122));
        assert_eq!(status_color(600), super::super::theme::MUTED);
    }

    #[test]
    fn auto_response_view_uses_media_type_and_safe_binary_fallbacks() {
        let content_type =
            |value: &str| vec![HttpHeader::new("Content-Type", value.as_bytes().to_vec())];
        assert!(
            effective_response_body_view(
                ResponseBodyView::Auto,
                &content_type("application/problem+json; charset=utf-8"),
                b"{}"
            ) == ResponseBodyView::Pretty
        );
        assert!(
            effective_response_body_view(
                ResponseBodyView::Auto,
                &content_type("application/soap+xml"),
                b"<root/>"
            ) == ResponseBodyView::XmlPretty
        );
        assert!(
            effective_response_body_view(
                ResponseBodyView::Auto,
                &content_type("text/html"),
                b"<script>"
            ) == ResponseBodyView::HtmlPretty
        );
        assert!(
            effective_response_body_view(
                ResponseBodyView::Auto,
                &content_type("application/xhtml+xml"),
                b"<html/>"
            ) == ResponseBodyView::HtmlPretty
        );
        assert_eq!(
            effective_response_body_view(
                ResponseBodyView::Auto,
                &content_type("image/png"),
                b"png"
            ),
            ResponseBodyView::Image
        );
        assert!(
            effective_response_body_view(
                ResponseBodyView::Auto,
                &content_type("application/octet-stream"),
                &[0, 255]
            ) == ResponseBodyView::Bytes
        );
        for media_type in ["application/pdf", "audio/mpeg", "video/mp4"] {
            assert_eq!(
                effective_response_body_view(
                    ResponseBodyView::Auto,
                    &content_type(media_type),
                    &[0, 255]
                ),
                ResponseBodyView::Bytes,
                "unsupported inline media type {media_type} must remain in the safe byte view"
            );
        }
        assert!(
            effective_response_body_view(ResponseBodyView::Auto, &[], "plain text".as_bytes())
                == ResponseBodyView::Text
        );
        assert!(
            effective_response_body_view(
                ResponseBodyView::Raw,
                &content_type("application/json"),
                b"{}"
            ) == ResponseBodyView::Raw
        );
    }

    #[test]
    fn pretty_view_formats_json_without_changing_raw_view() {
        let body = br#"{"answer":42}"#;
        assert_eq!(
            response_body_text(body, ResponseBodyView::Pretty),
            "{\n  \"answer\": 42\n}"
        );
        assert_eq!(
            response_body_text(body, ResponseBodyView::Raw),
            r#"{"answer":42}"#
        );
    }

    #[test]
    fn compact_view_formats_valid_json_and_preserves_invalid_json() {
        assert_eq!(
            response_body_text(br#"{ "answer": 42 }"#, ResponseBodyView::Compact),
            r#"{"answer":42}"#
        );
        assert_eq!(
            response_body_text(b"not json", ResponseBodyView::Compact),
            "not json"
        );
    }

    #[test]
    fn json_formatter_reports_parse_location_and_preserves_large_integer_values() {
        let invalid = json_format_error(b"{\n  \"answer\": }", ResponseBodyView::Pretty)
            .expect("invalid JSON should have a diagnostic");
        assert!(invalid.starts_with("line 2, column "), "{invalid}");
        assert!(json_format_error(b"not json", ResponseBodyView::Raw).is_none());

        let body = br#"{"id":1234567890123456789012345678901234567890}"#;
        assert_eq!(
            response_body_text(body, ResponseBodyView::Pretty),
            "{\n  \"id\": 1234567890123456789012345678901234567890\n}"
        );
    }

    #[test]
    fn xml_views_format_valid_responses_and_keep_invalid_text_visible() {
        let body = b"<root><item>one</item></root>";
        assert_eq!(
            response_body_text(body, ResponseBodyView::XmlPretty),
            "<root>\n  <item>one</item>\n</root>"
        );
        assert_eq!(
            response_body_text(body, ResponseBodyView::XmlCompact),
            "<root><item>one</item></root>"
        );
        assert_eq!(
            response_body_text(b"<root>", ResponseBodyView::XmlPretty),
            "<root>"
        );
    }

    #[test]
    fn html_pretty_is_a_separate_inert_source_view() {
        let body = b"<html><body><script>if (a < b) { x(); }</script></body></html>";
        assert_eq!(
            response_body_text(body, ResponseBodyView::HtmlPretty),
            "<html>\n  <body>\n    <script>\n      if (a < b) { x(); }\n    </script>\n  </body>\n</html>"
        );
        assert_eq!(
            response_body_text(body, ResponseBodyView::HtmlSource),
            String::from_utf8_lossy(body)
        );
        assert_eq!(
            response_body_text(body, ResponseBodyView::Raw),
            String::from_utf8_lossy(body)
        );
    }

    #[test]
    fn html_pretty_preview_skips_large_responses() {
        let body = vec![b'x'; RESPONSE_PREVIEW_BYTES + 1];
        let preview = response_body_preview(&body, ResponseBodyView::HtmlPretty);
        assert!(preview.truncated);
        assert!(preview.formatting_skipped);
        assert_eq!(preview.source_units, RESPONSE_PREVIEW_BYTES);
    }

    #[test]
    fn xml_preview_skips_formatting_above_the_response_limit() {
        let body = vec![b'x'; RESPONSE_PREVIEW_BYTES + 1];
        let preview = response_body_preview(&body, ResponseBodyView::XmlPretty);
        assert!(preview.truncated);
        assert!(preview.formatting_skipped);
        assert_eq!(preview.source_units, RESPONSE_PREVIEW_BYTES);
        assert_eq!(
            response_body_text(&body, ResponseBodyView::XmlPretty),
            String::from_utf8_lossy(&body)
        );
    }

    #[test]
    fn pretty_view_keeps_invalid_json_readable() {
        let body = b"not json";
        assert_eq!(
            response_body_text(body, ResponseBodyView::Pretty),
            "not json"
        );
    }

    #[test]
    fn bytes_view_preserves_non_text_values_in_a_hex_dump() {
        assert_eq!(
            response_body_text(&[0x00, b'A', 0xff], ResponseBodyView::Bytes),
            "00000000  00 41 ff                                         |.A.|"
        );
    }

    #[test]
    fn bytes_preview_limits_source_bytes_not_expanded_hex_characters() {
        let body = vec![0xaa; RESPONSE_PREVIEW_BYTES + 2];
        let preview = response_body_preview(&body, ResponseBodyView::Bytes);
        assert!(preview.truncated);
        assert_eq!(preview.source_units, RESPONSE_PREVIEW_BYTES);
        assert_eq!(
            preview.text,
            format_hex_dump(&body[..RESPONSE_PREVIEW_BYTES])
        );
        assert!(!preview.text.contains("010000"));
    }

    #[test]
    fn raw_preview_decodes_only_the_bounded_prefix() {
        let body = vec![b'a'; RESPONSE_PREVIEW_BYTES + 7];
        let preview = response_body_preview(&body, ResponseBodyView::Raw);

        assert!(preview.truncated);
        assert_eq!(preview.source_units, RESPONSE_PREVIEW_BYTES);
        assert_eq!(preview.text.len(), RESPONSE_PREVIEW_BYTES);
        assert!(!preview.formatting_skipped);
    }

    #[test]
    fn pretty_preview_skips_json_parsing_above_the_limit() {
        let mut body = br#"{"items":["""#.to_vec();
        body.extend(std::iter::repeat_n(b'x', RESPONSE_PREVIEW_BYTES));
        body.extend_from_slice(br#"""]}"#);
        let preview = response_body_preview(&body, ResponseBodyView::Pretty);

        assert!(preview.truncated);
        assert!(preview.formatting_skipped);
        assert_eq!(preview.source_units, RESPONSE_PREVIEW_BYTES);
        assert_eq!(preview.text.len(), RESPONSE_PREVIEW_BYTES);
        assert!(preview.text.starts_with(r#"{"items":[""#));
    }

    #[test]
    fn find_shortcut_accepts_command_or_control_f_only() {
        let modifiers = egui::Modifiers {
            command: true,
            ..Default::default()
        };
        assert!(is_find_shortcut(modifiers, egui::Key::F));
        assert!(!is_find_shortcut(modifiers, egui::Key::G));
        assert!(!is_find_shortcut(egui::Modifiers::default(), egui::Key::F));
    }

    #[test]
    fn cookie_view_keeps_repeated_set_cookie_headers_separate() {
        let headers = vec![
            HttpHeader::new("set-cookie", b"session=abc; HttpOnly".to_vec()),
            HttpHeader::new("Set-Cookie", b"theme=dark; Path=/".to_vec()),
            HttpHeader::new("content-type", b"text/plain".to_vec()),
        ];
        assert_eq!(
            response_cookie_headers(&headers),
            ["session=abc; HttpOnly", "theme=dark; Path=/"]
        );
    }

    #[test]
    fn test_tab_summary_counts_passed_and_failed_assertions() {
        let tests = vec![
            ScriptTestResult {
                name: "status".into(),
                passed: true,
                error: None,
            },
            ScriptTestResult {
                name: "body".into(),
                passed: false,
                error: Some("expected value".into()),
            },
        ];
        assert_eq!(test_counts(&tests), (1, 2));
    }
}

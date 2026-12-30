use eframe::egui::{self, Color32, RichText};

use super::super::{
    response_search,
    state::{RequestDocument, ResponseTab},
    theme::{MUTED, text_edit},
};

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let previous = (
        state.response_search_query.clone(),
        state.response_search_target,
        state.response_search_case_sensitive,
        state.response_search_regex,
    );
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        state.response_find_open = false;
        return;
    }
    if state.response_tab == ResponseTab::Body {
        let previous_mode = state.response_query_mode;
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut state.response_query_mode,
                response_search::QueryMode::Text,
                "Find",
            );
            ui.selectable_value(
                &mut state.response_query_mode,
                response_search::QueryMode::JsonPath,
                "JSONPath",
            );
            ui.selectable_value(
                &mut state.response_query_mode,
                response_search::QueryMode::XPath,
                "XPath",
            );
            if ui.small_button("×").on_hover_text("Close find").clicked() {
                state.response_find_open = false;
            }
        });
        if state.response_query_mode != previous_mode {
            clear_structured_query(state);
            state.response_find_focus = true;
        }
        if state.response_query_mode != response_search::QueryMode::Text {
            render_structured_query(ui, state);
            return;
        }
    }
    let mut run_search = false;
    let search_id = ui.make_persistent_id(("response-search", state.id));
    ui.horizontal_wrapped(|ui| {
        if state.response_tab == ResponseTab::Headers
            && ui.small_button("×").on_hover_text("Close find").clicked()
        {
            state.response_find_open = false;
        }
        ui.label("Find");
        let query = text_edit(
            ui,
            egui::TextEdit::singleline(&mut state.response_search_query)
                .id(search_id)
                .desired_width(220.0)
                .hint_text("Text or regular expression"),
            true,
        );
        if std::mem::take(&mut state.response_find_focus) {
            query.request_focus();
        }
        run_search = ui.button("Search").clicked()
            || (query.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
        egui::ComboBox::from_id_salt("response-search-target")
            .selected_text(match state.response_search_target {
                response_search::SearchTarget::Body => "Body",
                response_search::SearchTarget::Headers => "Headers",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut state.response_search_target,
                    response_search::SearchTarget::Body,
                    "Body",
                );
                ui.selectable_value(
                    &mut state.response_search_target,
                    response_search::SearchTarget::Headers,
                    "Headers",
                );
            });
        ui.checkbox(&mut state.response_search_case_sensitive, "Aa");
        ui.checkbox(&mut state.response_search_regex, ".*");
    });
    if previous
        != (
            state.response_search_query.clone(),
            state.response_search_target,
            state.response_search_case_sensitive,
            state.response_search_regex,
        )
    {
        state.response_search_result = None;
        state.pending_response_search = None;
        state.response_search_index = 0;
    }
    if run_search {
        state.search_response();
    }
    if let Some(result) = &state.response_search_result {
        match result {
            Ok(result) => {
                let total = result.matches.len();
                ui.horizontal_wrapped(|ui| {
                    ui.label(if total == 0 {
                        "No matches".to_owned()
                    } else {
                        format!(
                            "{} matches · {}/{}",
                            total,
                            state.response_search_index + 1,
                            total
                        )
                    });
                    if total > 0 {
                        if ui.small_button("‹").clicked() {
                            state.response_search_index = if state.response_search_index == 0 {
                                total - 1
                            } else {
                                state.response_search_index - 1
                            };
                        }
                        if ui.small_button("›").clicked() {
                            state.response_search_index = (state.response_search_index + 1) % total;
                        }
                        let preview = &result.matches[state.response_search_index].preview;
                        if ui.small_button("Copy preview").clicked() {
                            ui.ctx().copy_text(preview.clone());
                        }
                    }
                    if result.truncated {
                        ui.label(
                            RichText::new("Showing first 10,000 matches")
                                .small()
                                .color(MUTED),
                        );
                    }
                });
                if let Some(found) = result.matches.get(state.response_search_index) {
                    ui.label(RichText::new(&found.preview).monospace().small());
                    ui.label(
                        RichText::new(format!("Bytes {}..{}", found.start, found.end))
                            .small()
                            .color(MUTED),
                    );
                }
            }
            Err(error) => {
                ui.colored_label(
                    Color32::from_rgb(242, 122, 122),
                    format!("Invalid search: {error}"),
                );
            }
        }
    } else if state.pending_response_search.is_some() {
        ui.label(RichText::new("Searching…").small().color(MUTED));
    }
}

fn render_structured_query(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let (query, clicked) = ui
        .horizontal(|ui| {
            let width = (ui.available_width() - 70.0).clamp(80.0, 420.0);
            let query = text_edit(
                ui,
                egui::TextEdit::singleline(&mut state.response_query_expression)
                    .desired_width(width)
                    .hint_text(
                        if state.response_query_mode == response_search::QueryMode::JsonPath {
                            "$.data.items[*]"
                        } else {
                            "/root/item"
                        },
                    ),
                true,
            );
            if std::mem::take(&mut state.response_find_focus) {
                query.request_focus();
            }
            (query, ui.button("Query").clicked())
        })
        .inner;
    if query.changed() {
        clear_structured_query(state);
    }
    let run_query =
        clicked || (query.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
    if run_query {
        state.query_response();
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Capture as");
        ui.add(
            egui::TextEdit::singleline(&mut state.response_query_capture_name)
                .desired_width(180.0)
                .hint_text("request-local variable"),
        );
    });
    let mut capture_value = None;
    let mut assertion = None;
    if let Some(result) = &state.response_query_result {
        match result {
            Ok(result) => {
                ui.label(if result.matches.is_empty() {
                    "No matches".to_owned()
                } else {
                    format!("{} matches", result.matches.len())
                });
                if result.truncated {
                    ui.label(
                        RichText::new("Showing first 10,000 matches")
                            .small()
                            .color(MUTED),
                    );
                }
                let row_height = if ui.available_width() < 400.0 {
                    112.0
                } else {
                    76.0
                };
                egui::ScrollArea::vertical()
                    .id_salt(("response-query-results", state.id))
                    .max_height(160.0)
                    .show_rows(ui, row_height, result.matches.len(), |ui, rows| {
                        for found in &result.matches[rows] {
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), row_height),
                                egui::Sense::hover(),
                            );
                            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                            row.set_clip_rect(rect.intersect(ui.clip_rect()));
                            row.horizontal(|ui| {
                                ui.label(RichText::new(&found.kind).small().color(MUTED));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(display_excerpt(&found.path)).monospace(),
                                    )
                                    .truncate(),
                                );
                            });
                            row.add(
                                egui::Label::new(
                                    RichText::new(display_excerpt(&found.value))
                                        .monospace()
                                        .color(MUTED),
                                )
                                .truncate(),
                            );
                            row.horizontal_wrapped(|ui| {
                                if ui.small_button("Copy path").clicked() {
                                    ui.ctx().copy_text(found.path.clone());
                                }
                                if ui.small_button("Copy value").clicked() {
                                    ui.ctx().copy_text(found.value.clone());
                                }
                                if let (Some(pointer), Some(json_value)) =
                                    (&found.json_pointer, &found.json_value)
                                    && ui.small_button("Add assertion").clicked()
                                {
                                    assertion = Some((
                                        found.path.clone(),
                                        pointer.clone(),
                                        json_value.clone(),
                                    ));
                                }
                                let capture_name = state.response_query_capture_name.trim();
                                let button = if state.script_variables.contains_key(capture_name) {
                                    "Replace"
                                } else {
                                    "Capture"
                                };
                                if ui
                                    .add_enabled(
                                        !capture_name.is_empty(),
                                        egui::Button::new(button),
                                    )
                                    .on_hover_text("Save or replace a request-local variable")
                                    .clicked()
                                {
                                    capture_value = Some(found.value.clone());
                                }
                            });
                        }
                    });
            }
            Err(error) => {
                ui.colored_label(Color32::from_rgb(242, 122, 122), error);
            }
        }
    } else if state.pending_response_query.is_some() {
        ui.label(RichText::new("Querying response…").small().color(MUTED));
    }
    if let Some(value) = capture_value {
        state.capture_response_query_value(&value);
    }
    if let Some((path, pointer, value)) = assertion {
        state.add_response_query_assertion(&path, &pointer, &value);
    }
    if let Some(status) = &state.response_query_capture_status {
        ui.label(RichText::new(status).small().color(MUTED));
    }
}

fn clear_structured_query(state: &mut RequestDocument) {
    state.response_query_result = None;
    state.pending_response_query = None;
    state.response_query_capture_status = None;
}

fn display_excerpt(value: &str) -> String {
    let mut chars = value.chars();
    let mut excerpt: String = chars
        .by_ref()
        .take(240)
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect();
    if chars.next().is_some() {
        excerpt.push('…');
    }
    excerpt
}

#[cfg(test)]
mod tests {
    use super::*;
    use pocketfox_core::Application;
    use std::sync::Arc;

    #[test]
    fn editing_a_structured_query_discards_results_and_pending_work() {
        let context = egui::Context::default();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.response_tab = ResponseTab::Body;
        document.response_query_mode = response_search::QueryMode::JsonPath;
        document.response_query_expression = "$.old".into();
        document.response_query_result = Some(Err("old result".into()));
        document.response_query_capture_status = Some("Captured".into());
        let (sender, receiver) = std::sync::mpsc::channel();
        document.pending_response_query = Some(receiver);
        document.response_find_focus = true;
        for events in [vec![], vec![egui::Event::Text("x".into())]] {
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        super::render(ui, &mut document);
                    },
                )
                .drop_without_applying_deltas();
        }
        assert_ne!(document.response_query_expression, "$.old");
        assert!(document.response_query_result.is_none());
        assert!(document.response_query_capture_status.is_none());
        assert!(sender.send(Err("late result".into())).is_err());
    }

    #[test]
    fn switching_query_language_discards_previous_results() {
        let context = egui::Context::default();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.response_tab = ResponseTab::Body;
        document.response_query_mode = response_search::QueryMode::JsonPath;
        document.response_query_result = Some(Err("old result".into()));
        let (sender, receiver) = std::sync::mpsc::channel();
        document.pending_response_query = Some(receiver);
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            super::render(ui, &mut document)
        });
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "XPath" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("XPath tab");
        output.drop_without_applying_deltas();
        for pressed in [true, false] {
            context
                .run_ui(
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::default(),
                            },
                        ],
                        ..Default::default()
                    },
                    |ui| super::render(ui, &mut document),
                )
                .drop_without_applying_deltas();
        }
        assert_eq!(
            document.response_query_mode,
            response_search::QueryMode::XPath
        );
        assert!(document.response_query_result.is_none());
        assert!(sender.send(Err("late result".into())).is_err());
    }

    #[test]
    fn large_structured_results_render_only_visible_rows() {
        let context = egui::Context::default();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.response_tab = ResponseTab::Body;
        document.response_query_mode = response_search::QueryMode::JsonPath;
        let found = pocketfox_core::ResponseQueryMatch {
            kind: "string".into(),
            path: "$.items[0]".into(),
            value: "value".repeat(1000),
            json_pointer: Some("/items/0".into()),
            json_value: Some("value".into()),
        };
        document.response_query_result = Some(Ok(pocketfox_core::ResponseQueryResult {
            matches: vec![found; 10_000],
            truncated: false,
        }));
        let output = context.run_ui(egui::RawInput::default(), |ui| {
            super::render(ui, &mut document);
        });
        assert!(output.shapes.len() < 300, "{} shapes", output.shapes.len());
        output.drop_without_applying_deltas();
        assert!(display_excerpt(&"я".repeat(1000)).chars().count() <= 241);
    }

    #[test]
    fn opening_search_focuses_the_active_query_field() {
        for mode in [
            response_search::QueryMode::Text,
            response_search::QueryMode::JsonPath,
        ] {
            let context = egui::Context::default();
            let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
            document.response_tab = ResponseTab::Body;
            document.response_query_mode = mode;
            document.response_find_focus = true;
            for events in [vec![], vec![egui::Event::Text("Fox".into())]] {
                context
                    .run_ui(
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            super::render(ui, &mut document);
                        },
                    )
                    .drop_without_applying_deltas();
            }
            let query = if mode == response_search::QueryMode::Text {
                &document.response_search_query
            } else {
                &document.response_query_expression
            };
            assert_eq!(query, "Fox");
            assert!(!document.response_find_focus);
        }
    }

    #[test]
    fn search_controls_wrap_inside_narrow_panels() {
        let context = egui::Context::default();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.response_tab = ResponseTab::Body;
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| super::render(ui, &mut document));
            },
        );
        for name in ["Search", "Aa", ".*"] {
            let bounds = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == name => {
                        Some(text.visual_bounding_rect())
                    }
                    _ => None,
                })
                .expect("search control");
            assert!(bounds.right() <= 480.0, "{name}: {bounds:?}");
        }
        output.drop_without_applying_deltas();
    }

    #[test]
    fn structured_query_controls_fit_narrow_panels() {
        let context = egui::Context::default();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.response_tab = ResponseTab::Body;
        document.response_query_mode = response_search::QueryMode::JsonPath;
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(480.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| super::render(ui, &mut document));
            },
        );
        let query = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Query" => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("query button");
        assert!(query.right() <= 480.0);
        output.drop_without_applying_deltas();
    }
}

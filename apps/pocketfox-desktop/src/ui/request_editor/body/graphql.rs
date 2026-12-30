use eframe::egui::{self, Color32, FontId, RichText, TextFormat, text::LayoutJob};
use pocketfox_core::RequestBodyMode;

use super::super::super::{
    response_panel,
    state::{RequestDocument, ResponseBodyView},
    theme::{MUTED, focus_outline},
};

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let wide = ui.available_width() >= 640.0;
    let query_has_error = state
        .body_texts
        .get(&RequestBodyMode::Graphql)
        .filter(|text| !text.trim().is_empty())
        .is_some_and(|text| pocketfox_core::graphql_operations(text).is_err());
    let variables_have_error = variables_error(&state.graphql_variables).is_some();
    let diagnostic_space = if wide {
        if query_has_error || variables_have_error {
            48.0
        } else {
            0.0
        }
    } else {
        48.0 * (u8::from(query_has_error) + u8::from(variables_have_error)) as f32
    };
    let height = if wide {
        (ui.available_height() - 32.0 - diagnostic_space).clamp(72.0, 600.0)
    } else {
        ((ui.available_height() - 48.0 - diagnostic_space) / 2.0).clamp(64.0, 220.0)
    };
    if wide {
        let query_width = (ui.available_width() - ui.spacing().item_spacing.x) * 0.6;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(query_width, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(query_width);
                    query(ui, state, height);
                },
            );
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                variables(ui, state, height);
            });
        });
    } else {
        query(ui, state, height);
        variables(ui, state, height);
    }
}

fn query(ui: &mut egui::Ui, state: &mut RequestDocument, height: f32) {
    let document = state
        .body_texts
        .entry(RequestBodyMode::Graphql)
        .or_default();
    let operations = if document.trim().is_empty() {
        Ok(Vec::new())
    } else {
        pocketfox_core::graphql_operations(document)
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("Query").strong());
        if let Ok(operations) = &operations {
            if operations.len() > 1 {
                egui::ComboBox::from_id_salt(("graphql-operation", state.id))
                    .selected_text(
                        state
                            .graphql_operation_name
                            .as_deref()
                            .unwrap_or("Choose operation"),
                    )
                    .show_ui(ui, |ui| {
                        for name in operations
                            .iter()
                            .filter_map(|operation| operation.name.as_ref())
                        {
                            ui.selectable_value(
                                &mut state.graphql_operation_name,
                                Some(name.clone()),
                                name,
                            );
                        }
                    });
            } else {
                state.graphql_operation_name = operations
                    .first()
                    .and_then(|operation| operation.name.clone());
            }
        }
    });
    if code_editor(ui, ("graphql-query", state.id), document, height, false).changed() {
        state.graphql_operation_name = None;
    }
    if let Err(error) = operations {
        ui.colored_label(Color32::LIGHT_RED, error);
    }
}

fn variables(ui: &mut egui::Ui, state: &mut RequestDocument, height: f32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("GraphQL variables").strong());
    });
    code_editor(
        ui,
        ("graphql-variables", state.id),
        &mut state.graphql_variables,
        height,
        true,
    );
    if let Some(error) = variables_error(&state.graphql_variables) {
        ui.colored_label(Color32::LIGHT_RED, error);
    }
}

fn variables_error(source: &str) -> Option<String> {
    let source = source.trim();
    if source.is_empty() {
        return None;
    }
    match serde_json::from_str::<serde_json::Value>(source) {
        Ok(value) if value.is_object() => None,
        Ok(_) => Some("Variables must be a JSON object".into()),
        Err(error) => Some(format!("Invalid JSON: {error}")),
    }
}

fn code_editor(
    ui: &mut egui::Ui,
    id: (&str, u64),
    text: &mut String,
    height: f32,
    json: bool,
) -> egui::Response {
    let width = ui.available_width().max(1.0);
    let font = FontId::monospace(14.0);
    let mut input = None;
    let frame = egui::Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .stroke(ui.visuals().widgets.inactive.bg_stroke)
        .inner_margin(egui::Margin::same(6));
    let response = frame.show(ui, |ui| {
        let content_height = (height - 12.0).max(1.0);
        ui.set_max_height(content_height);
        ui.set_min_height(content_height);
        egui::ScrollArea::both()
            .id_salt(id)
            .max_height((height - 12.0).max(1.0))
            .min_scrolled_height((height - 12.0).max(1.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let lines = (1..=text.lines().count().max(1)
                        + usize::from(text.ends_with('\n')))
                        .map(|line| line.to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.add_sized(
                        [30.0, 0.0],
                        egui::Label::new(RichText::new(lines).font(font.clone()).color(MUTED))
                            .selectable(false),
                    );
                    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _: f32| {
                        let job = if json {
                            response_panel::syntax::highlighted_job(
                                buffer.as_str(),
                                ResponseBodyView::Pretty,
                            )
                        } else {
                            graphql_highlight(buffer.as_str())
                        };
                        ui.fonts_mut(|fonts| fonts.layout_job(job))
                    };
                    let edit = egui::TextEdit::multiline(text)
                        .font(font.clone())
                        .frame(egui::Frame::NONE)
                        .layouter(&mut layouter)
                        .desired_rows(1)
                        .min_size(egui::vec2(
                            (width - 56.0).max(1.0),
                            (height - 12.0).max(1.0),
                        ));
                    input = Some(ui.add(edit));
                });
            });
    });
    if let Some(input) = input {
        focus_outline(ui, &input, response.response.rect, 4);
        input
    } else {
        response.response
    }
}

fn graphql_highlight(source: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut plain = 0;
    let base = Color32::from_rgb(205, 211, 220);
    let append = |job: &mut LayoutJob, text: &str, color| {
        job.append(
            text,
            0.0,
            TextFormat {
                font_id: FontId::monospace(14.0),
                color,
                ..Default::default()
            },
        );
    };
    while index < bytes.len() {
        let start = index;
        let color = match bytes[index] {
            b'#' => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                Some(MUTED)
            }
            b'"' => {
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        index = (index + 2).min(bytes.len());
                    } else if bytes[index] == b'"' {
                        index += 1;
                        break;
                    } else {
                        index += 1;
                    }
                }
                Some(Color32::from_rgb(150, 201, 141))
            }
            b'$' => {
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                Some(Color32::from_rgb(220, 174, 111))
            }
            b if b.is_ascii_alphabetic() || b == b'_' => {
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                matches!(
                    &source[start..index],
                    "query"
                        | "mutation"
                        | "subscription"
                        | "fragment"
                        | "on"
                        | "true"
                        | "false"
                        | "null"
                )
                .then_some(Color32::from_rgb(197, 157, 232))
            }
            _ => {
                index += 1;
                None
            }
        };
        if let Some(color) = color {
            append(&mut job, &source[plain..start], base);
            append(&mut job, &source[start..index], color);
            plain = index;
        }
    }
    append(&mut job, &source[plain..], base);
    job
}

#[cfg(test)]
mod tests {
    use super::{graphql_highlight, variables_error};

    #[test]
    fn wide_editors_keep_equal_frame_heights_with_diagnostics() {
        use eframe::egui;
        use std::sync::Arc;
        let context = egui::Context::default();
        let mut document =
            super::RequestDocument::new(1, Arc::new(pocketfox_core::Application::new().unwrap()));
        document.graphql_variables = "[1,2]".into();
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                super::render(ui, &mut document);
            },
        );
        let mut frames = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.width() > 150.0 && rect.rect.height() > 100.0 =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let top = frames
            .iter()
            .map(|rect| rect.top())
            .fold(f32::INFINITY, f32::min);
        frames.retain(|rect| (rect.top() - top).abs() < 1.0);
        frames.sort_by(|a, b| a.left().total_cmp(&b.left()));
        output.drop_without_applying_deltas();
        assert_eq!(frames.len(), 2, "{frames:?}");
        assert!(
            (frames[0].height() - frames[1].height()).abs() < 1.0,
            "{frames:?}"
        );
    }

    #[test]
    fn code_editor_reports_field_focus_and_changes() {
        use eframe::egui;
        let context = egui::Context::default();
        let mut source = String::new();
        let mut frame = |events, focus| {
            let mut result = (false, false);
            context
                .run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let response =
                            super::code_editor(ui, ("test-query", 1), &mut source, 140.0, false);
                        if focus {
                            response.request_focus();
                        }
                        result = (response.has_focus(), response.changed());
                    },
                )
                .drop_without_applying_deltas();
            result
        };
        frame(vec![], true);
        let (focused, changed) = frame(vec![egui::Event::Text("query { name }".into())], false);
        assert!(focused && changed);
        assert_eq!(source, "query { name }");
    }

    #[test]
    fn variables_require_an_object() {
        assert_eq!(variables_error("  "), None);
        assert_eq!(variables_error(r#"{"id":"42"}"#), None);
        assert_eq!(
            variables_error("[1, 2]").as_deref(),
            Some("Variables must be a JSON object")
        );
        assert!(variables_error("{").unwrap().starts_with("Invalid JSON:"));
    }

    #[test]
    fn highlighting_preserves_unicode_comments_and_strings() {
        let source =
            "query Name($id: ID!) { user(id: $id) { name } }\n# текст\n{ field(value: \"été\") }";
        let job = graphql_highlight(source);
        assert_eq!(job.text, source);
        assert!(job.sections.len() > 3);
    }
}

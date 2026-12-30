use eframe::egui::{self, RichText};

mod syntax;

use super::{
    state::{RequestDocument, ScriptStage},
    theme::{MUTED, ORANGE, PANEL, menu_item},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SnippetStage {
    PreRequest,
    PostResponse,
    Both,
}

#[derive(Clone, Copy)]
struct ScriptSnippet {
    title: &'static str,
    category: &'static str,
    stage: SnippetStage,
    source: &'static str,
}

const SNIPPETS: &[ScriptSnippet] = &[
    ScriptSnippet {
        title: "Read a variable",
        category: "Variables",
        stage: SnippetStage::PreRequest,
        source: "const token = pm.variables.get(\"token\");\nconsole.log(token);",
    },
    ScriptSnippet {
        title: "Set a runtime variable",
        category: "Variables",
        stage: SnippetStage::PreRequest,
        source: "pm.variables.set(\"token\", \"value\");",
    },
    ScriptSnippet {
        title: "Add a request header",
        category: "Request",
        stage: SnippetStage::PreRequest,
        source: "pm.request.headers.add({ key: \"X-Client\", value: \"PocketFox\" });",
    },
    ScriptSnippet {
        title: "Check response status",
        category: "Tests",
        stage: SnippetStage::PostResponse,
        source: "pm.test(\"status is 200\", () => {\n  pm.expect(pm.response.code).to.eql(200);\n});",
    },
    ScriptSnippet {
        title: "Check a JSON response value",
        category: "Tests",
        stage: SnippetStage::PostResponse,
        source: "pm.test(\"response name matches\", () => {\n  pm.expect(pm.response.json().name).to.eql(\"expected\");\n});",
    },
    ScriptSnippet {
        title: "Log response status",
        category: "Console",
        stage: SnippetStage::PostResponse,
        source: "console.log(pm.response.code);",
    },
    ScriptSnippet {
        title: "Log a message",
        category: "Console",
        stage: SnippetStage::Both,
        source: "console.log(\"message\");",
    },
];

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let focus_line = state.pending_script_line.take();
    let editor_base_id = ui.make_persistent_id(("script-editor", state.id));
    if ui.available_width() < 640.0 {
        ui.columns(2, |columns| {
            stage_button(
                &mut columns[0],
                state,
                ScriptStage::PreRequest,
                "Pre-request",
            );
            stage_button(
                &mut columns[1],
                state,
                ScriptStage::PostResponse,
                "Post-response",
            );
        });
        ui.add_space(8.0);
        render_editor(ui, state, editor_base_id, focus_line);
        return;
    }
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(148.0);
            ui.add_space(4.0);
            stage_button(ui, state, ScriptStage::PreRequest, "Pre-request");
            stage_button(ui, state, ScriptStage::PostResponse, "Post-response");
        });
        ui.separator();
        ui.add_space(8.0);
        ui.vertical(|ui| render_editor(ui, state, editor_base_id, focus_line));
    });
}

fn render_editor(
    ui: &mut egui::Ui,
    state: &mut RequestDocument,
    editor_base_id: egui::Id,
    focus_line: Option<usize>,
) {
    let editor_id = editor_base_id.with(state.script_stage == ScriptStage::PostResponse);
    match state.script_stage {
        ScriptStage::PreRequest => {
            script_text(
                ui,
                &mut state.pre_request_script,
                editor_id,
                "console.log('ready');\npm.test('example', () => {});",
                focus_line,
            );
        }
        ScriptStage::PostResponse => {
            script_text(
                ui,
                &mut state.post_response_script,
                editor_id,
                "pm.test('status is 200', () => {});",
                focus_line,
            );
        }
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!state.is_running_script(), egui::Button::new("Run script"))
            .on_hover_text("QuickJS · 1 s timeout · 32 MiB memory · no filesystem/network")
            .clicked()
        {
            state.run_script();
        }
        if state.is_running_script() {
            ui.label(RichText::new("Running…").small().color(MUTED));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button("Snippets", |ui| {
                ui.set_min_width(280.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.script_snippet_search)
                        .desired_width(260.0)
                        .hint_text("Search snippets"),
                );
                let filter = state.script_snippet_search.trim().to_lowercase();
                for category in ["Variables", "Request", "Tests", "Console"] {
                    let snippets = SNIPPETS
                        .iter()
                        .filter(|snippet| {
                            snippet_available(snippet, state.script_stage)
                                && snippet.category == category
                                && snippet_matches(snippet, &filter)
                        })
                        .collect::<Vec<_>>();
                    if snippets.is_empty() {
                        continue;
                    }
                    egui::CollapsingHeader::new(category)
                        .default_open(true)
                        .show(ui, |ui| {
                            for snippet in snippets {
                                if menu_item(ui, snippet.title, true).clicked() {
                                    insert_snippet_at_cursor(
                                        state,
                                        editor_id,
                                        ui.ctx(),
                                        snippet.source,
                                    );
                                    ui.close();
                                }
                            }
                        });
                }
            });
        });
    });
}

fn script_text(
    ui: &mut egui::Ui,
    source: &mut String,
    id: egui::Id,
    hint: &str,
    focus_line: Option<usize>,
) {
    if let Some(line) = focus_line {
        let mut edit_state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        edit_state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(script_line_start(source, line)),
            )));
        edit_state.store(ui.ctx(), id);
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    egui::ScrollArea::horizontal()
        .id_salt(id.with("horizontal-scroll"))
        .show(ui, |ui| {
            let height = super::response_panel::syntax::request_editor_height(
                ui.clip_rect().bottom() - ui.cursor().top() - 12.0,
            );
            let mut layout = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _: f32| {
                let job = syntax::highlight(text.as_str(), ui.visuals().text_color());
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            };
            let line_count = source.bytes().filter(|byte| *byte == b'\n').count() + 1;
            let edit = egui::TextEdit::multiline(source)
                .id(id)
                .code_editor()
                .desired_rows(1)
                .min_size(egui::vec2(0.0, height))
                .layouter(&mut layout)
                .hint_text(hint);
            let output = super::response_panel::syntax::numbered_editor(ui, line_count, edit);
            if focus_line.is_some()
                && let Some(cursor) = output.cursor_range
            {
                let rect = output
                    .galley
                    .pos_from_cursor(cursor.primary)
                    .translate(output.galley_pos.to_vec2());
                ui.scroll_to_rect(rect, None);
            }
        });
}

fn script_line_start(source: &str, line: usize) -> usize {
    source
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::chars)
        .map(Iterator::count)
        .sum()
}

fn stage_button(ui: &mut egui::Ui, state: &mut RequestDocument, stage: ScriptStage, label: &str) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
    let selected = state.script_stage == stage;
    if selected || response.hovered() {
        ui.painter().rect_filled(rect, 4.0, PANEL);
    }
    if selected {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.left_top(), egui::vec2(2.0, rect.height())),
            0.0,
            ORANGE,
        );
    }
    ui.painter().text(
        rect.left_center() + egui::vec2(8.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::TextStyle::Body.resolve(ui.style()),
        if selected {
            ui.visuals().text_color()
        } else {
            MUTED
        },
    );
    let has_script = match stage {
        ScriptStage::PreRequest => !state.pre_request_script.trim().is_empty(),
        ScriptStage::PostResponse => !state.post_response_script.trim().is_empty(),
    };
    if has_script {
        ui.painter().circle_filled(
            rect.right_center() - egui::vec2(9.0, 0.0),
            3.0,
            egui::Color32::from_rgb(82, 190, 135),
        );
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        state.script_stage = stage;
    }
}

fn snippet_matches(snippet: &ScriptSnippet, filter: &str) -> bool {
    let filter = filter.to_lowercase();
    filter.is_empty()
        || snippet.title.to_lowercase().contains(&filter)
        || snippet.category.to_lowercase().contains(&filter)
}

fn snippet_available(snippet: &ScriptSnippet, stage: ScriptStage) -> bool {
    matches!(
        (snippet.stage, stage),
        (SnippetStage::Both, _)
            | (SnippetStage::PreRequest, ScriptStage::PreRequest)
            | (SnippetStage::PostResponse, ScriptStage::PostResponse)
    )
}

fn insert_snippet_at_cursor(
    state: &mut RequestDocument,
    editor_id: egui::Id,
    context: &egui::Context,
    snippet: &str,
) {
    let source = match state.script_stage {
        ScriptStage::PreRequest => &mut state.pre_request_script,
        ScriptStage::PostResponse => &mut state.post_response_script,
    };
    let cursor_range = egui::text_edit::TextEditState::load(context, editor_id)
        .and_then(|edit_state| edit_state.cursor.char_range())
        .map(|range| {
            let range = range.as_sorted_char_range();
            range.start.0..range.end.0
        });
    let cursor = insert_snippet_at(source, cursor_range, snippet);
    let mut edit_state =
        egui::text_edit::TextEditState::load(context, editor_id).unwrap_or_default();
    edit_state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(cursor),
        )));
    edit_state.store(context, editor_id);
    context.memory_mut(|memory| memory.request_focus(editor_id));
}

fn insert_snippet_at(
    source: &mut String,
    cursor_range: Option<std::ops::Range<usize>>,
    snippet: &str,
) -> usize {
    let char_count = source.chars().count();
    let append_without_cursor = cursor_range.is_none();
    let range = cursor_range.unwrap_or(char_count..char_count);
    let start = range.start.min(char_count);
    let end = range.end.max(start).min(char_count);
    let byte_start = char_to_byte(source, start);
    let byte_end = char_to_byte(source, end);
    let separator = if !append_without_cursor || start == 0 || source.ends_with("\n\n") {
        ""
    } else if source.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let insertion = format!("{separator}{snippet}");
    source.replace_range(byte_start..byte_end, &insertion);
    start + insertion.chars().count()
}

fn char_to_byte(source: &str, index: usize) -> usize {
    source
        .char_indices()
        .nth(index)
        .map(|(byte_index, _)| byte_index)
        .unwrap_or(source.len())
}

#[cfg(test)]
mod tests {
    use super::{
        SNIPPETS, ScriptStage, insert_snippet_at, snippet_available, snippet_matches, stage_button,
    };
    use crate::ui::state::RequestDocument;
    use eframe::egui::{self, Event, PointerButton, Pos2, Rect, Vec2};
    use pocketfox_core::Application;
    use std::sync::Arc;

    #[test]
    fn script_editor_grows_with_the_viewport() {
        let measure = |height| {
            let context = egui::Context::default();
            let mut height_used = 0.0;
            let mut source = String::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, height))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let top = ui.cursor().top();
                        super::script_text(ui, &mut source, egui::Id::unique("script"), "", None);
                        height_used = ui.cursor().top() - top;
                    });
                },
            );
            output.drop_without_applying_deltas();
            height_used
        };
        assert!(measure(500.0) > measure(300.0) + 150.0);
    }

    #[test]
    fn script_stages_share_a_row_in_narrow_panels() {
        for (width, same_row) in [(480.0, true), (1000.0, false)] {
            let context = egui::Context::default();
            let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| super::render(ui, &mut document));
                },
            );
            let label_y = |name: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == name => {
                            Some(text.visual_bounding_rect().center().y)
                        }
                        _ => None,
                    })
                    .expect("script stage label")
            };
            assert_eq!(
                (label_y("Pre-request") - label_y("Post-response")).abs() < 1.0,
                same_row
            );
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn script_long_lines_keep_one_visual_row() {
        let context = egui::Context::default();
        let mut source = format!("const value = '{}';", "x".repeat(300));
        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(480.0, 600.0))),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    super::script_text(ui, &mut source, egui::Id::unique("script-test"), "", None);
                });
            },
        );
        let rows = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == source => Some(text.galley.rows.len()),
            _ => None,
        });
        assert_eq!(rows, Some(1));
        output.drop_without_applying_deltas();
    }

    #[test]
    fn script_line_start_counts_characters_and_clamps_to_end() {
        assert_eq!(super::script_line_start("до\nsecond\nend", 1), 0);
        assert_eq!(super::script_line_start("до\nsecond\nend", 2), 3);
        assert_eq!(super::script_line_start("до\nsecond\nend", 9), 13);
    }

    #[test]
    fn snippets_filter_by_title_or_category_case_insensitively() {
        let read_variable = &SNIPPETS[0];
        assert!(snippet_matches(read_variable, "read a VAR"));
        assert!(snippet_matches(read_variable, "variables"));
        assert!(!snippet_matches(read_variable, "response"));
        assert!(snippet_matches(read_variable, ""));
    }

    #[test]
    fn snippets_are_limited_to_supported_script_stage() {
        let pre_request = &SNIPPETS[0];
        let post_response = &SNIPPETS[3];
        let both = &SNIPPETS[6];
        assert!(snippet_available(pre_request, ScriptStage::PreRequest));
        assert!(!snippet_available(pre_request, ScriptStage::PostResponse));
        assert!(snippet_available(post_response, ScriptStage::PostResponse));
        assert!(!snippet_available(post_response, ScriptStage::PreRequest));
        assert!(snippet_available(both, ScriptStage::PreRequest));
        assert!(snippet_available(both, ScriptStage::PostResponse));
    }

    #[test]
    fn inserting_a_snippet_uses_cursor_and_replaces_selection() {
        let mut source = "beforeafter".to_owned();
        let cursor = insert_snippet_at(&mut source, Some(6..6), "snippet");
        assert_eq!(source, "beforesnippetafter");
        assert_eq!(cursor, 13);

        let mut source = "before selected after".to_owned();
        let cursor = insert_snippet_at(&mut source, Some(7..15), "snippet");
        assert_eq!(source, "before snippet after");
        assert_eq!(cursor, 14);
    }

    #[test]
    fn snippet_insertion_handles_unicode_and_appends_at_the_end() {
        let mut source = "до||после".to_owned();
        let cursor = insert_snippet_at(&mut source, Some(2..4), "код");
        assert_eq!(source, "докодпосле");
        assert_eq!(cursor, 5);

        let mut source = "existing".to_owned();
        let cursor = insert_snippet_at(&mut source, None, "snippet");
        assert_eq!(source, "existing\n\nsnippet");
        assert_eq!(cursor, 17);

        let mut source = "existing\n".to_owned();
        insert_snippet_at(&mut source, None, "snippet");
        assert_eq!(source, "existing\n\nsnippet");

        let mut source = "existing\n\n".to_owned();
        insert_snippet_at(&mut source, None, "snippet");
        assert_eq!(source, "existing\n\nsnippet");

        let mut source = String::new();
        let cursor = insert_snippet_at(&mut source, None, "snippet");
        assert_eq!(source, "snippet");
        assert_eq!(cursor, 7);
    }

    #[test]
    fn switching_stage_renders_its_own_editor_in_the_click_frame() {
        let context = egui::Context::default();
        let mut document = RequestDocument::new(78, Arc::new(Application::new().unwrap()));
        document.pre_request_script = "pre draft".into();
        document.post_response_script = "post draft".into();
        let screen_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0));
        let click = Pos2::new(450.0, 15.0);
        let mut base = egui::Id::NULL;
        for pressed in [None, Some(true), Some(false)] {
            let events = pressed.map_or_else(Vec::new, |pressed| {
                vec![
                    Event::PointerMoved(click),
                    Event::PointerButton {
                        pos: click,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::default(),
                    },
                ]
            });
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen_rect),
                    events,
                    ..Default::default()
                },
                |ui| {
                    base = ui.make_persistent_id(("script-editor", document.id));
                    super::render(ui, &mut document);
                },
            );
            output.drop_without_applying_deltas();
        }
        assert!(matches!(document.script_stage, ScriptStage::PostResponse));
        assert!(context.read_response(base.with(true)).is_some());
        assert_eq!(document.pre_request_script, "pre draft");
        assert_eq!(document.post_response_script, "post draft");
    }

    #[test]
    fn clicking_post_response_stage_preserves_both_script_drafts() {
        let context = egui::Context::default();
        let mut document = RequestDocument::new(77, Arc::new(Application::new().unwrap()));
        document.pre_request_script = "pre draft".into();
        document.post_response_script = "post draft".into();
        let screen_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0));
        let mut target = Rect::NOTHING;

        let output = context.run_ui(
            egui::RawInput {
                screen_rect: Some(screen_rect),
                ..Default::default()
            },
            |ui| {
                ui.set_width(148.0);
                stage_button(
                    ui,
                    &mut document,
                    ScriptStage::PostResponse,
                    "Post-response",
                );
                target = ui.min_rect();
            },
        );
        output.drop_without_applying_deltas();
        let click = target.center();

        for pressed in [true, false] {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen_rect),
                    events: vec![
                        Event::PointerMoved(click),
                        Event::PointerButton {
                            pos: click,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::default(),
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(148.0);
                    stage_button(
                        ui,
                        &mut document,
                        ScriptStage::PostResponse,
                        "Post-response",
                    );
                },
            );
            output.drop_without_applying_deltas();
        }

        assert!(matches!(document.script_stage, ScriptStage::PostResponse));
        assert_eq!(document.pre_request_script, "pre draft");
        assert_eq!(document.post_response_script, "post draft");
    }
}

use eframe::egui::{self, Color32, RichText};

mod files;
mod graphql;
use pocketfox_core::{
    JsonFormat, RequestBodyMode, XmlFormat, format_json, format_xml, prepare_request_body,
};

use super::super::{
    state::RequestDocument,
    theme::{MUTED, text_input},
};
use super::fields::edit_fields;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BodyModeGroup {
    None,
    FormUrlEncoded,
    Multipart,
    Binary,
    Raw,
    Graphql,
}

pub(super) fn render(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let mut selected_group = body_mode_group(state.body_mode);
    if selected_group == BodyModeGroup::Raw {
        state.last_raw_body_mode = state.body_mode;
    }
    ui.horizontal_wrapped(|ui| {
        for (group, label) in [
            (BodyModeGroup::None, "none"),
            (BodyModeGroup::Multipart, "form-data"),
            (BodyModeGroup::FormUrlEncoded, "x-www-form-urlencoded"),
            (BodyModeGroup::Raw, "raw"),
            (BodyModeGroup::Binary, "binary"),
            (BodyModeGroup::Graphql, "GraphQL"),
        ] {
            ui.radio_value(&mut selected_group, group, label);
        }
        if selected_group == BodyModeGroup::Raw {
            let mut raw_mode =
                mode_for_body_group(selected_group, state.body_mode, state.last_raw_body_mode);
            egui::ComboBox::from_id_salt(("raw-body-type", state.id))
                .selected_text(raw_body_label(raw_mode))
                .show_ui(ui, |ui| {
                    for mode in [
                        RequestBodyMode::Text,
                        RequestBodyMode::Json,
                        RequestBodyMode::Xml,
                        RequestBodyMode::Html,
                        RequestBodyMode::Raw,
                    ] {
                        ui.selectable_value(&mut raw_mode, mode, raw_body_label(mode));
                    }
                });
            state.last_raw_body_mode = raw_mode;
            if matches!(raw_mode, RequestBodyMode::Json | RequestBodyMode::Xml) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let source = state.body_texts.entry(raw_mode).or_default();
                    if ui
                        .add_enabled(
                            !source.trim().is_empty(),
                            egui::Button::new("Beautify").frame(false),
                        )
                        .clicked()
                    {
                        beautify_body(source, raw_mode);
                    }
                });
            }
        }
    });
    let next_mode = if selected_group == BodyModeGroup::Raw {
        state.last_raw_body_mode
    } else {
        mode_for_body_group(selected_group, state.body_mode, state.last_raw_body_mode)
    };
    set_body_mode(state, next_mode);
    match state.body_mode {
        RequestBodyMode::None => {
            ui.vertical_centered(|ui| {
                ui.add_space(32.0);
                ui.label(RichText::new("This request has no body.").color(MUTED));
            });
        }
        RequestBodyMode::Json => render_json(ui, state),
        RequestBodyMode::Graphql => graphql::render(ui, state),
        RequestBodyMode::FormUrlEncoded => {
            edit_fields(
                ui,
                &mut state.form_fields,
                &mut state.form_bulk_edit,
                &mut state.form_bulk_text,
                "Form Fields",
                "form-fields",
            );
            render_form_urlencoded_preview(ui, state);
        }
        RequestBodyMode::Multipart => files::render_multipart(ui, state),
        RequestBodyMode::Binary => files::render_binary(ui, state),
        RequestBodyMode::Xml => render_xml(ui, state),
        mode => render_text(ui, state, mode),
    }
    render_body_summary(ui, state);
}

fn set_body_mode(state: &mut RequestDocument, mode: RequestBodyMode) {
    if state.body_mode != mode {
        if mode == RequestBodyMode::Graphql && state.method.eq_ignore_ascii_case("GET") {
            state.method = "POST".into();
        }
        state.body_mode = mode;
        state.invalid_json_confirmation_pending = false;
    }
    if body_mode_group(mode) == BodyModeGroup::Raw {
        state.last_raw_body_mode = mode;
    }
}

fn raw_body_label(mode: RequestBodyMode) -> &'static str {
    match mode {
        RequestBodyMode::Json => "JSON",
        RequestBodyMode::Xml => "XML",
        RequestBodyMode::Html => "HTML",
        RequestBodyMode::Raw => "Custom",
        _ => "Text",
    }
}

fn beautify_body(source: &mut String, mode: RequestBodyMode) -> bool {
    let formatted = match mode {
        RequestBodyMode::Json => format_json(source, JsonFormat::Pretty).ok(),
        RequestBodyMode::Xml => format_xml(source, XmlFormat::Pretty).ok(),
        _ => None,
    };
    if let Some(formatted) = formatted {
        *source = formatted;
        true
    } else {
        false
    }
}

fn render_json(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let source = state.body_texts.entry(RequestBodyMode::Json).or_default();
    if super::super::response_panel::render_request_body_editor(
        ui,
        source,
        super::super::state::ResponseBodyView::Pretty,
        "JSON request body",
    )
    .changed()
    {
        state.invalid_json_confirmation_pending = false;
    }
    show_validation_warning(ui, state, "JSON");
}

fn render_xml(ui: &mut egui::Ui, state: &mut RequestDocument) {
    let source = state.body_texts.entry(RequestBodyMode::Xml).or_default();
    if super::super::response_panel::render_request_body_editor(
        ui,
        source,
        super::super::state::ResponseBodyView::XmlPretty,
        "XML request body",
    )
    .changed()
    {
        state.invalid_json_confirmation_pending = false;
    }
    show_validation_warning(ui, state, "XML");
}

fn show_validation_warning(ui: &mut egui::Ui, state: &mut RequestDocument, name: &str) {
    let source = state
        .body_texts
        .get(&state.body_mode)
        .map(String::as_str)
        .unwrap_or_default();
    let invalid = match &state.body_validation_cache {
        Some((mode, text, invalid)) if *mode == state.body_mode && text == source => *invalid,
        _ => {
            let invalid = prepare_request_body(state.body_draft())
                .validation_warning
                .is_some();
            state.body_validation_cache = Some((state.body_mode, source.to_owned(), invalid));
            invalid
        }
    };
    if invalid {
        ui.colored_label(
            Color32::from_rgb(242, 174, 82),
            if state.invalid_json_confirmation_pending {
                format!("{name} is invalid. Click Send invalid body to continue.")
            } else {
                format!("{name} is invalid. Sending requires a second confirmation.")
            },
        );
    }
}

fn render_text(ui: &mut egui::Ui, state: &mut RequestDocument, mode: RequestBodyMode) {
    if mode == RequestBodyMode::Raw {
        let mut content_type = |ui: &mut egui::Ui| {
            ui.label("Content-Type");
            let width = ui.available_width().min(320.0);
            text_input(ui, &mut state.body_content_type, width);
        };
        if ui.available_width() < 420.0 {
            ui.vertical(&mut content_type);
        } else {
            ui.horizontal(&mut content_type);
        }
    }
    let body = state.body_texts.entry(mode).or_default();
    let response = super::super::response_panel::render_request_body_editor(
        ui,
        body,
        request_body_syntax(mode).unwrap_or(super::super::state::ResponseBodyView::Text),
        body_mode_hint(mode),
    );
    if response.changed() {
        state.invalid_json_confirmation_pending = false;
    }
}

fn request_body_syntax(mode: RequestBodyMode) -> Option<super::super::state::ResponseBodyView> {
    match mode {
        RequestBodyMode::Json => Some(super::super::state::ResponseBodyView::Pretty),
        RequestBodyMode::Xml => Some(super::super::state::ResponseBodyView::XmlPretty),
        RequestBodyMode::Html => Some(super::super::state::ResponseBodyView::HtmlSource),
        RequestBodyMode::Text | RequestBodyMode::Raw => {
            Some(super::super::state::ResponseBodyView::Text)
        }
        _ => None,
    }
}

fn render_body_summary(ui: &mut egui::Ui, state: &mut RequestDocument) {
    if state.url_input.trim().is_empty() || state.body_mode == RequestBodyMode::Graphql {
        return;
    }
    if state.body_mode == RequestBodyMode::Multipart {
        ui.label(
            RichText::new(format!(
                "Multipart · {} parts · files are read when sent",
                state.multipart_fields.len()
            ))
            .small()
            .color(MUTED),
        );
    } else if state.body_mode == RequestBodyMode::Binary {
        ui.label(
            RichText::new("Binary file body is streamed when sent")
                .small()
                .color(MUTED),
        );
    } else if state.body_mode != RequestBodyMode::None {
        match body_summary(state) {
            Ok((body_size, content_type, warning)) => {
                ui.label(
                    RichText::new(format!(
                        "Effective body: {body_size} bytes · {content_type}"
                    ))
                    .small()
                    .color(MUTED),
                );
                if let Some(warning) = warning {
                    ui.colored_label(Color32::from_rgb(246, 196, 96), warning);
                }
            }
            Err(error) => {
                ui.colored_label(
                    Color32::from_rgb(242, 122, 122),
                    format!("Request cannot be prepared: {error}"),
                );
            }
        }
    }
}

pub(in crate::ui) struct SummaryCache {
    draft: pocketfox_core::HttpRequestDraft,
    scopes: pocketfox_core::VariableScopes,
    result: Result<(usize, String, Option<String>), String>,
}

fn same_draft(draft: &pocketfox_core::HttpRequestDraft, state: &RequestDocument) -> bool {
    use pocketfox_core::RequestBodyDraft;
    let source = state
        .body_texts
        .get(&state.body_mode)
        .map(String::as_str)
        .unwrap_or_default();
    let same_body = match (&draft.body, state.body_mode) {
        (RequestBodyDraft::None, RequestBodyMode::None) => true,
        (RequestBodyDraft::Json(text), RequestBodyMode::Json)
        | (RequestBodyDraft::Xml(text), RequestBodyMode::Xml)
        | (RequestBodyDraft::Html(text), RequestBodyMode::Html)
        | (RequestBodyDraft::Text(text), RequestBodyMode::Text) => text == source,
        (RequestBodyDraft::RawText { text, content_type }, RequestBodyMode::Raw) => {
            text == source && content_type.as_ref() == Some(&state.body_content_type)
        }
        (
            RequestBodyDraft::Graphql {
                document,
                variables,
                operation_name,
            },
            RequestBodyMode::Graphql,
        ) => {
            document == source
                && variables == &state.graphql_variables
                && operation_name == &state.graphql_operation_name
        }
        (RequestBodyDraft::FormUrlEncoded(fields), RequestBodyMode::FormUrlEncoded) => {
            fields == &state.form_fields
        }
        _ => false,
    };
    same_body
        && draft.method == state.method
        && draft.url == state.url_input
        && draft.path_params == state.path_params
        && draft.query_params == state.params
        && draft.headers == state.headers
        && draft.authorization == state.authorization_draft()
}

fn body_summary(state: &mut RequestDocument) -> Result<(usize, String, Option<String>), String> {
    let scopes = state.variable_scopes();
    if let Some(cached) = &state.body_summary_cache
        && same_draft(&cached.draft, state)
        && cached.scopes == scopes
    {
        return cached.result.clone();
    }
    let draft = state.http_request_draft();
    let result = state.prepare_http_request().map(|prepared| {
        let size = prepared
            .request
            .body
            .as_ref()
            .map(|body| body.0.len())
            .unwrap_or_default();
        let content_type = prepared
            .request
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case("content-type"))
            .map(|header| String::from_utf8_lossy(&header.value).into_owned())
            .unwrap_or_else(|| "no Content-Type".into());
        (size, content_type, prepared.content_type_warning)
    });
    state.body_summary_cache = Some(SummaryCache {
        draft,
        scopes,
        result: result.clone(),
    });
    result
}

fn render_form_urlencoded_preview(ui: &mut egui::Ui, state: &RequestDocument) {
    egui::CollapsingHeader::new("Raw body preview")
        .id_salt(("form-urlencoded-preview", state.id))
        .default_open(false)
        .show(ui, |ui| match form_urlencoded_wire_preview(state) {
            Ok((body, size_bytes)) => {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{size_bytes} bytes"))
                            .small()
                            .color(MUTED),
                    );
                    if ui.small_button("Copy body").clicked() {
                        ui.ctx().copy_text(body.clone());
                    }
                });
                let mut display = body;
                ui.add(
                    egui::TextEdit::multiline(&mut display)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .interactive(false),
                );
            }
            Err(error) => {
                ui.colored_label(Color32::from_rgb(242, 122, 122), error);
            }
        });
}

fn form_urlencoded_wire_preview(state: &RequestDocument) -> Result<(String, usize), String> {
    form_urlencoded_preview_text(state.form_urlencoded_body_preview()?)
}

fn form_urlencoded_preview_text(bytes: Vec<u8>) -> Result<(String, usize), String> {
    let size_bytes = bytes.len();
    let text = String::from_utf8(bytes)
        .map_err(|error| format!("form-urlencoded preview is not UTF-8: {error}"))?;
    Ok((text, size_bytes))
}

fn body_mode_group(mode: RequestBodyMode) -> BodyModeGroup {
    match mode {
        RequestBodyMode::None => BodyModeGroup::None,
        RequestBodyMode::Graphql => BodyModeGroup::Graphql,
        RequestBodyMode::FormUrlEncoded => BodyModeGroup::FormUrlEncoded,
        RequestBodyMode::Multipart => BodyModeGroup::Multipart,
        RequestBodyMode::Binary => BodyModeGroup::Binary,
        _ => BodyModeGroup::Raw,
    }
}

fn mode_for_body_group(
    group: BodyModeGroup,
    current_mode: RequestBodyMode,
    last_raw_mode: RequestBodyMode,
) -> RequestBodyMode {
    match group {
        BodyModeGroup::None => RequestBodyMode::None,
        BodyModeGroup::Graphql => RequestBodyMode::Graphql,
        BodyModeGroup::FormUrlEncoded => RequestBodyMode::FormUrlEncoded,
        BodyModeGroup::Multipart => RequestBodyMode::Multipart,
        BodyModeGroup::Binary => RequestBodyMode::Binary,
        BodyModeGroup::Raw if body_mode_group(current_mode) == BodyModeGroup::Raw => current_mode,
        BodyModeGroup::Raw => last_raw_mode,
    }
}

fn body_mode_hint(mode: RequestBodyMode) -> &'static str {
    match mode {
        RequestBodyMode::Json => "JSON request body",
        RequestBodyMode::Graphql => "GraphQL document",
        RequestBodyMode::Xml => "XML request body",
        RequestBodyMode::Html => "HTML request body",
        RequestBodyMode::Text => "Text request body",
        RequestBodyMode::Raw => "Raw request body",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::beautify_body;
    use super::{
        BodyModeGroup, body_mode_group, form_urlencoded_preview_text, mode_for_body_group, render,
        request_body_syntax,
    };
    use crate::ui::state::RequestDocument;
    use eframe::egui;
    use pocketfox_core::{
        Application, AuthorizationDraft, HttpRequestDraft, NameValue, RequestBodyDraft,
        RequestBodyMode, prepare_http_request,
    };
    use std::sync::Arc;

    fn render_body_document(document: &mut RequestDocument) {
        let context = egui::Context::default();
        let mut output = context.run_ui(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| render(ui, document));
        });
        output.textures_delta.clear();
    }

    #[test]
    fn selecting_graphql_changes_only_get_to_post_once() {
        let app = Arc::new(Application::new().unwrap());
        let mut document = RequestDocument::new(1, app);
        document.method = "GET".into();
        super::set_body_mode(&mut document, RequestBodyMode::Graphql);
        assert_eq!(document.method, "POST");
        document.method = "PATCH".into();
        super::set_body_mode(&mut document, RequestBodyMode::Graphql);
        assert_eq!(document.method, "PATCH");
        super::set_body_mode(&mut document, RequestBodyMode::None);
        super::set_body_mode(&mut document, RequestBodyMode::Graphql);
        assert_eq!(document.method, "PATCH");
    }

    #[test]
    fn body_modes_follow_postman_groups_and_keep_raw_subtype() {
        assert_eq!(body_mode_group(RequestBodyMode::None), BodyModeGroup::None);
        assert_eq!(
            body_mode_group(RequestBodyMode::FormUrlEncoded),
            BodyModeGroup::FormUrlEncoded
        );
        assert_eq!(
            body_mode_group(RequestBodyMode::Multipart),
            BodyModeGroup::Multipart
        );
        assert_eq!(body_mode_group(RequestBodyMode::Json), BodyModeGroup::Raw);

        assert_eq!(
            mode_for_body_group(
                BodyModeGroup::Raw,
                RequestBodyMode::None,
                RequestBodyMode::Text
            ),
            RequestBodyMode::Text
        );
        assert_eq!(
            mode_for_body_group(
                BodyModeGroup::Raw,
                RequestBodyMode::Json,
                RequestBodyMode::Text
            ),
            RequestBodyMode::Json
        );
        assert_eq!(
            mode_for_body_group(
                BodyModeGroup::FormUrlEncoded,
                RequestBodyMode::Json,
                RequestBodyMode::Json
            ),
            RequestBodyMode::FormUrlEncoded
        );
        assert_eq!(
            mode_for_body_group(
                BodyModeGroup::Multipart,
                RequestBodyMode::Json,
                RequestBodyMode::Json
            ),
            RequestBodyMode::Multipart
        );
        assert_eq!(
            mode_for_body_group(
                BodyModeGroup::Raw,
                RequestBodyMode::FormUrlEncoded,
                RequestBodyMode::Json
            ),
            RequestBodyMode::Json
        );
    }

    #[test]
    fn request_body_editors_select_matching_syntax_highlighters() {
        assert_eq!(
            request_body_syntax(RequestBodyMode::Json),
            Some(crate::ui::state::ResponseBodyView::Pretty)
        );
        assert_eq!(
            request_body_syntax(RequestBodyMode::Xml),
            Some(crate::ui::state::ResponseBodyView::XmlPretty)
        );
        assert_eq!(
            request_body_syntax(RequestBodyMode::Html),
            Some(crate::ui::state::ResponseBodyView::HtmlSource)
        );
        assert_eq!(
            request_body_syntax(RequestBodyMode::Text),
            Some(crate::ui::state::ResponseBodyView::Text)
        );
        assert_eq!(
            request_body_syntax(RequestBodyMode::Raw),
            Some(crate::ui::state::ResponseBodyView::Text)
        );
    }

    #[test]
    fn beautify_formats_valid_body_and_preserves_invalid_input() {
        for (mode, source) in [
            (RequestBodyMode::Json, r#"{"name":"Fox","active":true}"#),
            (RequestBodyMode::Xml, "<root><value>Fox</value></root>"),
        ] {
            let mut body = source.to_owned();
            assert!(beautify_body(&mut body, mode));
            assert!(body.contains('\n'));
            let mut invalid = "{broken".to_owned();
            assert!(!beautify_body(&mut invalid, mode));
            assert_eq!(invalid, "{broken");
        }
    }

    #[test]
    fn text_body_editor_keeps_crlf_source_unchanged_during_render() {
        let source = "line one\r\nline two\r\n";
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.body_mode = RequestBodyMode::Text;
        document
            .body_texts
            .insert(RequestBodyMode::Text, source.into());

        render_body_document(&mut document);

        assert_eq!(document.body_texts[&RequestBodyMode::Text], source);
    }

    #[test]
    fn body_summary_tracks_body_headers_and_variable_changes() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input = "https://example.test/".into();
        document.body_mode = RequestBodyMode::Text;
        document
            .body_texts
            .insert(RequestBodyMode::Text, "{{value}}".into());
        assert!(super::body_summary(&mut document).is_err());
        document
            .script_variables
            .insert("value".into(), "Fox".into());
        assert_eq!(super::body_summary(&mut document).unwrap().0, 3);
        assert_eq!(super::body_summary(&mut document).unwrap().0, 3);
        document
            .script_variables
            .insert("value".into(), "Longer".into());
        assert_eq!(super::body_summary(&mut document).unwrap().0, 6);
        document
            .body_texts
            .insert(RequestBodyMode::Text, "Hello".into());
        document
            .headers
            .push(NameValue::new("Content-Type", "application/custom"));
        let (size, content_type, warning) = super::body_summary(&mut document).unwrap();
        assert_eq!(size, 5);
        assert_eq!(content_type, "application/custom");
        assert!(warning.is_some());
    }

    #[test]
    fn validation_cache_tracks_edits_and_body_mode() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.body_mode = RequestBodyMode::Json;
        document
            .body_texts
            .insert(RequestBodyMode::Json, "{broken".into());
        render_body_document(&mut document);
        assert!(matches!(
            document.body_validation_cache,
            Some((RequestBodyMode::Json, _, true))
        ));
        document
            .body_texts
            .insert(RequestBodyMode::Json, "{}".into());
        render_body_document(&mut document);
        assert!(matches!(
            document.body_validation_cache,
            Some((RequestBodyMode::Json, _, false))
        ));
        document.body_mode = RequestBodyMode::Xml;
        document
            .body_texts
            .insert(RequestBodyMode::Xml, "<broken>".into());
        render_body_document(&mut document);
        assert!(matches!(
            document.body_validation_cache,
            Some((RequestBodyMode::Xml, _, true))
        ));
    }

    #[test]
    fn form_urlencoded_preview_matches_the_prepared_request_body() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::FormUrlEncoded(vec![
                NameValue::new("tag", "two words"),
                NameValue::new("tag", "a&b"),
            ]),
        })
        .unwrap();

        assert_eq!(
            form_urlencoded_preview_text(prepared.request.body.unwrap().0).unwrap(),
            ("tag=two+words&tag=a%26b".into(), 23)
        );
    }
}

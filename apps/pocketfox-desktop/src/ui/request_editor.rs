use eframe::egui::{self, Color32, RichText};
use pocketfox_core::compose_url_query;

mod docs;
mod settings;
mod variables;

use super::{
    state::{
        ExternalRequestChange, ExternalRequestComparison, RequestDocument, RequestTab,
        WorkbenchState,
    },
    theme::{self, MUTED},
};
mod authorization;
pub(in crate::ui) mod body;
mod code_generation;
mod fields;
mod headers;
pub(super) mod toolbar;

use authorization::render as render_authorization;
use docs::render as render_docs;
pub(super) use fields::merge_parsed_parameters;
use fields::{active_header_count, body_has_content, edit_fields, edit_path_fields};
use headers::render as render_headers;
use settings::render as render_settings;
use std::sync::mpsc;
use variables::render as render_variables;

pub(super) fn merge_path_parameters(
    parsed: Vec<pocketfox_core::NameValue>,
    existing: &[pocketfox_core::NameValue],
) -> Vec<pocketfox_core::NameValue> {
    fields::merge_path_parameters(parsed, existing)
}

pub(super) fn render_external_change_banner(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    let (change, dirty) = {
        let document = state.active_document_mut();
        (document.external_change.clone(), document.is_dirty())
    };
    if let Some(change) = change {
        egui::Frame::new()
            .fill(Color32::from_rgb(61, 48, 28))
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let message = match &change {
                        ExternalRequestChange::Modified => "This saved request changed on disk.",
                        ExternalRequestChange::Moved => "This saved request moved to another file.",
                        ExternalRequestChange::Unavailable(_) => {
                            "This saved request is no longer available on disk."
                        }
                    };
                    ui.colored_label(Color32::from_rgb(255, 218, 150), message);
                    if let ExternalRequestChange::Unavailable(error) = &change {
                        ui.label(RichText::new(error).small().color(MUTED));
                    }
                    if dirty {
                        if matches!(
                            change,
                            ExternalRequestChange::Modified | ExternalRequestChange::Moved
                        ) && ui.button("Compare versions").clicked()
                        {
                            state.open_active_external_comparison();
                        }
                        if ui.button("Save local copy…").clicked() {
                            state.save_active_external_change_as_copy();
                        }
                        if matches!(
                            change,
                            ExternalRequestChange::Modified | ExternalRequestChange::Moved
                        ) && ui.button("Reload and discard local edits…").clicked()
                        {
                            state.active_document_mut().confirm_external_reload = true;
                        }
                        ui.label("Unsaved local edits are still in this tab.");
                    } else if matches!(
                        change,
                        ExternalRequestChange::Modified | ExternalRequestChange::Moved
                    ) && ui.button("Reload from disk").clicked()
                    {
                        state.reload_active_request_from_disk();
                    } else if matches!(change, ExternalRequestChange::Unavailable(_))
                        && ui.button("Save as new request…").clicked()
                    {
                        state.save_active_external_change_as_copy();
                    }
                });
            });
    }
}

pub(super) fn render_external_dialogs(context: &egui::Context, state: &mut WorkbenchState) {
    let document = state.active_document_mut();
    if document.confirm_external_reload {
        let title = document.title.clone();
        let mut confirm = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("discard-local-edits"))
            .frame(theme::dialog_frame())
            .show(context, |ui| {
                ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 400.0));
                ui.heading("Discard local edits?");
                ui.add_space(12.0);
                ui.label(format!(
                    "Reload ‘{title}’ from disk and discard the unsaved edits in this tab?"
                ));
                ui.add_space(16.0);
                ui.horizontal_wrapped(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        confirm = ui.button("Reload from disk").clicked();
                        cancel = ui.button("Cancel").clicked();
                    });
                });
            });
        if confirm {
            state.reload_active_request_from_disk();
        } else if cancel
            || context
                .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            state.active_document_mut().confirm_external_reload = false;
        }
    }
    render_external_comparison(context, state);
}

fn render_external_comparison(context: &egui::Context, state: &mut WorkbenchState) {
    let document = state.active_document_mut();
    let Some(comparison) = &mut document.external_comparison else {
        return;
    };
    let mut close = false;
    let width = (context.content_rect().width() - 64.0).clamp(220.0, 1000.0);
    let compact = width < 640.0;
    let height = (context.content_rect().height() - 190.0).clamp(64.0, 560.0);
    egui::Modal::new(egui::Id::unique("compare-request-versions"))
        .frame(theme::dialog_frame())
        .show(context, |ui| {
            ui.set_width(width);
            ui.heading("Compare request versions");
            ui.add_space(8.0);
            ui.label("Read-only comparison. Choose which values to reveal before inspecting them.");
            ui.checkbox(
                &mut comparison.reveal_sensitive,
                "Reveal headers, auth, query values, body and scripts",
            );
            if let Err(error) = &comparison.local {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!("Could not prepare local draft: {error}"),
                );
            }
            if let Err(error) = &comparison.disk {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!("Could not load disk version: {error}"),
                );
            }
            let rows = comparison_rows(comparison);
            egui::ScrollArea::vertical()
                .id_salt("comparison-table")
                .max_height(height)
                .show(ui, |ui| {
                    if compact {
                        for row in &rows {
                            ui.strong(row.label);
                            for (label, value, changed) in [
                                ("Base", &row.base, row.base_changed),
                                ("Local draft", &row.local, row.local_changed),
                                ("Disk version", &row.disk, row.disk_changed),
                            ] {
                                ui.label(label);
                                let value = comparison_display_value(
                                    value,
                                    changed,
                                    row.protected,
                                    comparison.reveal_sensitive,
                                );
                                ui.add(egui::Label::new(RichText::new(value).monospace()).wrap());
                            }
                            ui.separator();
                        }
                        return;
                    }
                    egui::Grid::new("external-request-comparison")
                        .striped(true)
                        .min_col_width(140.0)
                        .show(ui, |ui| {
                            ui.strong("Field");
                            ui.strong("Base");
                            ui.strong("Local draft");
                            ui.strong("Disk version");
                            ui.end_row();
                            for row in rows {
                                ui.label(row.label);
                                for (column, (value, changed)) in [
                                    (&row.base, row.base_changed),
                                    (&row.local, row.local_changed),
                                    (&row.disk, row.disk_changed),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    let value = comparison_display_value(
                                        value,
                                        changed,
                                        row.protected,
                                        comparison.reveal_sensitive,
                                    );
                                    egui::ScrollArea::vertical()
                                        .id_salt(("comparison-value", row.label, column))
                                        .max_height(90.0)
                                        .show(ui, |ui| {
                                            ui.set_width((width / 4.0 - 18.0).max(100.0));
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(value).monospace(),
                                                )
                                                .wrap(),
                                            );
                                        });
                                }
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.button("Close").clicked();
            });
        });
    if close || context.input(|input| input.key_pressed(egui::Key::Escape)) {
        document.external_comparison = None;
    }
}

struct ComparisonRow {
    label: &'static str,
    base: String,
    local: String,
    disk: String,
    protected: bool,
    base_changed: bool,
    local_changed: bool,
    disk_changed: bool,
}

fn comparison_display_value(
    value: &str,
    changed: bool,
    protected: bool,
    reveal_sensitive: bool,
) -> &str {
    if protected && !reveal_sensitive {
        if changed {
            "Changed · hidden"
        } else {
            "Unchanged · hidden"
        }
    } else {
        value
    }
}

fn comparison_rows(comparison: &ExternalRequestComparison) -> Vec<ComparisonRow> {
    let local = match &comparison.local {
        Ok(request) => request,
        Err(_) => return Vec::new(),
    };
    let disk = match &comparison.disk {
        Ok(request) => request,
        Err(_) => return Vec::new(),
    };
    let mut rows = Vec::new();
    macro_rules! add_row {
        ($label:literal, $field:ident, $protected:expr, $format:expr) => {{
            let base = $format(&comparison.base.$field);
            let local = $format(&local.$field);
            let disk = $format(&disk.$field);
            if base != local || local != disk {
                rows.push(ComparisonRow {
                    label: $label,
                    base_changed: base != local,
                    local_changed: local != disk,
                    disk_changed: base != disk,
                    base,
                    local,
                    disk,
                    protected: $protected,
                });
            }
        }};
    }
    add_row!("Name", name, false, |value: &String| value.clone());
    add_row!("Description", description, false, |value: &String| value
        .clone());
    add_row!("Tags", tags, false, |value: &Vec<String>| value.join(", "));
    add_row!("Method", method, false, |value: &String| value.clone());
    add_row!("URL", url, true, |value: &String| value.clone());
    add_row!("Path parameters", path_params, true, display_name_values);
    add_row!("Query parameters", query_params, true, display_name_values);
    add_row!("Headers", headers, true, display_name_values);
    add_row!("Authorization", authorization, true, display_authorization);
    add_row!("Body", body, true, display_request_body);
    add_row!(
        "Pre-request script",
        pre_request_script,
        true,
        |value: &String| value.clone()
    );
    add_row!(
        "Post-response script",
        post_response_script,
        true,
        |value: &String| value.clone()
    );
    add_row!("Timeout", timeout_ms, false, |value: &Option<u64>| {
        value.map_or_else(|| "Default".into(), |value| format!("{value} ms"))
    });
    add_row!(
        "Follow redirects",
        follow_redirects,
        false,
        display_optional_bool
    );
    add_row!(
        "Maximum redirects",
        max_redirects,
        false,
        |value: &Option<usize>| {
            value.map_or_else(|| "Default".into(), |value| value.to_string())
        }
    );
    add_row!(
        "Verify TLS certificates",
        verify_tls_certificates,
        false,
        display_optional_bool
    );
    add_row!(
        "Strip sensitive headers on cross-origin redirects",
        strip_sensitive_headers_on_cross_origin,
        false,
        display_optional_bool
    );
    add_row!(
        "Additional sensitive headers",
        additional_sensitive_headers,
        false,
        |value: &Vec<String>| value.join(", ")
    );
    add_row!("Record history", record_history, false, |value: &bool| {
        if *value { "On" } else { "Off" }.into()
    });
    rows
}

fn display_name_values(values: &[pocketfox_core::NameValue]) -> String {
    if values.is_empty() {
        return "None".into();
    }
    values
        .iter()
        .map(|field| {
            format!(
                "{}: {}{}",
                field.name,
                field.value,
                if field.enabled { "" } else { " (disabled)" }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn display_authorization(authorization: &pocketfox_core::AuthorizationDraft) -> String {
    use pocketfox_core::AuthorizationDraft;
    match authorization {
        AuthorizationDraft::None => "No Auth".into(),
        AuthorizationDraft::Bearer { token } => format!("Bearer Token\n{token}"),
        AuthorizationDraft::Basic { username, password } => {
            format!("Basic Auth\nUsername: {username}\nPassword: {password}")
        }
        AuthorizationDraft::ApiKey {
            name,
            value,
            placement,
        } => format!("API Key\n{name}: {value}\nAdded to: {placement:?}"),
        AuthorizationDraft::Custom {
            name,
            value,
            placement,
        } => format!("Custom\n{name}: {value}\nAdded to: {placement:?}"),
        AuthorizationDraft::Unsupported { kind, .. } => {
            format!("Unsupported authorization scheme: {kind}")
        }
    }
}

fn display_request_body(body: &pocketfox_core::SavedRequestBody) -> String {
    use pocketfox_core::SavedRequestBody;
    match body {
        SavedRequestBody::Empty => "No body".into(),
        SavedRequestBody::Raw { text, content_type } => {
            format!("{content_type} · {} bytes\n{text}", text.len())
        }
        SavedRequestBody::Graphql { document, .. } => {
            format!("GraphQL · {} characters", document.chars().count())
        }
        SavedRequestBody::FormUrlEncoded(fields) => {
            format!("Form URL Encoded\n{}", display_name_values(fields))
        }
        SavedRequestBody::Multipart(fields) => {
            let names = fields
                .iter()
                .map(|field| {
                    format!(
                        "{}: {}",
                        field.name,
                        if field.enabled { "On" } else { "Off" }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("Multipart\n{names}")
        }
        SavedRequestBody::BinaryFile { content_type, .. } => {
            format!("Binary file · {content_type}")
        }
    }
}

fn display_optional_bool(value: &Option<bool>) -> String {
    match value {
        Some(true) => "On".into(),
        Some(false) => "Off".into(),
        None => "Default".into(),
    }
}

pub(super) fn render_dry_run(context: &egui::Context, workbench: &mut WorkbenchState) {
    let state = workbench.active_document_mut();
    if !state.dry_run_open {
        return;
    }
    let mut open = state.dry_run_open;
    egui::Modal::new(egui::Id::unique("dry-run-preview"))
        .frame(theme::dialog_frame())
        .show(context, |ui| {
            ui.set_width((context.content_rect().width() - 64.0).clamp(220.0, 760.0));
            ui.horizontal_wrapped(|ui| {
                ui.heading("Dry Run · prepared request");
                if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    open = false;
                }
            });
            ui.label("This preview does not send a request or run scripts.");
            ui.checkbox(
                &mut state.dry_run_reveal,
                "Reveal path and query values, sensitive headers and body",
            );
            match state.prepare_http_request() {
                Ok(mut prepared) => {
                    state.apply_transport_settings(&mut prepared.request);
                    let (mut preview, validation_error) =
                        dry_run_prepared_preview(&prepared, state.dry_run_reveal);
                    if let Some(error) = validation_error {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    }
                    let has_files = match &preview.body {
                        pocketfox_core::PreviewBody::File { .. } => true,
                        pocketfox_core::PreviewBody::Multipart { parts } => {
                            parts.iter().any(|part| part.file_path.is_some())
                        }
                        _ => false,
                    };
                    if has_files {
                        preview = dry_run_preview_with_checksums(state, preview, ui.ctx());
                        if state
                            .ready_dry_run_checksum
                            .as_ref()
                            .is_none_or(|(key, _)| key != &preview_key(&preview))
                        {
                            ui.label("Calculating file SHA-256…");
                        }
                    }
                    let curl = preview.curl_command();
                    if ui
                        .button(if state.dry_run_reveal {
                            "Copy cURL with revealed values"
                        } else {
                            "Copy redacted cURL"
                        })
                        .clicked()
                    {
                        ui.ctx().copy_text(curl.command.clone());
                    }
                    egui::ScrollArea::vertical()
                        .max_height((context.content_rect().height() - 190.0).clamp(60.0, 700.0))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(preview.to_string()).monospace(),
                                )
                                .selectable(true),
                            );
                            ui.separator();
                            ui.label(egui::RichText::new("cURL command").strong());
                            ui.add(
                                egui::Label::new(egui::RichText::new(&curl.command).monospace())
                                    .selectable(true),
                            );
                            for warning in &curl.warnings {
                                ui.colored_label(egui::Color32::YELLOW, warning);
                            }
                        });
                }
                Err(error) => {
                    ui.colored_label(egui::Color32::LIGHT_RED, error);
                    ui.separator();
                    ui.label("Partial request plan (not sent)");
                    let plan = state.partial_request_plan(state.dry_run_reveal);
                    let plan_has_files = plan.body.file_parts > 0;
                    let plan = dry_run_partial_plan_with_checksums(state, plan, ui.ctx());
                    if plan_has_files
                        && state.workspace_root.is_some()
                        && state
                            .ready_dry_run_partial_checksum
                            .as_ref()
                            .is_none_or(|(key, _)| {
                                key != &state.partial_request_plan(state.dry_run_reveal)
                            })
                    {
                        ui.label("Calculating file SHA-256…");
                    }
                    egui::ScrollArea::vertical()
                        .max_height((context.content_rect().height() - 190.0).clamp(60.0, 700.0))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(plan.to_string()).monospace())
                                    .selectable(true),
                            );
                        });
                }
            }
        });
    state.dry_run_open = open;
    if !open {
        state.pending_dry_run_checksum = None;
        state.ready_dry_run_checksum = None;
        state.pending_dry_run_partial_checksum = None;
        state.ready_dry_run_partial_checksum = None;
    }
}

fn dry_run_prepared_preview(
    prepared: &pocketfox_core::PreparedHttpRequest,
    reveal: bool,
) -> (pocketfox_core::RequestPreview, Option<String>) {
    let validation_error = prepared.validate().err().map(|error| error.to_string());
    (
        pocketfox_core::RequestPreview::from_prepared_with_reveal(prepared, reveal),
        validation_error,
    )
}

fn preview_key(preview: &pocketfox_core::RequestPreview) -> pocketfox_core::RequestPreview {
    let mut key = preview.clone();
    match &mut key.body {
        pocketfox_core::PreviewBody::File { sha256, .. } => *sha256 = None,
        pocketfox_core::PreviewBody::Multipart { parts } => {
            for part in parts {
                part.file_size_bytes = None;
                part.sha256 = None;
            }
        }
        _ => {}
    }
    key.warnings.retain(|warning| !warning.contains("SHA-256"));
    key
}

fn dry_run_preview_with_checksums(
    state: &mut RequestDocument,
    preview: pocketfox_core::RequestPreview,
    context: &egui::Context,
) -> pocketfox_core::RequestPreview {
    let key = preview_key(&preview);
    if let Some((ready_key, ready)) = &state.ready_dry_run_checksum
        && ready_key == &key
    {
        return ready.clone();
    }
    if let Some((pending_key, receiver)) = &state.pending_dry_run_checksum {
        match receiver.try_recv() {
            Ok(ready) => {
                let completed_key = pending_key.clone();
                state.pending_dry_run_checksum = None;
                if completed_key == key {
                    state.ready_dry_run_checksum = Some((key, ready.clone()));
                    return ready;
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => state.pending_dry_run_checksum = None,
            Err(mpsc::TryRecvError::Empty) => return preview,
        }
    }
    if state.pending_dry_run_checksum.is_none() {
        let (sender, receiver) = mpsc::channel();
        let worker_key = key.clone();
        let worker_preview = preview.clone();
        let context = context.clone();
        std::thread::spawn(move || {
            let _ = sender.send(worker_preview.with_file_checksums());
            context.request_repaint();
        });
        state.pending_dry_run_checksum = Some((worker_key, receiver));
    }
    preview
}

fn dry_run_partial_plan_with_checksums(
    state: &mut RequestDocument,
    plan: pocketfox_core::PartialRequestPlan,
    context: &egui::Context,
) -> pocketfox_core::PartialRequestPlan {
    if plan.body.file_parts == 0 {
        return plan;
    }
    if let Some((ready_key, ready)) = &state.ready_dry_run_partial_checksum
        && ready_key == &plan
    {
        return ready.clone();
    }
    if let Some((pending_key, receiver)) = &state.pending_dry_run_partial_checksum {
        match receiver.try_recv() {
            Ok(ready) => {
                let completed_key = pending_key.clone();
                state.pending_dry_run_partial_checksum = None;
                if completed_key == plan {
                    state.ready_dry_run_partial_checksum = Some((plan, ready.clone()));
                    return ready;
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                state.pending_dry_run_partial_checksum = None;
            }
            Err(mpsc::TryRecvError::Empty) => return plan,
        }
    }
    if state.pending_dry_run_partial_checksum.is_none()
        && let Some(workspace_root) = state.workspace_root.clone()
    {
        let collection_path = state
            .collection_path
            .clone()
            .unwrap_or_else(|| workspace_root.clone());
        let (sender, receiver) = mpsc::channel();
        let worker_plan = plan.clone();
        let worker_context = context.clone();
        std::thread::spawn(move || {
            let _ = sender.send(worker_plan.with_file_checksums(workspace_root, collection_path));
            worker_context.request_repaint();
        });
        state.pending_dry_run_partial_checksum = Some((plan.clone(), receiver));
    }
    plan
}

pub(super) fn render_code_generation(context: &egui::Context, workbench: &mut WorkbenchState) {
    code_generation::render(context, workbench);
}

pub(super) fn render_editor(ui: &mut egui::Ui, state: &mut WorkbenchState) {
    let active_index = state.active_document_index();
    {
        let state = state.active_document_mut();
        let header_count = active_header_count(&state.headers);
        let body_has_content = body_has_content(
            state.body_mode,
            state
                .body_texts
                .get(&state.body_mode)
                .map(String::as_str)
                .unwrap_or_default(),
            &state.form_fields,
            &state.multipart_fields,
            state.binary_file.is_some(),
        );
        render_editor_tabs(ui, state, header_count, body_has_content);
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("request-editor-content", state.id, state.request_tab))
            .auto_shrink([false, false])
            .show(ui, |ui| match state.request_tab {
                RequestTab::Docs => render_docs(ui, state),
                RequestTab::Params => {
                    if !state.path_params.is_empty() {
                        ui.push_id("path-params", |ui| {
                            edit_path_fields(ui, &mut state.path_params)
                        });
                        ui.separator();
                    }
                    let changed = edit_fields(
                        ui,
                        &mut state.params,
                        &mut state.params_bulk_edit,
                        &mut state.params_bulk_text,
                        "Query Params",
                        "params",
                    );
                    if changed && let Ok(url) = compose_url_query(&state.url, &state.params) {
                        state.url_input = url;
                    }
                }
                RequestTab::Headers => render_headers(ui, state),
                RequestTab::Authorization => render_authorization(ui, state),
                RequestTab::Scripts => super::script_editor::render(ui, state),
                RequestTab::Settings => render_settings(ui, state),
                RequestTab::Variables => render_variables(ui, state),
                RequestTab::Body => body::render(ui, state),
            });
    }
    state.apply_pending_variable_scope_update(active_index);
}

fn render_editor_tabs(
    ui: &mut egui::Ui,
    state: &mut RequestDocument,
    header_count: usize,
    body_has_content: bool,
) {
    let tabs = [
        ("Docs".to_owned(), RequestTab::Docs),
        ("Params".to_owned(), RequestTab::Params),
        ("Authorization".to_owned(), RequestTab::Authorization),
        (format!("Headers ({header_count})"), RequestTab::Headers),
        ("Body".to_owned(), RequestTab::Body),
        ("Scripts".to_owned(), RequestTab::Scripts),
        ("Settings".to_owned(), RequestTab::Settings),
        (
            format!("Variables ({})", state.variable_scopes().names().len()),
            RequestTab::Variables,
        ),
    ];
    let font = egui::TextStyle::Button.resolve(ui.style());
    let widths: Vec<_> = tabs
        .iter()
        .map(|(label, tab)| {
            let width = ui
                .painter()
                .layout_no_wrap(label.clone(), font.clone(), MUTED)
                .size()
                .x
                + ui.spacing().button_padding.x * 2.0;
            if matches!(tab, RequestTab::Body | RequestTab::Scripts) {
                width.max(58.0)
            } else {
                width
            }
        })
        .collect();
    let spacing = ui.spacing().item_spacing.x;
    let total = widths.iter().sum::<f32>() + spacing * (tabs.len() as f32 - 1.0) + 2.0;
    let overflow = total > ui.available_width();
    let visible = if overflow {
        fitting_editor_tabs(
            &widths,
            spacing,
            (ui.available_width() - 42.0).max(0.0),
            tabs.iter()
                .position(|(_, tab)| *tab == state.request_tab)
                .unwrap_or(0),
        )
    } else {
        (0..tabs.len()).collect()
    };
    ui.horizontal(|ui| {
        for index in visible {
            let (label, tab) = &tabs[index];
            let selected = state.request_tab == *tab;
            if *tab == RequestTab::Body {
                tab_button_with_dot(ui, label, selected, body_has_content, false, || {
                    state.request_tab = *tab;
                });
            } else if *tab == RequestTab::Scripts {
                let has_scripts = !state.pre_request_script.trim().is_empty()
                    || !state.post_response_script.trim().is_empty();
                tab_button_with_dot(ui, label, selected, has_scripts, false, || {
                    state.request_tab = *tab;
                });
            } else {
                tab_button(ui, label, selected, false, || state.request_tab = *tab);
            }
        }
        if overflow {
            let focus_id = ui.make_persistent_id("editor-section-menu-focus");
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = 34.0;
                let menu = ui.menu_button(egui::RichText::new("»").size(16.0), |ui| {
                    let choices: Vec<_> = tabs
                        .iter()
                        .map(|(label, tab)| (label.as_str(), state.request_tab == *tab))
                        .collect();
                    if let Some(index) = super::theme::menu_choices(ui, &choices, focus_id) {
                        state.request_tab = tabs[index].1;
                        ui.close();
                    }
                });
                if menu.inner.is_none() {
                    ui.ctx().data_mut(|data| data.remove::<usize>(focus_id));
                }
                menu.response.on_hover_text("More editor tabs");
            });
        }
    });
}

fn fitting_editor_tabs(
    widths: &[f32],
    spacing: f32,
    available: f32,
    selected: usize,
) -> Vec<usize> {
    let mut visible = Vec::new();
    let mut used = 0.0;
    for (index, width) in widths.iter().enumerate() {
        let next = used + width + if visible.is_empty() { 0.0 } else { spacing };
        if next > available {
            break;
        }
        visible.push(index);
        used = next;
    }
    if selected < widths.len() && !visible.contains(&selected) && widths[selected] <= available {
        while used + if visible.is_empty() { 0.0 } else { spacing } + widths[selected] > available {
            let Some(last) = visible.pop() else { break };
            used -= widths[last] + if visible.is_empty() { 0.0 } else { spacing };
        }
        visible.push(selected);
    }
    visible
}

fn tab_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    reveal_selection: bool,
    clicked: impl FnOnce(),
) {
    let response = super::theme::section_tab(ui, label, selected, None);
    if selected && reveal_selection {
        ui.scroll_to_rect(response.rect, None);
    }
    if response.clicked() {
        clicked();
    }
}

fn tab_button_with_dot(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    show_dot: bool,
    reveal_selection: bool,
    clicked: impl FnOnce(),
) {
    let response = super::theme::section_tab(ui, label, selected, Some(show_dot));
    if selected && reveal_selection {
        ui.scroll_to_rect(response.rect, None);
    }
    if response.clicked() {
        clicked();
    }
}

pub(super) fn method_color(method: &str) -> Color32 {
    match method.to_ascii_uppercase().as_str() {
        "GET" | "HEAD" => Color32::from_rgb(91, 190, 135),
        "POST" => Color32::from_rgb(231, 178, 76),
        "PUT" => Color32::from_rgb(92, 163, 222),
        "PATCH" => Color32::from_rgb(178, 143, 227),
        "DELETE" => Color32::from_rgb(230, 111, 111),
        "OPTIONS" => Color32::from_rgb(224, 105, 174),
        _ => Color32::from_rgb(169, 174, 183),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn method_colors_are_shared_across_request_controls() {
        use super::method_color;

        assert_eq!(method_color("HEAD"), method_color("get"));
        assert_ne!(method_color("OPTIONS"), method_color("TRACE"));
    }

    #[test]
    fn preview_dialogs_render_without_the_editor_panel_and_close_on_escape() {
        use super::{render_code_generation, render_dry_run};
        use crate::ui::state::WorkbenchState;
        use eframe::egui;

        for code_generation in [false, true] {
            let context = egui::Context::default();
            let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
            if code_generation {
                state.active_document_mut().code_generation_open = true;
            } else {
                state.active_document_mut().dry_run_open = true;
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 400.0),
                )),
                ..Default::default()
            };
            let title = if code_generation {
                "Code snippet"
            } else {
                "Dry Run · prepared request"
            };
            let mut title_visible = false;
            for _ in 0..4 {
                let output = context.run_ui(input.clone(), |ui| {
                    if code_generation {
                        render_code_generation(ui.ctx(), &mut state);
                    } else {
                        render_dry_run(ui.ctx(), &mut state);
                    }
                });
                title_visible |= output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == title));
                output.drop_without_applying_deltas();
            }
            assert!(title_visible, "missing dialog title {title}");
            let mut escape = input;
            escape.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            context
                .run_ui(escape, |ui| {
                    if code_generation {
                        render_code_generation(ui.ctx(), &mut state);
                    } else {
                        render_dry_run(ui.ctx(), &mut state);
                    }
                })
                .drop_without_applying_deltas();
            assert!(!state.active_document_mut().code_generation_open);
            assert!(!state.active_document_mut().dry_run_open);
        }
    }
    use super::super::state::{AuthScheme, Command, ShortcutMap};
    use super::{
        ExternalRequestComparison, comparison_display_value, comparison_rows,
        dry_run_partial_plan_with_checksums, dry_run_prepared_preview,
        dry_run_preview_with_checksums, fitting_editor_tabs,
    };
    use eframe::egui;

    #[test]
    fn editor_tabs_keep_independent_scroll_positions() {
        use super::super::state::{RequestTab, WorkbenchState};
        let context = egui::Context::default();
        let mut state = WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        state.active_document_mut().params = (0..60)
            .map(|i| pocketfox_core::NameValue::new(format!("key{i}"), "value"))
            .collect();
        state.active_document_mut().request_tab = RequestTab::Params;
        let frame = |state: &mut WorkbenchState, events| {
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| super::render_editor(ui, state),
            )
        };
        for _ in 0..3 {
            frame(&mut state, vec![]).drop_without_applying_deltas();
        }
        frame(
            &mut state,
            vec![
                egui::Event::PointerMoved(egui::pos2(250.0, 180.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -500.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        )
        .drop_without_applying_deltas();
        for _ in 0..15 {
            frame(&mut state, vec![]).drop_without_applying_deltas();
        }
        state.active_document_mut().request_tab = RequestTab::Settings;
        let output = frame(&mut state, vec![]);
        let visible = output.shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "TLS certificate verification" => {
                shape
                    .clip_rect
                    .contains(text.visual_bounding_rect().center())
            }
            _ => false,
        });
        output.drop_without_applying_deltas();
        assert!(visible, "settings must start at its own scroll position");
    }

    #[test]
    fn editor_tabs_fit_without_clipping_and_keep_the_selection_visible() {
        let widths = [40.0, 50.0, 90.0, 70.0];
        assert_eq!(fitting_editor_tabs(&widths, 8.0, 180.0, 0), vec![0, 1]);
        assert_eq!(fitting_editor_tabs(&widths, 8.0, 180.0, 3), vec![0, 1, 3]);
        assert_eq!(fitting_editor_tabs(&widths, 8.0, 100.0, 2), vec![2]);
        assert!(fitting_editor_tabs(&widths, 8.0, 20.0, 0).is_empty());
    }

    fn request() -> pocketfox_core::SavedRequest {
        pocketfox_core::SavedRequest {
            id: "health".into(),
            name: "Health".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/health".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: pocketfox_core::SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: Some(30_000),
            follow_redirects: Some(true),
            max_redirects: Some(10),
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: Some(true),
            additional_sensitive_headers: Vec::new(),
            record_history: true,
            snapshot: "snapshot".into(),
        }
    }

    #[test]
    fn dry_run_checksums_complete_in_background_and_discard_stale_preview() {
        let directory = std::env::temp_dir().join(format!(
            "pocketfox-dry-run-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("body.bin");
        std::fs::write(&file, b"abc").unwrap();
        let prepared = pocketfox_core::prepare_http_request(pocketfox_core::HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/one".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: pocketfox_core::RequestBodyDraft::None,
        })
        .unwrap();
        let mut first = pocketfox_core::RequestPreview::from_prepared(&prepared);
        first.body = pocketfox_core::PreviewBody::File {
            path: file.display().to_string(),
            size_bytes: 3,
            content_type: "application/octet-stream".into(),
            sha256: None,
        };
        let mut second = first.clone();
        second.url = "https://example.test/two".into();

        let mut state = crate::ui::state::RequestDocument::new(
            77,
            std::sync::Arc::new(pocketfox_core::Application::new().unwrap()),
        );
        let context = egui::Context::default();
        let _ = dry_run_preview_with_checksums(&mut state, first, &context);
        let stale_call = dry_run_preview_with_checksums(&mut state, second.clone(), &context);
        assert_eq!(stale_call.url, second.url);
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            let rendered = dry_run_preview_with_checksums(&mut state, second.clone(), &context);
            if let pocketfox_core::PreviewBody::File {
                sha256: Some(hash), ..
            } = rendered.body
            {
                assert_eq!(
                    hash,
                    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                );
                std::fs::remove_dir_all(&directory).unwrap();
                return;
            }
        }
        panic!("background checksum did not complete for the current preview");
    }

    #[test]
    fn partial_plan_checksums_complete_in_background_and_discard_stale_request() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-dry-run-partial-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = root.join("collections/demo.pfox");
        let file = collection.join("request-files/request-a/payload.bin");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"abc").unwrap();
        let mut state = crate::ui::state::RequestDocument::new(
            78,
            std::sync::Arc::new(pocketfox_core::Application::new().unwrap()),
        );
        state.workspace_root = Some(root.clone());
        state.collection_path = Some(collection);
        state.body_mode = pocketfox_core::RequestBodyMode::Binary;
        state.binary_file = Some(pocketfox_core::RequestFileReference::CollectionAsset {
            path: "request-files/request-a/payload.bin".into(),
        });
        let plan = state.partial_request_plan(false);
        let context = egui::Context::default();
        let _ = dry_run_partial_plan_with_checksums(&mut state, plan.clone(), &context);
        let mut stale = plan.clone();
        stale.url.push_str("stale");
        let _ = dry_run_partial_plan_with_checksums(&mut state, stale, &context);

        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            let enriched = dry_run_partial_plan_with_checksums(&mut state, plan.clone(), &context);
            if enriched.body.file_metadata[0].sha256.is_some() {
                assert_eq!(enriched.body.file_metadata[0].size_bytes, Some(3));
                assert_eq!(
                    enriched.body.file_metadata[0].sha256.as_deref(),
                    Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
                );
                std::fs::remove_dir_all(root).unwrap();
                return;
            }
        }
        panic!("partial plan checksum did not complete for the current request");
    }

    #[test]
    fn dry_run_keeps_the_preview_when_final_validation_fails() {
        let mut prepared = pocketfox_core::prepare_http_request(pocketfox_core::HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/items".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: pocketfox_core::RequestBodyDraft::Text("private payload".into()),
        })
        .unwrap();
        prepared
            .request
            .headers
            .push(pocketfox_core::HttpHeader::new(
                "invalid header name",
                b"value".to_vec(),
            ));

        let (preview, error) = dry_run_prepared_preview(&prepared, false);

        assert!(error.is_some_and(|message| message.contains("headers")));
        assert_eq!(preview.method, "POST");
        assert_eq!(preview.url, "https://example.test/items");
        assert!(
            preview
                .headers
                .iter()
                .any(|header| header.name == "invalid header name")
        );
        assert!(!preview.to_string().contains("private payload"));
    }

    #[test]
    fn request_document_builds_a_redacted_partial_plan_after_preparation_fails() {
        let mut document = crate::ui::state::RequestDocument::new(
            88,
            std::sync::Arc::new(pocketfox_core::Application::new().unwrap()),
        );
        document.method = "POST".into();
        document.url_input = "https://example.test/items?token=query-secret".into();
        document.headers = vec![pocketfox_core::NameValue::new("X-Api-Key", "header-secret")];
        document.auth_scheme = AuthScheme::Bearer;
        document.auth_value = "auth-secret".into();
        document.body_mode = pocketfox_core::RequestBodyMode::Json;
        document
            .body_texts
            .insert(pocketfox_core::RequestBodyMode::Json, "body-secret".into());
        document.sensitive_headers_text = "X-Api-Key".into();

        let plan = document.partial_request_plan(false);
        let rendered = plan.to_string();

        assert_eq!(plan.method, "POST");
        assert_eq!(plan.url, "https://example.test/items");
        assert!(plan.query[0].redacted);
        assert!(rendered.contains("authorization: Bearer"));
        assert!(!rendered.contains("query-secret"));
        assert!(!rendered.contains("header-secret"));
        assert!(!rendered.contains("auth-secret"));
        assert!(!rendered.contains("body-secret"));
    }

    #[test]
    fn external_comparison_lists_changed_fields_and_marks_sensitive_values() {
        let base = request();
        let mut local = base.clone();
        local.name = "Local name".into();
        let mut disk = base.clone();
        disk.url = "https://example.test/disk?token=secret".into();
        let comparison = ExternalRequestComparison {
            base,
            local: Ok(local),
            disk: Ok(disk),
            reveal_sensitive: false,
        };

        let rows = comparison_rows(&comparison);

        assert_eq!(
            rows.iter().map(|row| row.label).collect::<Vec<_>>(),
            ["Name", "URL"]
        );
        assert_eq!(rows[0].local, "Local name");
        assert_eq!(rows[1].disk, "https://example.test/disk?token=secret");
        assert!(!rows[0].protected);
        assert!(rows[1].protected);
        assert_eq!(
            comparison_display_value(&rows[1].disk, true, true, false),
            "Changed · hidden"
        );
        assert!(comparison_display_value(&rows[1].disk, true, true, true).contains("secret"));
    }

    #[test]
    fn conflict_comparison_stacks_versions_on_narrow_screens() {
        let context = egui::Context::default();
        let mut state = super::WorkbenchState::new(pocketfox_core::Application::new().unwrap());
        let base = request();
        let mut local = base.clone();
        local.name = "Local name".into();
        state.active_document_mut().external_comparison = Some(ExternalRequestComparison {
            base: base.clone(),
            local: Ok(local),
            disk: Ok(base),
            reveal_sensitive: false,
        });
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320.0, 400.0),
            )),
            ..Default::default()
        };
        let mut labels = Vec::new();
        for _ in 0..4 {
            let output = context.run_ui(input.clone(), |ui| {
                super::render_external_dialogs(ui.ctx(), &mut state)
            });
            labels.extend(output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            }));
            output.drop_without_applying_deltas();
        }
        for label in [
            "Compare request versions",
            "Base",
            "Local draft",
            "Disk version",
            "Close",
        ] {
            assert!(labels.iter().any(|value| value == label), "missing {label}");
        }
        let mut escape = input;
        escape.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        context
            .run_ui(escape, |ui| {
                super::render_external_dialogs(ui.ctx(), &mut state)
            })
            .drop_without_applying_deltas();
        assert!(state.active_document_mut().external_comparison.is_none());
    }

    #[test]
    fn send_shortcut_defaults_to_command_or_control_enter() {
        let binding = ShortcutMap::default()
            .binding(Command::SendRequest)
            .unwrap();
        assert!(binding.matches(
            binding.key,
            egui::Modifiers {
                command: true,
                ..Default::default()
            }
        ));
        assert!(binding.matches(
            binding.key,
            egui::Modifiers {
                ctrl: true,
                ..Default::default()
            }
        ));
        assert!(!binding.matches(binding.key, egui::Modifiers::default()));
    }
}

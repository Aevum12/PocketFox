use eframe::egui::{self, Color32, RichText};

mod manual_editor;

use super::super::{state::RequestDocument, theme::MUTED};

fn create_manual_example(
    collection_path: &std::path::Path,
    request_id: &str,
    draft: &pocketfox_core::ResponseExampleDraft,
    state: &RequestDocument,
) -> Result<pocketfox_core::ResponseExample, String> {
    let response = manual_editor::manual_response_draft(&state.response_example_manual)?;
    let request = state.prepare_http_request()?.request;
    pocketfox_core::create_manual_response_example(
        collection_path,
        request_id,
        draft,
        &request,
        &response,
    )
}

fn response_example_candidate(
    state: &RequestDocument,
    manual_mode: bool,
    request: Option<&pocketfox_core::HttpRequest>,
    response: Option<&pocketfox_core::HttpResponse>,
) -> Result<(pocketfox_core::HttpRequest, pocketfox_core::HttpResponse), String> {
    if manual_mode {
        let request = state.prepare_http_request()?.request;
        let manual = manual_editor::manual_response_draft(&state.response_example_manual)?;
        let response = pocketfox_core::HttpResponse {
            status: manual.status,
            reason: manual.reason,
            version: manual.version.trim().to_owned(),
            headers: manual.headers,
            request_headers: request.headers.clone(),
            body: manual.body.into(),
            elapsed: std::time::Duration::ZERO,
            timing: Default::default(),
            final_url: request.url.clone(),
            redirect_chain: vec![request.url.clone()],
            warnings: Vec::new(),
        };
        Ok((request, response))
    } else {
        Ok((
            request
                .cloned()
                .ok_or_else(|| "request is not available for response examples".to_owned())?,
            response
                .cloned()
                .ok_or_else(|| "response is not available for response examples".to_owned())?,
        ))
    }
}

fn response_example_review_matches(
    review: &super::super::state::ResponseExampleSecretReview,
    draft: &pocketfox_core::ResponseExampleDraft,
    request: &pocketfox_core::HttpRequest,
    response: &pocketfox_core::HttpResponse,
) -> bool {
    review.draft == *draft && review.request == *request && review.response == *response
}

fn response_example_review_complete(
    review: &super::super::state::ResponseExampleSecretReview,
    draft: &pocketfox_core::ResponseExampleDraft,
    request: &pocketfox_core::HttpRequest,
    response: &pocketfox_core::HttpResponse,
) -> bool {
    response_example_review_matches(review, draft, request, response)
        && review
            .confirmed_false_positives
            .iter()
            .all(|confirmed| *confirmed)
}

fn response_example_metadata_review_matches(
    review: &super::super::state::ResponseExampleMetadataSecretReview,
    draft: &pocketfox_core::ResponseExampleMetadataDraft,
    existing: &pocketfox_core::ResponseExample,
    body: &[u8],
) -> bool {
    review.draft == *draft && review.existing == *existing && review.body == body
}

fn response_example_metadata_review_complete(
    review: &super::super::state::ResponseExampleMetadataSecretReview,
    draft: &pocketfox_core::ResponseExampleMetadataDraft,
    existing: &pocketfox_core::ResponseExample,
    body: &[u8],
) -> bool {
    response_example_metadata_review_matches(review, draft, existing, body)
        && review
            .confirmed_false_positives
            .iter()
            .all(|confirmed| *confirmed)
}

pub(super) fn render(
    context: &egui::Context,
    state: &mut RequestDocument,
    save_feedback: &mut Option<String>,
) {
    if !state.response_example_dialog_open {
        return;
    }
    let collection_path = state.collection_path.clone();
    let request_id = state.saved_request_id.clone();
    let request = state.latest_effective_request.clone();
    let response = state
        .result
        .as_ref()
        .and_then(|response| response.as_ref().ok())
        .cloned();
    let example_body_size = if state.response_example_manual.active {
        manual_editor::response_body_size(&state.response_example_manual).ok()
    } else {
        response.as_ref().map(|response| response.body.len())
    };
    let (size_warning, size_warning_error) = if state.response_example_metadata_edit {
        (None, None)
    } else if let Some(((root, request_id), size)) = state
        .workspace_root
        .as_deref()
        .zip(request_id.as_deref())
        .zip(example_body_size)
    {
        match pocketfox_core::response_example_size_warning(root, request_id, &state.title, size) {
            Ok(warning) => (warning, None),
            Err(error) => (None, Some(error)),
        }
    } else {
        (None, None)
    };
    let mut open = state.response_example_dialog_open;
    egui::Window::new("Response examples")
        .open(&mut open)
        .resizable(true)
        .default_width(440.0)
        .show(context, |ui| {
            if let Some(error) = &state.response_example_error {
                ui.colored_label(Color32::from_rgb(242, 122, 122), error);
            }
            ui.horizontal(|ui| {
                if response.is_some()
                    && ui
                        .selectable_label(!state.response_example_manual.active, "Current response")
                        .clicked()
                    && state.response_example_manual.active
                {
                    state.response_example_manual.active = false;
                    state.response_example_update_target = None;
                    state.response_example_metadata_edit = false;
                    state.response_example_secret_review = None;
                    state.response_example_metadata_secret_review = None;
                }
                if ui
                    .selectable_label(state.response_example_manual.active, "Create manually")
                    .clicked()
                    && !state.response_example_manual.active
                {
                    state.response_example_manual.active = true;
                    state.response_example_update_target = None;
                    state.response_example_metadata_edit = false;
                    state.response_example_secret_review = None;
                    state.response_example_metadata_secret_review = None;
                    state.response_example_name = format!("{} example", state.title);
                    state.response_example_secret_reviewed = false;
                    state.response_example_error = None;
                }
            });
            ui.label(RichText::new("Saved examples").strong());
            if state.response_examples.is_empty() {
                ui.label(RichText::new("No examples saved for this request yet.").color(MUTED));
            } else {
                let examples = state.response_examples.clone();
                for example in &examples {
                    ui.horizontal(|ui| {
                        ui.label(&example.name);
                        ui.label(
                            RichText::new(match example.variant {
                                pocketfox_core::ResponseExampleVariant::Success => "Success",
                                pocketfox_core::ResponseExampleVariant::Error => "Error",
                            })
                            .small()
                            .color(MUTED),
                        );
                        if example.is_default {
                            ui.label(RichText::new("Default").small().color(MUTED));
                        }
                        if ui.small_button("View").clicked()
                            && let (Some(path), Some(request_id)) =
                                (collection_path.as_deref(), request_id.as_deref())
                        {
                            match pocketfox_core::read_response_example_body(
                                path,
                                request_id,
                                &example.id,
                            ) {
                                Ok(body) => {
                                    let text = String::from_utf8_lossy(&body);
                                    let preview = text.chars().take(32 * 1024).collect::<String>();
                                    state.response_example_preview = Some((
                                        example.id.clone(),
                                        preview,
                                        if text.chars().count() > 32 * 1024 {
                                            format!(
                                                "Showing first 32k characters of {} bytes",
                                                body.len()
                                            )
                                        } else if std::str::from_utf8(&body).is_err() {
                                            format!("Binary body · {} bytes", body.len())
                                        } else {
                                            format!("{} bytes", body.len())
                                        },
                                    ));
                                    state.response_example_error = None;
                                }
                                Err(error) => state.response_example_error = Some(error),
                            }
                        }
                        if !example.is_default
                            && ui.small_button("Make default").clicked()
                            && let (Some(path), Some(request_id)) =
                                (collection_path.as_deref(), request_id.as_deref())
                        {
                            match pocketfox_core::set_response_example_default(
                                path,
                                request_id,
                                Some(&example.id),
                            ) {
                                Ok(()) => {
                                    match pocketfox_core::list_response_examples(path, request_id) {
                                        Ok(updated) => state.response_examples = updated,
                                        Err(error) => state.response_example_error = Some(error),
                                    }
                                }
                                Err(error) => state.response_example_error = Some(error),
                            }
                        }
                        if ui.small_button("Delete").clicked() {
                            state.response_example_delete_pending = Some(example.id.clone());
                        }
                        if ui.small_button("Copy").clicked()
                            && let (Some(path), Some(request_id)) =
                                (collection_path.as_deref(), request_id.as_deref())
                        {
                            let existing_names = state
                                .response_examples
                                .iter()
                                .map(|item| item.name.as_str())
                                .collect::<Vec<_>>();
                            let new_name = super::unique_response_example_copy_name(
                                &example.name,
                                &existing_names,
                            );
                            match pocketfox_core::copy_response_example(
                                path,
                                request_id,
                                &example.id,
                                &new_name,
                            ) {
                                Ok(copied) => {
                                    state.response_example_manual.active = false;
                                    state.response_example_name = copied.name.clone();
                                    state.response_example_description = copied.description.clone();
                                    state.response_example_tags = copied.tags.join("\n");
                                    state.response_example_is_error = matches!(
                                        copied.variant,
                                        pocketfox_core::ResponseExampleVariant::Error
                                    );
                                    state.response_example_environment_id =
                                        copied.environment_id.clone();
                                    state.response_example_make_default = false;
                                    state.response_example_update_target = Some(copied.id.clone());
                                    state.response_example_metadata_edit = true;
                                    state.response_example_secret_reviewed = false;
                                    state.response_example_error = None;
                                    state.response_examples.push(copied);
                                }
                                Err(error) => state.response_example_error = Some(error),
                            }
                        }
                        if ui.small_button("Edit").clicked() {
                            state.prepare_response_example_editor(example, true);
                        }
                        if ui
                            .add_enabled(
                                request.is_some() && response.is_some(),
                                egui::Button::new("Update"),
                            )
                            .clicked()
                        {
                            state.prepare_response_example_editor(example, false);
                        }
                    });
                }
            }
            if let Some(example_id) = state.response_example_delete_pending.clone() {
                let example_name = state
                    .response_examples
                    .iter()
                    .find(|example| example.id == example_id)
                    .map(|example| example.name.as_str())
                    .unwrap_or("this example");
                ui.colored_label(
                    Color32::from_rgb(242, 174, 82),
                    format!("Delete `{example_name}` and its saved response body?"),
                );
                ui.horizontal(|ui| {
                    if ui.button("Delete example").clicked()
                        && let (Some(path), Some(request_id)) =
                            (collection_path.as_deref(), request_id.as_deref())
                    {
                        match pocketfox_core::delete_response_example(path, request_id, &example_id)
                        {
                            Ok(()) => {
                                match pocketfox_core::list_response_examples(path, request_id) {
                                    Ok(updated) => state.response_examples = updated,
                                    Err(error) => state.response_example_error = Some(error),
                                }
                                if state
                                    .response_example_preview
                                    .as_ref()
                                    .is_some_and(|(preview_id, _, _)| preview_id == &example_id)
                                {
                                    state.response_example_preview = None;
                                }
                                state.response_example_delete_pending = None;
                            }
                            Err(error) => state.response_example_error = Some(error),
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        state.response_example_delete_pending = None;
                    }
                });
            }
            if let Some((_, preview, description)) = &state.response_example_preview {
                ui.label(RichText::new(description).small().color(MUTED));
                egui::ScrollArea::vertical()
                    .max_height(180.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(preview).monospace()).selectable(true),
                        );
                    });
            }
            ui.separator();
            ui.label(
                RichText::new(if state.response_example_metadata_edit {
                    "Edit example details"
                } else if state.response_example_update_target.is_some() {
                    "Update example from current response"
                } else if state.response_example_manual.active {
                    "Create response example manually"
                } else {
                    "Save current response as example"
                })
                .strong(),
            );
            ui.label(if state.response_example_manual.active {
                "The snapshot uses the current prepared request; no HTTP request is sent."
            } else {
                "The request snapshot uses the values that were actually sent."
            });
            ui.text_edit_singleline(&mut state.response_example_name);
            ui.add(
                egui::TextEdit::multiline(&mut state.response_example_description)
                    .hint_text("Description")
                    .desired_rows(2),
            );
            ui.add(
                egui::TextEdit::multiline(&mut state.response_example_tags)
                    .hint_text("Tags, one per line")
                    .desired_rows(2),
            );
            egui::ComboBox::from_label("Variant")
                .selected_text(if state.response_example_is_error {
                    "Error"
                } else {
                    "Success"
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.response_example_is_error, false, "Success");
                    ui.selectable_value(&mut state.response_example_is_error, true, "Error");
                });
            let selected_environment_name = state
                .response_example_environment_id
                .as_deref()
                .and_then(|id| state.environments.iter().find(|item| item.id == id))
                .map(|item| item.name.as_str())
                .unwrap_or("None");
            egui::ComboBox::from_label("Environment")
                .selected_text(selected_environment_name)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.response_example_environment_id, None, "None");
                    for environment in &state.environments {
                        ui.selectable_value(
                            &mut state.response_example_environment_id,
                            Some(environment.id.clone()),
                            &environment.name,
                        );
                    }
                });
            if state.response_example_manual.active {
                manual_editor::render(ui, &mut state.response_example_manual);
                if let Err(error) =
                    manual_editor::parse_manual_status(&state.response_example_manual.status)
                {
                    ui.colored_label(Color32::from_rgb(242, 122, 122), error);
                }
                if state.response_example_manual.version.trim().is_empty() {
                    ui.colored_label(
                        Color32::from_rgb(242, 122, 122),
                        "HTTP version cannot be empty",
                    );
                }
            }
            if state.response_examples.is_empty() {
                ui.checkbox(
                    &mut state.response_example_make_default,
                    "Make default example",
                );
            }
            if let Some(warning) = &size_warning
                && !state.response_example_metadata_edit
            {
                ui.colored_label(Color32::from_rgb(245, 190, 84), warning);
            }
            if let Some(error) = &size_warning_error {
                ui.colored_label(
                    Color32::from_rgb(242, 122, 122),
                    format!("Could not check response example size: {error}"),
                );
            }
            if !state.response_example_metadata_edit {
                ui.checkbox(
                    &mut state.response_example_secret_reviewed,
                    "I checked the response body for passwords, tokens, and other secrets",
                );
            }
            if let Some(review) = &mut state.response_example_secret_review {
                ui.separator();
                ui.label("Possible secrets detected. Matched text is hidden.");
                for (index, finding) in review.findings.iter().enumerate() {
                    ui.checkbox(
                        &mut review.confirmed_false_positives[index],
                        format!(
                            "Occurrence {} is a false positive: {} · {} (bytes {}–{})",
                            index + 1,
                            finding.rule_id,
                            finding.path,
                            finding.start,
                            finding.end
                        ),
                    );
                }
            }
            if let Some(review) = &mut state.response_example_metadata_secret_review {
                ui.separator();
                ui.label("Possible secrets in saved example data. Matched text is hidden.");
                for (index, finding) in review.findings.iter().enumerate() {
                    ui.checkbox(
                        &mut review.confirmed_false_positives[index],
                        format!(
                            "Occurrence {} is a false positive: {} · {} (bytes {}–{})",
                            index + 1,
                            finding.rule_id,
                            finding.path,
                            finding.start,
                            finding.end
                        ),
                    );
                }
            }
            ui.horizontal(|ui| {
                let manual_mode = state.response_example_manual.active;
                let prepared_request = if manual_mode {
                    Some(state.prepare_http_request())
                } else {
                    None
                };
                let request_is_preparable = prepared_request
                    .as_ref()
                    .is_none_or(|prepared| prepared.is_ok())
                    && (manual_mode || (request.is_some() && response.is_some()));
                let status_is_valid = !manual_mode
                    || manual_editor::parse_manual_status(&state.response_example_manual.status)
                        .is_ok();
                let version_is_valid =
                    !manual_mode || !state.response_example_manual.version.trim().is_empty();
                if let Some(Err(error)) = &prepared_request {
                    ui.colored_label(
                        Color32::from_rgb(242, 122, 122),
                        format!("Request snapshot is not valid: {error}"),
                    );
                }
                let can_save = (state.response_example_metadata_edit
                    || state.response_example_secret_reviewed)
                    && !state.response_example_name.trim().is_empty()
                    && collection_path.is_some()
                    && request_id.is_some()
                    && (state.response_example_metadata_edit || request_is_preparable)
                    && status_is_valid
                    && version_is_valid
                    && (state.response_example_metadata_edit || size_warning_error.is_none());
                if ui
                    .add_enabled(
                        can_save,
                        egui::Button::new(if state.response_example_metadata_edit {
                            "Save details"
                        } else if state.response_example_update_target.is_some() {
                            "Update example"
                        } else if manual_mode {
                            "Create example"
                        } else {
                            "Save example"
                        }),
                    )
                    .clicked()
                {
                    if state.response_example_metadata_edit {
                        let result = (|| {
                            let draft = state.response_example_metadata_draft()?;
                            let collection_path = collection_path
                                .as_deref()
                                .ok_or_else(|| "collection is not available".to_owned())?;
                            let request_id = request_id
                                .as_deref()
                                .ok_or_else(|| "saved request is not available".to_owned())?;
                            let example_id = state
                                .response_example_update_target
                                .as_deref()
                                .ok_or_else(|| "response example is not selected".to_owned())?;
                            let existing = pocketfox_core::load_response_example(
                                collection_path,
                                request_id,
                                example_id,
                            )?;
                            let body = pocketfox_core::read_response_example_body(
                                collection_path,
                                request_id,
                                example_id,
                            )?;
                            let findings = pocketfox_core::scan_response_example_metadata_update_secret_leaks(
                                collection_path,
                                request_id,
                                example_id,
                                &draft,
                                &[],
                            )?;
                            Ok((draft, existing, body, findings))
                        })();
                        match result {
                            Ok((draft, existing, body, findings)) if !findings.is_empty() => {
                                let reviewed = state
                                    .response_example_metadata_secret_review
                                    .as_ref()
                                    .is_some_and(|review| {
                                        response_example_metadata_review_complete(
                                            review, &draft, &existing, &body,
                                        )
                                    });
                                if !reviewed {
                                    let keep_review = state
                                        .response_example_metadata_secret_review
                                        .as_ref()
                                        .is_some_and(|review| {
                                            response_example_metadata_review_matches(
                                                review, &draft, &existing, &body,
                                            )
                                        });
                                    if !keep_review {
                                        state.response_example_metadata_secret_review = Some(
                                            super::super::state::ResponseExampleMetadataSecretReview {
                                                draft,
                                                existing,
                                                body,
                                                confirmed_false_positives: vec![false; findings.len()],
                                                findings,
                                            },
                                        );
                                    }
                                    state.response_example_error = Some(
                                        "Review every finding as a false positive before saving".into(),
                                    );
                                    return;
                                }
                            }
                            Ok(_) => state.response_example_metadata_secret_review = None,
                            Err(error) => {
                                state.response_example_error = Some(error);
                                return;
                            }
                        }
                    }
                    let draft = pocketfox_core::ResponseExampleDraft {
                        name: state.response_example_name.clone(),
                        description: state.response_example_description.clone(),
                        tags: state
                            .response_example_tags
                            .lines()
                            .map(str::to_owned)
                            .collect(),
                        variant: if state.response_example_is_error {
                            pocketfox_core::ResponseExampleVariant::Error
                        } else {
                            pocketfox_core::ResponseExampleVariant::Success
                        },
                        environment_id: state.response_example_environment_id.clone(),
                        make_default: state.response_example_make_default,
                        acknowledge_response_body_secrets: true,
                    };
                    if !state.response_example_metadata_edit {
                        let candidate = response_example_candidate(
                            state,
                            manual_mode,
                            request.as_ref(),
                            response.as_ref(),
                        );
                        match candidate.and_then(|(candidate_request, candidate_response)| {
                            let findings = pocketfox_core::scan_response_example_secret_leaks(
                                &draft,
                                &candidate_request,
                                &candidate_response,
                                &[],
                            )?;
                            Ok((candidate_request, candidate_response, findings))
                        }) {
                            Ok((candidate_request, candidate_response, findings))
                                if !findings.is_empty() =>
                            {
                                let reviewed = state
                                    .response_example_secret_review
                                    .as_ref()
                                    .is_some_and(|review| {
                                        response_example_review_complete(
                                            review,
                                            &draft,
                                            &candidate_request,
                                            &candidate_response,
                                        )
                                    });
                                if !reviewed {
                                    let keep_review = state
                                        .response_example_secret_review
                                        .as_ref()
                                        .is_some_and(|review| {
                                            response_example_review_matches(
                                                review,
                                                &draft,
                                                &candidate_request,
                                                &candidate_response,
                                            )
                                        });
                                    if !keep_review {
                                        state.response_example_secret_review = Some(
                                            super::super::state::ResponseExampleSecretReview {
                                                draft,
                                                request: candidate_request,
                                                response: candidate_response,
                                                confirmed_false_positives: vec![
                                                    false;
                                                    findings.len()
                                                ],
                                                findings,
                                            },
                                        );
                                    }
                                    state.response_example_error = Some(
                                        "Review every finding as a false positive before saving"
                                            .into(),
                                    );
                                    return;
                                }
                            }
                            Ok(_) => state.response_example_secret_review = None,
                            Err(error) => {
                                state.response_example_error = Some(error);
                                return;
                            }
                        }
                    }
                    let save_result = if manual_mode {
                        create_manual_example(
                            collection_path.as_deref().expect("enabled above"),
                            request_id.as_deref().expect("enabled above"),
                            &draft,
                            state,
                        )
                    } else if state.response_example_metadata_edit {
                        state.save_response_example_metadata()
                    } else if let Some(example_id) = state.response_example_update_target.as_deref()
                    {
                        pocketfox_core::update_response_example(
                            collection_path.as_deref().expect("enabled above"),
                            request_id.as_deref().expect("enabled above"),
                            example_id,
                            &draft,
                            request.as_ref().expect("enabled above"),
                            response.as_ref().expect("enabled above"),
                        )
                    } else {
                        pocketfox_core::save_response_example(
                            collection_path.as_deref().expect("enabled above"),
                            request_id.as_deref().expect("enabled above"),
                            &draft,
                            request.as_ref().expect("enabled above"),
                            response.as_ref().expect("enabled above"),
                        )
                    };
                    match save_result {
                        Ok(example) => {
                            if let Some(position) = state
                                .response_examples
                                .iter()
                                .position(|existing| existing.id == example.id)
                            {
                                state.response_examples[position] = example;
                            } else {
                                state.response_examples.push(example);
                            }
                            state.response_example_error = None;
                            state.response_example_update_target = None;
                            state.response_example_metadata_edit = false;
                            state.response_example_secret_review = None;
                            state.response_example_metadata_secret_review = None;
                            *save_feedback = Some("Response example saved".into());
                            state.response_example_dialog_open = false;
                        }
                        Err(error) => state.response_example_error = Some(error),
                    }
                }
                if ui.button("Close").clicked() {
                    state.response_example_dialog_open = false;
                    state.response_example_secret_review = None;
                    state.response_example_metadata_secret_review = None;
                }
            });
        });
    state.response_example_dialog_open = open && state.response_example_dialog_open;
    if !state.response_example_dialog_open {
        state.response_example_secret_review = None;
        state.response_example_metadata_secret_review = None;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        response_example_metadata_review_complete, response_example_metadata_review_matches,
        response_example_review_complete, response_example_review_matches,
    };
    use crate::ui::state::{ResponseExampleMetadataSecretReview, ResponseExampleSecretReview};
    use pocketfox_core::{
        HttpMethod, HttpRequest, HttpResponse, ResponseExampleDraft, ResponseExampleMetadataDraft,
        ResponseExampleVariant, SecretLeakFinding,
    };

    fn review_fixture() -> (
        ResponseExampleSecretReview,
        ResponseExampleDraft,
        HttpRequest,
        HttpResponse,
    ) {
        let draft = ResponseExampleDraft {
            name: "Example".into(),
            description: String::new(),
            tags: Vec::new(),
            variant: ResponseExampleVariant::Success,
            environment_id: None,
            make_default: false,
            acknowledge_response_body_secrets: true,
        };
        let request = HttpRequest::new(HttpMethod::Get, "https://example.test");
        let response = HttpResponse {
            status: 200,
            reason: Some("OK".into()),
            version: "HTTP/1.1".into(),
            headers: Vec::new(),
            request_headers: Vec::new(),
            body: b"response".to_vec().into(),
            elapsed: std::time::Duration::ZERO,
            timing: Default::default(),
            final_url: "https://example.test".into(),
            redirect_chain: Vec::new(),
            warnings: Vec::new(),
        };
        let review = ResponseExampleSecretReview {
            draft: draft.clone(),
            request: request.clone(),
            response: response.clone(),
            findings: vec![SecretLeakFinding {
                rule_id: "test-rule".into(),
                path: "$/response/body".into(),
                start: 0,
                end: 4,
            }],
            confirmed_false_positives: vec![false],
        };
        (review, draft, request, response)
    }

    #[test]
    fn response_example_review_requires_each_finding_and_exact_reviewed_input() {
        let (mut review, draft, request, mut response) = review_fixture();
        assert!(response_example_review_matches(
            &review, &draft, &request, &response
        ));
        assert!(!response_example_review_complete(
            &review, &draft, &request, &response
        ));

        review.confirmed_false_positives[0] = true;
        assert!(response_example_review_complete(
            &review, &draft, &request, &response
        ));

        response.body = [response.body.read_all().unwrap(), vec![b'!']]
            .concat()
            .into();
        assert!(!response_example_review_complete(
            &review, &draft, &request, &response
        ));
    }

    #[test]
    fn response_example_metadata_review_tracks_existing_body_and_metadata() {
        let draft = ResponseExampleMetadataDraft {
            name: "Example".into(),
            description: "Safe".into(),
            tags: vec!["api".into()],
            variant: ResponseExampleVariant::Success,
            environment_id: None,
        };
        let existing = pocketfox_core::ResponseExample {
            id: "example-id".into(),
            request_id: "request-id".into(),
            name: draft.name.clone(),
            description: draft.description.clone(),
            tags: draft.tags.clone(),
            variant: draft.variant.clone(),
            environment_id: None,
            is_default: false,
            created_at_unix_ms: 1,
            request: pocketfox_core::ExampleRequest {
                method: "GET".into(),
                url: "https://example.test".into(),
                query: Vec::new(),
                headers: Vec::new(),
                body_size_bytes: 0,
                body_redacted: false,
            },
            response: pocketfox_core::ExampleResponse {
                status: 200,
                reason: Some("OK".into()),
                version: "HTTP/1.1".into(),
                headers: Vec::new(),
                media_type: None,
                body: pocketfox_core::ExampleBody::Asset {
                    file: "body.bin".into(),
                    sha256: "hash".into(),
                    size_bytes: 7,
                },
                elapsed_ms: 0,
            },
        };
        let body = b"payload".to_vec();
        let mut review = ResponseExampleMetadataSecretReview {
            draft: draft.clone(),
            existing: existing.clone(),
            body: body.clone(),
            findings: vec![SecretLeakFinding {
                rule_id: "test-rule".into(),
                path: "$/description".into(),
                start: 0,
                end: 4,
            }],
            confirmed_false_positives: vec![false],
        };
        assert!(response_example_metadata_review_matches(
            &review, &draft, &existing, &body
        ));
        assert!(!response_example_metadata_review_complete(
            &review, &draft, &existing, &body
        ));
        review.confirmed_false_positives[0] = true;
        assert!(response_example_metadata_review_complete(
            &review, &draft, &existing, &body
        ));
        assert!(!response_example_metadata_review_complete(
            &review, &draft, &existing, b"changed"
        ));
    }
}

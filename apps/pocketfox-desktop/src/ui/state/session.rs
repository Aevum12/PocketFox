use super::super::response_search::SearchTarget;
use super::{
    AuthScheme, RequestDocument, RequestTab, ResponseBodyView, ResponseTab, ScriptStage,
    WorkbenchState,
};
use eframe::egui;
use pocketfox_core::{
    AuthPlacement, AuthorizationDraft, NameValue, RequestBodyMode, RequestFileReference,
    list_collection_environments, load_collection_environment, load_collection_request,
    load_collection_variable_values, load_workspace_variable_values, parse_url_path_parameters,
    parse_url_query,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

const SESSION_KIND: &str = "pocketfox_desktop_session";
const SESSION_SCHEMA_VERSION: u64 = 1;
const SESSION_WINDOW_INTERVAL: Duration = Duration::from_secs(30);
const SESSION_CHECK_INTERVAL: Duration = Duration::from_secs(1);

impl WorkbenchState {
    pub(in crate::ui) fn restore_local_session(&mut self) {
        let path = self.session_path.clone();
        let Some(path) = path else {
            return;
        };
        cleanup_abandoned_temps(&path);
        match fs::read_to_string(&path) {
            Ok(raw) => {
                match expand_session(&path, &raw).and_then(|expanded| {
                    let duplicates = has_duplicate_saved_requests(&expanded);
                    restore_session(self, &expanded)
                        .map(|notice| (notice, duplicates.then_some(expanded)))
                }) {
                    Ok((notice, previous_with_duplicates)) => {
                        cleanup_abandoned_drafts(&path, &raw);
                        self.recovery_notice = notice;
                        self.session_baseline =
                            previous_with_duplicates.or_else(|| self.session_value().ok());
                        self.session_window_saved_at = Instant::now();
                    }
                    Err(error) => {
                        self.session_restore_failed = true;
                        self.recovery_notice = Some(format!(
                            "Saved session could not be restored; the file was kept unchanged: {error}"
                        ));
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.session_baseline = self.session_value().ok();
            }
            Err(error) => {
                self.session_restore_failed = true;
                self.recovery_notice = Some(format!(
                    "Saved session could not be read; the file was kept unchanged: {error}"
                ));
            }
        }
    }

    pub(in crate::ui) fn poll_local_session_save(&mut self, context: &egui::Context) {
        if self.session_restore_failed || self.session_path.is_none() {
            return;
        }
        let now = Instant::now();
        if now.duration_since(self.session_checked_at) < SESSION_CHECK_INTERVAL {
            context.request_repaint_after(
                SESSION_CHECK_INTERVAL - now.duration_since(self.session_checked_at),
            );
            return;
        }
        self.session_checked_at = now;

        match self.session_value() {
            Ok(current) if self.session_baseline.as_deref() != Some(&current) => {
                self.session_pending = Some(current);
                self.session_changed_at.get_or_insert(now);
            }
            Ok(_) => {
                self.session_pending = None;
                self.session_changed_at = None;
            }
            Err(error) => {
                self.recovery_notice =
                    Some(format!("Session state could not be prepared: {error}"));
                return;
            }
        }

        let interval = Duration::from_secs(self.autosave_interval_secs.clamp(1, 3600));
        if self.session_changed_at.is_some_and(|changed_at| {
            now.checked_duration_since(changed_at)
                .is_some_and(|elapsed| elapsed >= interval)
        }) && let (Some(path), Some(contents)) =
            (self.session_path.as_ref(), self.session_pending.as_ref())
        {
            let save_window =
                now.duration_since(self.session_window_saved_at) >= SESSION_WINDOW_INTERVAL;
            match save_split_session(
                path,
                contents,
                self.session_baseline.as_deref(),
                save_window,
            ) {
                Ok(saved) => {
                    if window_part(&saved) != self.session_baseline.as_deref().and_then(window_part)
                    {
                        self.session_window_saved_at = now;
                    }
                    self.session_pending = (saved != *contents).then(|| contents.clone());
                    self.session_baseline = Some(saved);
                    self.session_changed_at = None;
                }
                Err(error) => {
                    self.recovery_notice = Some(format!(
                        "Session recovery could not be saved locally: {error}"
                    ));
                    self.session_changed_at = Some(now);
                }
            }
        }
        if self.session_pending.is_some() {
            context.request_repaint_after(SESSION_CHECK_INTERVAL);
        }
    }

    pub(in crate::ui) fn flush_local_session_save(&mut self) {
        if self.session_restore_failed {
            return;
        }
        let (Some(path), Ok(current)) = (self.session_path.clone(), self.session_value()) else {
            return;
        };
        if self.session_baseline.as_deref() == Some(&current) {
            return;
        }
        match save_split_session(&path, &current, self.session_baseline.as_deref(), true) {
            Ok(saved) => {
                self.session_baseline = Some(saved);
                self.session_window_saved_at = Instant::now();
                self.session_pending = None;
                self.session_changed_at = None;
            }
            Err(error) => {
                self.recovery_notice = Some(format!(
                    "Session recovery could not be saved locally: {error}"
                ));
            }
        }
    }

    fn session_value(&self) -> Result<String, String> {
        let root = self
            .workspace
            .as_ref()
            .map_err(Clone::clone)?
            .root
            .to_string_lossy();
        serde_json::to_string(&json!({
            "kind": SESSION_KIND,
            "schema_version": SESSION_SCHEMA_VERSION,
            "workspace_root": root,
            "active_document_id": self.documents.get(self.active_document).map(|doc| doc.id),
            "sidebar_width": self.sidebar_width,
            "editor_panel_height": self.editor_panel_height,
            "sidebar_search": self.sidebar_search,
            "network_retention_limit": self.network_retention_limit,
            "autosave_interval_secs": self.autosave_interval_secs,
            "always_discard_unsaved_tabs": self.always_discard_unsaved_tabs,
            "shortcuts": self.shortcuts.session_value(),
            "documents": self.documents.iter().map(document_value).collect::<Vec<_>>(),
        }))
        .map_err(|error| error.to_string())
    }
}

fn restore_session(state: &mut WorkbenchState, raw: &str) -> Result<Option<String>, String> {
    let value: Value = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    if value.get("kind").and_then(Value::as_str) != Some(SESSION_KIND) {
        return Err("file kind is not a desktop session".into());
    }
    if value.get("schema_version").and_then(Value::as_u64) != Some(SESSION_SCHEMA_VERSION) {
        return Err("unsupported desktop session schema version".into());
    }
    let workspace = state.workspace.as_ref().map_err(Clone::clone)?;
    if value.get("workspace_root").and_then(Value::as_str)
        != Some(workspace.root.to_string_lossy().as_ref())
    {
        return Err("session belongs to a different workspace".into());
    }
    let stored_documents = value
        .get("documents")
        .and_then(Value::as_array)
        .ok_or("session is missing its documents list")?;
    let application = Arc::clone(&state.documents[state.active_document].application);
    let mut documents = Vec::with_capacity(stored_documents.len());
    let mut external_changes = Vec::new();
    for stored in stored_documents {
        documents.push(restore_document(
            stored,
            Arc::clone(&application),
            &workspace.root,
            &workspace.collections,
            &mut external_changes,
        )?);
    }
    if documents.is_empty() {
        documents.push(state.new_request_document(1, application));
    }
    let active_id = value.get("active_document_id").and_then(Value::as_u64);
    let (documents, active_id, removed_duplicates, detached_drafts) =
        deduplicate_restored_documents(documents, active_id);
    state.active_document = active_id
        .and_then(|id| documents.iter().position(|document| document.id == id))
        .unwrap_or(0);
    state.documents = documents;
    let retention_limit = value
        .get("network_retention_limit")
        .and_then(Value::as_u64)
        .map(|limit| limit.clamp(100, 10_000) as usize)
        .unwrap_or(super::DEFAULT_NETWORK_EVENT_RETENTION_LIMIT);
    state.set_network_retention_limit(retention_limit);
    state.autosave_interval_secs = number(&value, "autosave_interval_secs", 5).clamp(1, 3600);
    state.always_discard_unsaved_tabs = boolean(&value, "always_discard_unsaved_tabs", false);
    state.sidebar_width = value
        .get("sidebar_width")
        .and_then(Value::as_f64)
        .unwrap_or(240.0) as f32;
    state.editor_panel_height = value
        .get("editor_panel_height")
        .and_then(Value::as_f64)
        .unwrap_or(320.0) as f32;
    state.sidebar_search = string(&value, "sidebar_search", "");
    state.shortcuts = super::ShortcutMap::from_session(value.get("shortcuts"))?;

    let count = state.documents.len();
    let mut notice = format!("Recovered {count} request tab(s) from the local session.");
    if removed_duplicates > 0 || detached_drafts > 0 {
        notice.push_str(&format!(
            " Removed {removed_duplicates} duplicate tab(s); kept {detached_drafts} changed duplicate(s) as separate drafts."
        ));
    }
    if !external_changes.is_empty() {
        notice.push_str(
            " Some source requests changed on disk; recovered drafts were kept separate: ",
        );
        notice.push_str(&external_changes.join(", "));
    }
    Ok(Some(notice))
}

fn deduplicate_restored_documents(
    documents: Vec<RequestDocument>,
    active_id: Option<u64>,
) -> (Vec<RequestDocument>, Option<u64>, usize, usize) {
    let mut linked = std::collections::HashMap::<(String, String), usize>::new();
    let mut unique: Vec<RequestDocument> = Vec::with_capacity(documents.len());
    let mut selected = active_id;
    let mut removed = 0;
    let mut detached = 0;
    for mut document in documents {
        let key = document
            .saved_collection_id
            .clone()
            .zip(document.saved_request_id.clone());
        if let Some(key) = key {
            if let Some(&index) = linked.get(&key) {
                if same_recovered_content(&document, &unique[index]) {
                    if active_id == Some(document.id) {
                        selected = Some(document.id);
                        unique[index] = document;
                    }
                    removed += 1;
                    continue;
                }
                document.saved_collection_id = None;
                document.saved_request_id = None;
                document.saved_snapshot = None;
                document.saved_baseline = None;
                document.saved_source_path = None;
                document.title = format!("{} (recovered draft {})", document.title, document.id);
                detached += 1;
            } else {
                linked.insert(key, unique.len());
            }
        }
        unique.push(document);
    }
    (unique, selected, removed, detached)
}

fn has_duplicate_saved_requests(raw: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    let mut seen = std::collections::HashSet::new();
    value["documents"].as_array().is_some_and(|documents| {
        documents.iter().any(|document| {
            match (
                document["saved_collection_id"].as_str(),
                document["saved_request_id"].as_str(),
            ) {
                (Some(collection), Some(request)) => !seen.insert((collection, request)),
                _ => false,
            }
        })
    })
}

fn same_recovered_content(left: &RequestDocument, right: &RequestDocument) -> bool {
    let content = |document: &RequestDocument| {
        let mut value = document_value(document);
        if let Some(fields) = value.as_object_mut() {
            for key in [
                "id",
                "last_raw_body_mode",
                "selected_environment_id",
                "request_tab",
                "response_tab",
                "response_body_view",
            ] {
                fields.remove(key);
            }
        }
        value
    };
    content(left) == content(right)
}

fn restore_document(
    value: &Value,
    application: Arc<pocketfox_core::Application>,
    workspace_root: &Path,
    collections: &[pocketfox_core::CollectionSummary],
    external_changes: &mut Vec<String>,
) -> Result<RequestDocument, String> {
    let id = value
        .get("id")
        .and_then(Value::as_u64)
        .ok_or("recovered request tab is missing its ID")?;
    let mut document = RequestDocument::new(id, application);
    document.workspace_root = Some(workspace_root.to_path_buf());
    document.title = string(value, "title", "New Request");
    document.description = string(value, "description", "");
    document.tags_text = string(value, "tags_text", "");
    document.method = string(value, "method", "GET");
    document.url_input = string(value, "url_input", "");
    document.url = parse_url_query(&document.url_input)
        .map(|(url, _)| url)
        .unwrap_or_else(|_| document.url_input.clone());
    document.params = name_values(value.get("params"));
    document.path_params = name_values(value.get("path_params"));
    if document.path_params.is_empty() {
        document.path_params = parse_url_path_parameters(&document.url_input).unwrap_or_default();
    }
    document.headers = name_values(value.get("headers"));
    document.params_bulk_edit = boolean(value, "params_bulk_edit", false);
    document.headers_bulk_edit = boolean(value, "headers_bulk_edit", false);
    document.params_bulk_text = string(value, "params_bulk_text", "");
    document.headers_bulk_text = string(value, "headers_bulk_text", "");
    document.auth_scheme = parse_auth_scheme(value);
    document.unsupported_authorization =
        value
            .get("unsupported_authorization")
            .cloned()
            .and_then(|raw| {
                let kind = raw.get("kind")?.as_str()?.to_owned();
                Some(AuthorizationDraft::Unsupported { kind, raw })
            });
    document.auth_placement = if string(value, "auth_placement", "header") == "query" {
        AuthPlacement::Query
    } else {
        AuthPlacement::Header
    };
    document.auth_name = string(value, "auth_name", "");
    document.auth_value = string(value, "auth_value", "");
    document.auth_username = string(value, "auth_username", "");
    document.auth_password = string(value, "auth_password", "");
    document.body_mode = parse_body_mode(value, "body_mode", RequestBodyMode::None);
    document.last_raw_body_mode =
        parse_body_mode(value, "last_raw_body_mode", RequestBodyMode::Json);
    document.graphql_variables = string(value, "graphql_variables", "");
    document.graphql_operation_name = value
        .get("graphql_operation_name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    document.body_texts = value
        .get("body_texts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| Some((parse_body_mode_name(key)?, value.as_str()?.to_owned())))
        .collect();
    document.body_content_type = string(value, "body_content_type", "");
    document.form_fields = name_values(value.get("form_fields"));
    document.multipart_fields = multipart_fields(value.get("multipart_fields"))?;
    document.binary_file = file_reference(value.get("binary_file"))?;
    document.binary_content_type = string(value, "binary_content_type", "application/octet-stream");
    document.form_bulk_edit = boolean(value, "form_bulk_edit", false);
    document.form_bulk_text = string(value, "form_bulk_text", "");
    document.script_stage = if string(value, "script_stage", "pre_request") == "post_response" {
        ScriptStage::PostResponse
    } else {
        ScriptStage::PreRequest
    };
    document.pre_request_script = string(value, "pre_request_script", "");
    document.post_response_script = string(value, "post_response_script", "");
    document.script_snippet_search = string(value, "script_snippet_search", "");
    document.new_variable_name = string(value, "new_variable_name", "");
    document.new_variable_value = string(value, "new_variable_value", "");
    document.script_variables = value
        .get("script_variables")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
        .collect();
    document.request_timeout_ms = number(value, "request_timeout_ms", 30_000);
    document.record_history = boolean(value, "record_history", true);
    document.follow_redirects = boolean(value, "follow_redirects", true);
    document.max_redirects = number(value, "max_redirects", 10) as usize;
    document.verify_tls_certificates = boolean(value, "verify_tls_certificates", true);
    document.strip_sensitive_headers_on_cross_origin =
        boolean(value, "strip_sensitive_headers_on_cross_origin", true);
    document.sensitive_headers_text = string(value, "sensitive_headers_text", "");
    document.request_tab = match string(value, "request_tab", "params").as_str() {
        "docs" => RequestTab::Docs,
        "headers" => RequestTab::Headers,
        "authorization" => RequestTab::Authorization,
        "body" => RequestTab::Body,
        "scripts" => RequestTab::Scripts,
        "settings" => RequestTab::Settings,
        "variables" => RequestTab::Variables,
        _ => RequestTab::Params,
    };
    document.response_tab = match string(value, "response_tab", "body").as_str() {
        "headers" => ResponseTab::Headers,
        "cookies" => ResponseTab::Cookies,
        "tests" => ResponseTab::Tests,
        "history" => ResponseTab::History,
        _ => ResponseTab::Body,
    };
    document.response_body_view = match string(value, "response_body_view", "pretty").as_str() {
        "auto" => ResponseBodyView::Auto,
        "raw" => ResponseBodyView::Raw,
        "compact" => ResponseBodyView::Compact,
        "tree" => ResponseBodyView::Tree,
        "xml-pretty" => ResponseBodyView::XmlPretty,
        "xml-compact" => ResponseBodyView::XmlCompact,
        "html-pretty" => ResponseBodyView::HtmlPretty,
        "text" => ResponseBodyView::Text,
        "html-source" => ResponseBodyView::HtmlSource,
        "bytes" => ResponseBodyView::Bytes,
        "image" => ResponseBodyView::Image,
        _ => ResponseBodyView::Pretty,
    };
    document.response_charset_override = string(value, "response_charset_override", "auto");
    document.response_search_query = string(value, "response_search_query", "");
    document.response_search_target =
        if string(value, "response_search_target", "body") == "headers" {
            SearchTarget::Headers
        } else {
            SearchTarget::Body
        };
    document.response_search_case_sensitive =
        boolean(value, "response_search_case_sensitive", false);
    document.response_search_regex = boolean(value, "response_search_regex", false);

    document.saved_collection_id = optional_string(value, "saved_collection_id");
    document.saved_request_id = optional_string(value, "saved_request_id");
    document.saved_snapshot = optional_string(value, "saved_snapshot");
    if let (Some(collection_id), Some(request_id)) = (
        document.saved_collection_id.as_deref(),
        document.saved_request_id.as_deref(),
    ) {
        if let Some(collection) = collections.iter().find(|item| item.id == collection_id) {
            document.collection_path = Some(collection.path.clone());
            let workspace_values = load_workspace_variable_values(workspace_root)?;
            document.workspace_variables = workspace_values.variables;
            document.workspace_variable_snapshot = workspace_values.snapshot;
            let collection_values = load_collection_variable_values(&collection.path)?;
            document.collection_variables = collection_values.variables;
            document.collection_variable_snapshot = collection_values.snapshot;
            match load_collection_request(&collection.path, request_id) {
                Ok(saved) => {
                    if document.saved_snapshot.as_deref() != Some(saved.snapshot.as_str()) {
                        external_changes.push(document.title.clone());
                        document.saved_baseline =
                            document.saved_snapshot.as_deref().and_then(|snapshot| {
                                pocketfox_core::parse_saved_request_snapshot(snapshot, request_id)
                                    .ok()
                            });
                    } else {
                        document.saved_baseline = Some(saved);
                    }
                    document.refresh_saved_source_path();
                    document.environments =
                        list_collection_environments(&collection.path).unwrap_or_default();
                    if let Some(environment_id) = optional_string(value, "selected_environment_id")
                        && let Ok(environment) =
                            load_collection_environment(&collection.path, &environment_id)
                    {
                        document.selected_environment = Some(environment.profile);
                    }
                }
                Err(error) => external_changes.push(format!("{} ({error})", document.title)),
            }
        } else {
            external_changes.push(format!("{} (collection unavailable)", document.title));
        }
    }
    Ok(document)
}

fn document_value(document: &RequestDocument) -> Value {
    let mut value = json!({
        "id": document.id,
        "title": document.title,
        "description": document.description,
        "tags_text": document.tags_text,
        "method": document.method,
        "url_input": document.url_input,
        "params": name_values_value(&document.params),
        "path_params": name_values_value(&document.path_params),
        "headers": name_values_value(&document.headers),
        "params_bulk_edit": document.params_bulk_edit,
        "headers_bulk_edit": document.headers_bulk_edit,
        "params_bulk_text": document.params_bulk_text,
        "headers_bulk_text": document.headers_bulk_text,
        "auth_scheme": auth_scheme_name(document.auth_scheme),
        "unsupported_authorization": document.unsupported_authorization.as_ref().and_then(|authorization| match authorization { AuthorizationDraft::Unsupported { raw, .. } => Some(raw.clone()), _ => None }),
        "auth_placement": match document.auth_placement { AuthPlacement::Header => "header", AuthPlacement::Query => "query" },
        "auth_name": document.auth_name,
        "auth_value": document.auth_value,
        "auth_username": document.auth_username,
        "auth_password": document.auth_password,
    });
    value.as_object_mut().unwrap().extend(json!({
        "body_mode": body_mode_name(document.body_mode),
        "last_raw_body_mode": body_mode_name(document.last_raw_body_mode),
        "graphql_variables": document.graphql_variables,
        "graphql_operation_name": document.graphql_operation_name,
        "body_texts": document.body_texts.iter().map(|(mode, text)| (body_mode_name(*mode).to_owned(), json!(text))).collect::<serde_json::Map<_, _>>(),
        "body_content_type": document.body_content_type,
        "form_fields": name_values_value(&document.form_fields),
        "multipart_fields": multipart_fields_value(&document.multipart_fields),
        "binary_file": file_reference_value(document.binary_file.as_ref()),
        "binary_content_type": document.binary_content_type,
        "form_bulk_edit": document.form_bulk_edit,
        "form_bulk_text": document.form_bulk_text,
        "script_stage": match document.script_stage { ScriptStage::PreRequest => "pre_request", ScriptStage::PostResponse => "post_response" },
        "pre_request_script": document.pre_request_script,
        "post_response_script": document.post_response_script,
        "script_snippet_search": document.script_snippet_search,
        "script_variables": document.script_variables,
        "new_variable_name": document.new_variable_name,
        "new_variable_value": document.new_variable_value,
    }).as_object().unwrap().clone());
    value.as_object_mut().unwrap().extend(json!({
        "request_timeout_ms": document.request_timeout_ms,
        "record_history": document.record_history,
        "follow_redirects": document.follow_redirects,
        "max_redirects": document.max_redirects,
        "verify_tls_certificates": document.verify_tls_certificates,
        "strip_sensitive_headers_on_cross_origin": document.strip_sensitive_headers_on_cross_origin,
        "sensitive_headers_text": document.sensitive_headers_text,
        "saved_collection_id": document.saved_collection_id,
        "saved_request_id": document.saved_request_id,
        "saved_snapshot": document.saved_snapshot,
        "selected_environment_id": document.selected_environment.as_ref().map(|environment| environment.id.clone()),
        "request_tab": request_tab_name(document.request_tab),
        "response_tab": response_tab_name(document.response_tab),
        "response_body_view": match document.response_body_view { ResponseBodyView::Auto => "auto", ResponseBodyView::Raw => "raw", ResponseBodyView::Pretty => "pretty", ResponseBodyView::Compact => "compact", ResponseBodyView::Tree => "tree", ResponseBodyView::XmlPretty => "xml-pretty", ResponseBodyView::XmlCompact => "xml-compact", ResponseBodyView::HtmlPretty => "html-pretty", ResponseBodyView::Text => "text", ResponseBodyView::HtmlSource => "html-source", ResponseBodyView::Bytes => "bytes", ResponseBodyView::Image => "image" },
        "response_charset_override": document.response_charset_override,
        "response_search_query": document.response_search_query,
        "response_search_target": match document.response_search_target { SearchTarget::Body => "body", SearchTarget::Headers => "headers" },
        "response_search_case_sensitive": document.response_search_case_sensitive,
        "response_search_regex": document.response_search_regex,
    }).as_object().unwrap().clone());
    value
}

fn name_values_value(fields: &[NameValue]) -> Vec<Value> {
    fields
        .iter()
        .map(|field| {
            json!({
                "name": field.name,
                "value": field.value,
                "description": field.description,
                "enabled": field.enabled,
            })
        })
        .collect()
}

fn name_values(value: Option<&Value>) -> Vec<NameValue> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|value| NameValue {
            name: string(value, "name", ""),
            value: string(value, "value", ""),
            description: string(value, "description", ""),
            enabled: boolean(value, "enabled", true),
        })
        .collect()
}

fn multipart_fields_value(fields: &[pocketfox_core::MultipartField]) -> Vec<Value> {
    fields.iter().map(|field| {
        let value = match &field.value {
            pocketfox_core::MultipartFieldValue::Text(text) => json!({ "kind": "text", "text": text }),
            pocketfox_core::MultipartFieldValue::File { reference, content_type } => json!({ "kind": "file", "reference": file_reference_value(Some(reference)), "content_type": content_type }),
        };
        json!({ "name": field.name, "enabled": field.enabled, "value": value, "headers": name_values_value(&field.headers) })
    }).collect()
}

fn multipart_fields(value: Option<&Value>) -> Result<Vec<pocketfox_core::MultipartField>, String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|field| {
            let field_value = field
                .get("value")
                .ok_or("recovered multipart field has no value")?;
            let value = match field_value.get("kind").and_then(Value::as_str) {
                Some("text") => {
                    pocketfox_core::MultipartFieldValue::Text(string(field_value, "text", ""))
                }
                Some("file") => pocketfox_core::MultipartFieldValue::File {
                    reference: file_reference(field_value.get("reference"))?
                        .ok_or("recovered file part has no reference")?,
                    content_type: optional_string(field_value, "content_type"),
                },
                _ => return Err("recovered multipart field has an unknown value kind".into()),
            };
            Ok(pocketfox_core::MultipartField {
                name: string(field, "name", ""),
                enabled: boolean(field, "enabled", true),
                value,
                headers: name_values(field.get("headers")),
            })
        })
        .collect()
}

fn file_reference_value(reference: Option<&RequestFileReference>) -> Value {
    match reference {
        Some(RequestFileReference::Runtime { id }) => json!({ "kind": "runtime", "id": id }),
        Some(RequestFileReference::CollectionAsset { path }) => {
            json!({ "kind": "collection_asset", "path": path })
        }
        None => Value::Null,
    }
}

fn file_reference(value: Option<&Value>) -> Result<Option<RequestFileReference>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    match value.get("kind").and_then(Value::as_str) {
        Some("runtime") => Ok(Some(RequestFileReference::Runtime {
            id: string(value, "id", ""),
        })),
        Some("collection_asset") => Ok(Some(RequestFileReference::CollectionAsset {
            path: string(value, "path", ""),
        })),
        _ => Err("recovered file reference has an unknown kind".into()),
    }
}

fn body_mode_name(mode: RequestBodyMode) -> &'static str {
    match mode {
        RequestBodyMode::None => "none",
        RequestBodyMode::Raw => "raw",
        RequestBodyMode::Json => "json",
        RequestBodyMode::Xml => "xml",
        RequestBodyMode::Html => "html",
        RequestBodyMode::Text => "text",
        RequestBodyMode::Graphql => "graphql",
        RequestBodyMode::FormUrlEncoded => "form_url_encoded",
        RequestBodyMode::Multipart => "multipart",
        RequestBodyMode::Binary => "binary",
    }
}

fn parse_body_mode(value: &Value, key: &str, default: RequestBodyMode) -> RequestBodyMode {
    value
        .get(key)
        .and_then(Value::as_str)
        .and_then(parse_body_mode_name)
        .unwrap_or(default)
}

fn parse_body_mode_name(value: &str) -> Option<RequestBodyMode> {
    Some(match value {
        "none" => RequestBodyMode::None,
        "raw" => RequestBodyMode::Raw,
        "json" => RequestBodyMode::Json,
        "xml" => RequestBodyMode::Xml,
        "html" => RequestBodyMode::Html,
        "text" => RequestBodyMode::Text,
        "graphql" => RequestBodyMode::Graphql,
        "form_url_encoded" => RequestBodyMode::FormUrlEncoded,
        "multipart" => RequestBodyMode::Multipart,
        "binary" => RequestBodyMode::Binary,
        _ => return None,
    })
}

fn auth_scheme_name(scheme: AuthScheme) -> &'static str {
    match scheme {
        AuthScheme::None => "none",
        AuthScheme::Bearer => "bearer",
        AuthScheme::Basic => "basic",
        AuthScheme::ApiKey => "api_key",
        AuthScheme::Custom => "custom",
        AuthScheme::Unsupported => "unsupported",
    }
}

fn parse_auth_scheme(value: &Value) -> AuthScheme {
    match string(value, "auth_scheme", "none").as_str() {
        "bearer" => AuthScheme::Bearer,
        "basic" => AuthScheme::Basic,
        "api_key" => AuthScheme::ApiKey,
        "custom" => AuthScheme::Custom,
        "unsupported" => AuthScheme::Unsupported,
        _ => AuthScheme::None,
    }
}

fn request_tab_name(tab: RequestTab) -> &'static str {
    match tab {
        RequestTab::Docs => "docs",
        RequestTab::Params => "params",
        RequestTab::Headers => "headers",
        RequestTab::Authorization => "authorization",
        RequestTab::Body => "body",
        RequestTab::Scripts => "scripts",
        RequestTab::Settings => "settings",
        RequestTab::Variables => "variables",
    }
}

fn response_tab_name(tab: ResponseTab) -> &'static str {
    match tab {
        ResponseTab::Body => "body",
        ResponseTab::Headers => "headers",
        ResponseTab::Cookies => "cookies",
        ResponseTab::Tests => "tests",
        ResponseTab::History => "history",
    }
}

fn string(value: &Value, key: &str, default: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_owned()
}

fn optional_string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn boolean(value: &Value, key: &str, default: bool) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn number(value: &Value, key: &str, default: u64) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(default)
}

// View state is saved with the window, independently of request edits.
const VIEW_KEYS: &[&str] = &[
    "params_bulk_edit",
    "headers_bulk_edit",
    "json_body_view",
    "xml_body_view",
    "form_bulk_edit",
    "script_stage",
    "script_snippet_search",
    "request_tab",
    "response_tab",
    "response_body_view",
    "response_charset_override",
    "response_search_query",
    "response_search_target",
    "response_search_case_sensitive",
    "response_search_regex",
];

fn take_view(document: &mut Value) -> Value {
    let mut view = json!({});
    if let Some(object) = document.as_object_mut() {
        for key in VIEW_KEYS {
            if let Some(value) = object.remove(*key) {
                view[*key] = value;
            }
        }
    }
    view
}

fn window_part(raw: &str) -> Option<Value> {
    let mut value: Value = serde_json::from_str(raw).ok()?;
    for document in value.get_mut("documents")?.as_array_mut()? {
        let id = document.get("id")?.clone();
        let view = take_view(document);
        *document = json!({"id": id, "view": view});
    }
    Some(value)
}

fn draft_path(session: &Path, id: u64, generation: u64) -> Result<std::path::PathBuf, String> {
    Ok(session
        .parent()
        .ok_or("session path has no parent")?
        .join("desktop-drafts")
        .join(format!("{id}-{generation}.json")))
}

fn window_path(session: &Path, generation: u64) -> Result<std::path::PathBuf, String> {
    Ok(session
        .parent()
        .ok_or("session path has no parent")?
        .join("desktop-drafts")
        .join(format!("window-{generation}.json")))
}

fn cleanup_abandoned_drafts(session: &Path, raw: &str) {
    let Ok(manifest) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    if manifest["schema_version"] != 2 {
        return;
    }
    let Some(refs) = manifest["documents"].as_array() else {
        return;
    };
    let Ok(window) = window_path(session, 0) else {
        return;
    };
    let Some(directory) = window.parent() else {
        return;
    };
    if !fs::symlink_metadata(directory).is_ok_and(|m| m.file_type().is_dir()) {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(stem) = name.to_str().and_then(|s| s.strip_suffix(".json")) else {
            continue;
        };
        let Some((id, generation)) = stem.split_once('-') else {
            continue;
        };
        let Ok(generation) = generation.parse::<u64>() else {
            continue;
        };
        let referenced = if id == "window" {
            manifest["window_generation"].as_u64() == Some(generation)
        } else if let Ok(id) = id.parse::<u64>() {
            refs.iter()
                .any(|r| r["id"] == id && r["generation"] == generation)
        } else {
            continue;
        };
        if referenced {
            continue;
        }
        let old = fs::symlink_metadata(entry.path())
            .ok()
            .filter(|m| m.file_type().is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= Duration::from_secs(86400));
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn cleanup_abandoned_temps(session: &Path) {
    let Some(runtime) = session.parent() else {
        return;
    };
    if !fs::symlink_metadata(runtime).is_ok_and(|m| m.file_type().is_dir()) {
        return;
    }
    for directory in [runtime.to_owned(), runtime.join("desktop-drafts")] {
        if !fs::symlink_metadata(&directory).is_ok_and(|m| m.file_type().is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(stem) = name
                .to_str()
                .and_then(|s| s.strip_prefix(".desktop-session."))
                .and_then(|s| s.strip_suffix(".tmp"))
            else {
                continue;
            };
            let Some((pid, counter)) = stem.split_once('.') else {
                continue;
            };
            if pid.parse::<u32>().is_err() || counter.parse::<u64>().is_err() {
                continue;
            }
            let old = fs::symlink_metadata(entry.path())
                .ok()
                .filter(|m| m.file_type().is_file())
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age >= Duration::from_secs(86400));
            if old {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn expand_session(path: &Path, raw: &str) -> Result<String, String> {
    let mut manifest: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if manifest.get("schema_version").and_then(Value::as_u64) != Some(2) {
        return Ok(raw.to_owned());
    }
    let refs = manifest["documents"]
        .as_array()
        .cloned()
        .ok_or("session is missing its documents list")?;
    if let Some(generation) = manifest["window_generation"].as_u64() {
        let file = window_path(path, generation)?;
        if !fs::symlink_metadata(&file).is_ok_and(|m| m.file_type().is_file()) {
            return Err(format!(
                "window state is not a regular file: {}",
                file.display()
            ));
        }
        manifest = serde_json::from_str(
            &fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?,
        )
        .map_err(|e| e.to_string())?;
    }
    let views = manifest["documents"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut documents = Vec::with_capacity(refs.len());
    for reference in &refs {
        let id = reference
            .get("id")
            .and_then(Value::as_u64)
            .ok_or("invalid draft id")?;
        let generation = reference
            .get("generation")
            .and_then(Value::as_u64)
            .ok_or("invalid draft generation")?;
        let draft = draft_path(path, id, generation)?;
        if !fs::symlink_metadata(&draft).is_ok_and(|m| m.file_type().is_file()) {
            return Err(format!("draft is not a regular file: {}", draft.display()));
        }
        let raw = fs::read_to_string(&draft).map_err(|e| format!("{}: {e}", draft.display()))?;
        let mut document: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if document.get("id").and_then(Value::as_u64) != Some(id) {
            return Err("draft id does not match session".into());
        }
        let view = reference.get("view").or_else(|| {
            views
                .iter()
                .find(|v| v["id"].as_u64() == Some(id))
                .and_then(|v| v.get("view"))
        });
        if let Some(view) = view.and_then(Value::as_object) {
            document
                .as_object_mut()
                .ok_or("invalid draft")?
                .extend(view.clone());
        }
        documents.push(document);
    }
    manifest["documents"] = json!(documents);
    manifest["schema_version"] = json!(SESSION_SCHEMA_VERSION);
    serde_json::to_string(&manifest).map_err(|e| e.to_string())
}

// Publish immutable draft generations first, then atomically switch the manifest.
// A failed write leaves the previous manifest and its drafts recoverable.
fn save_split_session(
    path: &Path,
    current: &str,
    baseline: Option<&str>,
    save_window: bool,
) -> Result<String, String> {
    let mut logical: Value = serde_json::from_str(current).map_err(|e| e.to_string())?;
    let previous: Option<Value> = baseline.and_then(|s| serde_json::from_str(s).ok());
    let old_manifest: Option<Value> = match fs::read_to_string(path) {
        Ok(raw) => Some(serde_json::from_str(&raw).map_err(|e| e.to_string())?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let old_refs = old_manifest
        .as_ref()
        .filter(|v| v["schema_version"] == 2)
        .and_then(|v| v["documents"].as_array())
        .cloned()
        .unwrap_or_default();
    let old_docs = previous.as_ref().and_then(|v| v["documents"].as_array());
    let current_docs = logical
        .get("documents")
        .and_then(Value::as_array)
        .ok_or("session is missing its documents list")?;
    let same_order = old_docs.is_some_and(|docs| {
        docs.len() == current_docs.len()
            && docs
                .iter()
                .zip(current_docs)
                .all(|(a, b)| a["id"] == b["id"])
    });
    let save_window = save_window
        || !same_order
        || old_manifest.is_none()
        || old_manifest
            .as_ref()
            .is_some_and(|v| v["schema_version"] != 2 || v["window_generation"].as_u64().is_none());
    if !save_window && let Some(previous) = previous.as_ref() {
        let docs = logical["documents"].clone();
        logical = previous.clone();
        logical["documents"] = docs;
        for (new, old) in logical["documents"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(previous["documents"].as_array().unwrap())
        {
            take_view(new);
            let mut old = old.clone();
            let view = take_view(&mut old);
            new.as_object_mut()
                .ok_or("invalid draft")?
                .extend(view.as_object().unwrap().clone());
        }
    }
    let saved = serde_json::to_string(&logical).map_err(|e| e.to_string())?;
    if old_manifest.is_some() && baseline == Some(saved.as_str()) {
        return Ok(saved);
    }
    let old_window = old_manifest
        .as_ref()
        .and_then(|v| v["window_generation"].as_u64());
    let mut refs = Vec::new();
    let mut obsolete = Vec::new();
    let mut created = Vec::new();
    let result = (|| {
        for document in logical["documents"].as_array().ok_or("invalid documents")? {
            let id = document["id"].as_u64().ok_or("invalid draft id")?;
            let mut data = document.clone();
            take_view(&mut data);
            let old_ref = old_refs.iter().find(|r| r["id"].as_u64() == Some(id));
            let old_generation = old_ref.and_then(|r| r["generation"].as_u64());
            let unchanged = old_generation.is_some()
                && old_docs
                    .and_then(|docs| docs.iter().find(|d| d["id"].as_u64() == Some(id)))
                    .is_some_and(|old| {
                        let mut old = old.clone();
                        take_view(&mut old);
                        old == data
                    });
            let generation = if unchanged {
                old_generation.unwrap()
            } else {
                let generation = old_generation
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or("draft generation overflow")?;
                let file = draft_path(path, id, generation)?;
                let contents = serde_json::to_string(&data).map_err(|e| e.to_string())?;
                write_session(&file, &contents)?;
                created.push(file);
                generation
            };
            refs.push(json!({"id": id, "generation": generation}));
        }
        let window = window_part(&saved).ok_or("invalid window state")?;
        let same_window =
            old_window.is_some() && baseline.and_then(window_part).as_ref() == Some(&window);
        let window_generation = if same_window {
            old_window.unwrap()
        } else {
            let generation = old_window
                .unwrap_or(0)
                .checked_add(1)
                .ok_or("window generation overflow")?;
            let file = window_path(path, generation)?;
            write_session(
                &file,
                &serde_json::to_string(&window).map_err(|e| e.to_string())?,
            )?;
            created.push(file);
            generation
        };
        let manifest = json!({
            "kind": SESSION_KIND, "schema_version": 2,
            "window_generation": window_generation, "documents": refs
        });
        let contents = serde_json::to_string(&manifest).map_err(|e| e.to_string())?;
        write_session(path, &contents)
    })();
    if let Err(error) = result {
        for file in created {
            let _ = fs::remove_file(file);
        }
        return Err(error);
    }
    for reference in old_refs {
        let id = reference["id"].as_u64();
        let generation = reference["generation"].as_u64();
        if let (Some(id), Some(generation)) = (id, generation)
            && !refs
                .iter()
                .any(|r| r["id"] == id && r["generation"] == generation)
        {
            obsolete.push(draft_path(path, id, generation)?);
        }
    }
    for file in obsolete {
        let _ = fs::remove_file(file);
    }
    if let Some(generation) = old_window
        && window_part(&saved) != baseline.and_then(window_part)
    {
        let _ = fs::remove_file(window_path(path, generation)?);
    }
    Ok(saved)
}

fn write_session(path: &Path, contents: &str) -> Result<(), String> {
    static TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = path
        .parent()
        .ok_or("session path has no parent directory")?;
    let runtime = if parent
        .file_name()
        .is_some_and(|name| name == "desktop-drafts")
    {
        parent.parent().ok_or("draft directory has no parent")?
    } else {
        parent
    };
    for directory in [runtime, parent] {
        match fs::symlink_metadata(directory) {
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => return Err(format!("not a regular directory: {}", directory.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", directory.display())),
        }
    }
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    let ignore = runtime.join(".gitignore");
    if fs::symlink_metadata(&ignore).is_ok_and(|m| !m.file_type().is_file()) {
        return Err(format!("not a regular file: {}", ignore.display()));
    }
    let existing_ignore = match fs::read_to_string(&ignore) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("{}: {error}", ignore.display())),
    };
    let lines = existing_ignore.lines().map(str::trim).collect::<Vec<_>>();
    let mut additions = String::new();
    if !lines.contains(&"*") {
        additions.push_str("*\n");
    }
    if !lines.contains(&"!.gitignore") {
        additions.push_str("!.gitignore\n");
    }
    if !additions.is_empty() {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&ignore)
            .map_err(|error| format!("{}: {error}", ignore.display()))?;
        if !existing_ignore.is_empty() && !existing_ignore.ends_with('\n') {
            file.write_all(b"\n")
                .map_err(|error| format!("{}: {error}", ignore.display()))?;
        }
        file.write_all(additions.as_bytes())
            .map_err(|error| format!("{}: {error}", ignore.display()))?;
    }
    let temp = parent.join(format!(
        ".desktop-session.{}.{}.tmp",
        std::process::id(),
        TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    ));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temp)
            .map_err(|error| format!("{}: {error}", temp.display()))?;
        file.write_all(contents.as_bytes())
            .map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        fs::rename(&temp, path).map_err(|error| format!("{}: {error}", path.display()))?;
        #[cfg(unix)]
        let _ = fs::File::open(parent).and_then(|directory| directory.sync_all());
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::command_palette::{Command, ShortcutBinding};
    use super::*;
    use pocketfox_core::{
        SavedRequest, SavedRequestBody, create_collection, create_collection_environment,
        load_collection_request, open_or_create_workspace, save_collection_request,
    };

    fn state(root: &Path) -> WorkbenchState {
        let workspace = open_or_create_workspace(root).unwrap();
        let application = pocketfox_core::Application::new().unwrap();
        WorkbenchState::with_workspace(application, Ok(workspace))
    }

    #[test]
    fn restore_collapses_clean_duplicates_and_keeps_changed_drafts() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-duplicates-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Recovery").unwrap();
        let mut original = state(&root);
        let document = original.active_document_mut();
        document.title = "Health check".into();
        document.url = "https://example.test/health".into();
        let saved = document
            .to_saved_request("health".into(), document.title.clone(), String::new())
            .unwrap();
        save_collection_request(&collection.path, &saved, None).unwrap();
        original.open_saved_request(&collection.id, "health");
        let mut session: Value = serde_json::from_str(&original.session_value().unwrap()).unwrap();
        let documents = session["documents"].as_array_mut().unwrap();
        let saved_document = documents
            .iter()
            .find(|document| document["saved_request_id"] == "health")
            .unwrap()
            .clone();
        let mut clean = saved_document.clone();
        clean["id"] = json!(999);
        let mut changed = saved_document;
        changed["id"] = json!(1000);
        changed["description"] = json!("Keep this edit");
        documents.push(clean);
        documents.push(changed);
        session["active_document_id"] = json!(999);
        let mut recovered = state(&root);
        let notice = restore_session(&mut recovered, &session.to_string())
            .unwrap()
            .unwrap();
        assert_eq!(recovered.documents.len(), original.documents.len() + 1);
        assert_eq!(recovered.documents[recovered.active_document].id, 999);
        assert_eq!(
            recovered
                .documents
                .iter()
                .filter(|document| document.saved_request_id.as_deref() == Some("health"))
                .count(),
            1
        );
        let draft = recovered
            .documents
            .iter()
            .find(|document| document.id == 1000)
            .unwrap();
        assert_eq!(draft.saved_request_id, None);
        assert_eq!(draft.description, "Keep this edit");
        assert!(notice.contains("Removed 1 duplicate tab(s)"));
        assert!(notice.contains("kept 1 changed duplicate(s)"));
        let path = root.join("runtime/desktop-session.json");
        write_session(&path, &session.to_string()).unwrap();
        let mut persisted = state(&root);
        persisted.restore_local_session();
        persisted.flush_local_session_save();
        let manifest = fs::read_to_string(&path).unwrap();
        let expanded = expand_session(&path, &manifest).unwrap();
        assert!(!has_duplicate_saved_requests(&expanded));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn html_views_survive_session_recovery() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-html-source-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut original = state(&root);
        original.response_body_view = ResponseBodyView::HtmlPretty;
        let saved_pretty = original.session_value().unwrap();

        let mut recovered = state(&root);
        restore_session(&mut recovered, &saved_pretty).unwrap();
        assert_eq!(recovered.response_body_view, ResponseBodyView::HtmlPretty);

        original.response_body_view = ResponseBodyView::HtmlSource;
        let saved_source = original.session_value().unwrap();
        restore_session(&mut recovered, &saved_source).unwrap();

        assert_eq!(recovered.response_body_view, ResponseBodyView::HtmlSource);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn auto_response_view_survives_session_recovery() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-auto-view-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut original = state(&root);
        original.response_body_view = ResponseBodyView::Auto;
        original.response_charset_override = "windows-1252".into();
        let saved = original.session_value().unwrap();

        let mut recovered = state(&root);
        restore_session(&mut recovered, &saved).unwrap();

        assert!(recovered.response_body_view == ResponseBodyView::Auto);
        assert_eq!(recovered.response_charset_override, "windows-1252");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn image_response_view_survives_session_recovery() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-image-view-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut original = state(&root);
        original.response_body_view = ResponseBodyView::Image;
        let saved = original.session_value().unwrap();

        let mut recovered = state(&root);
        restore_session(&mut recovered, &saved).unwrap();

        assert_eq!(recovered.response_body_view, ResponseBodyView::Image);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn graphql_draft_fields_survive_session_recovery() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-session-graphql-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut original = state(&root);
        original.body_mode = RequestBodyMode::Graphql;
        original.body_texts.insert(
            RequestBodyMode::Graphql,
            "query User($id: ID!) { user(id: $id) { name } }".into(),
        );
        original.graphql_variables = r#"{"id":"42"}"#.into();
        original.graphql_operation_name = Some("User".into());
        let saved = original.session_value().unwrap();

        let mut recovered = state(&root);
        restore_session(&mut recovered, &saved).unwrap();

        let document = &recovered.documents[0];
        assert_eq!(document.body_mode, RequestBodyMode::Graphql);
        assert_eq!(
            document.body_texts[&RequestBodyMode::Graphql],
            "query User($id: ID!) { user(id: $id) { name } }"
        );
        assert_eq!(document.graphql_variables, r#"{"id":"42"}"#);
        assert_eq!(document.graphql_operation_name.as_deref(), Some("User"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn local_session_round_trip_keeps_tabs_and_full_request_text() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-session-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut original = state(&root);
        original.title = "Draft with secret".into();
        original.url_input = "https://example.test/items?token=local-secret".into();
        original.params = vec![NameValue::new("token", "local-secret")];
        original.headers = vec![NameValue::new("Authorization", "Bearer local-secret")];
        original.auth_scheme = AuthScheme::Bearer;
        original.auth_value = "local-secret".into();
        original.auth_username = "user-local".into();
        original.auth_password = "password-local".into();
        original.body_mode = RequestBodyMode::Json;
        original.body_texts.insert(
            RequestBodyMode::Json,
            "{\r\n  \"token\": \"local-secret\"\r\n}".into(),
        );
        original.pre_request_script = "const token = 'local-secret';".into();
        original.response_tab = ResponseTab::History;
        original.response_body_view = ResponseBodyView::Tree;
        original.sidebar_search = "health".into();
        original.always_discard_unsaved_tabs = true;
        original
            .script_variables
            .insert("token".into(), "local-secret".into());
        original.new_variable_name = "temporary".into();
        original.new_variable_value = "draft-value".into();
        original.shortcuts.set(
            Command::SaveRequest,
            ShortcutBinding {
                key: egui::Key::Q,
                shift: true,
                alt: false,
            },
        );
        original.new_document();
        original.method = "POST".into();
        original.select_document(2);
        original.sidebar_width = 320.0;
        original.editor_panel_height = 410.0;
        original.set_network_retention_limit(250);
        let saved = original.session_value().unwrap();

        let mut recovered = state(&root);
        let notice = restore_session(&mut recovered, &saved).unwrap().unwrap();

        assert_eq!(recovered.documents.len(), 2);
        assert_eq!(recovered.active_document, 1);
        assert_eq!(recovered.documents[0].auth_value, "local-secret");
        assert_eq!(recovered.documents[0].response_tab, ResponseTab::History);
        assert!(recovered.documents[0].response_body_view == ResponseBodyView::Tree);
        assert_eq!(recovered.documents[0].auth_username, "user-local");
        assert_eq!(recovered.documents[0].auth_password, "password-local");
        assert_eq!(
            recovered.documents[0].headers[0].value,
            "Bearer local-secret"
        );
        assert_eq!(
            recovered.documents[0].body_texts[&RequestBodyMode::Json],
            "{\r\n  \"token\": \"local-secret\"\r\n}"
        );
        assert_eq!(
            recovered.documents[0].pre_request_script,
            "const token = 'local-secret';"
        );
        assert_eq!(
            recovered.documents[0].script_variables["token"],
            "local-secret"
        );
        assert_eq!(recovered.documents[0].new_variable_value, "draft-value");
        assert_eq!(recovered.sidebar_width, 320.0);
        assert_eq!(recovered.editor_panel_height, 410.0);
        assert_eq!(recovered.network_retention_limit, 250);
        assert!(
            recovered
                .documents
                .iter()
                .all(|document| document.network_retention_limit == 250)
        );
        assert_eq!(recovered.sidebar_search, "health");
        assert!(recovered.always_discard_unsaved_tabs);
        assert_eq!(
            recovered.shortcuts.binding(Command::SaveRequest),
            Some(ShortcutBinding {
                key: egui::Key::Q,
                shift: true,
                alt: false,
            })
        );
        assert!(notice.contains("Recovered 2 request tab(s)"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn always_discard_preference_closes_dirty_tab_without_confirmation() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-discard-tab-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut workbench = state(&root);
        workbench.documents[0].title = "Unsaved draft".into();
        workbench.documents[0].url_input = "https://example.test/changed".into();
        workbench.always_discard_unsaved_tabs = true;

        let tab_id = workbench.documents[0].id;
        workbench.request_close_document(tab_id);

        assert!(!workbench.close_confirmation_pending());
        assert_eq!(workbench.documents.len(), 1);
        assert_ne!(workbench.documents[0].title, "Unsaved draft");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn session_does_not_persist_response_data_or_in_flight_request_state() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-no-response-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut original = state(&root);
        original.active_document_mut().result = Some(Ok(pocketfox_core::HttpResponse {
            status: 200,
            reason: Some("OK".into()),
            version: "HTTP/1.1".into(),
            headers: Vec::new(),
            request_headers: Vec::new(),
            body: b"response-only-secret".to_vec().into(),
            elapsed: std::time::Duration::ZERO,
            timing: Default::default(),
            final_url: "https://example.test".into(),
            redirect_chain: Vec::new(),
            warnings: Vec::new(),
        }));
        let (_sender, receiver) = std::sync::mpsc::channel();
        original.active_document_mut().pending = Some(receiver);

        let serialized = original.session_value().unwrap();
        let value: Value = serde_json::from_str(&serialized).unwrap();
        let document = &value["documents"][0];
        assert!(document.get("result").is_none());
        assert!(document.get("pending").is_none());
        assert!(!serialized.contains("response-only-secret"));

        let mut recovered = state(&root);
        restore_session(&mut recovered, &serialized).unwrap();
        assert!(recovered.documents[0].result.is_none());
        assert!(recovered.documents[0].pending.is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn local_session_round_trip_keeps_unknown_authorization_payload() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-unknown-auth-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut original = state(&root);
        original.auth_scheme = AuthScheme::Unsupported;
        original.unsupported_authorization = Some(AuthorizationDraft::Unsupported {
            kind: "oauth2".into(),
            raw: json!({ "kind": "oauth2", "access_token": "local-secret" }),
        });
        let saved = original.session_value().unwrap();

        let mut recovered = state(&root);
        restore_session(&mut recovered, &saved).unwrap();

        assert_eq!(recovered.documents[0].auth_scheme, AuthScheme::Unsupported);
        assert_eq!(
            recovered.documents[0].unsupported_authorization,
            original.unsupported_authorization
        );
    }

    #[test]
    fn older_sessions_without_a_retention_limit_use_the_default() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-retention-default-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let original = state(&root);
        let mut saved: Value = serde_json::from_str(&original.session_value().unwrap()).unwrap();
        saved
            .as_object_mut()
            .unwrap()
            .remove("network_retention_limit");

        let mut recovered = state(&root);
        restore_session(&mut recovered, &saved.to_string()).unwrap();

        assert_eq!(
            recovered.network_retention_limit,
            super::super::DEFAULT_NETWORK_EVENT_RETENTION_LIMIT
        );
        assert_eq!(
            recovered.documents[0].network_retention_limit,
            super::super::DEFAULT_NETWORK_EVENT_RETENTION_LIMIT
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn corrupt_or_wrong_workspace_session_is_rejected_without_replacing_state() {
        let first_root =
            std::env::temp_dir().join(format!("pocketfox-session-a-{}", std::process::id()));
        let second_root =
            std::env::temp_dir().join(format!("pocketfox-session-b-{}", std::process::id()));
        let _ = fs::remove_dir_all(&first_root);
        let _ = fs::remove_dir_all(&second_root);
        let source = state(&first_root);
        let saved = source.session_value().unwrap();
        let mut other = state(&second_root);
        assert!(
            restore_session(&mut other, &saved)
                .unwrap_err()
                .contains("different workspace")
        );
        assert_eq!(other.documents.len(), 1);
        assert!(restore_session(&mut other, "not json").is_err());
        let _ = fs::remove_dir_all(first_root);
        let _ = fs::remove_dir_all(second_root);
    }

    #[test]
    fn session_file_is_written_under_an_ignored_runtime_directory() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-session-write-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let path = root.join("runtime/desktop-session.json");
        write_session(&path, "{\"kind\":\"test\"}").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"kind\":\"test\"}");
        assert_eq!(
            fs::read_to_string(root.join("runtime/.gitignore")).unwrap(),
            "*\n!.gitignore\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn session_writer_extends_existing_runtime_gitignore() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-session-ignore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let runtime = root.join("runtime");
        fs::create_dir_all(&runtime).unwrap();
        fs::write(runtime.join(".gitignore"), "request-file-references.json\n").unwrap();
        write_session(&runtime.join("desktop-session.json"), "{}").unwrap();
        let ignore = fs::read_to_string(runtime.join(".gitignore")).unwrap();
        assert!(ignore.contains("request-file-references.json"));
        assert!(ignore.lines().any(|line| line.trim() == "*"));
        assert!(ignore.lines().any(|line| line.trim() == "!.gitignore"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn app_session_flush_and_restore_use_the_workspace_runtime_file() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-lifecycle-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut original = state(&root);
        original.title = "Recover me".into();
        original.flush_local_session_save();
        assert!(root.join("runtime/desktop-session.json").is_file());

        let mut restored = state(&root);
        restored.restore_local_session();
        assert_eq!(restored.title, "Recover me");
        assert!(
            restored
                .recovery_notice
                .as_deref()
                .unwrap()
                .contains("Recovered")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn idle_autosave_flushes_the_latest_debounced_session() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-session-autosave-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut workbench = state(&root);
        workbench.session_baseline = Some(workbench.session_value().unwrap());
        workbench.title = "Debounced draft".into();
        workbench.session_pending = Some(workbench.session_value().unwrap());
        let now = Instant::now();
        workbench.session_changed_at =
            Some(now - Duration::from_secs(workbench.autosave_interval_secs + 1));
        workbench.session_checked_at = now - SESSION_CHECK_INTERVAL - Duration::from_secs(1);

        workbench.poll_local_session_save(&egui::Context::default());

        let mut restored = state(&root);
        restored.restore_local_session();
        assert_eq!(restored.title, "Debounced draft");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn explicit_save_and_autosave_keep_collection_and_newer_draft_separate() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-save-lifecycle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Save lifecycle").unwrap();
        let mut workbench = state(&root);
        let document = workbench.active_document_mut();
        document.title = "Request A".into();
        document.url = "https://example.test/health".into();
        let saved = document
            .to_saved_request("health".into(), document.title.clone(), String::new())
            .unwrap();
        save_collection_request(&collection.path, &saved, None).unwrap();
        workbench.refresh_workspace();
        workbench.open_saved_request(&collection.id, "health");
        workbench.flush_local_session_save();

        workbench.title = "Request B".into();
        workbench.flush_local_session_save();
        assert_eq!(
            load_collection_request(&collection.path, "health")
                .unwrap()
                .name,
            "Request A"
        );
        workbench.save_active();
        assert!(workbench.workspace_error.is_none());
        assert_eq!(
            load_collection_request(&collection.path, "health")
                .unwrap()
                .name,
            "Request B"
        );
        workbench.title = "Request C".into();
        workbench.flush_local_session_save();

        let mut restored = state(&root);
        restored.restore_local_session();
        assert_eq!(restored.title, "Request C");
        assert_eq!(
            load_collection_request(&collection.path, "health")
                .unwrap()
                .name,
            "Request B"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn draft_changes_do_not_rewrite_other_drafts_or_window_state() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-split-session-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut workbench = state(&root);
        workbench.new_document();
        let path = root.join("runtime/desktop-session.json");
        let initial = workbench.session_value().unwrap();
        let saved = save_split_session(&path, &initial, None, true).unwrap();
        let manifest: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let window_generation = manifest["window_generation"].as_u64().unwrap();
        let window_file = window_path(&path, window_generation).unwrap();
        let window_bytes = fs::read(&window_file).unwrap();
        let refs = manifest["documents"].as_array().unwrap();
        let first_id = refs[0]["id"].as_u64().unwrap();
        let first_gen = refs[0]["generation"].as_u64().unwrap();
        let first_path = draft_path(&path, first_id, first_gen).unwrap();
        let first_bytes = fs::read(&first_path).unwrap();

        workbench.title = "Changed draft".into();
        workbench.sidebar_width += 20.0;
        let current = workbench.session_value().unwrap();
        let persisted = save_split_session(&path, &current, Some(&saved), false).unwrap();
        let manifest: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(manifest["window_generation"], window_generation);
        assert_eq!(fs::read(window_file).unwrap(), window_bytes);
        assert_eq!(fs::read(&first_path).unwrap(), first_bytes);
        assert_ne!(persisted, current);
        let mut restored = state(&root);
        restored.restore_local_session();
        assert_eq!(restored.title, "Changed draft");
        assert_ne!(restored.sidebar_width, workbench.sidebar_width);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_draft_preserves_session_on_restore() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-missing-draft-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let workbench = state(&root);
        let path = root.join("runtime/desktop-session.json");
        save_split_session(&path, &workbench.session_value().unwrap(), None, true).unwrap();
        let manifest_raw = fs::read_to_string(&path).unwrap();
        let manifest: Value = serde_json::from_str(&manifest_raw).unwrap();
        let reference = &manifest["documents"][0];
        fs::remove_file(
            draft_path(
                &path,
                reference["id"].as_u64().unwrap(),
                reference["generation"].as_u64().unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        let mut restored = state(&root);
        restored.restore_local_session();
        assert!(restored.session_restore_failed);
        restored.flush_local_session_save();
        assert_eq!(fs::read_to_string(path).unwrap(), manifest_raw);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn session_autosave_failure_keeps_draft_and_shows_recovery_notice() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-read-only-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut workbench = state(&root);
        let previous = workbench.session_value().unwrap();
        workbench.session_baseline = Some(previous);
        workbench.title = "Draft while workspace is read-only".into();
        workbench.session_pending = Some(workbench.session_value().unwrap());
        let runtime = root.join("runtime");
        fs::write(&runtime, "blocks runtime directory creation").unwrap();
        workbench.session_path = Some(runtime.join("desktop-session.json"));
        let now = Instant::now();
        workbench.session_changed_at =
            Some(now - Duration::from_secs(workbench.autosave_interval_secs + 1));
        workbench.session_checked_at = now - SESSION_CHECK_INTERVAL - Duration::from_secs(1);

        workbench.poll_local_session_save(&egui::Context::default());

        assert_eq!(workbench.title, "Draft while workspace is read-only");
        assert!(workbench.session_pending.is_some());
        assert!(workbench.recovery_notice.as_deref().is_some_and(|notice| {
            notice.contains("Session recovery could not be saved locally")
        }));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unreadable_session_is_preserved_and_not_replaced_by_empty_state() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-session-corrupt-file-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut state = state(&root);
        let path = root.join("runtime/desktop-session.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "broken session contents").unwrap();

        state.restore_local_session();
        state.title = "Unsaved new state".into();
        state.flush_local_session_save();

        assert_eq!(fs::read_to_string(path).unwrap(), "broken session contents");
        assert!(
            state
                .recovery_notice
                .as_deref()
                .unwrap()
                .contains("kept unchanged")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn recovered_draft_detects_external_source_change_and_cannot_overwrite_it() {
        let root =
            std::env::temp_dir().join(format!("pocketfox-session-conflict-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Recovery").unwrap();
        let saved = SavedRequest {
            id: "health-check".into(),
            name: "Health check".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/health".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        let snapshot = save_collection_request(&collection.path, &saved, None).unwrap();
        let environment = create_collection_environment(&collection.path, "Staging").unwrap();

        let mut original = state(&root);
        original.open_saved_request(&collection.id, "health-check");
        original.select_environment(Some(&environment.profile.id));
        original.description = "Unsaved local edit".into();
        let session = original.session_value().unwrap();

        let mut external = load_collection_request(&collection.path, "health-check").unwrap();
        external.description = "Changed outside PocketFox".into();
        save_collection_request(&collection.path, &external, Some(&snapshot)).unwrap();

        let mut recovered = state(&root);
        let notice = restore_session(&mut recovered, &session).unwrap().unwrap();
        assert!(notice.contains("source requests changed on disk"));
        assert_eq!(recovered.description, "Unsaved local edit");
        assert_eq!(recovered.saved_baseline.as_ref().unwrap().description, "");
        assert_eq!(
            recovered.saved_baseline.as_ref().unwrap().snapshot,
            snapshot
        );
        assert_eq!(
            recovered.selected_environment.as_ref().unwrap().name,
            "Staging"
        );
        recovered.save_active();
        assert!(
            recovered
                .workspace_error
                .as_deref()
                .unwrap()
                .contains("changed on disk")
        );
        let persisted = load_collection_request(&collection.path, "health-check").unwrap();
        assert_eq!(persisted.description, "Changed outside PocketFox");
        let _ = fs::remove_dir_all(root);
    }
}

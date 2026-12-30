use super::super::response_search::{
    QueryMode, SearchOptions, SearchResult, SearchTarget, search_body, search_text,
};
use super::{
    AuthScheme, DEFAULT_NETWORK_EVENT_RETENTION_LIMIT, ManualResponseExampleEditor,
    RequestDocument, RequestTab, ResponseBodyView, ResponseTab, ScriptStage,
};
use super::{invalid_body_confirmation_required, run_until_cancel};
use eframe::egui;
use pocketfox_core::{
    Application, AuthPlacement, AuthorizationDraft, HttpRequest, HttpRequestDraft, NameValue,
    RequestBodyDraft, RequestBodyMode, ResponseQueryLanguage, SavedRequest, SavedRequestBody,
    ScriptLimits, ScriptedHttpExecution, VariableDefinition, VariableScopes, execute_script,
    load_inherited_script_plan, parse_url_path_parameters, parse_url_query,
    prepare_http_request_with_variables, query_response_bytes,
};
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

impl RequestDocument {
    pub(super) fn replace_from_saved_request(&mut self, saved: SavedRequest) {
        self.external_comparison = None;
        self.title = saved.name.clone();
        self.description = saved.description.clone();
        self.tags_text = saved.tags.join("\n");
        self.method = saved.method.clone();
        self.url = saved.url.clone();
        self.url_input = saved.url.clone();
        self.url_required = false;
        self.params = if saved.query_params.is_empty() {
            vec![NameValue::new("", "")]
        } else {
            saved.query_params.clone()
        };
        if !saved.query_params.is_empty()
            && !saved.url.contains('?')
            && !saved
                .query_params
                .iter()
                .any(|field| field.name.contains("{{") || field.value.contains("{{"))
            && let Ok(url) = pocketfox_core::compose_url_query(&saved.url, &self.params)
        {
            self.url_input = url;
        }
        let parsed_path_params = parse_url_path_parameters(&saved.url).unwrap_or_default();
        self.path_params = super::super::request_editor::merge_path_parameters(
            parsed_path_params,
            &saved.path_params,
        );
        self.headers = if saved.headers.is_empty() {
            vec![NameValue::new("", "")]
        } else {
            saved.headers.clone()
        };
        self.pre_request_script = saved.pre_request_script.clone();
        self.post_response_script = saved.post_response_script.clone();
        self.request_timeout_ms = saved.timeout_ms.unwrap_or(30_000);
        self.record_history = saved.record_history;
        self.follow_redirects = saved.follow_redirects.unwrap_or(true);
        self.max_redirects = saved.max_redirects.unwrap_or(10);
        self.verify_tls_certificates = saved.verify_tls_certificates.unwrap_or(true);
        self.strip_sensitive_headers_on_cross_origin = saved
            .strip_sensitive_headers_on_cross_origin
            .unwrap_or(true);
        self.sensitive_headers_text = saved.additional_sensitive_headers.join(", ");
        self.auth_name.clear();
        self.auth_value.clear();
        self.auth_username.clear();
        self.auth_password.clear();
        self.auth_placement = AuthPlacement::Header;
        self.unsupported_authorization = match &saved.authorization {
            AuthorizationDraft::Unsupported { .. } => Some(saved.authorization.clone()),
            _ => None,
        };
        self.auth_scheme = match saved.authorization.clone() {
            AuthorizationDraft::None => super::AuthScheme::None,
            AuthorizationDraft::Bearer { token } => {
                self.auth_value = token;
                super::AuthScheme::Bearer
            }
            AuthorizationDraft::Basic { username, password } => {
                self.auth_username = username;
                self.auth_password = password;
                super::AuthScheme::Basic
            }
            AuthorizationDraft::ApiKey {
                name,
                value,
                placement,
            } => {
                self.auth_name = name;
                self.auth_value = value;
                self.auth_placement = placement;
                super::AuthScheme::ApiKey
            }
            AuthorizationDraft::Custom {
                name,
                value,
                placement,
            } => {
                self.auth_name = name;
                self.auth_value = value;
                self.auth_placement = placement;
                super::AuthScheme::Custom
            }
            AuthorizationDraft::Unsupported { .. } => super::AuthScheme::Unsupported,
        };
        self.body_texts.clear();
        self.body_content_type.clear();
        self.graphql_variables.clear();
        self.graphql_operation_name = None;
        self.params_bulk_edit = false;
        self.headers_bulk_edit = false;
        self.params_bulk_text.clear();
        self.headers_bulk_text.clear();
        self.form_fields = vec![NameValue::new("", "")];
        self.multipart_fields.clear();
        self.form_bulk_edit = false;
        self.form_bulk_text.clear();
        self.binary_file = None;
        self.binary_content_type = "application/octet-stream".into();
        self.body_mode = RequestBodyMode::None;
        self.last_raw_body_mode = RequestBodyMode::Json;
        match &saved.body {
            SavedRequestBody::Empty => {}
            SavedRequestBody::Raw { text, content_type } => {
                self.body_mode = match content_type.to_ascii_lowercase().as_str() {
                    "application/json" => RequestBodyMode::Json,
                    "application/xml" | "text/xml" => RequestBodyMode::Xml,
                    "text/html" => RequestBodyMode::Html,
                    "text/plain" => RequestBodyMode::Text,
                    _ => RequestBodyMode::Raw,
                };
                self.last_raw_body_mode = self.body_mode;
                self.body_content_type = content_type.clone();
                self.body_texts.insert(self.body_mode, text.clone());
            }
            SavedRequestBody::Graphql {
                document,
                variables,
                operation_name,
            } => {
                self.body_mode = RequestBodyMode::Graphql;
                self.body_texts
                    .insert(RequestBodyMode::Graphql, document.clone());
                self.graphql_variables = variables.clone();
                self.graphql_operation_name = operation_name.clone();
            }
            SavedRequestBody::FormUrlEncoded(fields) => {
                self.body_mode = RequestBodyMode::FormUrlEncoded;
                self.form_fields = if fields.is_empty() {
                    vec![NameValue::new("", "")]
                } else {
                    fields.clone()
                };
            }
            SavedRequestBody::Multipart(fields) => {
                self.body_mode = RequestBodyMode::Multipart;
                self.multipart_fields = fields.clone();
            }
            SavedRequestBody::BinaryFile {
                reference,
                content_type,
            } => {
                self.body_mode = RequestBodyMode::Binary;
                self.binary_file = Some(reference.clone());
                self.binary_content_type = content_type.clone();
            }
        }
        self.saved_request_id = Some(saved.id.clone());
        self.saved_snapshot = Some(saved.snapshot.clone());
        self.saved_baseline = Some(saved);
        self.refresh_saved_source_path();
        self.external_change = None;
        self.confirm_external_reload = false;
    }

    pub(in crate::ui) fn new(id: u64, application: Arc<Application>) -> Self {
        Self {
            id,
            application,
            workspace_root: pocketfox_core::default_workspace_path(),
            collection_path: None,
            request_timeout_ms: 30_000,
            record_history: true,
            follow_redirects: true,
            max_redirects: 10,
            verify_tls_certificates: true,
            strip_sensitive_headers_on_cross_origin: true,
            sensitive_headers_text: String::new(),
            title: "New Request".to_owned(),
            description: String::new(),
            tags_text: String::new(),
            method: "GET".to_owned(),
            url: String::new(),
            url_input: String::new(),
            url_required: false,
            params: vec![NameValue::new("", "")],
            path_params: Vec::new(),
            headers: vec![NameValue::new("", "")],
            params_bulk_edit: false,
            headers_bulk_edit: false,
            params_bulk_text: String::new(),
            headers_bulk_text: String::new(),
            auth_scheme: AuthScheme::None,
            unsupported_authorization: None,
            auth_placement: AuthPlacement::Header,
            auth_name: String::new(),
            auth_value: String::new(),
            auth_username: String::new(),
            auth_password: String::new(),
            body_mode: RequestBodyMode::None,
            body_summary_cache: None,
            body_validation_cache: None,
            last_raw_body_mode: RequestBodyMode::Json,
            last_sent_body_mode: None,
            graphql_variables: String::new(),
            graphql_operation_name: None,
            invalid_json_confirmation_pending: false,
            pending_large_file_warnings: Vec::new(),
            pending_large_file_copy: None,
            dry_run_open: false,
            dry_run_reveal: false,
            pending_dry_run_checksum: None,
            ready_dry_run_checksum: None,
            pending_dry_run_partial_checksum: None,
            ready_dry_run_partial_checksum: None,
            code_generation_open: false,
            code_generation_target: pocketfox_core::CodeTarget::Curl,
            code_generation_reveal: false,
            body_texts: std::collections::HashMap::new(),
            body_content_type: String::new(),
            form_fields: vec![NameValue::new("", "")],
            multipart_fields: Vec::new(),
            binary_file: None,
            binary_content_type: "application/octet-stream".into(),
            form_bulk_edit: false,
            form_bulk_text: String::new(),
            script_stage: ScriptStage::PreRequest,
            last_script_stage: ScriptStage::PreRequest,
            pending_script_line: None,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            script_snippet_search: String::new(),
            script_variables: std::collections::BTreeMap::new(),
            new_variable_name: String::new(),
            new_variable_value: String::new(),
            script_result: None,
            script_execution: None,
            saved_collection_id: None,
            saved_request_id: None,
            workspace_variables: Vec::new(),
            collection_variables: Vec::new(),
            workspace_variable_snapshot: "[]".into(),
            collection_variable_snapshot: "[]".into(),
            variable_error: None,
            variable_notice: None,
            variable_reviewed_snapshot: None,
            variable_values_revealed: false,
            pending_variable_scope_update: None,
            saved_snapshot: None,
            saved_baseline: None,
            saved_source_path: None,
            external_change: None,
            confirm_external_reload: false,
            external_comparison: None,
            environments: Vec::new(),
            selected_environment: None,
            request_tab: RequestTab::Params,
            variable_diagnostics: Vec::new(),
            focused_variable_name: None,
            variable_focus_pending: false,
            focus_new_variable_value: false,
            response_tab: ResponseTab::Body,
            response_body_view: ResponseBodyView::Auto,
            image_preview_cache: None,
            response_charset_override: "auto".into(),
            cookie_values_visible: false,
            response_find_open: false,
            response_find_focus: false,
            response_search_query: String::new(),
            response_search_target: SearchTarget::Body,
            response_search_case_sensitive: false,
            response_search_regex: false,
            response_search_result: None,
            response_search_index: 0,
            response_query_mode: QueryMode::Text,
            response_query_expression: String::new(),
            response_query_result: None,
            response_query_capture_name: String::new(),
            response_query_capture_status: None,
            result: None,
            download_response_requested: false,
            download_response_ready: false,
            response_example_dialog_open: false,
            response_example_name: String::new(),
            response_example_description: String::new(),
            response_example_tags: String::new(),
            response_example_is_error: false,
            response_example_make_default: false,
            response_example_secret_reviewed: false,
            response_example_secret_review: None,
            response_example_metadata_secret_review: None,
            response_example_error: None,
            response_examples: Vec::new(),
            response_example_preview: None,
            response_example_delete_pending: None,
            response_example_update_target: None,
            response_example_metadata_edit: false,
            response_example_environment_id: None,
            response_example_manual: ManualResponseExampleEditor::default(),
            latest_effective_request: None,
            execution_history: Vec::new(),
            execution_history_error: None,
            execution_history_loaded: false,
            history_clear_confirmation_pending: false,
            network_events: Vec::new(),
            network_retention_limit: DEFAULT_NETWORK_EVENT_RETENTION_LIMIT,
            active_network_correlation_id: None,
            last_request_warning: None,
            pending: None,
            pending_cancel: None,
            pending_script: None,
            pending_response_search: None,
            pending_response_query: None,
            pending_network_events: None,
        }
    }

    pub(super) fn to_saved_request(
        &self,
        id: String,
        name: String,
        snapshot: String,
    ) -> Result<SavedRequest, String> {
        let text = |mode| self.body_texts.get(&mode).cloned().unwrap_or_default();
        let body = match self.body_mode {
            RequestBodyMode::None => SavedRequestBody::Empty,
            RequestBodyMode::Raw => SavedRequestBody::Raw {
                text: text(RequestBodyMode::Raw),
                content_type: self.body_content_type.clone(),
            },
            RequestBodyMode::Graphql => SavedRequestBody::Graphql {
                document: text(RequestBodyMode::Graphql),
                variables: self.graphql_variables.clone(),
                operation_name: self.graphql_operation_name.clone(),
            },
            RequestBodyMode::Json => SavedRequestBody::Raw {
                text: text(RequestBodyMode::Json),
                content_type: "application/json".into(),
            },
            RequestBodyMode::Xml => SavedRequestBody::Raw {
                text: text(RequestBodyMode::Xml),
                content_type: "application/xml".into(),
            },
            RequestBodyMode::Html => SavedRequestBody::Raw {
                text: text(RequestBodyMode::Html),
                content_type: "text/html".into(),
            },
            RequestBodyMode::Text => SavedRequestBody::Raw {
                text: text(RequestBodyMode::Text),
                content_type: "text/plain".into(),
            },
            RequestBodyMode::FormUrlEncoded => {
                SavedRequestBody::FormUrlEncoded(self.form_fields.clone())
            }
            RequestBodyMode::Multipart => {
                SavedRequestBody::Multipart(self.multipart_fields.clone())
            }
            RequestBodyMode::Binary => SavedRequestBody::BinaryFile {
                reference: self
                    .binary_file
                    .clone()
                    .ok_or("select a file for the binary request body")?,
                content_type: self.binary_content_type.clone(),
            },
        };
        let (url, parsed_query) = if self.url_input.trim().is_empty() {
            (String::new(), Vec::new())
        } else {
            parse_url_query(self.url_input.trim())?
        };
        let query_params = if self.url_input.contains('?') {
            super::super::request_editor::merge_parsed_parameters(parsed_query, &self.params)
        } else {
            self.params
                .iter()
                .filter(|field| !field.name.is_empty() || !field.value.is_empty())
                .cloned()
                .collect()
        };
        Ok(SavedRequest {
            id,
            name,
            description: self.description.clone(),
            tags: self
                .tags_text
                .lines()
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
                .collect(),
            method: self.method.trim().to_ascii_uppercase(),
            url,
            path_params: self.path_params.clone(),
            query_params,
            headers: self
                .headers
                .iter()
                .filter(|field| !field.name.is_empty() || !field.value.is_empty())
                .cloned()
                .collect(),
            authorization: self.authorization_draft(),
            body,
            pre_request_script: self.pre_request_script.clone(),
            post_response_script: self.post_response_script.clone(),
            timeout_ms: Some(self.request_timeout_ms),
            follow_redirects: Some(self.follow_redirects),
            max_redirects: Some(self.max_redirects),
            verify_tls_certificates: Some(self.verify_tls_certificates),
            strip_sensitive_headers_on_cross_origin: Some(
                self.strip_sensitive_headers_on_cross_origin,
            ),
            additional_sensitive_headers: self
                .sensitive_headers_text
                .split(',')
                .map(str::trim)
                .filter(|header| !header.is_empty())
                .map(str::to_owned)
                .collect(),
            record_history: self.record_history,
            snapshot,
        })
    }

    pub(in crate::ui) fn prepare_response_example_editor(
        &mut self,
        example: &pocketfox_core::ResponseExample,
        edit_metadata: bool,
    ) {
        self.response_example_manual.active = false;
        self.response_example_update_target = Some(example.id.clone());
        self.response_example_metadata_edit = edit_metadata;
        self.response_example_secret_review = None;
        self.response_example_metadata_secret_review = None;
        self.response_example_name = example.name.clone();
        self.response_example_description = example.description.clone();
        self.response_example_tags = example.tags.join("\n");
        self.response_example_is_error = matches!(
            example.variant,
            pocketfox_core::ResponseExampleVariant::Error
        );
        self.response_example_environment_id = example.environment_id.clone();
        self.response_example_make_default = example.is_default;
        self.response_example_secret_reviewed = false;
        self.response_example_secret_review = None;
        self.response_example_error = None;
    }

    pub(in crate::ui) fn save_response_example_metadata(
        &self,
    ) -> Result<pocketfox_core::ResponseExample, String> {
        let collection_path = self
            .collection_path
            .as_deref()
            .ok_or_else(|| "collection is not available for response examples".to_owned())?;
        let request_id = self
            .saved_request_id
            .as_deref()
            .ok_or_else(|| "saved request is not available for response examples".to_owned())?;
        let example_id = self
            .response_example_update_target
            .as_deref()
            .ok_or_else(|| "response example edit target is not available".to_owned())?;
        let draft = self.response_example_metadata_draft()?;
        pocketfox_core::update_response_example_metadata(
            collection_path,
            request_id,
            example_id,
            &draft,
        )
    }

    pub(in crate::ui) fn response_example_metadata_draft(
        &self,
    ) -> Result<pocketfox_core::ResponseExampleMetadataDraft, String> {
        let draft = pocketfox_core::ResponseExampleMetadataDraft {
            name: self.response_example_name.clone(),
            description: self.response_example_description.clone(),
            tags: self
                .response_example_tags
                .lines()
                .map(str::to_owned)
                .collect(),
            variant: if self.response_example_is_error {
                pocketfox_core::ResponseExampleVariant::Error
            } else {
                pocketfox_core::ResponseExampleVariant::Success
            },
            environment_id: self.response_example_environment_id.clone(),
        };
        Ok(draft)
    }

    pub(in crate::ui) fn is_sending(&self) -> bool {
        self.pending.is_some()
    }

    pub(in crate::ui) fn refresh_execution_history(&mut self) {
        let Some((workspace_root, collection_id, request_id)) = self
            .workspace_root
            .clone()
            .zip(self.saved_collection_id.clone())
            .zip(self.saved_request_id.clone())
            .map(|((root, collection), request)| (root, collection, request))
        else {
            self.execution_history.clear();
            self.execution_history_error = Some("Save this request to view its history".into());
            self.execution_history_loaded = true;
            return;
        };
        match pocketfox_core::list_execution_history(
            workspace_root,
            Some(&collection_id),
            Some(&request_id),
        ) {
            Ok(entries) => {
                self.execution_history = entries;
                self.execution_history_error = None;
            }
            Err(error) => {
                self.execution_history.clear();
                self.execution_history_error = Some(error);
            }
        }
        self.execution_history_loaded = true;
    }

    pub(in crate::ui) fn clear_saved_request_history(&mut self) {
        let Some((workspace_root, collection_id, request_id)) = self
            .workspace_root
            .clone()
            .zip(self.saved_collection_id.clone())
            .zip(self.saved_request_id.clone())
            .map(|((root, collection), request)| (root, collection, request))
        else {
            self.execution_history_error =
                Some("Save this request before clearing its history".into());
            return;
        };
        match pocketfox_core::clear_execution_history(
            workspace_root,
            Some(&collection_id),
            Some(&request_id),
        ) {
            Ok(_) => self.refresh_execution_history(),
            Err(error) => self.execution_history_error = Some(error),
        }
        self.history_clear_confirmation_pending = false;
    }

    pub(in crate::ui) fn is_dirty(&self) -> bool {
        let Some(baseline) = &self.saved_baseline else {
            return true;
        };
        let mut baseline = baseline.clone();
        baseline.timeout_ms = Some(baseline.timeout_ms.unwrap_or(30_000));
        baseline.follow_redirects = Some(baseline.follow_redirects.unwrap_or(true));
        baseline.max_redirects = Some(baseline.max_redirects.unwrap_or(10));
        baseline.verify_tls_certificates = Some(baseline.verify_tls_certificates.unwrap_or(true));
        baseline.strip_sensitive_headers_on_cross_origin = Some(
            baseline
                .strip_sensitive_headers_on_cross_origin
                .unwrap_or(true),
        );
        match self.to_saved_request(
            baseline.id.clone(),
            self.title.clone(),
            baseline.snapshot.clone(),
        ) {
            Ok(draft) => draft != baseline,
            Err(_) => true,
        }
    }

    pub(super) fn refresh_saved_source_path(&mut self) {
        self.saved_source_path = self
            .collection_path
            .as_deref()
            .zip(self.saved_request_id.as_deref())
            .and_then(|(path, id)| pocketfox_core::collection_request_source_path(path, id).ok());
    }

    pub(in crate::ui) fn can_cancel_request(&self) -> bool {
        self.pending_cancel.is_some()
    }

    pub(super) fn configured_timeout(&self) -> Duration {
        Duration::from_millis(self.request_timeout_ms)
    }

    pub(in crate::ui) fn apply_transport_settings(&self, request: &mut HttpRequest) {
        request.timeout = self.configured_timeout();
        request.follow_redirects = self.follow_redirects;
        request.max_redirects = self.max_redirects;
        request.verify_tls_certificates = self.verify_tls_certificates;
        request.strip_sensitive_headers_on_cross_origin =
            self.strip_sensitive_headers_on_cross_origin;
        request.sensitive_headers.extend(
            self.sensitive_headers_text
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
        );
    }

    pub(in crate::ui) fn cancel_request(&mut self) {
        if let Some(cancel) = self.pending_cancel.take() {
            let _ = cancel.send(());
        }
        self.download_response_requested = false;
        self.download_response_ready = false;
    }

    pub(in crate::ui) fn is_running_script(&self) -> bool {
        self.pending_script.is_some()
    }

    pub(super) fn poll_request(&mut self, context: &egui::Context) {
        self.poll_network_events();
        match self.pending.as_ref().map(mpsc::Receiver::try_recv) {
            Some(Ok((result, history_warning))) => {
                if let Some(warning) = history_warning {
                    self.last_request_warning = Some(match self.last_request_warning.take() {
                        Some(existing) => format!("{existing}\n{warning}"),
                        None => warning,
                    });
                }
                match result {
                    Ok(execution) => {
                        self.download_response_ready =
                            self.download_response_requested && execution.response.is_ok();
                        self.download_response_requested = false;
                        self.latest_effective_request = if execution.response.is_ok() {
                            Some(execution.request.clone())
                        } else {
                            None
                        };
                        self.script_variables = execution
                            .variable_scopes
                            .local
                            .iter()
                            .map(|(name, definition)| (name.clone(), definition.value.clone()))
                            .collect();
                        self.result = Some(execution.response.clone());
                        for event in &execution.events {
                            self.record_network_event(event.clone());
                        }
                        self.active_network_correlation_id = None;
                        self.trim_network_events();
                        self.script_execution = Some(execution);
                    }
                    Err(error) => {
                        self.download_response_requested = false;
                        self.download_response_ready = false;
                        self.result = Some(Err(error));
                    }
                }
                self.pending = None;
                self.pending_cancel = None;
                self.execution_history_loaded = false;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.download_response_requested = false;
                self.download_response_ready = false;
                self.result = Some(Err("request worker stopped unexpectedly".to_owned()));
                self.latest_effective_request = None;
                self.pending = None;
                self.pending_cancel = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100))
            }
            None => {}
        }
        match self.pending_script.as_ref().map(mpsc::Receiver::try_recv) {
            Some(Ok(result)) => {
                if let Ok(execution) = &result {
                    self.script_variables = execution.variables.clone();
                }
                self.script_result = Some(result);
                self.pending_script = None;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.script_result = Some(Err("script worker stopped unexpectedly".to_owned()));
                self.pending_script = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100))
            }
            None => {}
        }
        match self
            .pending_response_search
            .as_ref()
            .map(mpsc::Receiver::try_recv)
        {
            Some(Ok(result)) => {
                self.response_search_result = Some(result);
                self.pending_response_search = None;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.response_search_result =
                    Some(Err("search worker stopped unexpectedly".into()));
                self.pending_response_search = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
        match self
            .pending_response_query
            .as_ref()
            .map(mpsc::Receiver::try_recv)
        {
            Some(Ok(result)) => {
                self.response_query_result = Some(result);
                self.pending_response_query = None;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.response_query_result = Some(Err("query worker stopped unexpectedly".into()));
                self.pending_response_query = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) => {
                context.request_repaint_after(Duration::from_millis(100));
            }
            None => {}
        }
    }

    pub(in crate::ui) fn search_response(&mut self) {
        let Some(Ok(response)) = &self.result else {
            self.response_search_result = Some(Ok(SearchResult {
                matches: Vec::new(),
                truncated: false,
            }));
            return;
        };
        let body_source = (self.response_search_target == SearchTarget::Body).then(|| {
            (
                response.body.clone(),
                response.headers.clone(),
                (self.response_charset_override != "auto")
                    .then(|| self.response_charset_override.clone()),
            )
        });
        let header_source = if self.response_search_target == SearchTarget::Headers {
            response
                .headers
                .iter()
                .map(|header| {
                    format!(
                        "{}: {}",
                        header.name,
                        String::from_utf8_lossy(&header.value)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            String::new()
        };
        let options = SearchOptions {
            query: self.response_search_query.clone(),
            case_sensitive: self.response_search_case_sensitive,
            regular_expression: self.response_search_regex,
        };
        let (sender, receiver) = mpsc::channel();
        self.pending_response_search = Some(receiver);
        self.response_search_result = None;
        self.response_search_index = 0;
        std::thread::spawn(move || {
            let result = if let Some((body, headers, charset_override)) = body_source {
                search_body(&body, &headers, charset_override.as_deref(), &options)
            } else {
                search_text(&header_source, &options)
            };
            let _ = sender.send(result);
        });
    }

    pub(in crate::ui) fn query_response(&mut self) {
        let Some(Ok(response)) = &self.result else {
            self.response_query_result = Some(Err("no response body to query".into()));
            return;
        };
        let language = match self.response_query_mode {
            QueryMode::JsonPath => ResponseQueryLanguage::JsonPath,
            QueryMode::XPath => ResponseQueryLanguage::XPath,
            QueryMode::Text => return,
        };
        let body = response.body.clone();
        let headers = response.headers.clone();
        let charset_override = (self.response_charset_override != "auto")
            .then(|| self.response_charset_override.clone());
        let expression = self.response_query_expression.clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_response_query = Some(receiver);
        self.response_query_result = None;
        self.response_query_capture_status = None;
        std::thread::spawn(move || {
            let body = body.read_all().unwrap_or_default();
            let _ = sender.send(query_response_bytes(
                &body,
                &headers,
                charset_override.as_deref(),
                language,
                &expression,
            ));
        });
    }

    pub(in crate::ui) fn capture_response_query_value(&mut self, value: &str) {
        let name = self.response_query_capture_name.trim();
        if name.is_empty() {
            self.response_query_capture_status = Some("Enter a variable name first.".into());
            return;
        }
        let replaced = self
            .script_variables
            .insert(name.to_owned(), value.to_owned());
        let action = if replaced.is_some() {
            "Updated"
        } else {
            "Captured"
        };
        self.response_query_capture_status =
            Some(format!("{action} request-local variable `{{{{{name}}}}}`."));
    }

    pub(in crate::ui) fn add_response_query_assertion(
        &mut self,
        path: &str,
        json_pointer: &str,
        json_value: &str,
    ) {
        let Ok(expected) = serde_json::from_str::<serde_json::Value>(json_value) else {
            self.response_query_capture_status =
                Some("Could not create assertion from this result.".into());
            return;
        };
        let test_name = serde_json::to_string(&format!("response value at {path}"))
            .expect("serializing a test name cannot fail");
        let pointer =
            serde_json::to_string(json_pointer).expect("serializing a JSON Pointer cannot fail");
        let assertion = format!(
            "pm.test({test_name}, () => {{\n  pm.response.to.have.jsonBody({pointer}, {});\n}});",
            expected
        );
        if !self.post_response_script.is_empty() && !self.post_response_script.ends_with('\n') {
            self.post_response_script.push('\n');
        }
        self.post_response_script.push_str(&assertion);
        self.post_response_script.push('\n');
        self.request_tab = RequestTab::Scripts;
        self.script_stage = ScriptStage::PostResponse;
        self.response_query_capture_status =
            Some("Added post-response assertion. Review it before running.".into());
    }

    pub(in crate::ui) fn run_script(&mut self) {
        self.last_script_stage = self.script_stage;
        let source = match self.script_stage {
            ScriptStage::PreRequest => self.pre_request_script.clone(),
            ScriptStage::PostResponse => self.post_response_script.clone(),
        };
        let variables = self.script_variables.clone();
        let (sender, receiver) = mpsc::channel();
        self.pending_script = Some(receiver);
        self.script_result = None;
        std::thread::spawn(move || {
            let result = execute_script(&source, variables, ScriptLimits::default())
                .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
    }

    pub(in crate::ui) fn send_and_download(&mut self) {
        self.send();
        self.download_response_requested = self.pending.is_some();
    }

    pub(in crate::ui) fn send(&mut self) {
        self.url_required = self.url_input.trim().is_empty();
        if self.url_required {
            return;
        }
        self.download_response_requested = false;
        self.download_response_ready = false;
        self.last_request_warning = None;
        let variable_scopes = self.variable_scopes();
        let history_context = self
            .saved_collection_id
            .clone()
            .zip(self.saved_request_id.clone())
            .zip(self.workspace_root.clone())
            .map(|((collection_id, request_id), workspace_root)| {
                (
                    workspace_root,
                    collection_id,
                    request_id,
                    self.record_history,
                    self.selected_environment
                        .as_ref()
                        .map(|environment| environment.id.clone()),
                )
            });
        let prepared = match self.prepare_http_request_with_diagnostics() {
            Ok(prepared) => prepared,
            Err(error) => {
                self.download_response_requested = false;
                if let Some((root, collection_id, request_id, record_history, environment_id)) =
                    &history_context
                    && let Err(history_error) =
                        pocketfox_core::record_saved_request_validation_error(
                            root,
                            collection_id,
                            request_id,
                            *record_history,
                            environment_id.as_deref(),
                        )
                {
                    self.last_request_warning = Some(format!(
                        "Validation failure was not saved to history: {history_error}"
                    ));
                }
                self.execution_history_loaded = false;
                self.variable_diagnostics = match &error {
                    pocketfox_core::RequestPreparationError::VariableResolution(errors) => {
                        let mut diagnostics = errors.clone();
                        qualify_variable_diagnostics(
                            &mut diagnostics,
                            self.saved_request_id.as_deref(),
                        );
                        diagnostics
                    }
                    pocketfox_core::RequestPreparationError::Other(_) => Vec::new(),
                };
                self.result = Some(Err(error.to_string()));
                return;
            }
        };
        self.variable_diagnostics.clear();
        self.last_request_warning = prepared.content_type_warning.clone();
        if !prepared.large_file_warnings.is_empty()
            && prepared.large_file_warnings != self.pending_large_file_warnings
        {
            self.pending_large_file_warnings = prepared.large_file_warnings.clone();
            self.last_request_warning = Some(
                prepared
                    .large_file_warnings
                    .iter()
                    .map(pocketfox_core::RequestFileWarning::message)
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            return;
        }
        self.pending_large_file_warnings.clear();
        if invalid_body_confirmation_required(
            prepared.body_validation_warning.as_deref(),
            self.invalid_json_confirmation_pending,
        ) {
            self.invalid_json_confirmation_pending = true;
            return;
        }
        self.invalid_json_confirmation_pending = false;
        let mut request = prepared.request;
        self.apply_transport_settings(&mut request);
        let mut script_plan = match (&self.collection_path, &self.saved_request_id) {
            (Some(collection_path), Some(request_id)) => {
                match load_inherited_script_plan(collection_path, request_id) {
                    Ok(plan) => plan,
                    Err(error) => {
                        self.download_response_requested = false;
                        self.result = Some(Err(error));
                        return;
                    }
                }
            }
            _ => Default::default(),
        };
        script_plan.append(
            "request",
            &self.title,
            self.pre_request_script.clone(),
            self.post_response_script.clone(),
        );
        let pre_request_script = script_plan.pre_request_source();
        let post_response_script = script_plan.post_response_source();
        let variable_scopes = variable_scopes.clone();

        let (sender, receiver) = mpsc::channel();
        let (cancel_sender, cancel_receiver) = tokio::sync::oneshot::channel();
        self.pending = Some(receiver);
        self.pending_cancel = Some(cancel_sender);
        self.last_sent_body_mode = Some(self.body_mode);
        self.result = None;
        self.latest_effective_request = None;
        self.image_preview_cache = None;
        self.script_result = None;
        self.script_execution = None;
        self.response_tab = ResponseTab::Body;
        self.response_search_result = None;
        self.pending_response_search = None;
        self.response_query_result = None;
        self.pending_response_query = None;
        let (event_sender, event_receiver) = tokio::sync::mpsc::unbounded_channel();
        let history_event_sender = event_sender.clone();
        self.pending_network_events = Some(event_receiver);
        self.active_network_correlation_id = None;
        let application = Arc::clone(&self.application);
        std::thread::spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
                .map(|runtime| {
                    runtime.block_on(run_until_cancel(
                        application.execute_http_with_variable_scopes_and_events_in_session(
                            request,
                            &pre_request_script,
                            &post_response_script,
                            variable_scopes,
                            ScriptLimits::default(),
                            Some(event_sender),
                        ),
                        cancel_receiver,
                    ))
                });
            let result: Result<ScriptedHttpExecution, String> = match result {
                Ok(Ok(execution)) => Ok(execution),
                Ok(Err(())) => Err("request canceled".to_owned()),
                Err(error) => Err(error),
            };
            let history_warning = match (&result, history_context) {
                (
                    Ok(execution),
                    Some((root, collection_id, request_id, record_history, environment_id)),
                ) => pocketfox_core::record_saved_request_execution_history_with_events(
                    root,
                    &collection_id,
                    &request_id,
                    record_history,
                    pocketfox_core::execution_history_summary(execution, environment_id.as_deref()),
                    Some(&history_event_sender),
                )
                .err()
                .map(|error| format!("Execution history was not saved: {error}")),
                _ => None,
            };
            let _ = sender.send((result, history_warning));
        });
    }

    fn poll_network_events(&mut self) {
        loop {
            let next_event = match self.pending_network_events.as_mut() {
                Some(receiver) => match receiver.try_recv() {
                    Ok(event) => Some(event),
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        self.pending_network_events = None;
                        self.active_network_correlation_id = None;
                        self.trim_network_events();
                        None
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => None,
                },
                None => None,
            };
            let Some(event) = next_event else {
                break;
            };
            self.record_network_event(event);
        }
    }

    pub(super) fn record_network_event(&mut self, event: pocketfox_core::NetworkEvent) {
        if !self.network_events.contains(&event) {
            self.network_events.push(event.clone());
        }
        if event.fields.contains_key("body_size_bytes")
            && let Some(threshold_mib) = event
                .fields
                .get("warning_threshold_bytes")
                .and_then(|threshold| threshold.parse::<u64>().ok())
                .map(|threshold| threshold.div_ceil(1024 * 1024))
        {
            self.last_request_warning = Some(format!(
                "Large media response exceeds the {threshold_mib} MiB inline preview threshold; loading continues and buffers the response in memory."
            ));
        }
        if event.message == "execution started" {
            self.active_network_correlation_id = Some(event.correlation_id.clone());
        } else if event.message == "execution completed" {
            self.active_network_correlation_id = None;
        }
        self.trim_network_events();
    }

    fn trim_network_events(&mut self) {
        while self.network_events.len() > self.network_retention_limit {
            let removable = self
                .active_network_correlation_id
                .as_ref()
                .map_or(Some(0), |active| {
                    self.network_events
                        .iter()
                        .position(|event| &event.correlation_id != active)
                });
            let Some(index) = removable else {
                break;
            };
            self.network_events.remove(index);
        }
    }

    pub(super) fn set_network_retention_limit(&mut self, limit: usize) {
        self.network_retention_limit = limit;
        self.trim_network_events();
    }

    pub(in crate::ui) fn focus_variable_definition(&mut self, name: String) {
        self.request_tab = RequestTab::Variables;
        let exists = self
            .variable_scopes()
            .names()
            .iter()
            .any(|value| *value == name);
        if !exists && self.new_variable_name.is_empty() && self.new_variable_value.is_empty() {
            self.new_variable_name = name.clone();
            self.focus_new_variable_value = true;
        }
        self.focused_variable_name = Some(name);
        self.variable_focus_pending = exists || self.focus_new_variable_value;
    }

    pub(in crate::ui) fn prepare_http_request(
        &self,
    ) -> Result<pocketfox_core::PreparedHttpRequest, String> {
        self.prepare_http_request_with_diagnostics()
            .map_err(|error| error.to_string())
    }

    fn prepare_http_request_with_diagnostics(
        &self,
    ) -> Result<pocketfox_core::PreparedHttpRequest, pocketfox_core::RequestPreparationError> {
        let draft = self.http_request_draft();
        if matches!(
            self.body_mode,
            RequestBodyMode::Multipart | RequestBodyMode::Binary
        ) {
            let root = self.workspace_root.as_ref().ok_or_else(|| {
                pocketfox_core::RequestPreparationError::Other(
                    "workspace is not available for multipart file references".into(),
                )
            })?;
            return pocketfox_core::prepare_http_request_with_file_context_diagnostics(
                draft,
                &self.variable_scopes(),
                root,
                self.collection_path.as_deref().unwrap_or(root),
            );
        }
        pocketfox_core::prepare_http_request_with_variable_diagnostics(
            draft,
            &self.variable_scopes(),
        )
    }

    pub(in crate::ui) fn http_request_draft(&self) -> HttpRequestDraft {
        HttpRequestDraft {
            method: self.method.clone(),
            url: self.url_input.clone(),
            path_params: self.path_params.clone(),
            query_params: self.params.clone(),
            headers: self.headers.clone(),
            authorization: self.authorization_draft(),
            body: self.body_draft(),
        }
    }

    pub(in crate::ui) fn partial_request_plan(
        &self,
        reveal_values: bool,
    ) -> pocketfox_core::PartialRequestPlan {
        let sensitive_headers = self
            .sensitive_headers_text
            .split(',')
            .map(str::trim)
            .filter(|header| !header.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        pocketfox_core::PartialRequestPlan::from_draft(
            &self.http_request_draft(),
            &sensitive_headers,
            reveal_values,
        )
    }

    pub(in crate::ui) fn form_urlencoded_body_preview(&self) -> Result<Vec<u8>, String> {
        let draft = HttpRequestDraft {
            method: "POST".into(),
            url: "http://localhost/".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: self
                .headers
                .iter()
                .filter(|header| header.name.eq_ignore_ascii_case("content-type"))
                .cloned()
                .collect(),
            authorization: AuthorizationDraft::None,
            body: self.body_draft(),
        };
        let prepared = prepare_http_request_with_variables(draft, &self.variable_scopes())?;
        Ok(prepared.request.body.map(|body| body.0).unwrap_or_default())
    }

    pub(in crate::ui) fn variable_scopes(&self) -> VariableScopes {
        let mut variable_scopes = VariableScopes::default();
        variable_scopes.workspace.extend(
            self.workspace_variables
                .iter()
                .filter(|variable| variable.enabled)
                .map(|variable| {
                    (
                        variable.name.clone(),
                        VariableDefinition::from_source(
                            variable.value.clone(),
                            "workspace".to_owned(),
                        ),
                    )
                }),
        );
        variable_scopes.collection.extend(
            self.collection_variables
                .iter()
                .filter(|variable| variable.enabled)
                .map(|variable| {
                    (
                        variable.name.clone(),
                        VariableDefinition::from_source(
                            variable.value.clone(),
                            "collection".to_owned(),
                        ),
                    )
                }),
        );
        if let Some(environment) = &self.selected_environment {
            variable_scopes.environment.extend(
                environment
                    .variables
                    .iter()
                    .filter(|variable| variable.enabled)
                    .map(|variable| {
                        (
                            variable.name.clone(),
                            VariableDefinition::from_source(
                                variable.value.clone(),
                                format!("environment {}", environment.name),
                            ),
                        )
                    }),
            );
        }
        variable_scopes.local.extend(
            self.script_variables
                .iter()
                .map(|(name, value)| (name.clone(), VariableDefinition::new(value.clone()))),
        );
        variable_scopes
    }

    pub(in crate::ui) fn authorization_draft(&self) -> AuthorizationDraft {
        match self.auth_scheme {
            AuthScheme::None => AuthorizationDraft::None,
            AuthScheme::Bearer => AuthorizationDraft::Bearer {
                token: self.auth_value.clone(),
            },
            AuthScheme::Basic => AuthorizationDraft::Basic {
                username: self.auth_username.clone(),
                password: self.auth_password.clone(),
            },
            AuthScheme::ApiKey => AuthorizationDraft::ApiKey {
                name: self.auth_name.clone(),
                value: self.auth_value.clone(),
                placement: self.auth_placement,
            },
            AuthScheme::Custom => AuthorizationDraft::Custom {
                name: self.auth_name.clone(),
                value: self.auth_value.clone(),
                placement: self.auth_placement,
            },
            AuthScheme::Unsupported => self
                .unsupported_authorization
                .clone()
                .unwrap_or(AuthorizationDraft::None),
        }
    }

    pub(in crate::ui) fn body_draft(&self) -> RequestBodyDraft {
        match self.body_mode {
            RequestBodyMode::None => RequestBodyDraft::None,
            RequestBodyMode::Raw => RequestBodyDraft::RawText {
                text: self
                    .body_texts
                    .get(&RequestBodyMode::Raw)
                    .cloned()
                    .unwrap_or_default(),
                content_type: Some(self.body_content_type.clone()),
            },
            RequestBodyMode::Json => RequestBodyDraft::Json(
                self.body_texts
                    .get(&RequestBodyMode::Json)
                    .cloned()
                    .unwrap_or_default(),
            ),
            RequestBodyMode::Xml => RequestBodyDraft::Xml(
                self.body_texts
                    .get(&RequestBodyMode::Xml)
                    .cloned()
                    .unwrap_or_default(),
            ),
            RequestBodyMode::Html => RequestBodyDraft::Html(
                self.body_texts
                    .get(&RequestBodyMode::Html)
                    .cloned()
                    .unwrap_or_default(),
            ),
            RequestBodyMode::Text => RequestBodyDraft::Text(
                self.body_texts
                    .get(&RequestBodyMode::Text)
                    .cloned()
                    .unwrap_or_default(),
            ),
            RequestBodyMode::Graphql => RequestBodyDraft::Graphql {
                document: self
                    .body_texts
                    .get(&RequestBodyMode::Graphql)
                    .cloned()
                    .unwrap_or_default(),
                variables: self.graphql_variables.clone(),
                operation_name: self.graphql_operation_name.clone(),
            },
            RequestBodyMode::FormUrlEncoded => {
                RequestBodyDraft::FormUrlEncoded(self.form_fields.clone())
            }
            RequestBodyMode::Multipart => {
                RequestBodyDraft::Multipart(self.multipart_fields.clone())
            }
            RequestBodyMode::Binary => RequestBodyDraft::BinaryFile {
                reference: self.binary_file.clone(),
                content_type: self.binary_content_type.clone(),
            },
        }
    }
}

fn qualify_variable_diagnostics(
    diagnostics: &mut [pocketfox_core::RequestVariableDiagnostic],
    request_id: Option<&str>,
) {
    if let Some(request_id) = request_id {
        for diagnostic in diagnostics {
            diagnostic.entity_path = Some(format!("requests/{request_id}.json"));
        }
    }
}

#[cfg(test)]
mod network_event_tests {
    use super::*;
    use pocketfox_core::{NetworkEvent, NetworkEventComponent, NetworkEventLevel};

    #[test]
    fn completed_request_keeps_only_local_variables_between_environments() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        let mut scopes = VariableScopes::default();
        scopes
            .local
            .insert("local".into(), VariableDefinition::new("kept"));
        scopes
            .environment
            .insert("route".into(), VariableDefinition::new("old"));
        let (sender, receiver) = mpsc::channel();
        sender
            .send((
                Ok(ScriptedHttpExecution {
                    correlation_id: "test".into(),
                    events: Vec::new(),
                    request: pocketfox_core::HttpRequest::new(
                        pocketfox_core::HttpMethod::Get,
                        "http://localhost",
                    ),
                    response: Err("test response".into()),
                    variables: [
                        ("local".into(), "kept".into()),
                        ("route".into(), "old".into()),
                    ]
                    .into(),
                    variable_scopes: scopes,
                    pre_request: None,
                    post_response: None,
                    script_error: None,
                }),
                None,
            ))
            .unwrap();
        document.pending = Some(receiver);
        document.poll_request(&egui::Context::default());
        assert_eq!(
            document.script_variables.get("local").map(String::as_str),
            Some("kept")
        );
        assert!(!document.script_variables.contains_key("route"));
    }

    #[test]
    fn reopening_saved_request_restores_query_in_url_without_losing_disabled_rows() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input = "https://example.test/items".into();
        document.params = vec![
            NameValue::new("tag", "two words"),
            NameValue::new("hidden", "1"),
        ];
        document.params[0].description = "Filter".into();
        document.params[1].enabled = false;
        let saved = document
            .to_saved_request("items".into(), "Items".into(), String::new())
            .unwrap();

        document.replace_from_saved_request(saved);

        assert_eq!(
            document.url_input,
            "https://example.test/items?tag=two+words"
        );
        assert_eq!(document.params.len(), 2);
        assert!(!document.params[1].enabled);
        assert!(!document.is_dirty());
        let saved = document
            .to_saved_request("items".into(), "Items".into(), String::new())
            .unwrap();
        assert_eq!(saved.query_params.len(), 2);
        assert!(!saved.query_params[1].enabled);
    }

    #[test]
    fn reopening_keeps_query_templates_available_for_variable_resolution() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input = "https://example.test/items".into();
        document.params = vec![NameValue::new("token", "{{token}}")];
        let saved = document
            .to_saved_request("items".into(), "Items".into(), String::new())
            .unwrap();

        document.replace_from_saved_request(saved);

        assert_eq!(document.url_input, "https://example.test/items");
        assert_eq!(document.params[0].value, "{{token}}");
    }

    #[test]
    fn reopening_a_request_with_a_variable_host_is_clean() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input = "{{host}}:{{port}}/{{prefix}}/health-check".into();
        document.params = vec![NameValue::new("tag", "two words")];
        let saved = document
            .to_saved_request("health-check".into(), "health-check".into(), String::new())
            .unwrap();
        document.replace_from_saved_request(saved);
        assert_eq!(
            document.url_input,
            "{{host}}:{{port}}/{{prefix}}/health-check?tag=two+words"
        );
        assert!(!document.is_dirty());
    }

    #[test]
    fn blank_request_can_be_saved_before_entering_a_url() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input.clear();
        let saved = document
            .to_saved_request("draft".into(), "Draft".into(), String::new())
            .unwrap();
        assert!(saved.url.is_empty());
        document.url_input = "invalid relative path".into();
        assert!(
            document
                .to_saved_request("draft".into(), "Draft".into(), String::new())
                .is_err()
        );
    }

    #[test]
    fn sending_without_a_url_marks_the_field_without_starting_a_request() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input = "  ".into();
        document.send_and_download();
        assert!(document.url_required);
        assert!(document.pending.is_none());
        assert!(document.result.is_none());
        assert!(!document.download_response_requested);
    }

    #[test]
    fn request_preparation_keeps_structured_variable_diagnostics_for_the_response_panel() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input = "https://example.test/{{missing}}".into();

        let error = document
            .prepare_http_request_with_diagnostics()
            .unwrap_err();

        let pocketfox_core::RequestPreparationError::VariableResolution(errors) = error else {
            panic!("expected structured variable diagnostics");
        };
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field_path, "url");
        assert_eq!(
            errors[0].error,
            pocketfox_core::VariableResolutionError::Context {
                error: Box::new(pocketfox_core::VariableResolutionError::Unresolved(
                    "missing".into()
                )),
                expression: "{{missing}}".into(),
                source_chain: Vec::new(),
            }
        );
    }

    #[test]
    fn focusing_a_variable_definition_opens_variables_and_marks_the_name() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));

        document.focus_variable_definition("api_base".into());

        assert!(matches!(document.request_tab, RequestTab::Variables));
        assert_eq!(document.focused_variable_name.as_deref(), Some("api_base"));
        assert_eq!(document.new_variable_name, "api_base");
        assert!(document.focus_new_variable_value);
    }

    #[test]
    fn variable_navigation_preserves_an_unfinished_entry() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.new_variable_name = "another".into();
        document.new_variable_value = "draft".into();
        document.focus_variable_definition("missing".into());
        assert_eq!(document.new_variable_name, "another");
        assert_eq!(document.new_variable_value, "draft");
        assert!(!document.focus_new_variable_value);
    }

    #[test]
    fn canceling_a_send_and_download_clears_the_deferred_save() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.download_response_requested = true;
        document.download_response_ready = true;

        document.cancel_request();

        assert!(!document.download_response_requested);
        assert!(!document.download_response_ready);
    }

    #[test]
    fn unconfirmed_download_does_not_leak_into_a_later_send() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input = "http://127.0.0.1:1/".into();
        document.body_mode = RequestBodyMode::Json;
        document
            .body_texts
            .insert(RequestBodyMode::Json, "{".into());

        document.send_and_download();
        assert!(document.invalid_json_confirmation_pending);
        assert!(document.pending.is_none());
        assert!(!document.download_response_requested);

        document
            .body_texts
            .insert(RequestBodyMode::Json, "{}".into());
        document.send();
        assert!(document.pending.is_some());
        assert!(!document.download_response_requested);
        document.cancel_request();
    }

    #[test]
    fn download_is_requested_only_after_transport_starts() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.url_input = "http://127.0.0.1:1/".into();

        document.send_and_download();
        assert!(document.pending.is_some());
        assert!(document.download_response_requested);
        document.cancel_request();
    }

    #[test]
    fn saved_request_variable_diagnostics_include_the_collection_relative_entity_path() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.saved_request_id = Some("request-7".into());
        document.url_input = "https://example.test/{{missing}}".into();
        let pocketfox_core::RequestPreparationError::VariableResolution(mut diagnostics) = document
            .prepare_http_request_with_diagnostics()
            .unwrap_err()
        else {
            panic!("expected variable diagnostics");
        };

        qualify_variable_diagnostics(&mut diagnostics, document.saved_request_id.as_deref());

        assert_eq!(
            diagnostics[0].entity_path.as_deref(),
            Some("requests/request-7.json")
        );
    }

    #[test]
    fn unsupported_authorization_is_preserved_until_the_user_changes_scheme() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        let authorization = AuthorizationDraft::Unsupported {
            kind: "oauth2".into(),
            raw: serde_json::json!({ "kind": "oauth2", "access_token": "kept" }),
        };
        document.auth_scheme = AuthScheme::Unsupported;
        document.unsupported_authorization = Some(authorization.clone());
        assert_eq!(document.authorization_draft(), authorization);

        document.auth_scheme = AuthScheme::Bearer;
        document.unsupported_authorization = None;
        assert!(matches!(
            document.authorization_draft(),
            AuthorizationDraft::Bearer { .. }
        ));
    }

    #[test]
    fn switching_body_modes_preserves_each_mode_draft() {
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document
            .body_texts
            .insert(RequestBodyMode::Json, "{\"x\":1}".into());
        document.form_fields = vec![pocketfox_core::NameValue::new("query", "kept")];
        document.body_mode = RequestBodyMode::Json;
        let json = document.body_draft();

        document.body_mode = RequestBodyMode::FormUrlEncoded;
        let form = document.body_draft();
        document.body_mode = RequestBodyMode::Json;

        assert_eq!(document.body_draft(), json);
        document.body_mode = RequestBodyMode::FormUrlEncoded;
        assert_eq!(document.body_draft(), form);
    }

    #[test]
    fn saved_request_history_refresh_and_clear_use_the_shared_core_store() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-history-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = pocketfox_core::create_collection(&root, "History").unwrap();
        pocketfox_core::set_execution_history_retention(
            &root,
            &pocketfox_core::ExecutionHistoryRetention {
                max_age_days: None,
                ..Default::default()
            },
        )
        .unwrap();
        pocketfox_core::record_execution_history(
            &root,
            &collection.id,
            "request-one",
            pocketfox_core::ExecutionHistorySummary {
                execution_id: "run-one".into(),
                executed_at: "2026-11-24T00:00:00.000Z".into(),
                environment_id: None,
                duration_ms: Some(7),
                result: pocketfox_core::ExecutionHistoryResult::Response,
                status_code: Some(200),
                size_bytes: 12,
            },
        )
        .unwrap();
        let mut document = RequestDocument::new(1, Arc::new(Application::new().unwrap()));
        document.workspace_root = Some(root.clone());
        document.saved_collection_id = Some(collection.id.clone());
        document.saved_request_id = Some("request-one".into());

        document.refresh_execution_history();
        assert_eq!(document.execution_history.len(), 1);
        assert_eq!(document.execution_history[0].execution_id, "run-one");
        let broken_root = root.join("broken-workspace");
        std::fs::create_dir_all(broken_root.join("runtime")).unwrap();
        std::fs::write(broken_root.join("runtime/history"), "not a directory").unwrap();
        document.workspace_root = Some(broken_root);
        document.execution_history_loaded = false;
        document.refresh_execution_history();
        assert!(document.execution_history.is_empty());
        assert!(document.execution_history_error.is_some());
        document.workspace_root = Some(root.clone());
        document.execution_history_loaded = false;
        document.refresh_execution_history();
        document.clear_saved_request_history();
        assert!(document.execution_history.is_empty());
        assert!(document.execution_history_error.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    fn event(correlation_id: &str, message: &str) -> NetworkEvent {
        NetworkEvent {
            timestamp_unix_ms: 1,
            correlation_id: correlation_id.into(),
            level: NetworkEventLevel::Info,
            component: NetworkEventComponent::Runner,
            message: message.into(),
            fields: Default::default(),
        }
    }

    #[test]
    fn retention_preserves_active_execution_and_deduplicates_final_result_events() {
        let application = Arc::new(Application::new().unwrap());
        let mut document = RequestDocument::new(1, application);
        document.network_retention_limit = 1;
        document.record_network_event(event("old", "execution completed"));
        document.record_network_event(event("active", "execution started"));
        document.record_network_event(event("active", "HTTP request started"));
        assert_eq!(document.network_events.len(), 2);
        assert_eq!(
            document.active_network_correlation_id.as_deref(),
            Some("active")
        );

        let completed = event("active", "execution completed");
        document.record_network_event(completed.clone());
        document.record_network_event(completed);
        assert_eq!(document.network_events.len(), 1);
        assert_eq!(document.network_events[0].message, "execution completed");
        assert!(document.active_network_correlation_id.is_none());
    }
}

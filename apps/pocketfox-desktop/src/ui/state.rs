mod assets;
mod collection_runner;
mod command_palette;
mod commands;
pub(in crate::ui) mod cookies;
mod curl_import;
mod external_changes;
mod postman_import;
mod request_document;
mod search;
mod session;
mod workspace;

pub(in crate::ui) use assets::WorkspaceAssetsState;
pub(in crate::ui) use collection_runner::{
    CollectionRunDialog, CollectionRunOutput, CollectionRunReport, CollectionRunReportFormat,
};
pub(in crate::ui) use command_palette::{
    Command, CommandPaletteState, ShortcutBinding, ShortcutMap, ShortcutSettingsState,
    command_definitions, filter_commands, move_selection,
};
pub(in crate::ui) use cookies::{CookieAction, CookieManagerState};
pub(in crate::ui) use curl_import::CurlImportState;
pub(in crate::ui) use postman_import::PostmanImportState;
pub(in crate::ui) use search::{WorkspaceSearchState, search_result_key};
pub(in crate::ui) use workspace::CollectionFolderDialog;
pub(in crate::ui) use workspace::CollectionMetadataDialog;
pub(in crate::ui) use workspace::CollectionScriptsDialog;

use super::response_search::{QueryMode, SearchResult, SearchTarget};
use eframe::egui;
use pocketfox_core::{
    Application, AuthPlacement, EnvironmentProfile, EnvironmentSummary, HttpResponse, NameValue,
    RequestBodyMode, SavedEnvironmentProfile, SavedRequest, ScriptExecutionResult,
    ScriptedHttpExecution, WorkspaceSummary, load_workspace_variable_values,
};
use std::{
    future::Future,
    ops::{Deref, DerefMut},
    sync::{Arc, mpsc},
};

type RequestExecutionOutcome = (Result<ScriptedHttpExecution, String>, Option<String>);
const DEFAULT_NETWORK_EVENT_RETENTION_LIMIT: usize = 1000;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum RequestTab {
    Docs,
    Params,
    Headers,
    Authorization,
    Body,
    Scripts,
    Settings,
    Variables,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ScriptStage {
    PreRequest,
    PostResponse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AuthScheme {
    None,
    Bearer,
    Basic,
    ApiKey,
    Custom,
    Unsupported,
}

pub(super) struct ExternalRequestComparison {
    pub(super) base: SavedRequest,
    pub(super) local: Result<SavedRequest, String>,
    pub(super) disk: Result<SavedRequest, String>,
    pub(super) reveal_sensitive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResponseTab {
    Body,
    Headers,
    Cookies,
    Tests,
    History,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SidebarSection {
    #[default]
    Collections,
    History,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResponseBodyView {
    Auto,
    Raw,
    Pretty,
    Compact,
    Tree,
    XmlPretty,
    XmlCompact,
    HtmlPretty,
    Text,
    HtmlSource,
    Bytes,
    Image,
}

pub(super) struct WorkbenchState {
    pub(super) workspace: Result<WorkspaceSummary, String>,
    pub(super) workspace_error: Option<String>,
    pub(super) save_notice: Option<String>,
    pub(super) secret_leak_review: Option<SecretLeakReview>,
    pub(super) secret_leak_acknowledged_request: Option<SavedRequest>,
    pub(super) save_dialog: Option<SaveDialog>,
    pub(super) pending_focus: Option<egui::Id>,
    pub(super) dialog_input_focus: bool,
    pub(super) collection_dialog: Option<String>,
    pub(super) link_collection_dialog: Option<String>,
    pub(super) collection_rename_id: Option<String>,
    pub(super) collection_folder_dialog: Option<CollectionFolderDialog>,
    pub(super) collection_metadata_dialog: Option<CollectionMetadataDialog>,
    pub(super) collection_metadata_secret_review: Option<CollectionMetadataSecretReview>,
    pub(super) collection_scripts_dialog: Option<CollectionScriptsDialog>,
    pub(super) postman_import: PostmanImportState,
    pub(super) curl_import: CurlImportState,
    pub(super) request_rename_dialog: Option<RequestRenameDialog>,
    pub(super) request_delete_dialog: Option<RequestDeleteDialog>,
    pub(super) folder_delete_dialog: Option<FolderDeleteDialog>,
    pub(super) collection_run_dialog: Option<CollectionRunDialog>,
    pub(super) collection_run_report: Option<CollectionRunReport>,
    pub(super) collection_run_report_format: CollectionRunReportFormat,
    pub(super) collection_run_report_policy: pocketfox_core::RunReportPolicy,
    pub(super) collection_run_running: bool,
    collection_run_task: Option<collection_runner::CollectionRunTask>,
    pub(super) environment_editor_open: bool,
    pub(super) confirm_environment_delete: bool,
    pub(super) new_environment_name: String,
    pub(super) editing_environment: Option<SavedEnvironmentProfile>,
    pub(super) environment_original: Option<pocketfox_core::EnvironmentProfile>,
    pub(super) environment_pending_action: Option<EnvironmentAction>,
    pub(super) environment_secret_review: Option<EnvironmentSecretReview>,
    pub(super) sidebar_search: String,
    pub(super) sidebar_filter_was_active: bool,
    pub(super) sidebar_reveal_selection: bool,
    pub(super) environment_search: String,
    pub(super) workspace_history_search: String,
    pub(super) sidebar_section: SidebarSection,
    pub(super) workspace_history: Vec<pocketfox_core::ExecutionHistoryEntry>,
    pub(super) workspace_history_error: Option<String>,
    pub(super) workspace_history_clear_confirmation_pending: bool,
    pub(super) workspace_history_retention_open: bool,
    pub(super) workspace_history_retention_focus: bool,
    pub(super) workspace_history_enabled: bool,
    pub(super) workspace_history_max_entries: String,
    pub(super) workspace_history_max_age_days: String,
    pub(super) workspace_history_max_bytes: String,
    pub(super) workspace_history_retention_error: Option<String>,
    pub(super) asset_warning_settings_open: bool,
    pub(super) asset_warning_threshold_mib: String,
    pub(super) asset_warning_original: Option<u64>,
    pub(super) asset_warning_focus: bool,
    pub(super) asset_warning_settings_error: Option<String>,
    pub(super) cookie_manager: CookieManagerState,
    pub(super) workspace_search: WorkspaceSearchState,
    pub(super) workspace_assets: WorkspaceAssetsState,
    pub(super) command_palette: CommandPaletteState,
    pub(super) tab_search_open: bool,
    pub(super) tab_search_query: String,
    pub(super) tab_search_focus_query: bool,
    pub(super) custom_method_dialog_open: bool,
    pub(super) custom_method_dialog_focus: bool,
    pub(super) custom_method_dialog_value: String,
    pub(super) last_custom_method: Option<String>,
    pub(super) shortcuts: ShortcutMap,
    pub(super) shortcut_settings: ShortcutSettingsState,
    pub(super) sidebar_width: f32,
    pub(super) compact_sidebar_open: bool,
    pub(super) editor_panel_height: f32,
    pub(super) network_console_open: bool,
    pub(super) network_console_height: f32,
    pub(super) network_correlation_filter: String,
    pub(super) network_component_filter: String,
    pub(super) network_level_filter: String,
    pub(super) network_console_notice: Option<String>,
    pub(super) network_retention_limit: usize,
    pub(super) autosave_interval_secs: u64,
    session_path: Option<std::path::PathBuf>,
    session_baseline: Option<String>,
    session_pending: Option<String>,
    session_changed_at: Option<std::time::Instant>,
    session_checked_at: std::time::Instant,
    session_window_saved_at: std::time::Instant,
    external_change_checked_at: std::time::Instant,
    external_workspace_checked_at: std::time::Instant,
    external_workspace_refresh: Option<WorkspaceRefreshTask>,
    external_workspace_stamps: Option<Vec<external_changes::FileStamp>>,
    external_request_stamps: std::collections::HashMap<u64, Vec<external_changes::FileStamp>>,
    session_restore_failed: bool,
    pub(super) recovery_notice: Option<String>,
    documents: Vec<RequestDocument>,
    active_document: usize,
    close_confirmation: Option<usize>,
    pub(super) close_after_save: Option<u64>,
    pub(super) always_discard_unsaved_tabs: bool,
}

pub(super) struct SecretLeakReview {
    pub(super) request: SavedRequest,
    pub(super) findings: Vec<pocketfox_core::SecretLeakFinding>,
    pub(super) confirmed_false_positives: Vec<bool>,
    pub(super) save_as_new: bool,
}

pub(super) struct ResponseExampleSecretReview {
    pub(super) draft: pocketfox_core::ResponseExampleDraft,
    pub(super) request: pocketfox_core::HttpRequest,
    pub(super) response: pocketfox_core::HttpResponse,
    pub(super) findings: Vec<pocketfox_core::SecretLeakFinding>,
    pub(super) confirmed_false_positives: Vec<bool>,
}

pub(super) struct ResponseExampleMetadataSecretReview {
    pub(super) draft: pocketfox_core::ResponseExampleMetadataDraft,
    pub(super) existing: pocketfox_core::ResponseExample,
    pub(super) body: Vec<u8>,
    pub(super) findings: Vec<pocketfox_core::SecretLeakFinding>,
    pub(super) confirmed_false_positives: Vec<bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum EnvironmentAction {
    Close,
    Create,
    Import,
}

pub(super) struct EnvironmentSecretReview {
    pub(super) profile: EnvironmentProfile,
    pub(super) snapshot: String,
    pub(super) findings: Vec<pocketfox_core::SecretLeakFinding>,
    pub(super) confirmed_false_positives: Vec<bool>,
}

pub(super) struct CollectionMetadataSecretReview {
    pub(super) dialog: CollectionMetadataDialog,
    pub(super) findings: Vec<pocketfox_core::SecretLeakFinding>,
    pub(super) confirmed_false_positives: Vec<bool>,
}

struct WorkspaceRefreshTask {
    baseline: WorkspaceSummary,
    receiver: mpsc::Receiver<Result<WorkspaceSummary, String>>,
}

#[derive(Clone)]
pub(super) struct SaveDialog {
    pub(super) collection_id: String,
    pub(super) folder_id: Option<String>,
    pub(super) name: String,
    pub(super) focus_name: bool,
    pub(super) return_focus: Option<egui::Id>,
    pub(super) description: String,
    pub(super) show_description: bool,
    pub(super) search: String,
    pub(super) expanded: std::collections::HashSet<String>,
    pub(super) new_collection_name: Option<String>,
}

#[derive(Clone)]
pub(super) struct RequestRenameDialog {
    pub(super) collection_id: String,
    pub(super) request_id: String,
    pub(super) name: String,
}

#[derive(Clone)]
pub(in crate::ui) struct CollectionRunRequestSelection {
    pub(in crate::ui) id: String,
    pub(in crate::ui) name: String,
    pub(in crate::ui) method: String,
    pub(in crate::ui) url: String,
    pub(in crate::ui) selected: bool,
}

#[derive(Clone)]
pub(super) struct RequestDeleteDialog {
    pub(super) collection_id: String,
    pub(super) preview: pocketfox_core::RequestDeletionPreview,
}

#[derive(Clone)]
pub(super) struct FolderDeleteDialog {
    pub(super) collection_id: String,
    pub(super) preview: pocketfox_core::FolderDeletionPreview,
}

pub(super) struct ManualResponseExampleEditor {
    pub(super) active: bool,
    pub(super) status: String,
    pub(super) reason: String,
    pub(super) version: String,
    pub(super) headers: Vec<NameValue>,
    pub(super) body_text: String,
    pub(super) body_file: Option<std::path::PathBuf>,
}

impl Default for ManualResponseExampleEditor {
    fn default() -> Self {
        Self {
            active: false,
            status: "200".into(),
            reason: String::new(),
            version: "HTTP/1.1".into(),
            headers: vec![NameValue::new("", "")],
            body_text: String::new(),
            body_file: None,
        }
    }
}

pub(super) struct RequestDocument {
    pub(super) id: u64,
    application: Arc<Application>,
    pub(super) workspace_root: Option<std::path::PathBuf>,
    pub(super) collection_path: Option<std::path::PathBuf>,
    pub(super) request_timeout_ms: u64,
    pub(super) record_history: bool,
    pub(super) follow_redirects: bool,
    pub(super) max_redirects: usize,
    pub(super) verify_tls_certificates: bool,
    pub(super) strip_sensitive_headers_on_cross_origin: bool,
    pub(super) sensitive_headers_text: String,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) tags_text: String,
    pub(super) method: String,
    pub(super) url: String,
    pub(super) url_input: String,
    pub(super) url_required: bool,
    pub(super) params: Vec<NameValue>,
    pub(super) path_params: Vec<NameValue>,
    pub(super) headers: Vec<NameValue>,
    pub(super) params_bulk_edit: bool,
    pub(super) headers_bulk_edit: bool,
    pub(super) params_bulk_text: String,
    pub(super) headers_bulk_text: String,
    pub(super) auth_scheme: AuthScheme,
    pub(super) unsupported_authorization: Option<pocketfox_core::AuthorizationDraft>,
    pub(super) auth_placement: AuthPlacement,
    pub(super) auth_name: String,
    pub(super) auth_value: String,
    pub(super) auth_username: String,
    pub(super) auth_password: String,
    pub(super) body_mode: RequestBodyMode,
    pub(super) body_summary_cache: Option<super::request_editor::body::SummaryCache>,
    pub(super) body_validation_cache: Option<(RequestBodyMode, String, bool)>,
    pub(super) last_raw_body_mode: RequestBodyMode,
    pub(super) last_sent_body_mode: Option<RequestBodyMode>,
    pub(super) graphql_variables: String,
    pub(super) graphql_operation_name: Option<String>,
    pub(super) invalid_json_confirmation_pending: bool,
    pub(super) pending_large_file_warnings: Vec<pocketfox_core::RequestFileWarning>,
    pub(super) pending_large_file_copy:
        Option<(pocketfox_core::RequestFileReference, Option<usize>)>,
    pub(super) dry_run_open: bool,
    pub(super) dry_run_reveal: bool,
    pub(super) pending_dry_run_checksum: Option<(
        pocketfox_core::RequestPreview,
        mpsc::Receiver<pocketfox_core::RequestPreview>,
    )>,
    pub(super) ready_dry_run_checksum: Option<(
        pocketfox_core::RequestPreview,
        pocketfox_core::RequestPreview,
    )>,
    pub(super) pending_dry_run_partial_checksum: Option<(
        pocketfox_core::PartialRequestPlan,
        mpsc::Receiver<pocketfox_core::PartialRequestPlan>,
    )>,
    pub(super) ready_dry_run_partial_checksum: Option<(
        pocketfox_core::PartialRequestPlan,
        pocketfox_core::PartialRequestPlan,
    )>,
    pub(super) code_generation_open: bool,
    pub(super) code_generation_target: pocketfox_core::CodeTarget,
    pub(super) code_generation_reveal: bool,
    pub(super) body_texts: std::collections::HashMap<RequestBodyMode, String>,
    pub(super) body_content_type: String,
    pub(super) form_fields: Vec<NameValue>,
    pub(super) multipart_fields: Vec<pocketfox_core::MultipartField>,
    pub(super) binary_file: Option<pocketfox_core::RequestFileReference>,
    pub(super) binary_content_type: String,
    pub(super) form_bulk_edit: bool,
    pub(super) form_bulk_text: String,
    pub(super) script_stage: ScriptStage,
    pub(super) last_script_stage: ScriptStage,
    pub(super) pending_script_line: Option<usize>,
    pub(super) pre_request_script: String,
    pub(super) post_response_script: String,
    pub(super) script_snippet_search: String,
    pub(super) script_variables: std::collections::BTreeMap<String, String>,
    pub(super) new_variable_name: String,
    pub(super) new_variable_value: String,
    pub(super) script_result: Option<Result<ScriptExecutionResult, String>>,
    pub(super) script_execution: Option<ScriptedHttpExecution>,
    pub(super) saved_collection_id: Option<String>,
    pub(super) saved_request_id: Option<String>,
    pub(super) workspace_variables: Vec<NameValue>,
    pub(super) collection_variables: Vec<NameValue>,
    pub(super) workspace_variable_snapshot: String,
    pub(super) collection_variable_snapshot: String,
    pub(super) variable_error: Option<String>,
    pub(super) variable_notice: Option<String>,
    pub(super) variable_reviewed_snapshot: Option<String>,
    pub(super) variable_values_revealed: bool,
    pub(super) pending_variable_scope_update: Option<PersistedVariableScopeUpdate>,
    saved_snapshot: Option<String>,
    saved_baseline: Option<pocketfox_core::SavedRequest>,
    pub(super) saved_source_path: Option<std::path::PathBuf>,
    pub(super) external_change: Option<ExternalRequestChange>,
    pub(super) confirm_external_reload: bool,
    pub(super) external_comparison: Option<ExternalRequestComparison>,
    pub(super) environments: Vec<EnvironmentSummary>,
    pub(super) selected_environment: Option<EnvironmentProfile>,
    pub(super) request_tab: RequestTab,
    pub(super) variable_diagnostics: Vec<pocketfox_core::RequestVariableDiagnostic>,
    pub(super) focused_variable_name: Option<String>,
    pub(super) variable_focus_pending: bool,
    pub(super) focus_new_variable_value: bool,
    pub(super) response_tab: ResponseTab,
    pub(super) response_body_view: ResponseBodyView,
    pub(super) image_preview_cache: Option<super::response_panel::media_preview::Cache>,
    pub(super) response_charset_override: String,
    pub(super) cookie_values_visible: bool,
    pub(super) response_find_open: bool,
    pub(super) response_find_focus: bool,
    pub(super) response_search_query: String,
    pub(super) response_search_target: SearchTarget,
    pub(super) response_search_case_sensitive: bool,
    pub(super) response_search_regex: bool,
    pub(super) response_search_result: Option<Result<SearchResult, String>>,
    pub(super) response_search_index: usize,
    pub(super) response_query_mode: QueryMode,
    pub(super) response_query_expression: String,
    pub(super) response_query_result: Option<Result<pocketfox_core::ResponseQueryResult, String>>,
    pub(super) response_query_capture_name: String,
    pub(super) response_query_capture_status: Option<String>,
    pub(super) result: Option<Result<HttpResponse, String>>,
    pub(super) download_response_requested: bool,
    pub(super) download_response_ready: bool,
    pub(super) response_example_dialog_open: bool,
    pub(super) response_example_name: String,
    pub(super) response_example_description: String,
    pub(super) response_example_tags: String,
    pub(super) response_example_is_error: bool,
    pub(super) response_example_make_default: bool,
    pub(super) response_example_secret_reviewed: bool,
    pub(super) response_example_secret_review: Option<ResponseExampleSecretReview>,
    pub(super) response_example_metadata_secret_review: Option<ResponseExampleMetadataSecretReview>,
    pub(super) response_example_error: Option<String>,
    pub(super) response_examples: Vec<pocketfox_core::ResponseExample>,
    pub(super) response_example_preview: Option<(String, String, String)>,
    pub(super) response_example_delete_pending: Option<String>,
    pub(super) response_example_update_target: Option<String>,
    pub(super) response_example_metadata_edit: bool,
    pub(super) response_example_environment_id: Option<String>,
    pub(super) response_example_manual: ManualResponseExampleEditor,
    pub(super) latest_effective_request: Option<pocketfox_core::HttpRequest>,
    pub(super) execution_history: Vec<pocketfox_core::ExecutionHistoryEntry>,
    pub(super) execution_history_error: Option<String>,
    pub(super) execution_history_loaded: bool,
    pub(super) history_clear_confirmation_pending: bool,
    pub(super) network_events: Vec<pocketfox_core::NetworkEvent>,
    pub(super) network_retention_limit: usize,
    pub(super) active_network_correlation_id: Option<String>,
    pub(super) last_request_warning: Option<String>,
    pending: Option<mpsc::Receiver<RequestExecutionOutcome>>,
    pending_cancel: Option<tokio::sync::oneshot::Sender<()>>,
    pending_script: Option<mpsc::Receiver<Result<ScriptExecutionResult, String>>>,
    pub(super) pending_response_search: Option<mpsc::Receiver<Result<SearchResult, String>>>,
    pub(super) pending_response_query:
        Option<mpsc::Receiver<Result<pocketfox_core::ResponseQueryResult, String>>>,
    pub(super) pending_network_events:
        Option<tokio::sync::mpsc::UnboundedReceiver<pocketfox_core::NetworkEvent>>,
}

pub(super) struct PersistedVariableScopeUpdate {
    pub(super) collection: bool,
    pub(super) path: std::path::PathBuf,
    pub(super) variables: Vec<NameValue>,
    pub(super) snapshot: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ExternalRequestChange {
    Modified,
    Moved,
    Unavailable(String),
}

impl WorkbenchState {
    #[cfg(test)]
    pub(super) fn new(application: Application) -> Self {
        Self::with_workspace(application, Err("Workspace is not loaded".into()))
    }

    pub(super) fn with_workspace(
        application: Application,
        workspace: Result<WorkspaceSummary, String>,
    ) -> Self {
        let session_path = workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.join("runtime/desktop-session.json"));
        let mut initial_document = RequestDocument::new(1, Arc::new(application));
        initial_document.workspace_root = workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone());
        if let Some(root) = initial_document.workspace_root.as_deref() {
            match load_workspace_variable_values(root) {
                Ok(values) => {
                    initial_document.workspace_variables = values.variables;
                    initial_document.workspace_variable_snapshot = values.snapshot;
                }
                Err(error) => initial_document.variable_error = Some(error),
            }
        }
        Self {
            workspace,
            workspace_error: None,
            save_notice: None,
            secret_leak_review: None,
            secret_leak_acknowledged_request: None,
            save_dialog: None,
            pending_focus: None,
            dialog_input_focus: false,
            collection_dialog: None,
            link_collection_dialog: None,
            collection_rename_id: None,
            collection_folder_dialog: None,
            collection_metadata_dialog: None,
            collection_metadata_secret_review: None,
            collection_scripts_dialog: None,
            postman_import: PostmanImportState::default(),
            curl_import: CurlImportState::default(),
            request_rename_dialog: None,
            request_delete_dialog: None,
            folder_delete_dialog: None,
            collection_run_dialog: None,
            collection_run_report: None,
            collection_run_report_format: CollectionRunReportFormat::default(),
            collection_run_report_policy: pocketfox_core::RunReportPolicy::default(),
            collection_run_running: false,
            collection_run_task: None,
            environment_editor_open: false,
            confirm_environment_delete: false,
            new_environment_name: String::new(),
            editing_environment: None,
            environment_original: None,
            environment_pending_action: None,
            environment_secret_review: None,
            sidebar_search: String::new(),
            sidebar_filter_was_active: false,
            sidebar_reveal_selection: false,
            environment_search: String::new(),
            workspace_history_search: String::new(),
            sidebar_section: SidebarSection::Collections,
            workspace_history: Vec::new(),
            workspace_history_error: None,
            workspace_history_clear_confirmation_pending: false,
            workspace_history_retention_open: false,
            workspace_history_retention_focus: false,
            workspace_history_enabled: true,
            workspace_history_max_entries: "100".into(),
            workspace_history_max_age_days: String::new(),
            workspace_history_max_bytes: String::new(),
            workspace_history_retention_error: None,
            asset_warning_settings_open: false,
            asset_warning_threshold_mib: "10".into(),
            asset_warning_original: None,
            asset_warning_focus: false,
            asset_warning_settings_error: None,
            cookie_manager: CookieManagerState::default(),
            workspace_search: WorkspaceSearchState::default(),
            workspace_assets: WorkspaceAssetsState::default(),
            command_palette: CommandPaletteState::default(),
            tab_search_open: false,
            tab_search_query: String::new(),
            tab_search_focus_query: false,
            custom_method_dialog_open: false,
            custom_method_dialog_focus: false,
            custom_method_dialog_value: String::new(),
            last_custom_method: None,
            shortcuts: ShortcutMap::default(),
            shortcut_settings: ShortcutSettingsState::default(),
            sidebar_width: 390.0,
            compact_sidebar_open: false,
            editor_panel_height: 320.0,
            network_console_open: false,
            network_console_height: 260.0,
            network_correlation_filter: String::new(),
            network_component_filter: "all".into(),
            network_level_filter: "all".into(),
            network_console_notice: None,
            network_retention_limit: DEFAULT_NETWORK_EVENT_RETENTION_LIMIT,
            autosave_interval_secs: 5,
            session_path,
            session_baseline: None,
            session_pending: None,
            session_changed_at: None,
            session_checked_at: std::time::Instant::now(),
            session_window_saved_at: std::time::Instant::now(),
            external_change_checked_at: std::time::Instant::now(),
            external_workspace_checked_at: std::time::Instant::now(),
            external_workspace_refresh: None,
            external_workspace_stamps: None,
            external_request_stamps: Default::default(),
            session_restore_failed: false,
            recovery_notice: None,
            documents: vec![initial_document],
            active_document: 0,
            close_confirmation: None,
            close_after_save: None,
            always_discard_unsaved_tabs: false,
        }
    }

    pub(super) fn document_tabs(&self) -> Vec<(u64, String, String, bool, bool, bool)> {
        self.documents
            .iter()
            .enumerate()
            .map(|(index, document)| {
                (
                    document.id,
                    document.title.clone(),
                    document.method.clone(),
                    index == self.active_document,
                    document.is_sending(),
                    document.is_dirty(),
                )
            })
            .collect()
    }

    pub(super) fn network_console_events(
        &self,
    ) -> Vec<(u64, String, pocketfox_core::NetworkEvent)> {
        let mut events = self
            .documents
            .iter()
            .flat_map(|document| {
                document
                    .network_events
                    .iter()
                    .cloned()
                    .map(|event| (document.id, document.title.clone(), event))
            })
            .collect::<Vec<_>>();
        events.sort_by_key(|(_, _, event)| event.timestamp_unix_ms);
        events.reverse();
        events
    }

    pub(super) fn clear_network_console(&mut self) {
        for document in &mut self.documents {
            document.network_events.clear();
        }
        self.network_console_notice = Some("Console cleared".into());
    }

    pub(super) fn set_network_retention_limit(&mut self, limit: usize) {
        self.network_retention_limit = limit;
        for document in &mut self.documents {
            document.set_network_retention_limit(limit);
        }
    }

    pub(super) fn new_request_document(
        &self,
        id: u64,
        application: Arc<Application>,
    ) -> RequestDocument {
        let mut document = RequestDocument::new(id, application);
        document.workspace_root = self
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone());
        if let Some(root) = document.workspace_root.as_deref() {
            match load_workspace_variable_values(root) {
                Ok(values) => {
                    document.workspace_variables = values.variables;
                    document.workspace_variable_snapshot = values.snapshot;
                }
                Err(error) => document.variable_error = Some(error),
            }
        }
        document.set_network_retention_limit(self.network_retention_limit);
        document
    }

    pub(super) fn active_document_mut(&mut self) -> &mut RequestDocument {
        &mut self.documents[self.active_document]
    }

    pub(in crate::ui) fn active_document_index(&self) -> usize {
        self.active_document
    }

    pub(super) fn active_request_is_saved(&self) -> bool {
        self.documents[self.active_document]
            .saved_request_id
            .is_some()
    }

    pub(super) fn select_document(&mut self, id: u64) {
        if let Some(index) = self.documents.iter().position(|document| document.id == id) {
            self.active_document = index;
        }
    }

    pub(super) fn select_adjacent_document(&mut self, direction: isize) {
        let count = self.documents.len();
        if count > 1 {
            self.active_document =
                (self.active_document as isize + direction).rem_euclid(count as isize) as usize;
        }
    }

    pub(super) fn new_document(&mut self) {
        let id = self
            .documents
            .iter()
            .map(|document| document.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let application = Arc::clone(&self.documents[self.active_document].application);
        let document = self.new_request_document(id, application);
        self.documents.push(document);
        self.active_document = self.documents.len() - 1;
        self.save_notice = None;
    }

    pub(super) fn request_close_document(&mut self, id: u64) {
        if let Some(index) = self.documents.iter().position(|document| document.id == id) {
            let is_dirty = self.documents[index].is_dirty();
            let is_sending = self.documents[index].is_sending();
            if is_dirty && self.always_discard_unsaved_tabs && !is_sending {
                self.close_confirmation = Some(index);
                self.discard_close_document();
            } else if is_dirty || is_sending {
                self.close_confirmation = Some(index);
            } else {
                self.close_confirmation = Some(index);
                self.discard_close_document();
            }
        }
    }

    pub(super) fn close_confirmation_pending(&self) -> bool {
        self.close_confirmation.is_some()
    }

    pub(super) fn close_confirmation_title(&self) -> Option<&str> {
        self.close_confirmation
            .and_then(|index| self.documents.get(index))
            .map(|document| document.title.as_str())
    }

    pub(super) fn close_confirmation_is_sending(&self) -> bool {
        self.close_confirmation
            .and_then(|index| self.documents.get(index))
            .is_some_and(RequestDocument::is_sending)
    }

    pub(super) fn discard_close_document(&mut self) {
        let Some(index) = self.close_confirmation.take() else {
            return;
        };
        if self.documents[index].is_sending() {
            self.documents[index].cancel_request();
        }
        let application = Arc::clone(&self.documents[index].application);
        self.documents.remove(index);
        if self.documents.is_empty() {
            let document = self.new_request_document(1, application);
            self.documents.push(document);
            self.active_document = 0;
        } else {
            if self.active_document > index {
                self.active_document -= 1;
            } else if self.active_document == index {
                self.active_document = index.min(self.documents.len() - 1);
            }
        }
    }

    pub(super) fn cancel_close_document(&mut self) {
        self.close_confirmation = None;
    }

    pub(super) fn save_and_close_document(&mut self) {
        let Some(index) = self.close_confirmation else {
            return;
        };
        let id = self.documents[index].id;
        self.active_document = index;
        self.save_active();
        if self.save_dialog.is_some() {
            self.close_confirmation = None;
            self.close_after_save = Some(id);
        } else if self.documents[index].is_dirty() {
            self.close_confirmation = Some(index);
        } else {
            self.close_confirmation = Some(index);
            self.discard_close_document();
        }
    }

    pub(super) fn poll_request(&mut self, context: &egui::Context) {
        for document in &mut self.documents {
            document.poll_request(context);
        }
        self.poll_workspace_search(context);
        self.poll_workspace_assets(context);
        self.poll_collection_run();
    }
}

impl Deref for WorkbenchState {
    type Target = RequestDocument;

    fn deref(&self) -> &Self::Target {
        &self.documents[self.active_document]
    }
}

impl DerefMut for WorkbenchState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.documents[self.active_document]
    }
}

async fn run_until_cancel<F, T>(
    request: F,
    cancel: tokio::sync::oneshot::Receiver<()>,
) -> Result<T, ()>
where
    F: Future<Output = T>,
{
    tokio::select! {
        result = request => Ok(result),
        _ = cancel => Err(()),
    }
}

fn invalid_body_confirmation_required(warning: Option<&str>, confirmed: bool) -> bool {
    warning.is_some() && !confirmed
}

#[cfg(test)]
mod tests;

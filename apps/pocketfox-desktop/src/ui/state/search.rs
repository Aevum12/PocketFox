use super::WorkbenchState;
use eframe::egui;
use pocketfox_core::{
    WorkspaceSearchCriteria, WorkspaceSearchEntityType, WorkspaceSearchResponse,
    WorkspaceSearchResult, WorkspaceTagEditPreview, WorkspaceTagEditTarget, search_workspace,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(in crate::ui) struct WorkspaceSearchState {
    pub(in crate::ui) open: bool,
    pub(in crate::ui) focus_query: bool,
    pub(in crate::ui) query: String,
    pub(in crate::ui) include_body_and_scripts: bool,
    pub(in crate::ui) collection_id: Option<String>,
    pub(in crate::ui) entity_type: Option<WorkspaceSearchEntityType>,
    pub(in crate::ui) protocol: Option<String>,
    pub(in crate::ui) method: String,
    pub(in crate::ui) tag: String,
    pub(in crate::ui) response: Option<WorkspaceSearchResponse>,
    pub(in crate::ui) selected_keys: std::collections::HashSet<String>,
    pub(in crate::ui) tag_edit_dialog: Option<WorkspaceTagEditDialog>,
    pub(in crate::ui) error: Option<String>,
    pub(in crate::ui) pending: Option<Receiver<Result<WorkspaceSearchResponse, String>>>,
    last_criteria: Option<WorkspaceSearchCriteria>,
    refresh_after: Option<std::time::Instant>,
    search_due: Option<std::time::Instant>,
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct WorkspaceTagEditDialog {
    pub(in crate::ui) targets: Vec<WorkspaceTagEditTarget>,
    pub(in crate::ui) add_tags: String,
    pub(in crate::ui) remove_tags: String,
    pub(in crate::ui) preview: Option<WorkspaceTagEditPreview>,
    pub(in crate::ui) error: Option<String>,
    pub(in crate::ui) focus_add_tags: bool,
}

const SEARCH_REFRESH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
const SEARCH_INPUT_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

impl WorkbenchState {
    pub(in crate::ui) fn open_workspace_search(&mut self) {
        self.workspace_search.open = true;
        self.workspace_search.focus_query = true;
        self.workspace_search.error = None;
    }

    pub(in crate::ui) fn start_workspace_search(&mut self) {
        self.workspace_search.search_due = None;
        self.begin_workspace_search(false);
    }

    pub(in crate::ui) fn schedule_workspace_search(&mut self) {
        let search = &mut self.workspace_search;
        search.pending = None;
        search.response = None;
        search.selected_keys.clear();
        search.error = None;
        search.refresh_after = None;
        search.search_due = search
            .has_criteria()
            .then(|| std::time::Instant::now() + SEARCH_INPUT_DELAY);
    }

    fn begin_workspace_search(&mut self, refresh: bool) {
        let root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(error) => {
                self.workspace_search.error = Some(error.clone());
                return;
            }
        };
        let criteria = self.workspace_search.criteria();
        self.workspace_search.last_criteria = Some(criteria.clone());
        self.workspace_search.refresh_after = None;
        if !refresh {
            self.workspace_search.response = None;
            self.workspace_search.selected_keys.clear();
        }
        self.workspace_search.error = None;
        let (sender, receiver) = mpsc::channel();
        self.workspace_search.pending = Some(receiver);
        std::thread::spawn(move || {
            let result = search_workspace(root, &criteria);
            let _ = sender.send(result);
        });
    }

    pub(in crate::ui) fn poll_workspace_search(&mut self, context: &egui::Context) {
        if let Some(due) = self.workspace_search.search_due {
            let delay = due.saturating_duration_since(std::time::Instant::now());
            if !self.workspace_search.open {
                self.workspace_search.search_due = None;
            } else if delay.is_zero() {
                self.start_workspace_search();
            } else {
                context.request_repaint_after(delay);
            }
        }
        let result = match self.workspace_search.pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => Some(Err(
                    "Workspace search stopped before returning results".into(),
                )),
            },
            None => None,
        };
        if let Some(result) = result {
            self.workspace_search.pending = None;
            match result {
                Ok(response) => {
                    let keys = response
                        .results
                        .iter()
                        .map(search_result_key)
                        .collect::<std::collections::HashSet<_>>();
                    self.workspace_search
                        .selected_keys
                        .retain(|key| keys.contains(key));
                    self.workspace_search.response = Some(response);
                    self.workspace_search.refresh_after =
                        Some(std::time::Instant::now() + SEARCH_REFRESH_INTERVAL);
                }
                Err(error) => self.workspace_search.error = Some(error),
            }
        }

        let Some(refresh_delay) = self
            .workspace_search
            .refresh_delay(std::time::Instant::now())
        else {
            return;
        };
        if refresh_delay.is_zero() {
            self.begin_workspace_search(true);
        } else {
            context.request_repaint_after(refresh_delay);
        }
    }

    pub(in crate::ui) fn open_workspace_search_result(&mut self, result: &WorkspaceSearchResult) {
        self.workspace_search.open = false;
        match result.entity_type {
            WorkspaceSearchEntityType::Request => {
                if let Some(collection_id) = &result.collection_id {
                    self.select_saved_request(collection_id, &result.id);
                }
            }
            WorkspaceSearchEntityType::ResponseExample => {
                let (Some(collection_id), Some(request_id)) =
                    (&result.collection_id, &result.owner_request_id)
                else {
                    return;
                };
                self.select_saved_request(collection_id, request_id);
                if self.workspace_error.is_none()
                    && self.active_document_mut().saved_request_id.as_deref()
                        == Some(request_id.as_str())
                {
                    self.active_document_mut().response_example_dialog_open = true;
                }
            }
            WorkspaceSearchEntityType::Collection => {
                self.sidebar_search.clone_from(&result.name);
            }
            WorkspaceSearchEntityType::Folder => {
                self.sidebar_search.clone_from(&result.name);
            }
            WorkspaceSearchEntityType::Environment => {
                let Some(collection_id) = result.collection_id.as_deref() else {
                    return;
                };
                let collection = self.workspace.as_ref().ok().and_then(|workspace| {
                    workspace
                        .collections
                        .iter()
                        .find(|collection| collection.id == collection_id)
                        .map(|collection| {
                            (
                                collection.name.clone(),
                                collection
                                    .requests
                                    .first()
                                    .map(|request| request.id.clone()),
                            )
                        })
                });
                let Some((collection_name, first_request_id)) = collection else {
                    return;
                };
                if let Some(request_id) = first_request_id {
                    self.select_saved_request(collection_id, &request_id);
                    if self.workspace_error.is_some() {
                        return;
                    }
                    self.select_environment(Some(&result.id));
                    if self
                        .selected_environment
                        .as_ref()
                        .is_some_and(|environment| environment.id == result.id)
                    {
                        self.open_environment_editor();
                        return;
                    }
                }
                self.sidebar_search = collection_name.clone();
                self.save_notice = Some(format!(
                    "Open a request in `{collection_name}` to edit environment `{}`",
                    result.name
                ));
            }
        }
    }

    pub(in crate::ui) fn open_workspace_tag_edit(&mut self) {
        let Some(response) = self.workspace_search.response.as_ref() else {
            return;
        };
        let targets = response
            .results
            .iter()
            .filter(|result| {
                self.workspace_search
                    .selected_keys
                    .contains(&search_result_key(result))
            })
            .filter_map(|result| {
                Some(WorkspaceTagEditTarget {
                    entity_type: result.entity_type,
                    collection_id: result.collection_id.clone()?,
                    id: result.id.clone(),
                    owner_request_id: result.owner_request_id.clone(),
                })
            })
            .collect::<Vec<_>>();
        if targets.is_empty() {
            return;
        }
        self.workspace_search.tag_edit_dialog = Some(WorkspaceTagEditDialog {
            targets,
            add_tags: String::new(),
            remove_tags: String::new(),
            preview: None,
            error: None,
            focus_add_tags: true,
        });
    }

    fn select_saved_request(&mut self, collection_id: &str, request_id: &str) {
        if let Some(index) = self.documents.iter().position(|document| {
            document.saved_collection_id.as_deref() == Some(collection_id)
                && document.saved_request_id.as_deref() == Some(request_id)
        }) {
            self.active_document = index;
        } else {
            self.open_saved_request(collection_id, request_id);
        }
    }
}

pub(in crate::ui) fn search_result_key(result: &WorkspaceSearchResult) -> String {
    format!(
        "{:?}:{}:{}:{}",
        result.entity_type,
        result.collection_id.as_deref().unwrap_or_default(),
        result.owner_request_id.as_deref().unwrap_or_default(),
        result.id
    )
}

impl WorkspaceSearchState {
    fn has_criteria(&self) -> bool {
        !self.query.trim().is_empty()
            || self.collection_id.is_some()
            || self.entity_type.is_some()
            || self.protocol.is_some()
            || nonempty(&self.method).is_some()
            || nonempty(&self.tag).is_some()
    }

    pub(in crate::ui) fn criteria(&self) -> WorkspaceSearchCriteria {
        WorkspaceSearchCriteria {
            text: self.query.clone(),
            include_body_and_scripts: self.include_body_and_scripts,
            collection_id: self.collection_id.clone(),
            entity_type: self.entity_type,
            protocol: self.protocol.clone(),
            method: nonempty(&self.method),
            tag: nonempty(&self.tag),
        }
    }

    fn refresh_delay(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        if !self.open
            || self.pending.is_some()
            || self.response.is_none()
            || self.last_criteria.as_ref() != Some(&self.criteria())
        {
            return None;
        }
        self.refresh_after
            .map(|refresh_after| refresh_after.saturating_duration_since(now))
    }
}

fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{SEARCH_REFRESH_INTERVAL, WorkspaceSearchState, nonempty, search_result_key};
    use crate::ui::state::WorkbenchState;
    use pocketfox_core::{
        Application, AuthorizationDraft, SavedRequest, SavedRequestBody, WorkspaceSearchCriteria,
        WorkspaceSearchEntityType, WorkspaceSearchResponse, WorkspaceSearchResult,
        create_collection, create_collection_environment, open_workspace, save_collection_request,
    };
    use std::path::PathBuf;

    #[test]
    fn blank_filters_are_omitted_and_nonblank_values_are_trimmed() {
        assert_eq!(nonempty("  "), None);
        assert_eq!(nonempty("  GET "), Some("GET".into()));
    }

    #[test]
    fn criteria_keeps_selected_filters_and_trims_text_filters() {
        let state = WorkspaceSearchState {
            query: "health".into(),
            include_body_and_scripts: true,
            collection_id: Some("demo".into()),
            entity_type: Some(WorkspaceSearchEntityType::ResponseExample),
            protocol: Some("rest".into()),
            method: " GET ".into(),
            tag: " smoke ".into(),
            ..WorkspaceSearchState::default()
        };
        assert_eq!(
            state.criteria(),
            WorkspaceSearchCriteria {
                text: "health".into(),
                collection_id: Some("demo".into()),
                entity_type: Some(WorkspaceSearchEntityType::ResponseExample),
                protocol: Some("rest".into()),
                method: Some("GET".into()),
                tag: Some("smoke".into()),
                include_body_and_scripts: true,
            }
        );
    }

    #[test]
    fn typing_schedules_one_search_and_clearing_cancels_it() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.workspace_search.open = true;
        state.workspace_search.query = "h".into();
        state.schedule_workspace_search();
        let first_due = state.workspace_search.search_due.unwrap();
        state.workspace_search.query = "health".into();
        state.schedule_workspace_search();
        assert!(state.workspace_search.search_due.unwrap() >= first_due);
        assert!(state.workspace_search.pending.is_none());
        state.workspace_search.query.clear();
        state.schedule_workspace_search();
        assert!(state.workspace_search.search_due.is_none());
        assert!(state.workspace_search.response.is_none());
    }

    #[test]
    fn search_refreshes_only_when_open_with_unchanged_criteria() {
        let now = std::time::Instant::now();
        let criteria = WorkspaceSearchCriteria {
            text: "health".into(),
            ..WorkspaceSearchCriteria::default()
        };
        let state = WorkspaceSearchState {
            open: true,
            query: "health".into(),
            response: Some(Default::default()),
            last_criteria: Some(criteria),
            refresh_after: Some(now + SEARCH_REFRESH_INTERVAL),
            ..WorkspaceSearchState::default()
        };

        assert_eq!(state.refresh_delay(now), Some(SEARCH_REFRESH_INTERVAL));

        let mut changed = state;
        changed.query = "readiness".into();
        assert_eq!(changed.refresh_delay(now), None);
        changed.query = "health".into();
        changed.open = false;
        assert_eq!(changed.refresh_delay(now), None);
    }

    #[test]
    fn tag_edit_selection_keeps_entity_identity_and_owner_request() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let result = WorkspaceSearchResult {
            entity_type: WorkspaceSearchEntityType::ResponseExample,
            collection_id: Some("demo".into()),
            id: "example-1".into(),
            owner_request_id: Some("request-1".into()),
            name: "Unauthorized".into(),
            path: PathBuf::from("examples/request-1/example-1/example.json"),
            matches: Vec::new(),
        };
        state.workspace_search.response = Some(WorkspaceSearchResponse {
            results: vec![result.clone()],
            warnings: Vec::new(),
        });
        state
            .workspace_search
            .selected_keys
            .insert(search_result_key(&result));

        state.open_workspace_tag_edit();

        let dialog = state.workspace_search.tag_edit_dialog.as_ref().unwrap();
        assert_eq!(dialog.targets.len(), 1);
        assert_eq!(
            dialog.targets[0].entity_type,
            WorkspaceSearchEntityType::ResponseExample
        );
        assert_eq!(dialog.targets[0].collection_id, "demo");
        assert_eq!(
            dialog.targets[0].owner_request_id.as_deref(),
            Some("request-1")
        );
    }

    #[test]
    fn search_refresh_delay_is_zero_after_one_second() {
        let now = std::time::Instant::now();
        let state = WorkspaceSearchState {
            open: true,
            query: "health".into(),
            response: Some(Default::default()),
            last_criteria: Some(WorkspaceSearchCriteria {
                text: "health".into(),
                ..WorkspaceSearchCriteria::default()
            }),
            refresh_after: Some(now + SEARCH_REFRESH_INTERVAL),
            ..WorkspaceSearchState::default()
        };

        assert_eq!(
            state.refresh_delay(now + SEARCH_REFRESH_INTERVAL),
            Some(std::time::Duration::ZERO)
        );
    }

    #[test]
    fn open_search_reloads_results_after_a_workspace_file_changes() {
        use pocketfox_core::{
            SavedRequest, SavedRequestBody, create_collection, load_collection_request,
            save_collection_request,
        };

        let root = std::env::temp_dir().join(format!(
            "pocketfox-search-refresh-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Search refresh").unwrap();
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: "health".into(),
                name: "Health check".into(),
                description: String::new(),
                tags: Vec::new(),
                method: "GET".into(),
                url: "https://example.test/health".into(),
                path_params: Vec::new(),
                query_params: Vec::new(),
                headers: Vec::new(),
                authorization: Default::default(),
                body: SavedRequestBody::Empty,
                pre_request_script: String::new(),
                post_response_script: String::new(),
                timeout_ms: None,
                follow_redirects: None,
                max_redirects: None,
                verify_tls_certificates: None,
                strip_sensitive_headers_on_cross_origin: None,
                additional_sensitive_headers: Vec::new(),
                record_history: true,
                snapshot: String::new(),
            },
            None,
        )
        .unwrap();

        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.workspace = open_workspace(&root);
        state.workspace_search.open = true;
        state.workspace_search.query = "health".into();
        state.start_workspace_search();
        let context = eframe::egui::Context::default();
        let initial_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while state.workspace_search.response.is_none()
            && std::time::Instant::now() < initial_deadline
        {
            state.poll_workspace_search(&context);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            state
                .workspace_search
                .response
                .as_ref()
                .and_then(|response| response.results.first())
                .map(|result| result.name.as_str()),
            Some("Health check")
        );
        let selected_key =
            search_result_key(&state.workspace_search.response.as_ref().unwrap().results[0]);
        state
            .workspace_search
            .selected_keys
            .insert(selected_key.clone());

        let mut request = load_collection_request(&collection.path, "health").unwrap();
        request.name = "Readiness probe".into();
        request.description = "health endpoint".into();
        let snapshot = request.snapshot.clone();
        save_collection_request(&collection.path, &request, Some(&snapshot)).unwrap();

        let refresh_deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while state
            .workspace_search
            .response
            .as_ref()
            .and_then(|response| response.results.first())
            .is_none_or(|result| result.name != "Readiness probe")
            && std::time::Instant::now() < refresh_deadline
        {
            state.poll_workspace_search(&context);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let refreshed = state.workspace_search.response.as_ref().unwrap();
        assert_eq!(refreshed.results[0].name, "Readiness probe");
        assert_eq!(refreshed.results[0].matches[0].field, "description");
        assert!(state.workspace_search.selected_keys.contains(&selected_key));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn selecting_a_collection_result_filters_the_sidebar_to_that_collection() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.workspace_search.open = true;
        let result = WorkspaceSearchResult {
            entity_type: WorkspaceSearchEntityType::Collection,
            collection_id: Some("example".into()),
            id: "example".into(),
            owner_request_id: None,
            name: "Example APIs".into(),
            path: PathBuf::from("collections/example.pfox"),
            matches: vec![],
        };

        state.open_workspace_search_result(&result);

        assert!(!state.workspace_search.open);
        assert_eq!(state.sidebar_search, "Example APIs");
    }

    #[test]
    fn selecting_a_folder_result_filters_the_sidebar_to_that_folder() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.workspace_search.open = true;
        let result = WorkspaceSearchResult {
            entity_type: WorkspaceSearchEntityType::Folder,
            collection_id: Some("example".into()),
            id: "health-checks".into(),
            owner_request_id: None,
            name: "Health checks".into(),
            path: PathBuf::from("collections/example.pfox/collection.json"),
            matches: vec![],
        };

        state.open_workspace_search_result(&result);

        assert!(!state.workspace_search.open);
        assert_eq!(state.sidebar_search, "Health checks");
    }

    #[test]
    fn selecting_request_and_environment_results_opens_the_owning_workbench_context() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-search-environment-ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Demo").unwrap();
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: "health".into(),
                name: "Health".into(),
                description: String::new(),
                tags: Vec::new(),
                method: "GET".into(),
                url: "https://example.test/health".into(),
                path_params: Vec::new(),
                query_params: Vec::new(),
                headers: Vec::new(),
                authorization: AuthorizationDraft::None,
                body: SavedRequestBody::Empty,
                pre_request_script: String::new(),
                post_response_script: String::new(),
                timeout_ms: None,
                follow_redirects: None,
                max_redirects: None,
                verify_tls_certificates: None,
                strip_sensitive_headers_on_cross_origin: None,
                additional_sensitive_headers: Vec::new(),
                record_history: true,
                snapshot: String::new(),
            },
            None,
        )
        .unwrap();
        let environment = create_collection_environment(&collection.path, "Local").unwrap();
        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.workspace = open_workspace(&root);
        state.workspace_search.open = true;
        let request_result = WorkspaceSearchResult {
            entity_type: WorkspaceSearchEntityType::Request,
            collection_id: Some(collection.id.clone()),
            id: "health".into(),
            owner_request_id: None,
            name: "Health".into(),
            path: collection.path.join("requests/health.json"),
            matches: Vec::new(),
        };
        state.open_workspace_search_result(&request_result);
        assert!(!state.workspace_search.open);
        assert_eq!(
            state.active_document_mut().saved_request_id.as_deref(),
            Some("health")
        );

        state.workspace_search.open = true;
        let result = WorkspaceSearchResult {
            entity_type: WorkspaceSearchEntityType::Environment,
            collection_id: Some(collection.id.clone()),
            id: environment.profile.id.clone(),
            owner_request_id: None,
            name: environment.profile.name.clone(),
            path: collection.path.join("environments"),
            matches: Vec::new(),
        };

        state.open_workspace_search_result(&result);

        assert!(!state.workspace_search.open);
        assert_eq!(
            state.active_document_mut().saved_request_id.as_deref(),
            Some("health")
        );
        assert_eq!(
            state
                .active_document_mut()
                .selected_environment
                .as_ref()
                .map(|profile| profile.id.as_str()),
            Some(environment.profile.id.as_str())
        );
        assert!(state.environment_editor_open);
        assert_eq!(
            state
                .editing_environment
                .as_ref()
                .map(|saved| saved.profile.id.as_str()),
            Some(environment.profile.id.as_str())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn selecting_a_response_example_opens_its_request_and_examples_dialog() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-search-example-ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = root.join("collections/demo.pfox");
        std::fs::create_dir_all(collection.join("requests")).unwrap();
        std::fs::write(
            root.join("workspace.json"),
            r#"{"kind":"workspace","schema_version":1,"id":"main","name":"Test"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("collections.json"),
            r#"{"kind":"workspace_collections","schema_version":1,"collections":[{"id":"demo","name":"Demo","path":"collections/demo.pfox","path_kind":"workspace_relative"}]}"#,
        )
        .unwrap();
        std::fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","schema_version":1,"id":"demo","name":"Demo","requests":[{"id":"health","name":"Health","file":"requests/health.json"}]}"#,
        )
        .unwrap();
        std::fs::write(
            collection.join("requests/health.json"),
            r#"{"kind":"request","schema_version":1,"id":"health","name":"Health","request":{"method":"GET","url":"https://example.test/health","query_params":[],"headers":[],"body":{"kind":"empty"},"scripts":{"pre_request":"","post_response":""}}}"#,
        )
        .unwrap();

        let mut state = WorkbenchState::new(Application::new().unwrap());
        state.workspace = Ok(open_workspace(&root).unwrap());
        let result = WorkspaceSearchResult {
            entity_type: WorkspaceSearchEntityType::ResponseExample,
            collection_id: Some("demo".into()),
            id: "example-id".into(),
            owner_request_id: Some("health".into()),
            name: "Unauthorized".into(),
            path: collection.join("examples/health/example-id/example.json"),
            matches: vec![],
        };

        state.open_workspace_search_result(&result);

        assert_eq!(
            state.active_document_mut().saved_request_id.as_deref(),
            Some("health")
        );
        assert!(state.active_document_mut().response_example_dialog_open);
        assert!(!state.workspace_search.open);
        std::fs::remove_dir_all(root).unwrap();
    }
}

use super::{CollectionRunRequestSelection, WorkbenchState};
use eframe::egui;
use pocketfox_core::{
    CollectionDataRunPlan, CollectionDataRunPreflightIssue, CollectionDataRunResult,
    CollectionEnvironmentMatrixCellPlan, CollectionEnvironmentMatrixCellPlanKind,
    CollectionEnvironmentMatrixPlan, CollectionEnvironmentMatrixPreflightIssue,
    CollectionEnvironmentMatrixResult, CollectionRunFailurePolicy, CollectionRunPlan,
    CollectionRunPreflight, CollectionRunResult, EnvironmentSummary, IterationDataRow,
    IterationDataSource, VariableDefinition, VariableScopes, collection_folder_request_ids,
    create_collection_data_run_plan, create_collection_data_run_plan_from_source,
    create_collection_environment_matrix_plan, create_collection_run_plan_with_workspace_root,
    list_collection_environments, load_collection_environment, load_collection_request,
    load_collection_variable_values, load_iteration_data_source, load_workspace_variable_values,
    preflight_collection_data_run_plan, preflight_collection_environment_matrix_plan,
    preflight_collection_run_plan, run_collection_data_plan,
    run_collection_environment_matrix_plan, run_collection_plan,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
};

type DataSourceLoadTask = Arc<Mutex<mpsc::Receiver<Result<IterationDataSource, String>>>>;
type DataPreflightTask = Arc<Mutex<mpsc::Receiver<(u64, DataPreflightResult)>>>;

#[derive(Clone)]
struct DataPreflightResult {
    preflight: Result<Option<CollectionRunPreflight>, String>,
    data_preflight: Vec<CollectionDataRunPreflightIssue>,
    matrix_preflight: Vec<CollectionEnvironmentMatrixPreflightIssue>,
    large_file_warnings: Vec<pocketfox_core::RequestFileWarning>,
}

#[derive(Clone)]
pub(in crate::ui) struct CollectionRunDialog {
    pub(in crate::ui) collection_id: String,
    pub(in crate::ui) collection_name: String,
    pub(in crate::ui) scope_name: String,
    pub(in crate::ui) collection_path: PathBuf,
    pub(in crate::ui) workspace_root: PathBuf,
    pub(in crate::ui) requests: Vec<CollectionRunRequestSelection>,
    pub(in crate::ui) failure_policy: CollectionRunFailurePolicy,
    pub(in crate::ui) environments: Vec<EnvironmentSummary>,
    pub(in crate::ui) selected_environment_ids: std::collections::BTreeSet<String>,
    pub(in crate::ui) preflight: Result<Option<CollectionRunPreflight>, String>,
    pub(in crate::ui) data_file_path: Option<PathBuf>,
    pub(in crate::ui) data_source: Option<IterationDataSource>,
    pub(in crate::ui) data_loading: bool,
    data_load_task: Option<DataSourceLoadTask>,
    data_preflight_task: Option<DataPreflightTask>,
    data_preflight_generation: u64,
    pub(in crate::ui) data_preflight_pending: bool,
    pub(in crate::ui) data_rows: Vec<IterationDataRow>,
    pub(in crate::ui) selected_data_rows: std::collections::BTreeSet<usize>,
    pub(in crate::ui) data_preflight: Vec<CollectionDataRunPreflightIssue>,
    pub(in crate::ui) matrix_preflight: Vec<CollectionEnvironmentMatrixPreflightIssue>,
    pub(in crate::ui) large_file_warnings: Vec<pocketfox_core::RequestFileWarning>,
    pub(in crate::ui) data_error: Option<String>,
}

impl CollectionRunDialog {
    fn build_plan(&self) -> Result<CollectionRunPlan, String> {
        let request_ids = self
            .requests
            .iter()
            .filter(|request| request.selected)
            .map(|request| request.id.clone())
            .collect::<Vec<_>>();
        if request_ids.is_empty() {
            return Err("Select at least one request to run".into());
        }
        let mut scopes = VariableScopes::default();
        for variable in load_workspace_variable_values(&self.workspace_root)?.variables {
            if variable.enabled {
                scopes.workspace.entry(variable.name).or_insert_with(|| {
                    VariableDefinition::from_source(variable.value, "workspace")
                });
            }
        }
        for variable in load_collection_variable_values(&self.collection_path)?.variables {
            if variable.enabled {
                scopes.collection.entry(variable.name).or_insert_with(|| {
                    VariableDefinition::from_source(variable.value, "collection")
                });
            }
        }
        let selected_environment_id = self.selected_environment_ids.iter().next();
        if let Some(environment_id) = selected_environment_id {
            let environment = load_collection_environment(&self.collection_path, environment_id)?;
            for variable in environment
                .profile
                .variables
                .into_iter()
                .filter(|variable| variable.enabled)
            {
                scopes.environment.insert(
                    variable.name,
                    VariableDefinition::from_source(
                        variable.value,
                        format!("environment {}", environment.profile.name),
                    ),
                );
            }
        }
        create_collection_run_plan_with_workspace_root(
            &self.workspace_root,
            &self.collection_path,
            &self.collection_id,
            &request_ids,
            self.failure_policy,
            selected_environment_id.cloned(),
            scopes,
        )
    }

    fn build_data_plan(&self) -> Result<CollectionDataRunPlan, String> {
        let plan = if let Some(source) = &self.data_source {
            create_collection_data_run_plan_from_source(self.build_plan()?, source.clone())?
        } else {
            create_collection_data_run_plan(self.build_plan()?, self.data_rows.clone())?
        };
        pocketfox_core::select_collection_data_run_rows(
            &plan,
            &self.selected_data_rows.iter().copied().collect::<Vec<_>>(),
        )
    }

    fn build_matrix_plan(&self) -> Result<CollectionEnvironmentMatrixPlan, String> {
        let request_ids = self
            .requests
            .iter()
            .filter(|request| request.selected)
            .map(|request| request.id.clone())
            .collect::<Vec<_>>();
        if request_ids.is_empty() {
            return Err("Select at least one request to run".into());
        }
        if self.selected_environment_ids.len() < 2 {
            return Err("Select at least two environments for a matrix run".into());
        }
        let mut cells = Vec::with_capacity(self.selected_environment_ids.len());
        for summary in self
            .environments
            .iter()
            .filter(|environment| self.selected_environment_ids.contains(&environment.id))
        {
            let environment = load_collection_environment(&self.collection_path, &summary.id)?;
            let mut scopes = VariableScopes::default();
            for variable in environment
                .profile
                .variables
                .iter()
                .filter(|variable| variable.enabled)
            {
                scopes.environment.insert(
                    variable.name.clone(),
                    VariableDefinition::from_source(
                        variable.value.clone(),
                        format!("environment {}", environment.profile.name),
                    ),
                );
            }
            let plan = create_collection_run_plan_with_workspace_root(
                &self.workspace_root,
                &self.collection_path,
                &self.collection_id,
                &request_ids,
                self.failure_policy,
                Some(environment.profile.id.clone()),
                scopes,
            )?;
            let plan = if self.data_file_path.is_some() {
                let data_plan = if let Some(source) = &self.data_source {
                    create_collection_data_run_plan_from_source(plan, source.clone())?
                } else {
                    create_collection_data_run_plan(plan, self.data_rows.clone())?
                };
                let data_plan = pocketfox_core::select_collection_data_run_rows(
                    &data_plan,
                    &self.selected_data_rows.iter().copied().collect::<Vec<_>>(),
                )?;
                CollectionEnvironmentMatrixCellPlanKind::Data(data_plan)
            } else {
                CollectionEnvironmentMatrixCellPlanKind::Single(plan)
            };
            cells.push(CollectionEnvironmentMatrixCellPlan {
                environment_id: Some(environment.profile.id),
                environment_name: environment.profile.name,
                plan,
            });
        }
        if cells.len() != self.selected_environment_ids.len() {
            return Err("a selected environment is no longer available".into());
        }
        create_collection_environment_matrix_plan(cells, self.failure_policy)
    }

    pub(in crate::ui) fn can_start(&self) -> bool {
        if self.data_loading || self.data_preflight_pending {
            return false;
        }
        if !self.requests.iter().any(|request| request.selected) {
            return false;
        }
        if self.selected_environment_ids.len() > 1 {
            self.preflight.is_ok()
                && self.data_error.is_none()
                && (self.data_file_path.is_none()
                    || (self.data_row_count() > 0 && !self.selected_data_rows.is_empty()))
                && self
                    .matrix_preflight
                    .iter()
                    .all(|issue| issue.issue.deferred)
        } else if self.data_file_path.is_some() {
            self.preflight.is_ok()
                && self.data_row_count() > 0
                && !self.selected_data_rows.is_empty()
                && self.data_error.is_none()
                && self.data_preflight.iter().all(|issue| issue.issue.deferred)
        } else {
            self.preflight.as_ref().is_ok_and(|preflight| {
                preflight
                    .as_ref()
                    .is_some_and(CollectionRunPreflight::can_start)
            })
        }
    }

    pub(in crate::ui) fn data_row_count(&self) -> usize {
        self.data_source
            .as_ref()
            .map_or(self.data_rows.len(), IterationDataSource::row_count)
    }

    pub(in crate::ui) fn refresh_preflight(&mut self) {
        if self.data_loading {
            return;
        }
        if self.data_source.is_some() {
            self.schedule_data_preflight();
            return;
        }
        self.refresh_preflight_sync();
    }

    fn refresh_preflight_sync(&mut self) {
        self.data_preflight.clear();
        self.matrix_preflight.clear();
        self.large_file_warnings.clear();
        if let Some(error) = &self.data_error {
            self.preflight = Err(error.clone());
            return;
        }
        if !self.requests.iter().any(|request| request.selected) {
            self.preflight = Ok(None);
            return;
        }
        if self.selected_environment_ids.len() > 1 {
            self.preflight = self.build_matrix_plan().map(|plan| {
                self.large_file_warnings =
                    pocketfox_core::preflight_collection_environment_matrix_warnings(
                        &plan,
                        &self.workspace_root,
                    );
                self.matrix_preflight =
                    preflight_collection_environment_matrix_plan(&plan, &self.workspace_root);
                None
            });
        } else if self.data_file_path.is_some() {
            self.preflight = self.build_data_plan().map(|plan| {
                self.large_file_warnings = pocketfox_core::preflight_collection_data_run_warnings(
                    &plan,
                    &self.workspace_root,
                );
                self.data_preflight =
                    preflight_collection_data_run_plan(&plan, &self.workspace_root);
                None
            });
        } else {
            self.preflight = self.build_plan().map(|plan| {
                let preflight = preflight_collection_run_plan(&plan, &self.workspace_root);
                self.large_file_warnings = preflight.large_file_warnings.clone();
                Some(preflight)
            });
        }
    }

    fn schedule_data_preflight(&mut self) {
        self.data_preflight_generation = self.data_preflight_generation.wrapping_add(1);
        let generation = self.data_preflight_generation;
        self.data_preflight_pending = true;
        self.data_preflight.clear();
        self.matrix_preflight.clear();
        self.large_file_warnings.clear();
        let mut snapshot = self.clone();
        snapshot.data_load_task = None;
        snapshot.data_preflight_task = None;
        snapshot.data_preflight_pending = false;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            snapshot.refresh_preflight_sync();
            let _ = sender.send((
                generation,
                DataPreflightResult {
                    preflight: snapshot.preflight,
                    data_preflight: snapshot.data_preflight,
                    matrix_preflight: snapshot.matrix_preflight,
                    large_file_warnings: snapshot.large_file_warnings,
                },
            ));
        });
        self.data_preflight_task = Some(Arc::new(Mutex::new(receiver)));
    }

    pub(in crate::ui) fn poll_data_tasks(&mut self, context: &egui::Context) {
        if let Some(task) = self.data_load_task.clone() {
            let result = match task.lock() {
                Ok(receiver) => match receiver.try_recv() {
                    Ok(result) => Some(result),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err("iteration data loading stopped unexpectedly".into()))
                    }
                },
                Err(_) => Some(Err("iteration data loading task failed".into())),
            };
            match result {
                Some(result) => {
                    self.data_load_task = None;
                    self.data_loading = false;
                    match result {
                        Ok(source) => {
                            self.selected_data_rows = (1..=source.row_count()).collect();
                            self.data_rows.clear();
                            self.data_source = Some(source);
                            self.data_error = None;
                            self.refresh_preflight();
                        }
                        Err(error) => {
                            self.data_source = None;
                            self.selected_data_rows.clear();
                            self.data_error = Some(error);
                            self.refresh_preflight_sync();
                        }
                    }
                }
                None => context.request_repaint_after(std::time::Duration::from_millis(80)),
            }
        }

        if let Some(task) = self.data_preflight_task.clone() {
            let result = task.lock().ok().map(|receiver| match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some((
                    self.data_preflight_generation,
                    DataPreflightResult {
                        preflight: Err("iteration data preflight stopped unexpectedly".into()),
                        data_preflight: Vec::new(),
                        matrix_preflight: Vec::new(),
                        large_file_warnings: Vec::new(),
                    },
                )),
            });
            match result {
                Some(Some((generation, result))) => {
                    self.data_preflight_task = None;
                    if generation == self.data_preflight_generation {
                        self.preflight = result.preflight;
                        self.data_preflight = result.data_preflight;
                        self.matrix_preflight = result.matrix_preflight;
                        self.large_file_warnings = result.large_file_warnings;
                        self.data_preflight_pending = false;
                    }
                }
                Some(None) => context.request_repaint_after(std::time::Duration::from_millis(80)),
                None => {
                    self.data_preflight_task = None;
                    self.data_preflight_pending = false;
                    self.preflight = Err("iteration data preflight task failed".into());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selecting_a_data_file_checks_all_rows_and_clear_resets_selection() {
        let path = std::env::temp_dir().join(format!(
            "pocketfox-desktop-iterations-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, r#"[{"id":1},{"id":2}]"#).unwrap();
        let mut dialog = CollectionRunDialog {
            collection_id: "collection".into(),
            collection_name: "Collection".into(),
            scope_name: "Collection".into(),
            collection_path: path.parent().unwrap().to_path_buf(),
            workspace_root: path.parent().unwrap().to_path_buf(),
            requests: Vec::new(),
            failure_policy: CollectionRunFailurePolicy::FailFast,
            environments: Vec::new(),
            selected_environment_ids: std::collections::BTreeSet::new(),
            preflight: Ok(None),
            data_file_path: None,
            data_source: None,
            data_loading: false,
            data_load_task: None,
            data_preflight_task: None,
            data_preflight_generation: 0,
            data_preflight_pending: false,
            data_rows: Vec::new(),
            selected_data_rows: std::collections::BTreeSet::new(),
            data_preflight: Vec::new(),
            matrix_preflight: Vec::new(),
            large_file_warnings: Vec::new(),
            data_error: None,
        };

        dialog.choose_data_file(path.clone());
        assert!(dialog.data_loading);
        let context = egui::Context::default();
        let started = std::time::Instant::now();
        while dialog.data_loading || dialog.data_preflight_pending {
            dialog.poll_data_tasks(&context);
            assert!(
                started.elapsed().as_secs() < 5,
                "iteration data load timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(dialog.selected_data_rows, [1, 2].into_iter().collect());
        assert_eq!(dialog.data_row_count(), 2);
        dialog.selected_data_rows.remove(&2);
        assert_eq!(dialog.selected_data_rows, [1].into_iter().collect());
        dialog.clear_data_file();
        assert!(dialog.selected_data_rows.is_empty());
        assert!(dialog.data_rows.is_empty());
        assert!(!dialog.data_loading);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn invalid_data_file_loads_in_background_and_keeps_run_disabled() {
        let path = std::env::temp_dir().join(format!(
            "pocketfox-desktop-invalid-iterations-{}-{}.jsonl",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, "not-json\n").unwrap();
        let mut dialog = CollectionRunDialog {
            collection_id: "collection".into(),
            collection_name: "Collection".into(),
            scope_name: "Collection".into(),
            collection_path: path.parent().unwrap().to_path_buf(),
            workspace_root: path.parent().unwrap().to_path_buf(),
            requests: vec![CollectionRunRequestSelection {
                id: "request".into(),
                name: "Request".into(),
                method: "GET".into(),
                url: "https://example.test".into(),
                selected: true,
            }],
            failure_policy: CollectionRunFailurePolicy::FailFast,
            environments: Vec::new(),
            selected_environment_ids: Default::default(),
            preflight: Ok(None),
            data_file_path: None,
            data_source: None,
            data_loading: false,
            data_load_task: None,
            data_preflight_task: None,
            data_preflight_generation: 0,
            data_preflight_pending: false,
            data_rows: Vec::new(),
            selected_data_rows: Default::default(),
            data_preflight: Vec::new(),
            matrix_preflight: Vec::new(),
            large_file_warnings: Vec::new(),
            data_error: None,
        };

        dialog.choose_data_file(path.clone());
        assert!(dialog.data_loading);
        assert!(!dialog.can_start());
        let context = egui::Context::default();
        let started = std::time::Instant::now();
        while dialog.data_loading {
            dialog.poll_data_tasks(&context);
            assert!(
                started.elapsed().as_secs() < 5,
                "iteration data load timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert!(
            dialog
                .data_error
                .as_deref()
                .is_some_and(|error| error.contains("line 1"))
        );
        assert!(!dialog.can_start());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn valid_data_file_preflight_runs_in_background_before_enabling_run() {
        use pocketfox_core::{
            SavedRequest, SavedRequestBody, create_collection, save_collection_request,
        };

        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-data-preflight-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Async data preflight").unwrap();
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: "request".into(),
                name: "Request".into(),
                description: String::new(),
                tags: Vec::new(),
                method: "GET".into(),
                url: "https://example.test/{{id}}".into(),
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
            },
            None,
        )
        .unwrap();
        let data_path = root.join("rows.json");
        std::fs::write(&data_path, r#"[{"id":"item"}]"#).unwrap();
        let mut dialog = CollectionRunDialog {
            collection_id: collection.id,
            collection_name: "Async data preflight".into(),
            scope_name: "Collection".into(),
            collection_path: collection.path,
            workspace_root: root.clone(),
            requests: vec![CollectionRunRequestSelection {
                id: "request".into(),
                name: "Request".into(),
                method: "GET".into(),
                url: "https://example.test/{{id}}".into(),
                selected: true,
            }],
            failure_policy: CollectionRunFailurePolicy::FailFast,
            environments: Vec::new(),
            selected_environment_ids: Default::default(),
            preflight: Ok(None),
            data_file_path: None,
            data_source: None,
            data_loading: false,
            data_load_task: None,
            data_preflight_task: None,
            data_preflight_generation: 0,
            data_preflight_pending: false,
            data_rows: Vec::new(),
            selected_data_rows: Default::default(),
            data_preflight: Vec::new(),
            matrix_preflight: Vec::new(),
            large_file_warnings: Vec::new(),
            data_error: None,
        };

        dialog.choose_data_file(data_path);
        assert!(!dialog.can_start());
        let context = egui::Context::default();
        let started = std::time::Instant::now();
        while dialog.data_loading || dialog.data_preflight_pending {
            dialog.poll_data_tasks(&context);
            assert!(
                started.elapsed().as_secs() < 5,
                "iteration preflight timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert!(dialog.preflight.is_ok());
        assert!(dialog.data_preflight.is_empty());
        assert!(dialog.can_start());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_data_run_plan_disables_run() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-invalid-data-plan-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut dialog = CollectionRunDialog {
            collection_id: "collection".into(),
            collection_name: "Collection".into(),
            scope_name: "Collection".into(),
            collection_path: root.join("missing-collection"),
            workspace_root: root.clone(),
            requests: vec![CollectionRunRequestSelection {
                id: "missing-request".into(),
                name: "Missing request".into(),
                method: "GET".into(),
                url: "https://example.test".into(),
                selected: true,
            }],
            failure_policy: CollectionRunFailurePolicy::FailFast,
            environments: Vec::new(),
            selected_environment_ids: Default::default(),
            preflight: Ok(None),
            data_file_path: Some(root.join("rows.json")),
            data_source: None,
            data_loading: false,
            data_load_task: None,
            data_preflight_task: None,
            data_preflight_generation: 0,
            data_preflight_pending: false,
            data_rows: vec![IterationDataRow {
                index: 1,
                values: Default::default(),
            }],
            selected_data_rows: [1].into_iter().collect(),
            data_preflight: Vec::new(),
            matrix_preflight: Vec::new(),
            large_file_warnings: Vec::new(),
            data_error: None,
        };

        dialog.refresh_preflight();

        assert!(dialog.preflight.is_err());
        assert!(!dialog.can_start());
    }

    #[test]
    fn blocking_iteration_preflight_issue_disables_run() {
        use pocketfox_core::{
            SavedRequest, SavedRequestBody, create_collection, save_collection_request,
        };

        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-blocked-data-preflight-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Blocked data run").unwrap();
        let request = SavedRequest {
            id: "resource".into(),
            name: "Resource".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "{{missing_host}}/resource".into(),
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
        save_collection_request(&collection.path, &request, None).unwrap();
        let mut dialog = CollectionRunDialog {
            collection_id: collection.id,
            collection_name: "Blocked data run".into(),
            scope_name: "Collection".into(),
            collection_path: collection.path,
            workspace_root: root.clone(),
            requests: vec![CollectionRunRequestSelection {
                id: "resource".into(),
                name: "Resource".into(),
                method: "GET".into(),
                url: "{{missing_host}}/resource".into(),
                selected: true,
            }],
            failure_policy: CollectionRunFailurePolicy::FailFast,
            environments: Vec::new(),
            selected_environment_ids: Default::default(),
            preflight: Ok(None),
            data_file_path: Some(root.join("rows.json")),
            data_source: None,
            data_loading: false,
            data_load_task: None,
            data_preflight_task: None,
            data_preflight_generation: 0,
            data_preflight_pending: false,
            data_rows: vec![IterationDataRow {
                index: 1,
                values: Default::default(),
            }],
            selected_data_rows: [1].into_iter().collect(),
            data_preflight: Vec::new(),
            matrix_preflight: Vec::new(),
            large_file_warnings: Vec::new(),
            data_error: None,
        };

        dialog.refresh_preflight();

        assert_eq!(dialog.data_preflight.len(), 1);
        assert!(!dialog.data_preflight[0].issue.deferred);
        assert!(dialog.data_preflight[0].issue.partial_request.is_some());
        assert!(!dialog.can_start());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn matrix_plan_keeps_selected_environment_order_and_preflights_each_profile() {
        use pocketfox_core::{
            NameValue, SavedRequest, SavedRequestBody, create_collection,
            create_collection_environment, list_collection_environments,
            save_collection_environment, save_collection_request,
        };

        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-matrix-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Matrix UI").unwrap();
        let request = SavedRequest {
            id: "resource".into(),
            name: "Resource".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "{{host}}/resource".into(),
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
        save_collection_request(&collection.path, &request, None).unwrap();
        for (name, host) in [
            ("Staging", "https://staging.example.test"),
            ("Local", "https://localhost.test"),
        ] {
            let mut environment = create_collection_environment(&collection.path, name).unwrap();
            environment.profile.variables = vec![NameValue::new("host", host)];
            save_collection_environment(
                &collection.path,
                &environment.profile,
                &environment.snapshot,
            )
            .unwrap();
        }
        let environments = list_collection_environments(&collection.path).unwrap();
        let local = environments
            .iter()
            .find(|environment| environment.name == "Local")
            .unwrap();
        let staging = environments
            .iter()
            .find(|environment| environment.name == "Staging")
            .unwrap();
        let local_id = local.id.clone();
        let staging_id = staging.id.clone();
        let rows = vec![IterationDataRow {
            index: 1,
            values: [("id".to_owned(), "123".to_owned())].into(),
        }];
        let mut dialog = CollectionRunDialog {
            collection_id: collection.id,
            collection_name: "Matrix UI".into(),
            scope_name: "Collection".into(),
            collection_path: collection.path.clone(),
            workspace_root: root.clone(),
            requests: vec![CollectionRunRequestSelection {
                id: "resource".into(),
                name: "Resource".into(),
                method: "GET".into(),
                url: "{{host}}/resource".into(),
                selected: true,
            }],
            failure_policy: CollectionRunFailurePolicy::ContinueOnError,
            environments,
            selected_environment_ids: [staging_id, local_id].into(),
            preflight: Ok(None),
            data_file_path: Some(root.join("rows.json")),
            data_source: None,
            data_loading: false,
            data_load_task: None,
            data_preflight_task: None,
            data_preflight_generation: 0,
            data_preflight_pending: false,
            data_rows: rows,
            selected_data_rows: [1].into(),
            data_preflight: Vec::new(),
            matrix_preflight: Vec::new(),
            large_file_warnings: Vec::new(),
            data_error: None,
        };

        let plan = dialog.build_matrix_plan().unwrap();
        assert_eq!(
            plan.cells()
                .iter()
                .map(|cell| cell.environment_name.as_str())
                .collect::<Vec<_>>(),
            ["Local", "Staging"]
        );
        dialog.refresh_preflight();
        assert!(dialog.can_start());
        assert!(dialog.matrix_preflight.is_empty());
        let mut invalid = load_collection_environment(
            &collection.path,
            &dialog
                .environments
                .iter()
                .find(|environment| environment.name == "Staging")
                .unwrap()
                .id,
        )
        .unwrap();
        invalid.profile.variables.clear();
        save_collection_environment(&collection.path, &invalid.profile, &invalid.snapshot).unwrap();
        dialog.refresh_preflight();
        assert!(!dialog.can_start());
        assert!(
            dialog
                .matrix_preflight
                .iter()
                .any(|issue| { issue.environment_name == "Staging" && !issue.issue.deferred })
        );
        let mut restored =
            load_collection_environment(&collection.path, &invalid.profile.id).unwrap();
        restored.profile.variables = vec![NameValue::new("host", "https://staging.example.test")];
        save_collection_environment(&collection.path, &restored.profile, &restored.snapshot)
            .unwrap();
        dialog.data_file_path = None;
        dialog.data_rows.clear();
        dialog.selected_data_rows.clear();
        dialog.refresh_preflight();
        assert!(dialog.can_start());
        let plan = dialog.build_matrix_plan().unwrap();
        assert!(matches!(
            plan.cells()[0].plan,
            CollectionEnvironmentMatrixCellPlanKind::Single(_)
        ));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[derive(Clone)]
pub(in crate::ui) enum CollectionRunOutput {
    Single(CollectionRunResult),
    Data(CollectionDataRunResult),
    Matrix(CollectionEnvironmentMatrixResult),
}

#[derive(Clone)]
pub(in crate::ui) struct CollectionRunReport {
    pub(in crate::ui) collection_id: String,
    pub(in crate::ui) collection_name: String,
    pub(in crate::ui) result: CollectionRunOutput,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) enum CollectionRunReportFormat {
    #[default]
    Json,
    Jsonl,
    Junit,
    Html,
}

impl CollectionRunReportFormat {
    pub(in crate::ui) fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Jsonl => "JSONL",
            Self::Junit => "JUnit XML",
            Self::Html => "HTML",
        }
    }
}

pub(super) struct CollectionRunTask {
    receiver: mpsc::Receiver<Result<CollectionRunOutput, String>>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    collection_name: String,
    collection_id: String,
}

impl WorkbenchState {
    pub(in crate::ui) fn open_collection_run_dialog(&mut self, collection_id: &str) {
        self.open_collection_run_dialog_in_scope(collection_id, None);
    }

    pub(in crate::ui) fn open_folder_collection_run_dialog(
        &mut self,
        collection_id: &str,
        folder_id: &str,
    ) {
        self.open_collection_run_dialog_in_scope(collection_id, Some(folder_id));
    }

    fn open_collection_run_dialog_in_scope(
        &mut self,
        collection_id: &str,
        folder_id: Option<&str>,
    ) {
        if self.collection_run_running {
            self.workspace_error = Some("A collection run is already in progress".into());
            return;
        }
        let workspace = match &self.workspace {
            Ok(workspace) => workspace,
            Err(error) => {
                self.workspace_error = Some(error.clone());
                return;
            }
        };
        let Some(collection) = workspace
            .collections
            .iter()
            .find(|item| item.id == collection_id)
        else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        if let Some(error) = &collection.error {
            self.workspace_error = Some(error.clone());
            return;
        }
        let (scope_name, requests) = if let Some(folder_id) = folder_id {
            let (folder_name, request_ids) =
                match collection_folder_request_ids(&collection.items, folder_id) {
                    Ok(result) => result,
                    Err(error) => {
                        self.workspace_error = Some(error);
                        return;
                    }
                };
            let ids = request_ids
                .into_iter()
                .collect::<std::collections::HashSet<_>>();
            let requests = collection
                .requests
                .iter()
                .filter(|request| ids.contains(&request.id))
                .cloned()
                .collect::<Vec<_>>();
            (format!("Folder · {folder_name}"), requests)
        } else {
            ("Collection".to_owned(), collection.requests.clone())
        };
        let environments = match list_collection_environments(&collection.path) {
            Ok(environments) => environments,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        let selected_environment_ids = self.documents[self.active_document]
            .saved_collection_id
            .as_deref()
            .filter(|active_id| *active_id == collection_id)
            .and_then(|_| {
                self.documents[self.active_document]
                    .selected_environment
                    .as_ref()
            })
            .map(|environment| [environment.id.clone()].into_iter().collect())
            .unwrap_or_default();
        let requests = match requests
            .iter()
            .map(|summary| {
                load_collection_request(&collection.path, &summary.id).map(|saved| {
                    CollectionRunRequestSelection {
                        id: saved.id,
                        name: saved.name,
                        method: saved.method,
                        url: saved.url,
                        selected: true,
                    }
                })
            })
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(requests) => requests,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        let mut dialog = CollectionRunDialog {
            collection_id: collection.id.clone(),
            collection_name: collection.name.clone(),
            scope_name,
            collection_path: collection.path.clone(),
            workspace_root: workspace.root.clone(),
            requests,
            failure_policy: CollectionRunFailurePolicy::FailFast,
            environments,
            selected_environment_ids,
            preflight: Ok(None),
            data_file_path: None,
            data_source: None,
            data_loading: false,
            data_load_task: None,
            data_preflight_task: None,
            data_preflight_generation: 0,
            data_preflight_pending: false,
            data_rows: Vec::new(),
            selected_data_rows: std::collections::BTreeSet::new(),
            data_preflight: Vec::new(),
            matrix_preflight: Vec::new(),
            large_file_warnings: Vec::new(),
            data_error: None,
        };
        dialog.refresh_preflight();
        self.collection_run_dialog = Some(dialog);
        self.collection_run_report = None;
        self.workspace_error = None;
    }

    #[cfg(test)]
    pub(in crate::ui) fn move_collection_run_request(&mut self, index: usize, direction: isize) {
        let Some(dialog) = &mut self.collection_run_dialog else {
            return;
        };
        let Some(target) = (index as isize)
            .checked_add(direction)
            .and_then(|target| usize::try_from(target).ok())
            .filter(|target| *target < dialog.requests.len())
        else {
            return;
        };
        dialog.requests.swap(index, target);
    }

    pub(in crate::ui) fn start_collection_run(&mut self) {
        if self.collection_run_running {
            self.workspace_error = Some("A collection run is already in progress".into());
            return;
        }
        let Some(mut dialog) = self.collection_run_dialog.clone() else {
            return;
        };
        dialog.refresh_preflight();
        let blocking_preflight = !dialog.can_start();
        let preflight_error = dialog.preflight.as_ref().err().cloned();
        if blocking_preflight || preflight_error.is_some() {
            self.collection_run_dialog = Some(dialog);
            self.workspace_error = Some(
                preflight_error
                    .unwrap_or_else(|| "Resolve static preflight issues before running".into()),
            );
            return;
        }
        let plan = match if dialog.selected_environment_ids.len() > 1 {
            dialog
                .build_matrix_plan()
                .map(CollectionRunOutputPlan::Matrix)
        } else if dialog.data_file_path.is_some() {
            dialog.build_data_plan().map(CollectionRunOutputPlan::Data)
        } else {
            dialog.build_plan().map(CollectionRunOutputPlan::Single)
        } {
            Ok(plan) => plan,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        let application = Arc::clone(&self.documents[self.active_document].application);
        let workspace_root = dialog.workspace_root;
        let (result_sender, receiver) = mpsc::channel();
        let (cancel, cancel_receiver) = tokio::sync::oneshot::channel();
        let report_name = dialog.collection_name;
        let report_collection_id = dialog.collection_id;
        let worker_plan = plan.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("pocketfox-collection-run".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = result_sender
                            .send(Err(format!("failed to start collection runner: {error}")));
                        return;
                    }
                };
                let result = runtime.block_on(async {
                    match worker_plan {
                        CollectionRunOutputPlan::Single(plan) => CollectionRunOutput::Single(
                            run_collection_plan(&application, workspace_root, &plan, async {
                                let _ = cancel_receiver.await;
                            })
                            .await,
                        ),
                        CollectionRunOutputPlan::Data(plan) => CollectionRunOutput::Data(
                            run_collection_data_plan(&application, workspace_root, &plan, async {
                                let _ = cancel_receiver.await;
                            })
                            .await,
                        ),
                        CollectionRunOutputPlan::Matrix(plan) => CollectionRunOutput::Matrix(
                            run_collection_environment_matrix_plan(
                                &application,
                                workspace_root,
                                &plan,
                                async {
                                    let _ = cancel_receiver.await;
                                },
                            )
                            .await,
                        ),
                    }
                });
                let _ = result_sender.send(Ok(result));
            })
        {
            self.workspace_error = Some(format!("failed to start collection runner: {error}"));
            return;
        }
        self.collection_run_dialog = None;
        self.collection_run_running = true;
        self.collection_run_task = Some(CollectionRunTask {
            receiver,
            cancel: Some(cancel),
            collection_name: report_name,
            collection_id: report_collection_id,
        });
        self.collection_run_report = None;
        self.collection_run_report_policy = pocketfox_core::RunReportPolicy::default();
        self.workspace_error = None;
    }

    pub(in crate::ui) fn cancel_collection_run(&mut self) {
        if let Some(task) = &mut self.collection_run_task
            && let Some(cancel) = task.cancel.take()
        {
            let _ = cancel.send(());
        }
    }

    pub(in crate::ui) fn poll_collection_run(&mut self) {
        let Some(task) = self.collection_run_task.take() else {
            return;
        };
        match task.receiver.try_recv() {
            Ok(Ok(result)) => {
                self.collection_run_running = false;
                self.collection_run_report = Some(CollectionRunReport {
                    collection_id: task.collection_id,
                    collection_name: task.collection_name,
                    result,
                });
                self.collection_run_report_policy = pocketfox_core::RunReportPolicy::default();
            }
            Ok(Err(error)) => {
                self.collection_run_running = false;
                self.collection_run_report = None;
                self.workspace_error = Some(error);
            }
            Err(mpsc::TryRecvError::Empty) => self.collection_run_task = Some(task),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.collection_run_running = false;
                self.collection_run_report = None;
                self.workspace_error = Some("collection runner stopped unexpectedly".into());
            }
        }
    }

    pub(in crate::ui) fn close_collection_run_report(&mut self) {
        if !self.collection_run_running {
            self.collection_run_report = None;
            self.collection_run_report_policy = pocketfox_core::RunReportPolicy::default();
        }
    }
}

#[derive(Clone)]
enum CollectionRunOutputPlan {
    Single(CollectionRunPlan),
    Data(CollectionDataRunPlan),
    Matrix(CollectionEnvironmentMatrixPlan),
}

impl CollectionRunDialog {
    pub(in crate::ui) fn choose_data_file(&mut self, path: PathBuf) {
        self.data_preflight_generation = self.data_preflight_generation.wrapping_add(1);
        self.data_preflight_task = None;
        self.data_preflight_pending = false;
        self.data_file_path = Some(path.clone());
        self.data_source = None;
        self.data_rows.clear();
        self.selected_data_rows.clear();
        self.data_preflight.clear();
        self.matrix_preflight.clear();
        self.large_file_warnings.clear();
        self.data_error = None;
        self.preflight = Ok(None);
        self.data_loading = true;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(load_iteration_data_source(path));
        });
        self.data_load_task = Some(Arc::new(Mutex::new(receiver)));
    }

    pub(in crate::ui) fn clear_data_file(&mut self) {
        self.data_preflight_generation = self.data_preflight_generation.wrapping_add(1);
        self.data_load_task = None;
        self.data_preflight_task = None;
        self.data_loading = false;
        self.data_preflight_pending = false;
        self.data_file_path = None;
        self.data_source = None;
        self.data_rows.clear();
        self.selected_data_rows.clear();
        self.data_preflight.clear();
        self.data_error = None;
        self.refresh_preflight();
    }
}

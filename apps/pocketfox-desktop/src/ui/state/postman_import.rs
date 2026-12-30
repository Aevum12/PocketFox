use super::WorkbenchState;
use eframe::egui;
use pocketfox_core::{
    EnvironmentSummary, PostmanCollectionImportResult, PostmanCollectionPreview,
    PostmanEnvironmentImportResult, PostmanEnvironmentPreview,
};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
};

#[derive(Default)]
pub(in crate::ui) struct PostmanImportState {
    pub(in crate::ui) open: bool,
    pub(in crate::ui) path: Option<PathBuf>,
    pub(in crate::ui) preview: Option<PostmanCollectionPreview>,
    pub(in crate::ui) reviewed_source: Option<String>,
    pub(in crate::ui) completed: Option<PostmanCollectionImportResult>,
    pub(in crate::ui) pending: Option<Receiver<Result<PostmanImportTaskOutput, String>>>,
    pub(in crate::ui) error: Option<String>,
    pub(in crate::ui) environment: PostmanEnvironmentImportState,
}

#[derive(Default)]
pub(in crate::ui) struct PostmanEnvironmentImportState {
    pub(in crate::ui) open: bool,
    pub(in crate::ui) path: Option<PathBuf>,
    pub(in crate::ui) preview: Option<PostmanEnvironmentPreview>,
    pub(in crate::ui) reviewed_source: Option<String>,
    pub(in crate::ui) completed: Option<PostmanEnvironmentImportResult>,
    pub(in crate::ui) pending: Option<Receiver<Result<PostmanEnvironmentImportTaskOutput, String>>>,
    pub(in crate::ui) error: Option<String>,
}

pub(in crate::ui) enum PostmanImportTaskOutput {
    Preview {
        preview: PostmanCollectionPreview,
        source: String,
    },
    Imported(PostmanCollectionImportResult),
}

pub(in crate::ui) enum PostmanEnvironmentImportTaskOutput {
    Preview {
        preview: PostmanEnvironmentPreview,
        source: String,
    },
    Imported {
        result: PostmanEnvironmentImportResult,
        environments: Vec<EnvironmentSummary>,
        collection_id: String,
    },
}

impl WorkbenchState {
    pub(in crate::ui) fn open_postman_environment_import(&mut self) {
        if self.active_collection_path().is_none() {
            self.workspace_error = Some("Open a saved collection request first".into());
            return;
        }
        self.postman_import.environment.open = true;
        self.postman_import.environment.error = None;
        self.postman_import.environment.completed = None;
    }

    pub(in crate::ui) fn pick_postman_environment_file(&mut self, context: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Postman Environment JSON", &["json"])
            .pick_file()
        else {
            return;
        };
        self.preview_postman_environment_file(context, path);
    }

    pub(in crate::ui) fn preview_postman_environment_file(
        &mut self,
        context: &egui::Context,
        path: PathBuf,
    ) {
        self.postman_import.environment.path = Some(path.clone());
        self.postman_import.environment.preview = None;
        self.postman_import.environment.reviewed_source = None;
        self.postman_import.environment.error = None;
        self.start_postman_environment_task(context, move || {
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let preview = pocketfox_core::preview_postman_environment(&source)?;
            Ok(PostmanEnvironmentImportTaskOutput::Preview { preview, source })
        });
    }

    pub(in crate::ui) fn confirm_postman_environment_import(&mut self, context: &egui::Context) {
        let (Some(path), Some(reviewed_source)) = (
            self.postman_import.environment.path.clone(),
            self.postman_import.environment.reviewed_source.clone(),
        ) else {
            return;
        };
        let collection_id = self.documents[self.active_document]
            .saved_collection_id
            .clone();
        let Some(collection_id) = collection_id else {
            self.postman_import.environment.error =
                Some("Open a saved collection request first".into());
            return;
        };
        let Some(collection_path) = self.active_collection_path() else {
            self.postman_import.environment.error = Some("Collection is unavailable".into());
            return;
        };
        self.start_postman_environment_task(context, move || {
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if source != reviewed_source {
                return Err(
                    "The selected file changed after preview. Review it again before importing."
                        .into(),
                );
            }
            let result = pocketfox_core::import_postman_environment(&collection_path, &source)?;
            let environments = pocketfox_core::list_collection_environments(&collection_path)?;
            Ok(PostmanEnvironmentImportTaskOutput::Imported {
                result,
                environments,
                collection_id,
            })
        });
    }

    pub(in crate::ui) fn poll_postman_environment_import_task(&mut self, context: &egui::Context) {
        let result = match self.postman_import.environment.pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => Some(Err(
                    "Postman environment import stopped before returning a result".into(),
                )),
            },
            None => None,
        };
        if let Some(result) = result {
            self.postman_import.environment.pending = None;
            match result {
                Ok(PostmanEnvironmentImportTaskOutput::Preview { preview, source }) => {
                    self.postman_import.environment.preview = Some(preview);
                    self.postman_import.environment.reviewed_source = Some(source);
                    self.postman_import.environment.error = None;
                }
                Ok(PostmanEnvironmentImportTaskOutput::Imported {
                    result,
                    environments,
                    collection_id,
                }) => {
                    for document in self.documents.iter_mut().filter(|document| {
                        document.saved_collection_id.as_deref() == Some(collection_id.as_str())
                    }) {
                        document.environments = environments.clone();
                    }
                    self.postman_import.environment.completed = Some(result);
                    self.postman_import.environment.error = None;
                    self.workspace_error = None;
                }
                Err(error) => self.postman_import.environment.error = Some(error),
            }
        }
    }

    fn start_postman_environment_task(
        &mut self,
        context: &egui::Context,
        task: impl FnOnce() -> Result<PostmanEnvironmentImportTaskOutput, String> + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        self.postman_import.environment.pending = Some(receiver);
        std::thread::spawn(move || {
            let _ = sender.send(task());
        });
        context.request_repaint_after(std::time::Duration::from_millis(40));
    }

    pub(in crate::ui) fn open_postman_import(&mut self) {
        self.postman_import.open = true;
        self.postman_import.error = None;
        self.postman_import.completed = None;
    }

    pub(in crate::ui) fn pick_postman_file(&mut self, context: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Postman Collection JSON", &["json"])
            .pick_file()
        else {
            return;
        };
        self.preview_postman_file(context, path);
    }

    pub(in crate::ui) fn preview_postman_file(&mut self, context: &egui::Context, path: PathBuf) {
        self.postman_import.path = Some(path.clone());
        self.postman_import.preview = None;
        self.postman_import.reviewed_source = None;
        self.postman_import.error = None;
        self.start_postman_task(context, move || {
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let preview = pocketfox_core::preview_postman_collection(&source)?;
            Ok(PostmanImportTaskOutput::Preview { preview, source })
        });
    }

    pub(in crate::ui) fn confirm_postman_import(&mut self, context: &egui::Context) {
        let (Some(path), Some(reviewed_source)) = (
            self.postman_import.path.clone(),
            self.postman_import.reviewed_source.clone(),
        ) else {
            return;
        };
        let Some(root) = self
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone())
        else {
            self.postman_import.error = Some("Workspace is unavailable".into());
            return;
        };
        self.postman_import.error = None;
        self.start_postman_task(context, move || {
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if source != reviewed_source {
                return Err(
                    "The selected file changed after preview. Review it again before importing."
                        .into(),
                );
            }
            pocketfox_core::import_postman_collection(root, &source, true)
                .map(PostmanImportTaskOutput::Imported)
        });
    }

    pub(in crate::ui) fn poll_postman_import_task(&mut self, context: &egui::Context) {
        let result = match self.postman_import.pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => Some(Err(
                    "Postman import stopped before returning a result".into(),
                )),
            },
            None => None,
        };
        if let Some(result) = result {
            self.postman_import.pending = None;
            match result {
                Ok(PostmanImportTaskOutput::Preview { preview, source }) => {
                    self.postman_import.preview = Some(preview);
                    self.postman_import.reviewed_source = Some(source);
                    self.postman_import.error = None;
                }
                Ok(PostmanImportTaskOutput::Imported(result)) => {
                    self.refresh_workspace();
                    self.postman_import.completed = Some(result);
                    self.postman_import.error = None;
                }
                Err(error) => self.postman_import.error = Some(error),
            }
        }
    }

    fn start_postman_task(
        &mut self,
        context: &egui::Context,
        task: impl FnOnce() -> Result<PostmanImportTaskOutput, String> + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        self.postman_import.pending = Some(receiver);
        std::thread::spawn(move || {
            let _ = sender.send(task());
        });
        context.request_repaint_after(std::time::Duration::from_millis(40));
    }
}

#[cfg(test)]
mod tests {
    use super::WorkbenchState;
    use pocketfox_core::{Application, create_collection, open_or_create_workspace};
    use std::{fs, path::PathBuf, time::SystemTime};

    #[test]
    fn desktop_postman_flow_previews_before_import_and_refreshes_workspace() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-postman-import-{}-{suffix}",
            std::process::id()
        ));
        create_collection(&root, "Existing").unwrap();
        let workspace = open_or_create_workspace(&root).unwrap();
        let source_path = root.join("source.json");
        fs::write(
            &source_path,
            r#"{"info":{"name":"Imported","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":[{"name":"Health","request":{"method":"POST","url":"https://api.example.test/health","body":{"mode":"raw","raw":"mongodb://admin:long-password@db.example.test/app"}},"event":[{"listen":"test","script":{"exec":["pm[apiRoot].setNextRequest('next');"]}}]}]}"#,
        )
        .unwrap();
        let mut state = WorkbenchState::with_workspace(Application::new().unwrap(), Ok(workspace));
        let context = eframe::egui::Context::default();
        state.open_postman_import();
        state.preview_postman_file(&context, PathBuf::from(&source_path));
        wait_for_task(&mut state, &context);
        let preview = state.postman_import.preview.as_ref().unwrap();
        assert_eq!(preview.name, "Imported");
        assert_eq!(preview.request_count, 1);
        assert_eq!(preview.script_compatibility_profile_version, 1);
        assert!(preview.unsupported.iter().any(|issue| {
            issue.message.contains("manual compatibility review")
                && issue.path.ends_with(".script.exec[line 1]")
        }));
        let secret_issue = preview
            .unsupported
            .iter()
            .find(|issue| issue.message.contains("database-connection-password"))
            .unwrap();
        assert!(
            secret_issue
                .path
                .ends_with("saved JSON pointer /request/body/text]")
        );
        assert!(!secret_issue.message.contains("long-password"));
        assert_eq!(state.workspace.as_ref().unwrap().collections.len(), 1);

        let reviewed_source = fs::read_to_string(&source_path).unwrap();
        fs::write(&source_path, reviewed_source.replace("Health", "Changed")).unwrap();
        state.confirm_postman_import(&context);
        wait_for_task(&mut state, &context);
        assert!(
            state
                .postman_import
                .error
                .as_deref()
                .is_some_and(|error| error.contains("changed after preview"))
        );
        assert_eq!(state.workspace.as_ref().unwrap().collections.len(), 1);

        fs::write(&source_path, reviewed_source).unwrap();
        state.preview_postman_file(&context, PathBuf::from(&source_path));
        wait_for_task(&mut state, &context);
        state.confirm_postman_import(&context);
        wait_for_task(&mut state, &context);
        assert_eq!(state.workspace.as_ref().unwrap().collections.len(), 2);
        assert_eq!(
            state
                .postman_import
                .completed
                .as_ref()
                .unwrap()
                .imported_requests,
            1
        );
        let imported_request = pocketfox_core::load_collection_request(
            &state
                .postman_import
                .completed
                .as_ref()
                .unwrap()
                .collection
                .path,
            &state
                .postman_import
                .completed
                .as_ref()
                .unwrap()
                .collection
                .requests[0]
                .id,
        )
        .unwrap();
        assert!(
            matches!(imported_request.body, pocketfox_core::SavedRequestBody::Raw { ref text, .. } if text.contains("long-password"))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn desktop_environment_import_adds_a_collection_owned_profile_after_preview() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-postman-environment-{}-{suffix}",
            std::process::id()
        ));
        let collection = create_collection(&root, "Existing").unwrap();
        let workspace = open_or_create_workspace(&root).unwrap();
        let source_path = root.join("staging.json");
        let source = r#"{"name":"Staging","values":[{"key":"baseUrl","value":"https://staging.example.test"}],"_postman_variable_scope":"environment"}"#;
        fs::write(&source_path, source).unwrap();
        let mut state = WorkbenchState::with_workspace(Application::new().unwrap(), Ok(workspace));
        state.active_document_mut().saved_collection_id = Some(collection.id.clone());
        let context = eframe::egui::Context::default();
        state.open_postman_environment_import();
        state.preview_postman_environment_file(&context, PathBuf::from(&source_path));
        wait_for_environment_task(&mut state, &context);
        assert_eq!(
            state
                .postman_import
                .environment
                .preview
                .as_ref()
                .unwrap()
                .imported_variable_count,
            1
        );
        assert!(state.active_document_mut().environments.is_empty());

        fs::write(&source_path, source.replace("Staging", "Changed")).unwrap();
        state.confirm_postman_environment_import(&context);
        wait_for_environment_task(&mut state, &context);
        assert!(
            state
                .postman_import
                .environment
                .error
                .as_deref()
                .is_some_and(|error| error.contains("changed after preview"))
        );
        assert!(
            pocketfox_core::list_collection_environments(&collection.path)
                .unwrap()
                .is_empty()
        );

        fs::write(&source_path, source).unwrap();
        state.preview_postman_environment_file(&context, PathBuf::from(&source_path));
        wait_for_environment_task(&mut state, &context);
        state.confirm_postman_environment_import(&context);
        wait_for_environment_task(&mut state, &context);
        let imported = state.postman_import.environment.completed.as_ref().unwrap();
        assert_eq!(imported.environment.name, "Staging");
        let document = state.active_document_mut();
        assert_eq!(document.environments.len(), 1);
        assert!(document.selected_environment.is_none());
        assert!(state.editing_environment.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    fn wait_for_task(state: &mut WorkbenchState, context: &eframe::egui::Context) {
        for _ in 0..200 {
            state.poll_postman_import_task(context);
            if state.postman_import.pending.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("Postman import worker did not complete");
    }

    fn wait_for_environment_task(state: &mut WorkbenchState, context: &eframe::egui::Context) {
        for _ in 0..200 {
            state.poll_postman_environment_import_task(context);
            if state.postman_import.environment.pending.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("Postman environment import worker did not complete");
    }
}

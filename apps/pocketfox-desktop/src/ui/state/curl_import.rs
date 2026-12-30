use super::WorkbenchState;
use eframe::egui;
use pocketfox_core::{CurlImportPreview, CurlImportResult};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(in crate::ui) struct CurlImportState {
    pub(in crate::ui) open: bool,
    pub(in crate::ui) source: String,
    pub(in crate::ui) target_collection_id: Option<String>,
    pub(in crate::ui) preview: Option<CurlImportPreview>,
    pub(in crate::ui) reviewed_source: Option<String>,
    pub(in crate::ui) completed: Option<CurlImportResult>,
    pub(in crate::ui) pending: Option<Receiver<Result<CurlImportTaskOutput, String>>>,
    pub(in crate::ui) error: Option<String>,
}

pub(in crate::ui) enum CurlImportTaskOutput {
    Preview {
        preview: CurlImportPreview,
        source: String,
    },
    Imported {
        result: Box<CurlImportResult>,
        collection_id: String,
    },
}

impl WorkbenchState {
    pub(in crate::ui) fn open_curl_import(&mut self) {
        self.curl_import.open = true;
        self.curl_import.error = None;
        self.curl_import.completed = None;
        self.curl_import.target_collection_id = self.documents[self.active_document]
            .saved_collection_id
            .clone();
    }

    pub(in crate::ui) fn load_curl_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("cURL command", &["curl", "sh", "txt"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(source) => {
                self.curl_import.source = source;
                self.curl_import.preview = None;
                self.curl_import.reviewed_source = None;
                self.curl_import.error = None;
            }
            Err(error) => self.curl_import.error = Some(format!("{}: {error}", path.display())),
        }
    }

    pub(in crate::ui) fn preview_curl_source(&mut self, context: &egui::Context) {
        let source = self.curl_import.source.clone();
        self.curl_import.preview = None;
        self.curl_import.reviewed_source = None;
        self.curl_import.error = None;
        self.start_curl_task(context, move || {
            let preview = pocketfox_core::preview_curl_import(&source)?;
            Ok(CurlImportTaskOutput::Preview { preview, source })
        });
    }

    pub(in crate::ui) fn confirm_curl_import(&mut self, context: &egui::Context) {
        let Some(reviewed_source) = self.curl_import.reviewed_source.clone() else {
            return;
        };
        if self.curl_import.source != reviewed_source {
            self.curl_import.error =
                Some("The command changed after preview. Review it again before importing.".into());
            return;
        }
        let Some((collection_id, collection_path)) = self
            .curl_import
            .target_collection_id
            .as_deref()
            .and_then(|id| {
                self.workspace
                    .as_ref()
                    .ok()?
                    .collections
                    .iter()
                    .find(|collection| collection.id == id)
                    .map(|collection| (collection.id.clone(), collection.path.clone()))
            })
        else {
            self.curl_import.error = Some("Select an available target collection first".into());
            return;
        };
        let Some(workspace_root) = self
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone())
        else {
            self.curl_import.error = Some("Workspace is unavailable".into());
            return;
        };
        let source = reviewed_source;
        self.curl_import.error = None;
        self.start_curl_task(context, move || {
            let result =
                pocketfox_core::import_curl_command(workspace_root, collection_path, &source)?;
            Ok(CurlImportTaskOutput::Imported {
                result: Box::new(result),
                collection_id,
            })
        });
    }

    pub(in crate::ui) fn poll_curl_import_task(&mut self, context: &egui::Context) {
        let received = match self.curl_import.pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => {
                    Some(Err("cURL import stopped before returning a result".into()))
                }
            },
            None => None,
        };
        if let Some(received) = received {
            self.curl_import.pending = None;
            match received {
                Ok(CurlImportTaskOutput::Preview { preview, source }) => {
                    self.curl_import.preview = Some(preview);
                    self.curl_import.reviewed_source = Some(source);
                    self.curl_import.error = None;
                }
                Ok(CurlImportTaskOutput::Imported {
                    result,
                    collection_id,
                }) => {
                    self.refresh_workspace();
                    self.open_saved_request(&collection_id, &result.request.id);
                    self.curl_import.completed = Some(*result);
                    self.curl_import.error = None;
                }
                Err(error) => self.curl_import.error = Some(error),
            }
        }
    }

    fn start_curl_task(
        &mut self,
        context: &egui::Context,
        task: impl FnOnce() -> Result<CurlImportTaskOutput, String> + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        self.curl_import.pending = Some(receiver);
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

    #[test]
    fn desktop_curl_flow_previews_then_opens_the_imported_request() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-desktop-curl-import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Imported").unwrap();
        let workspace = open_or_create_workspace(&root).unwrap();
        let mut state = WorkbenchState::with_workspace(Application::new().unwrap(), Ok(workspace));
        state.open_curl_import();
        assert!(state.curl_import.target_collection_id.is_none());
        state.curl_import.target_collection_id = Some(collection.id.clone());
        state.curl_import.source = "curl https://api.example.test/health".into();
        let context = eframe::egui::Context::default();
        state.preview_curl_source(&context);
        wait_for_task(&mut state, &context);
        assert_eq!(state.curl_import.preview.as_ref().unwrap().method, "GET");
        state.confirm_curl_import(&context);
        wait_for_task(&mut state, &context);
        let imported = state.curl_import.completed.as_ref().unwrap();
        let imported_id = imported.request.id.clone();
        assert_eq!(imported.request.url, "https://api.example.test/health");
        assert_eq!(
            state.active_document_mut().saved_request_id.as_deref(),
            Some(imported_id.as_str())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    fn wait_for_task(state: &mut WorkbenchState, context: &eframe::egui::Context) {
        for _ in 0..200 {
            state.poll_curl_import_task(context);
            if state.curl_import.pending.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("cURL import worker did not complete");
    }
}

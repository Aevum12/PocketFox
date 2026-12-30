use super::WorkbenchState;
use eframe::egui;
use pocketfox_core::{
    WorkspaceAsset, add_workspace_asset, list_workspace_assets, move_workspace_asset,
    restore_missing_workspace_asset,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(in crate::ui) struct WorkspaceAssetsState {
    pub(in crate::ui) open: bool,
    pub(in crate::ui) collection_id: Option<String>,
    pub(in crate::ui) status: Option<String>,
    pub(in crate::ui) selected_collection_id: Option<String>,
    pub(in crate::ui) selected_path: Option<String>,
    pub(in crate::ui) assets: Option<Vec<WorkspaceAsset>>,
    pub(in crate::ui) error: Option<String>,
    pub(in crate::ui) pending: Option<Receiver<Result<Vec<WorkspaceAsset>, String>>>,
    pub(in crate::ui) restore_pending: Option<Receiver<Result<(), String>>>,
    pub(in crate::ui) restore_message: Option<Result<String, String>>,
    pub(in crate::ui) add_source_file: Option<std::path::PathBuf>,
    pub(in crate::ui) add_asset_path: String,
    pub(in crate::ui) add_pending: Option<Receiver<Result<(), String>>>,
    pub(in crate::ui) move_destination: String,
    pub(in crate::ui) move_pending: Option<Receiver<Result<Vec<String>, String>>>,
}

impl WorkbenchState {
    pub(in crate::ui) fn open_workspace_assets(&mut self) {
        self.workspace_assets.open = true;
        self.refresh_workspace_assets();
    }

    pub(in crate::ui) fn refresh_workspace_assets(&mut self) {
        let root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(error) => {
                self.workspace_assets.error = Some(error.clone());
                return;
            }
        };
        self.workspace_assets.error = None;
        self.workspace_assets.assets = None;
        let (sender, receiver) = mpsc::channel();
        self.workspace_assets.pending = Some(receiver);
        std::thread::spawn(move || {
            let _ = sender.send(list_workspace_assets(root));
        });
    }

    pub(in crate::ui) fn restore_missing_asset(
        &mut self,
        collection_id: String,
        asset_path: String,
        source_file: std::path::PathBuf,
        confirm_large_file: bool,
    ) {
        let root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(error) => {
                self.workspace_assets.restore_message = Some(Err(error.clone()));
                return;
            }
        };
        let (sender, receiver) = mpsc::channel();
        self.workspace_assets.restore_pending = Some(receiver);
        self.workspace_assets.restore_message = None;
        std::thread::spawn(move || {
            let result = restore_missing_workspace_asset(
                root,
                &collection_id,
                &asset_path,
                source_file,
                confirm_large_file,
            );
            let _ = sender.send(result);
        });
    }

    pub(in crate::ui) fn start_add_asset(&mut self, source_file: std::path::PathBuf) {
        self.workspace_assets.add_asset_path = format!(
            "request-files/{}",
            source_file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("asset.bin")
        );
        self.workspace_assets.add_source_file = Some(source_file);
    }

    pub(in crate::ui) fn add_asset(&mut self, confirm_large_file: bool) {
        let (collection_id, source_file, asset_path) = match (
            self.workspace_assets.collection_id.clone(),
            self.workspace_assets.add_source_file.clone(),
        ) {
            (Some(collection_id), Some(source_file)) => (
                collection_id,
                source_file,
                self.workspace_assets.add_asset_path.clone(),
            ),
            _ => {
                self.workspace_assets.restore_message =
                    Some(Err("Choose a collection and a local file first".into()));
                return;
            }
        };
        let root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(error) => {
                self.workspace_assets.restore_message = Some(Err(error.clone()));
                return;
            }
        };
        let (sender, receiver) = mpsc::channel();
        self.workspace_assets.add_pending = Some(receiver);
        self.workspace_assets.restore_message = None;
        std::thread::spawn(move || {
            let result = add_workspace_asset(
                root,
                &collection_id,
                &asset_path,
                source_file,
                confirm_large_file,
            );
            let _ = sender.send(result);
        });
    }

    pub(in crate::ui) fn move_asset(&mut self, collection_id: String, source_path: String) {
        let destination = self.workspace_assets.move_destination.trim().to_owned();
        if destination.is_empty() {
            self.workspace_assets.restore_message =
                Some(Err("Enter a collection-relative destination path".into()));
            return;
        }
        let root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(error) => {
                self.workspace_assets.restore_message = Some(Err(error.clone()));
                return;
            }
        };
        let (sender, receiver) = mpsc::channel();
        self.workspace_assets.move_pending = Some(receiver);
        std::thread::spawn(move || {
            let _ = sender.send(move_workspace_asset(
                root,
                &collection_id,
                &source_path,
                &destination,
            ));
        });
    }

    pub(in crate::ui) fn poll_workspace_assets(&mut self, context: &egui::Context) {
        let result = match self.workspace_assets.pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => Some(Err(
                    "Asset inventory stopped before returning results".into(),
                )),
            },
            None => None,
        };
        if let Some(result) = result {
            self.workspace_assets.pending = None;
            match result {
                Ok(assets) => self.workspace_assets.assets = Some(assets),
                Err(error) => self.workspace_assets.error = Some(error),
            }
        }
        let restore_result = match self.workspace_assets.restore_pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Asset restore stopped before returning a result".into()))
                }
            },
            None => None,
        };
        if let Some(result) = restore_result {
            self.workspace_assets.restore_pending = None;
            match result {
                Ok(()) => {
                    self.workspace_assets.restore_message =
                        Some(Ok("Asset restored in the collection.".into()));
                    self.refresh_workspace_assets();
                }
                Err(error) => self.workspace_assets.restore_message = Some(Err(error)),
            }
        }
        let add_result = match self.workspace_assets.add_pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Asset copy stopped before returning a result".into()))
                }
            },
            None => None,
        };
        if let Some(result) = add_result {
            self.workspace_assets.add_pending = None;
            match result {
                Ok(()) => {
                    self.workspace_assets.restore_message =
                        Some(Ok("File copied into the collection.".into()));
                    self.workspace_assets.add_source_file = None;
                    self.refresh_workspace_assets();
                }
                Err(error) => {
                    self.workspace_assets.restore_message = Some(Err(error));
                }
            }
        }
        let move_result = match self.workspace_assets.move_pending.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(std::time::Duration::from_millis(40));
                    None
                }
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Asset move stopped before returning a result".into()))
                }
            },
            None => None,
        };
        if let Some(result) = move_result {
            self.workspace_assets.move_pending = None;
            match result {
                Ok(requests) => {
                    self.workspace_assets.restore_message = Some(Ok(format!(
                        "Asset moved; updated {} reference owner(s).",
                        requests.len()
                    )));
                    self.workspace_assets.selected_path =
                        Some(self.workspace_assets.move_destination.clone());
                    self.workspace_assets.move_destination.clear();
                    self.refresh_workspace_assets();
                }
                Err(error) => self.workspace_assets.restore_message = Some(Err(error)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pocketfox_core::{
        Application, AuthorizationDraft, RequestFileReference, SavedRequest, SavedRequestBody,
        create_collection, open_or_create_workspace, open_workspace, save_collection_request,
    };

    #[test]
    fn opening_asset_inventory_starts_loading() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let root = std::env::temp_dir().join(format!(
            "pocketfox-assets-ui-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        state.workspace = open_or_create_workspace(&root);
        state.open_workspace_assets();
        assert!(state.workspace_assets.open);
        assert!(state.workspace_assets.pending.is_some());
        assert!(state.workspace_assets.error.is_none());
        let context = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while state.workspace_assets.pending.is_some() && std::time::Instant::now() < deadline {
            state.poll_workspace_assets(&context);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(state.workspace_assets.assets.is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn add_asset_state_copies_selected_file_into_the_chosen_collection() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let root = std::env::temp_dir().join(format!(
            "pocketfox-add-asset-ui-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Assets").unwrap();
        state.workspace = Ok(open_workspace(&root).unwrap());
        state.workspace_assets.collection_id = Some(collection.id.clone());
        let source = root.join("runtime-source.bin");
        std::fs::write(&source, b"desktop explicit copy").unwrap();
        state.start_add_asset(source.clone());
        state.add_asset(false);

        let context = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while state.workspace_assets.add_pending.is_some() && std::time::Instant::now() < deadline {
            state.poll_workspace_assets(&context);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert!(state.workspace_assets.add_pending.is_none());
        assert_eq!(
            std::fs::read(collection.path.join("request-files/runtime-source.bin")).unwrap(),
            b"desktop explicit copy"
        );
        assert!(source.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn move_asset_state_updates_references_and_refreshes_inventory() {
        let mut state = WorkbenchState::new(Application::new().unwrap());
        let root = std::env::temp_dir().join(format!(
            "pocketfox-move-asset-ui-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Assets").unwrap();
        let source = "request-files/upload/payload.bin";
        let destination = "request-files/archive/payload.bin";
        let source_file = collection.path.join(source);
        std::fs::create_dir_all(source_file.parent().unwrap()).unwrap();
        std::fs::write(&source_file, b"desktop move").unwrap();
        save_collection_request(
            &collection.path,
            &SavedRequest {
                id: "upload".into(),
                name: "Upload".into(),
                description: String::new(),
                tags: Vec::new(),
                method: "POST".into(),
                url: "https://example.test".into(),
                path_params: Vec::new(),
                query_params: Vec::new(),
                headers: Vec::new(),
                authorization: AuthorizationDraft::None,
                body: SavedRequestBody::BinaryFile {
                    reference: RequestFileReference::CollectionAsset {
                        path: source.into(),
                    },
                    content_type: "application/octet-stream".into(),
                },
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
        state.workspace = Ok(open_workspace(&root).unwrap());
        state.workspace_assets.selected_collection_id = Some(collection.id.clone());
        state.workspace_assets.selected_path = Some(source.into());
        state.workspace_assets.move_destination = destination.into();
        state.move_asset(collection.id, source.into());

        let context = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while state.workspace_assets.move_pending.is_some() && std::time::Instant::now() < deadline
        {
            state.poll_workspace_assets(&context);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert!(std::fs::read(collection.path.join(destination)).is_ok());
        assert!(matches!(
            state.workspace_assets.restore_message,
            Some(Ok(_))
        ));
        assert_eq!(
            state.workspace_assets.selected_path.as_deref(),
            Some(destination)
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

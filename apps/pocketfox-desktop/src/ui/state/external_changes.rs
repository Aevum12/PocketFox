use super::{ExternalRequestChange, ExternalRequestComparison, WorkbenchState};
use pocketfox_core::{collection_request_source_path, load_collection_request};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileStamp {
    path: PathBuf,
    metadata: Option<(u64, std::time::SystemTime)>,
}

impl FileStamp {
    fn read(path: &Path) -> Self {
        let metadata = std::fs::metadata(path)
            .ok()
            .and_then(|metadata| Some((metadata.len(), metadata.modified().ok()?)));
        Self {
            path: path.to_owned(),
            metadata,
        }
    }
}

impl WorkbenchState {
    pub(in crate::ui) fn open_active_external_comparison(&mut self) {
        let index = self.active_document;
        let document = &self.documents[index];
        let (Some(base), Some(request_id), Some(snapshot)) = (
            document.saved_baseline.clone(),
            document.saved_request_id.clone(),
            document.saved_snapshot.clone(),
        ) else {
            return;
        };
        if !matches!(
            document.external_change.as_ref(),
            Some(ExternalRequestChange::Modified | ExternalRequestChange::Moved)
        ) {
            return;
        }
        let collection_path = self
            .workspace
            .as_ref()
            .ok()
            .and_then(|workspace| {
                document
                    .saved_collection_id
                    .as_ref()
                    .and_then(|id| workspace.collections.iter().find(|item| &item.id == id))
                    .map(|collection| collection.path.clone())
            })
            .or_else(|| document.collection_path.clone());
        let Some(collection_path) = collection_path else {
            return;
        };
        let local = document.to_saved_request(request_id.clone(), document.title.clone(), snapshot);
        let disk = load_collection_request(&collection_path, &request_id);
        self.documents[index].external_comparison = Some(ExternalRequestComparison {
            base,
            local,
            disk,
            reveal_sensitive: false,
        });
    }

    pub(in crate::ui) fn poll_external_request_changes(&mut self, context: &eframe::egui::Context) {
        const POLL_INTERVAL: Duration = Duration::from_millis(900);
        context.request_repaint_after(POLL_INTERVAL);
        if self.external_change_checked_at.elapsed() < POLL_INTERVAL {
            return;
        }
        self.external_change_checked_at = std::time::Instant::now();
        self.poll_external_workspace_manifest();
        let collection_paths = self.workspace.as_ref().ok().map(|workspace| {
            workspace
                .collections
                .iter()
                .map(|collection| (collection.id.clone(), collection.path.clone()))
                .collect::<std::collections::HashMap<_, _>>()
        });
        self.external_request_stamps
            .retain(|id, _| self.documents.iter().any(|document| document.id == *id));
        for document in &mut self.documents {
            let Some((
                request_id,
                snapshot,
                previous_path,
                previous_collection_path,
                collection_id,
            )) = document
                .saved_request_id
                .as_deref()
                .zip(document.saved_snapshot.as_deref())
                .map(|(id, snapshot)| {
                    (
                        id.to_owned(),
                        snapshot.to_owned(),
                        document.saved_source_path.clone(),
                        document.collection_path.clone(),
                        document.saved_collection_id.clone(),
                    )
                })
            else {
                continue;
            };
            let latest_collection_path = collection_id
                .as_ref()
                .and_then(|id| collection_paths.as_ref()?.get(id).cloned());
            if collection_paths.is_some()
                && collection_id.is_some()
                && latest_collection_path.is_none()
            {
                document.external_change = Some(ExternalRequestChange::Unavailable(
                    "collection is no longer indexed in this workspace".into(),
                ));
                continue;
            }
            let collection_path = latest_collection_path.or(previous_collection_path.clone());
            let Some(collection_path) = collection_path else {
                continue;
            };
            if previous_collection_path.as_ref() != Some(&collection_path) {
                document.external_change = Some(ExternalRequestChange::Moved);
                continue;
            }
            let mut stamps = vec![FileStamp::read(&collection_path.join("collection.json"))];
            if let Some(path) = &previous_path {
                stamps.push(FileStamp::read(path));
            }
            if self.external_request_stamps.get(&document.id) == Some(&stamps) {
                continue;
            }
            self.external_request_stamps.insert(document.id, stamps);
            let current_path = match collection_request_source_path(&collection_path, &request_id) {
                Ok(path) => path,
                Err(error) => {
                    document.external_change = Some(ExternalRequestChange::Unavailable(error));
                    continue;
                }
            };
            let latest = load_collection_request(&collection_path, &request_id);
            document.external_change = match &latest {
                Ok(current) if current.snapshot != snapshot => {
                    Some(ExternalRequestChange::Modified)
                }
                Ok(_) if previous_path.as_ref() != Some(&current_path) => {
                    Some(ExternalRequestChange::Moved)
                }
                Ok(_) => None,
                Err(error) => Some(ExternalRequestChange::Unavailable(error.clone())),
            };
            if latest.as_ref().is_ok_and(|current| {
                document
                    .external_comparison
                    .as_ref()
                    .is_some_and(|comparison| {
                        comparison
                            .disk
                            .as_ref()
                            .is_ok_and(|disk| disk.snapshot != current.snapshot)
                    })
            }) || !matches!(
                document.external_change.as_ref(),
                Some(ExternalRequestChange::Modified | ExternalRequestChange::Moved)
            ) {
                document.external_comparison = None;
            }
        }
    }

    fn poll_external_workspace_manifest(&mut self) {
        if let Some(task) = &self.external_workspace_refresh {
            match task.receiver.try_recv() {
                Ok(result) => {
                    let baseline = task.baseline.clone();
                    self.external_workspace_refresh = None;
                    match result {
                        Ok(updated)
                            if self
                                .workspace
                                .as_ref()
                                .is_ok_and(|current| current == &baseline) =>
                        {
                            if updated != baseline {
                                self.workspace = Ok(updated);
                                self.save_notice = Some(
                                    "Workspace files changed on disk; collections refreshed".into(),
                                );
                            }
                            if self
                                .workspace_error
                                .as_deref()
                                .is_some_and(|error| error.starts_with("Workspace refresh failed:"))
                            {
                                self.workspace_error = None;
                            }
                        }
                        Err(error) => {
                            self.external_workspace_stamps = None;
                            self.workspace_error =
                                Some(format!("Workspace refresh failed: {error}"));
                        }
                        Ok(_) => {}
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.external_workspace_refresh = None;
                    self.external_workspace_stamps = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.external_workspace_refresh.is_some()
            || self.external_workspace_checked_at.elapsed() < Duration::from_secs(2)
        {
            return;
        }
        let Ok(workspace) = self.workspace.as_ref() else {
            return;
        };
        self.external_workspace_checked_at = Instant::now();
        let mut stamps = vec![
            FileStamp::read(&workspace.root.join("workspace.json")),
            FileStamp::read(&workspace.root.join("collections.json")),
        ];
        stamps.extend(
            workspace
                .collections
                .iter()
                .map(|collection| FileStamp::read(&collection.path.join("collection.json"))),
        );
        if self.external_workspace_stamps.as_ref() == Some(&stamps) {
            return;
        }
        self.external_workspace_stamps = Some(stamps);
        let baseline = workspace.clone();
        let root = baseline.root.clone();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(pocketfox_core::open_workspace(root));
        });
        self.external_workspace_refresh = Some(super::WorkspaceRefreshTask { baseline, receiver });
    }

    pub(in crate::ui) fn reload_active_request_from_disk(&mut self) {
        if self.active_document_mut().is_dirty()
            && !self.active_document_mut().confirm_external_reload
        {
            self.active_document_mut().confirm_external_reload = true;
            return;
        }
        let document = &self.documents[self.active_document];
        let Some(request_id) = document.saved_request_id.clone() else {
            return;
        };
        let collection_path = match (&self.workspace, document.saved_collection_id.as_deref()) {
            (Ok(workspace), Some(collection_id)) => workspace
                .collections
                .iter()
                .find(|item| item.id == collection_id)
                .map(|item| item.path.clone()),
            _ => document.collection_path.clone(),
        };
        let Some(collection_path) = collection_path else {
            self.workspace_error =
                Some("Collection is no longer available in this workspace".into());
            return;
        };
        match load_collection_request(&collection_path, &request_id) {
            Ok(saved) => {
                self.documents[self.active_document].collection_path = Some(collection_path);
                self.documents[self.active_document].replace_from_saved_request(saved);
                self.workspace_error = None;
                self.save_notice = Some("Reloaded request from disk".into());
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn save_active_external_change_as_copy(&mut self) {
        self.open_save_dialog();
        let document = &self.documents[self.active_document];
        if let Some(dialog) = &mut self.save_dialog {
            if let Some(collection_id) = document.saved_collection_id.as_ref()
                && self.workspace.as_ref().is_ok_and(|workspace| {
                    workspace
                        .collections
                        .iter()
                        .any(|item| &item.id == collection_id)
                })
            {
                dialog.collection_id = collection_id.clone();
            }
            dialog.name = format!("{} copy", document.title);
        }
    }
}

use super::{
    CollectionMetadataSecretReview, EnvironmentAction, EnvironmentSecretReview, FolderDeleteDialog,
    RequestDeleteDialog, RequestRenameDialog, SaveDialog, WorkbenchState,
};
use pocketfox_core::{
    SavedEnvironmentProfile, clear_execution_history, create_collection_environment,
    create_collection_folder, delete_collection_environment, delete_collection_folder,
    delete_collection_request, duplicate_collection_folder, duplicate_collection_request,
    list_collection_environments, list_execution_history, load_collection_entity_metadata,
    load_collection_environment, load_collection_request, load_collection_scripts,
    load_collection_variable_values, load_workspace_variable_values, move_collection_folder,
    move_collection_request, move_collection_request_to_folder, open_workspace,
    preview_collection_folder_deletion, preview_collection_request_deletion,
    rename_collection_folder, rename_collection_request, reorder_collection_item,
    save_collection_entity_metadata, save_collection_environment, save_collection_request,
    save_collection_scripts, scan_collection_environment_secret_leaks, scan_secret_leaks,
};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone)]
pub(in crate::ui) struct CollectionFolderDialog {
    pub(in crate::ui) collection_id: String,
    pub(in crate::ui) parent_folder_id: Option<String>,
    pub(in crate::ui) folder_id: Option<String>,
    pub(in crate::ui) name: String,
}

#[derive(Clone)]
pub(in crate::ui) struct CollectionScriptsDialog {
    pub(in crate::ui) collection_id: String,
    pub(in crate::ui) folder_id: Option<String>,
    pub(in crate::ui) target_name: String,
    pub(in crate::ui) pre_request: String,
    pub(in crate::ui) post_response: String,
}

#[derive(Clone)]
pub(in crate::ui) struct CollectionMetadataDialog {
    pub(in crate::ui) collection_id: String,
    pub(in crate::ui) folder_id: Option<String>,
    pub(in crate::ui) target_name: String,
    pub(in crate::ui) description: String,
    pub(in crate::ui) tags: String,
}

impl WorkbenchState {
    pub(in crate::ui) fn apply_pending_variable_scope_update(&mut self, source_index: usize) {
        let Some(update) = self.documents[source_index]
            .pending_variable_scope_update
            .take()
        else {
            return;
        };
        for document in &mut self.documents {
            let same_scope = if update.collection {
                document.collection_path.as_deref() == Some(update.path.as_path())
            } else {
                document.workspace_root.as_deref() == Some(update.path.as_path())
            };
            if !same_scope {
                continue;
            }
            let (current, snapshot) = if update.collection {
                (
                    &mut document.collection_variables,
                    &mut document.collection_variable_snapshot,
                )
            } else {
                (
                    &mut document.workspace_variables,
                    &mut document.workspace_variable_snapshot,
                )
            };
            if variables_match_snapshot(current, snapshot) {
                *current = update.variables.clone();
                *snapshot = update.snapshot.clone();
                document.variable_error = None;
            } else {
                document.variable_error = Some(
                    "Variables changed in another tab. Your edits were kept; reopen this request before saving this scope again.".into(),
                );
            }
        }
    }

    pub(in crate::ui) fn open_collection_metadata_editor(
        &mut self,
        collection_id: &str,
        folder_id: Option<&str>,
        target_name: &str,
    ) {
        let collection_path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match load_collection_entity_metadata(&collection_path, folder_id) {
            Ok(metadata) => {
                self.collection_metadata_secret_review = None;
                self.collection_metadata_dialog = Some(CollectionMetadataDialog {
                    collection_id: collection_id.to_owned(),
                    folder_id: folder_id.map(str::to_owned),
                    target_name: target_name.to_owned(),
                    description: metadata.description,
                    tags: metadata.tags.join("\n"),
                });
                self.dialog_input_focus = true;
                self.workspace_error = None;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn save_collection_metadata_editor(
        &mut self,
        dialog: &CollectionMetadataDialog,
    ) {
        self.collection_metadata_dialog = Some(dialog.clone());
        let collection_path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == dialog.collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        let tags = dialog.tags.lines().map(str::to_owned).collect::<Vec<_>>();
        if let Some(review) = &self.collection_metadata_secret_review {
            if review.dialog.collection_id != dialog.collection_id
                || review.dialog.folder_id != dialog.folder_id
                || review.dialog.description != dialog.description
                || review.dialog.tags != dialog.tags
            {
                self.collection_metadata_secret_review = None;
            } else if !review
                .confirmed_false_positives
                .iter()
                .all(|confirmed| *confirmed)
            {
                return;
            } else {
                self.collection_metadata_secret_review = None;
                self.persist_collection_metadata(&collection_path, dialog, &tags);
                return;
            }
        }
        let candidate = serde_json::json!({
            "description": dialog.description.as_str(),
            "tags": &tags,
        });
        let findings = scan_secret_leaks(&candidate, &[]);
        if !findings.is_empty() {
            self.collection_metadata_secret_review = Some(CollectionMetadataSecretReview {
                dialog: dialog.clone(),
                confirmed_false_positives: vec![false; findings.len()],
                findings,
            });
            self.workspace_error = None;
            return;
        }
        self.persist_collection_metadata(&collection_path, dialog, &tags);
    }

    fn persist_collection_metadata(
        &mut self,
        collection_path: &std::path::Path,
        dialog: &CollectionMetadataDialog,
        tags: &[String],
    ) {
        match save_collection_entity_metadata(
            collection_path,
            dialog.folder_id.as_deref(),
            &dialog.description,
            tags,
        ) {
            Ok(()) => {
                self.collection_metadata_dialog = None;
                self.collection_metadata_secret_review = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(format!("Saved documentation for {}", dialog.target_name));
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_workspace_history_retention_editor(&mut self) {
        let Some(root) = self
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone())
        else {
            self.workspace_history_retention_error = Some("Workspace is not available".into());
            return;
        };
        match pocketfox_core::execution_history_retention(root) {
            Ok(retention) => {
                self.workspace_history_enabled = retention.enabled;
                self.workspace_history_max_entries = retention.max_entries_per_request.to_string();
                self.workspace_history_max_age_days = retention
                    .max_age_days
                    .map_or_else(String::new, |value| value.to_string());
                self.workspace_history_max_bytes = retention
                    .max_bytes
                    .map_or_else(String::new, |value| value.to_string());
                self.workspace_history_retention_error = None;
                self.workspace_history_retention_open = true;
                self.workspace_history_retention_focus = true;
            }
            Err(error) => self.workspace_history_retention_error = Some(error),
        }
    }

    pub(in crate::ui) fn save_workspace_history_retention(&mut self) {
        let max_entries = match self.workspace_history_max_entries.trim().parse::<usize>() {
            Ok(value) if value > 0 => value,
            _ => {
                self.workspace_history_retention_error =
                    Some("Entries per request must be a positive integer".into());
                return;
            }
        };
        let max_age_days =
            match parse_optional_positive_history_limit(&self.workspace_history_max_age_days) {
                Ok(value) => value,
                Err(error) => {
                    self.workspace_history_retention_error = Some(format!("Max age days: {error}"));
                    return;
                }
            };
        let max_bytes =
            match parse_optional_positive_history_limit(&self.workspace_history_max_bytes) {
                Ok(value) => value,
                Err(error) => {
                    self.workspace_history_retention_error =
                        Some(format!("Max metadata bytes: {error}"));
                    return;
                }
            };
        let Some(root) = self
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone())
        else {
            self.workspace_history_retention_error = Some("Workspace is not available".into());
            return;
        };
        let before = match pocketfox_core::list_execution_history(&root, None, None) {
            Ok(entries) => entries.len(),
            Err(error) => {
                self.workspace_history_retention_error = Some(error);
                return;
            }
        };
        let retention = pocketfox_core::ExecutionHistoryRetention {
            enabled: self.workspace_history_enabled,
            max_entries_per_request: max_entries,
            max_age_days,
            max_bytes,
        };
        match pocketfox_core::set_execution_history_retention(&root, &retention) {
            Ok(()) => {
                self.workspace_history_retention_error = None;
                self.workspace_history_retention_open = false;
                self.refresh_workspace_history();
                let removed = before.saturating_sub(self.workspace_history.len());
                self.save_notice = Some(format!(
                    "Updated history retention; removed {removed} entries"
                ));
            }
            Err(error) => self.workspace_history_retention_error = Some(error),
        }
    }

    pub(in crate::ui) fn clear_workspace_history(&mut self) {
        let Some(root) = self
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone())
        else {
            self.workspace_history_error = Some("Workspace is not available".into());
            return;
        };
        match clear_execution_history(root, None, None) {
            Ok(removed) => {
                self.workspace_history_clear_confirmation_pending = false;
                self.save_notice = Some(format!("Cleared {removed} workspace history entries"));
                self.refresh_workspace_history();
            }
            Err(error) => self.workspace_history_error = Some(error),
        }
    }

    pub(in crate::ui) fn refresh_workspace_history(&mut self) {
        match self.workspace.as_ref() {
            Ok(workspace) => match list_execution_history(&workspace.root, None, None) {
                Ok(entries) => {
                    self.workspace_history = entries;
                    self.workspace_history_error = None;
                }
                Err(error) => {
                    self.workspace_history.clear();
                    self.workspace_history_error = Some(error);
                }
            },
            Err(error) => {
                self.workspace_history.clear();
                self.workspace_history_error = Some(error.clone());
            }
        }
    }

    pub(in crate::ui) fn duplicate_folder_from_sidebar(
        &mut self,
        collection_id: &str,
        folder_id: &str,
    ) {
        let collection_path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match duplicate_collection_folder(&collection_path, folder_id) {
            Ok(_new_folder_id) => {
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some("Duplicated folder with its requests and examples".into());
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_scripts_editor(
        &mut self,
        collection_id: &str,
        folder_id: Option<&str>,
        target_name: &str,
    ) {
        let collection_path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match load_collection_scripts(&collection_path, folder_id) {
            Ok(scripts) => {
                self.collection_scripts_dialog = Some(CollectionScriptsDialog {
                    collection_id: collection_id.to_owned(),
                    folder_id: folder_id.map(str::to_owned),
                    target_name: target_name.to_owned(),
                    pre_request: scripts.pre_request,
                    post_response: scripts.post_response,
                });
                self.dialog_input_focus = true;
                self.workspace_error = None;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn save_scripts_editor(&mut self, dialog: &CollectionScriptsDialog) {
        self.collection_scripts_dialog = Some(dialog.clone());
        let collection_path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == dialog.collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        let scripts = pocketfox_core::CollectionScripts {
            pre_request: dialog.pre_request.clone(),
            post_response: dialog.post_response.clone(),
        };
        match save_collection_scripts(&collection_path, dialog.folder_id.as_deref(), &scripts) {
            Ok(()) => {
                self.collection_scripts_dialog = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(format!("Saved scripts for {}", dialog.target_name));
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_create_folder_dialog(
        &mut self,
        collection_id: &str,
        parent_folder_id: Option<&str>,
    ) {
        self.collection_folder_dialog = Some(CollectionFolderDialog {
            collection_id: collection_id.to_owned(),
            parent_folder_id: parent_folder_id.map(str::to_owned),
            folder_id: None,
            name: "New folder".into(),
        });
        self.dialog_input_focus = true;
        self.workspace_error = None;
    }

    pub(in crate::ui) fn open_rename_folder_dialog(
        &mut self,
        collection_id: &str,
        folder_id: &str,
        name: &str,
    ) {
        self.collection_folder_dialog = Some(CollectionFolderDialog {
            collection_id: collection_id.to_owned(),
            parent_folder_id: None,
            folder_id: Some(folder_id.to_owned()),
            name: name.to_owned(),
        });
        self.dialog_input_focus = true;
        self.workspace_error = None;
    }

    pub(in crate::ui) fn save_folder_dialog(&mut self) {
        let Some(dialog) = self.collection_folder_dialog.clone() else {
            return;
        };
        let path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == dialog.collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(path) = path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        let result = if let Some(folder_id) = &dialog.folder_id {
            rename_collection_folder(&path, folder_id, &dialog.name)
        } else {
            create_collection_folder(&path, dialog.parent_folder_id.as_deref(), &dialog.name)
                .map(|_| ())
        };
        match result {
            Ok(()) => {
                self.collection_folder_dialog = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(if dialog.folder_id.is_some() {
                    format!("Renamed folder to {}", dialog.name.trim())
                } else {
                    format!("Created folder {}", dialog.name.trim())
                });
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_folder_delete_dialog(
        &mut self,
        collection_id: &str,
        folder_id: &str,
    ) {
        let target = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| (workspace.root.clone(), collection.path.clone()))
        });
        let Some((workspace_root, collection_path)) = target else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match preview_collection_folder_deletion(workspace_root, collection_path, folder_id) {
            Ok(preview) => {
                self.folder_delete_dialog = Some(FolderDeleteDialog {
                    collection_id: collection_id.to_owned(),
                    preview,
                });
                self.workspace_error = None;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn folder_delete_blocker(&self) -> bool {
        let Some(dialog) = &self.folder_delete_dialog else {
            return false;
        };
        self.documents.iter().any(|document| {
            document.saved_collection_id.as_deref() == Some(&dialog.collection_id)
                && dialog.preview.requests().iter().any(|request| {
                    document.saved_request_id.as_deref() == Some(&request.request.id)
                })
                && (document.is_dirty() || document.is_sending())
        })
    }

    pub(in crate::ui) fn delete_folder_from_dialog(&mut self) {
        let Some(dialog) = self.folder_delete_dialog.clone() else {
            return;
        };
        if self.folder_delete_blocker() {
            self.workspace_error = Some(
                "Save or close modified or running request tabs before deleting this folder".into(),
            );
            return;
        }
        let collection_path = match &self.workspace {
            Ok(workspace) => workspace
                .collections
                .iter()
                .find(|collection| collection.id == dialog.collection_id)
                .map(|collection| collection.path.clone()),
            Err(_) => None,
        };
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match delete_collection_folder(&collection_path, &dialog.preview) {
            Ok(()) => {
                let removed_ids = dialog
                    .preview
                    .requests()
                    .iter()
                    .map(|request| request.request.id.as_str())
                    .collect::<std::collections::HashSet<_>>();
                let old_active_id = self
                    .documents
                    .get(self.active_document)
                    .map(|document| document.id);
                let application = Arc::clone(&self.documents[self.active_document].application);
                let old_active_index = self.active_document;
                let mut removed_active_index = None;
                self.documents.retain(|document| {
                    let remove = document.saved_collection_id.as_deref()
                        == Some(&dialog.collection_id)
                        && document
                            .saved_request_id
                            .as_deref()
                            .is_some_and(|id| removed_ids.contains(id));
                    if remove && Some(document.id) == old_active_id {
                        removed_active_index = Some(old_active_index);
                    }
                    !remove
                });
                if self.documents.is_empty() {
                    let document = self.new_request_document(1, application);
                    self.documents.push(document);
                    self.active_document = 0;
                } else if let Some(active_id) = old_active_id {
                    if let Some(index) = self
                        .documents
                        .iter()
                        .position(|document| document.id == active_id)
                    {
                        self.active_document = index;
                    } else {
                        self.active_document = removed_active_index
                            .unwrap_or(0)
                            .min(self.documents.len() - 1);
                    }
                }
                self.folder_delete_dialog = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(format!(
                    "Deleted folder, {} requests, and {} child items",
                    dialog.preview.request_count(),
                    dialog.preview.child_count()
                ));
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn move_request_to_folder(
        &mut self,
        collection_id: &str,
        request_id: &str,
        folder_id: Option<&str>,
    ) {
        let path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(path) = path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match move_collection_request_to_folder(path, request_id, folder_id) {
            Ok(()) => {
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some("Moved request".into());
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn move_folder(
        &mut self,
        collection_id: &str,
        folder_id: &str,
        parent_folder_id: Option<&str>,
    ) {
        let path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(path) = path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match move_collection_folder(path, folder_id, parent_folder_id) {
            Ok(()) => {
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some("Moved folder".into());
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn reorder_collection_tree_item(
        &mut self,
        collection_id: &str,
        parent_folder_id: Option<&str>,
        item_id: &str,
        position: usize,
    ) {
        let path = self.workspace.as_ref().ok().and_then(|workspace| {
            workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone())
        });
        let Some(path) = path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match reorder_collection_item(path, parent_folder_id, item_id, position) {
            Ok(()) => {
                self.refresh_workspace();
                self.workspace_error = None;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_request_delete_dialog(
        &mut self,
        collection_id: &str,
        request_id: &str,
    ) {
        let target = match &self.workspace {
            Ok(workspace) => workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| (workspace.root.clone(), collection.path.clone())),
            Err(_) => None,
        };
        let Some((workspace_root, collection_path)) = target else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match preview_collection_request_deletion(&workspace_root, &collection_path, request_id) {
            Ok(preview) => {
                self.request_delete_dialog = Some(RequestDeleteDialog {
                    collection_id: collection_id.to_owned(),
                    preview,
                });
                self.workspace_error = None;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn request_delete_blocker(&self) -> bool {
        let Some(dialog) = &self.request_delete_dialog else {
            return false;
        };
        self.documents.iter().any(|document| {
            document.saved_collection_id.as_deref() == Some(&dialog.collection_id)
                && document.saved_request_id.as_deref() == Some(&dialog.preview.request.id)
                && (document.is_dirty() || document.is_sending())
        })
    }

    pub(in crate::ui) fn delete_request_from_dialog(&mut self) {
        let Some(dialog) = self.request_delete_dialog.clone() else {
            return;
        };
        if self.request_delete_blocker() {
            self.workspace_error =
                Some("Save or close open request tabs before deleting this request".into());
            return;
        }
        let collection_path = match &self.workspace {
            Ok(workspace) => workspace
                .collections
                .iter()
                .find(|collection| collection.id == dialog.collection_id)
                .map(|collection| collection.path.clone()),
            Err(_) => None,
        };
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match delete_collection_request(&collection_path, &dialog.preview) {
            Ok(()) => {
                let old_active_id = self
                    .documents
                    .get(self.active_document)
                    .map(|document| document.id);
                let application = Arc::clone(&self.documents[self.active_document].application);
                let old_active_index = self.active_document;
                let mut removed_active_index = None;
                self.documents.retain(|document| {
                    let remove = document.saved_collection_id.as_deref()
                        == Some(&dialog.collection_id)
                        && document.saved_request_id.as_deref() == Some(&dialog.preview.request.id);
                    if remove && Some(document.id) == old_active_id {
                        removed_active_index = Some(old_active_index);
                    }
                    !remove
                });
                if self.documents.is_empty() {
                    let document = self.new_request_document(1, application);
                    self.documents.push(document);
                    self.active_document = 0;
                } else if let Some(active_id) = old_active_id {
                    if let Some(index) = self
                        .documents
                        .iter()
                        .position(|document| document.id == active_id)
                    {
                        self.active_document = index;
                    } else {
                        self.active_document = removed_active_index
                            .unwrap_or(0)
                            .min(self.documents.len() - 1);
                    }
                }
                self.request_delete_dialog = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(format!(
                    "Deleted request and {} child items",
                    dialog.preview.child_count()
                ));
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_saved_request(&mut self, collection_id: &str, request_id: &str) {
        let existing_tab_index = self.documents.iter().position(|document| {
            document.saved_collection_id.as_deref() == Some(collection_id)
                && document.saved_request_id.as_deref() == Some(request_id)
        });
        if let Some(index) = existing_tab_index {
            self.active_document = index;
            if self.documents[index].is_dirty() {
                self.compact_sidebar_open = false;
                return;
            }
        }

        let collection_path = match &self.workspace {
            Ok(workspace) => workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone()),
            Err(_) => None,
        };
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        let workspace_root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(_) => {
                self.workspace_error = Some("Workspace is not available".into());
                return;
            }
        };
        let workspace_variable_values = match load_workspace_variable_values(&workspace_root) {
            Ok(values) => values,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        let collection_variable_values = match load_collection_variable_values(&collection_path) {
            Ok(values) => values,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        let saved = match load_collection_request(&collection_path, request_id) {
            Ok(saved) => saved,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        let environments = match list_collection_environments(&collection_path) {
            Ok(environments) => environments,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        if let Some(index) = existing_tab_index {
            let document = &mut self.documents[index];
            document.workspace_root = Some(workspace_root);
            document.collection_path = Some(collection_path);
            document.saved_collection_id = Some(collection_id.to_owned());
            document.workspace_variables = workspace_variable_values.variables;
            document.workspace_variable_snapshot = workspace_variable_values.snapshot;
            document.collection_variables = collection_variable_values.variables;
            document.collection_variable_snapshot = collection_variable_values.snapshot;
            document.environments = environments;
            document.execution_history_loaded = false;
            document.replace_from_saved_request(saved);
            self.compact_sidebar_open = false;
            self.workspace_error = None;
            self.save_notice = None;
            return;
        }
        let id = self
            .documents
            .iter()
            .map(|document| document.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let application = Arc::clone(&self.documents[self.active_document].application);
        let mut document = self.new_request_document(id, application);
        document.workspace_root = Some(workspace_root);
        document.collection_path = Some(collection_path.clone());
        document.saved_collection_id = Some(collection_id.to_owned());
        document.workspace_variables = workspace_variable_values.variables;
        document.workspace_variable_snapshot = workspace_variable_values.snapshot;
        document.collection_variables = collection_variable_values.variables;
        document.collection_variable_snapshot = collection_variable_values.snapshot;
        document.environments = environments;
        document.execution_history_loaded = false;
        document.replace_from_saved_request(saved);
        self.documents.push(document);
        self.active_document = self.documents.len() - 1;
        self.compact_sidebar_open = false;
        self.workspace_error = None;
        self.save_notice = None;
    }

    pub(in crate::ui) fn run_current_saved_request_from_history(
        &mut self,
        collection_id: &str,
        request_id: &str,
    ) {
        let documents_before_open = self.documents.len();
        self.open_saved_request(collection_id, request_id);
        if self.documents.len() == documents_before_open + 1
            && self.documents.last().is_some_and(|document| {
                document.saved_collection_id.as_deref() == Some(collection_id)
                    && document.saved_request_id.as_deref() == Some(request_id)
            })
        {
            self.send();
        }
    }

    pub(in crate::ui) fn select_environment(&mut self, environment_id: Option<&str>) {
        let collection_path = self.documents[self.active_document]
            .saved_collection_id
            .as_deref()
            .and_then(|collection_id| match &self.workspace {
                Ok(workspace) => workspace
                    .collections
                    .iter()
                    .find(|collection| collection.id == collection_id)
                    .map(|collection| collection.path.clone()),
                Err(_) => None,
            });
        let Some(collection_path) = collection_path else {
            return;
        };
        let selected = match environment_id {
            Some(id) => match load_collection_environment(&collection_path, id) {
                Ok(environment) => Some(environment.profile),
                Err(error) => {
                    self.workspace_error = Some(error);
                    return;
                }
            },
            None => None,
        };
        self.documents[self.active_document].selected_environment = selected;
        self.workspace_error = None;
    }

    pub(in crate::ui) fn open_environment_editor(&mut self) {
        self.environment_editor_open = true;
        self.environment_secret_review = None;
        self.new_environment_name.clear();
        self.editing_environment = self.documents[self.active_document]
            .selected_environment
            .as_ref()
            .and_then(|environment| {
                self.active_collection_path()
                    .and_then(|path| load_collection_environment(path, &environment.id).ok())
            });
        self.environment_original = self
            .editing_environment
            .as_ref()
            .map(|env| env.profile.clone());
        self.environment_pending_action = None;
        self.workspace_error = None;
    }

    pub(in crate::ui) fn request_environment_action(&mut self, action: EnvironmentAction) {
        let changed = self.editing_environment.as_ref().is_some_and(|env| {
            self.environment_original
                .as_ref()
                .is_some_and(|original| original != &env.profile)
        });
        if changed {
            self.environment_pending_action = Some(action);
        } else {
            self.perform_environment_action(action);
        }
    }

    pub(in crate::ui) fn discard_environment_changes(&mut self) {
        let Some(action) = self.environment_pending_action.take() else {
            return;
        };
        if let (Some(env), Some(original)) =
            (&mut self.editing_environment, &self.environment_original)
        {
            env.profile = original.clone();
        }
        self.environment_secret_review = None;
        self.perform_environment_action(action);
    }

    fn perform_environment_action(&mut self, action: EnvironmentAction) {
        match action {
            EnvironmentAction::Close => {
                self.environment_editor_open = false;
                self.environment_secret_review = None;
                self.confirm_environment_delete = false;
            }
            EnvironmentAction::Create => self.create_environment_from_editor(),
            EnvironmentAction::Import => self.open_postman_environment_import(),
        }
    }

    pub(in crate::ui) fn create_environment_from_editor(&mut self) {
        let Some(path) = self.active_collection_path() else {
            self.workspace_error = Some("Open a saved collection request first".into());
            return;
        };
        match create_collection_environment(&path, &self.new_environment_name) {
            Ok(environment) => {
                self.environment_secret_review = None;
                self.new_environment_name.clear();
                self.set_active_environment_list(&path);
                self.documents[self.active_document].selected_environment =
                    Some(environment.profile.clone());
                self.environment_original = Some(environment.profile.clone());
                self.editing_environment = Some(environment);
                self.workspace_error = None;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn save_environment_from_editor(&mut self) {
        let Some(path) = self.active_collection_path() else {
            self.workspace_error = Some("The source collection is unavailable".into());
            return;
        };
        let Some(environment) = self.editing_environment.clone() else {
            return;
        };
        if let Some(review) = &self.environment_secret_review {
            if review.profile != environment.profile || review.snapshot != environment.snapshot {
                self.environment_secret_review = None;
            } else if !review
                .confirmed_false_positives
                .iter()
                .all(|confirmed| *confirmed)
            {
                return;
            } else {
                self.environment_secret_review = None;
                self.persist_environment(&path, environment);
                return;
            }
        }
        let findings = scan_collection_environment_secret_leaks(&environment.profile, &[]);
        if !findings.is_empty() {
            self.environment_secret_review = Some(EnvironmentSecretReview {
                profile: environment.profile,
                snapshot: environment.snapshot,
                confirmed_false_positives: vec![false; findings.len()],
                findings,
            });
            self.workspace_error = None;
            return;
        }
        self.persist_environment(&path, environment);
    }

    fn persist_environment(
        &mut self,
        path: &std::path::Path,
        environment: SavedEnvironmentProfile,
    ) {
        match save_collection_environment(path, &environment.profile, &environment.snapshot) {
            Ok(snapshot) => {
                self.environment_secret_review = None;
                self.environment_original = Some(environment.profile.clone());
                self.editing_environment = Some(SavedEnvironmentProfile {
                    snapshot,
                    ..environment.clone()
                });
                self.set_active_environment_list(path);
                let collection_id = self.documents[self.active_document]
                    .saved_collection_id
                    .clone();
                for document in self.documents.iter_mut().filter(|document| {
                    document.saved_collection_id == collection_id
                        && document
                            .selected_environment
                            .as_ref()
                            .is_some_and(|selected| selected.id == environment.profile.id)
                }) {
                    document.selected_environment = Some(environment.profile.clone());
                }
                self.documents[self.active_document].selected_environment =
                    Some(environment.profile);
                self.workspace_error = None;
                self.save_notice = Some("Environment saved to collection".into());
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn delete_environment_from_editor(&mut self) {
        let Some(path) = self.active_collection_path() else {
            self.workspace_error = Some("The source collection is unavailable".into());
            return;
        };
        let Some(environment) = self.editing_environment.clone() else {
            return;
        };
        match delete_collection_environment(&path, &environment.profile.id, &environment.snapshot) {
            Ok(()) => {
                self.environment_secret_review = None;
                self.editing_environment = None;
                self.environment_original = None;
                self.set_active_environment_list(&path);
                let collection_id = self.documents[self.active_document]
                    .saved_collection_id
                    .clone();
                for document in self.documents.iter_mut().filter(|document| {
                    document.saved_collection_id == collection_id
                        && document
                            .selected_environment
                            .as_ref()
                            .is_some_and(|selected| selected.id == environment.profile.id)
                }) {
                    document.selected_environment = None;
                }
                self.workspace_error = None;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn active_collection_path(&self) -> Option<std::path::PathBuf> {
        let collection_id = self.documents[self.active_document]
            .saved_collection_id
            .as_deref()?;
        self.workspace
            .as_ref()
            .ok()?
            .collections
            .iter()
            .find(|collection| collection.id == collection_id)
            .map(|collection| collection.path.clone())
    }

    fn set_active_environment_list(&mut self, path: &std::path::Path) {
        match list_collection_environments(path) {
            Ok(environments) => {
                let collection_id = self.documents[self.active_document]
                    .saved_collection_id
                    .clone();
                for document in self
                    .documents
                    .iter_mut()
                    .filter(|document| document.saved_collection_id == collection_id)
                {
                    document.environments = environments.clone();
                }
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn save_active(&mut self) {
        let (collection_id, request_id, snapshot) = {
            let document = &self.documents[self.active_document];
            (
                document.saved_collection_id.clone(),
                document.saved_request_id.clone(),
                document.saved_snapshot.clone(),
            )
        };
        let (collection_id, request_id, snapshot) = match (collection_id, request_id, snapshot) {
            (Some(collection_id), Some(request_id), Some(snapshot)) => {
                (collection_id, request_id, snapshot)
            }
            _ => {
                self.open_save_dialog();
                return;
            }
        };
        let path = match &self.workspace {
            Ok(workspace) => workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone()),
            Err(_) => None,
        };
        let Some(path) = path else {
            self.workspace_error = Some("The source collection is unavailable".into());
            return;
        };
        let document = &self.documents[self.active_document];
        let draft =
            match document.to_saved_request(request_id, document.title.clone(), snapshot.clone()) {
                Ok(draft) => draft,
                Err(error) => {
                    self.workspace_error = Some(error);
                    return;
                }
            };
        if self.review_secret_leaks_before_save(&draft, false) {
            return;
        }
        match save_collection_request(&path, &draft, Some(&snapshot)) {
            Ok(snapshot) => {
                let mut baseline = draft;
                baseline.snapshot = snapshot.clone();
                let document = &mut self.documents[self.active_document];
                document.saved_snapshot = Some(snapshot);
                document.saved_baseline = Some(baseline);
                document.collection_path = Some(path.to_path_buf());
                document.refresh_saved_source_path();
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some("Saved to collection".into());
                self.secret_leak_acknowledged_request = None;
                self.secret_leak_review = None;
            }
            Err(error) => {
                self.workspace_error = Some(error);
                self.save_notice = None;
            }
        }
    }

    pub(in crate::ui) fn open_save_dialog(&mut self) {
        if self.workspace.is_err() {
            self.workspace_error = Some("Workspace is unavailable".into());
            return;
        }
        let document = &self.documents[self.active_document];
        let collection_id = document.saved_collection_id.clone().unwrap_or_default();
        let description = document.description.clone();
        self.save_dialog = Some(SaveDialog {
            collection_id,
            folder_id: None,
            name: document.title.clone(),
            focus_name: true,
            return_focus: None,
            show_description: !description.is_empty(),
            description,
            search: String::new(),
            expanded: Default::default(),
            new_collection_name: None,
        });
        self.workspace_error = None;
    }

    pub(in crate::ui) fn create_collection_for_save(&mut self, name: &str) {
        let Ok(workspace) = &self.workspace else {
            self.workspace_error = Some("Workspace is unavailable".into());
            return;
        };
        match pocketfox_core::create_collection(&workspace.root, name) {
            Ok(collection) => {
                self.refresh_workspace();
                if let Some(dialog) = &mut self.save_dialog {
                    dialog.collection_id = collection.id;
                    dialog.folder_id = None;
                    dialog.new_collection_name = None;
                    dialog.search.clear();
                }
                self.workspace_error = None;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_collection_dialog(&mut self) {
        self.collection_dialog = Some("New collection".into());
        self.dialog_input_focus = true;
        self.collection_rename_id = None;
        self.workspace_error = None;
    }

    pub(in crate::ui) fn open_link_collection_dialog(&mut self) {
        self.link_collection_dialog = Some(String::new());
        self.dialog_input_focus = true;
        self.workspace_error = None;
    }

    pub(in crate::ui) fn link_collection_from_dialog(&mut self) {
        let Some(path) = self.link_collection_dialog.as_deref().map(str::trim) else {
            return;
        };
        if path.is_empty() {
            self.workspace_error = Some("Choose an existing collection folder".into());
            return;
        }
        let root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(_) => {
                self.workspace_error = Some("Workspace is unavailable".into());
                return;
            }
        };
        match pocketfox_core::link_collection(root, std::path::Path::new(path)) {
            Ok(collection) => {
                self.link_collection_dialog = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(format!("Linked collection {}", collection.name));
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_collection_rename_dialog(&mut self, collection_id: &str, name: &str) {
        self.collection_dialog = Some(name.to_owned());
        self.dialog_input_focus = true;
        self.collection_rename_id = Some(collection_id.to_owned());
        self.workspace_error = None;
    }

    pub(in crate::ui) fn create_collection_from_dialog(&mut self) {
        let Some(name) = self.collection_dialog.clone() else {
            return;
        };
        let root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(_) => {
                self.workspace_error = Some("Workspace is unavailable".into());
                return;
            }
        };
        match pocketfox_core::create_collection(root, &name) {
            Ok(collection) => {
                self.collection_dialog = None;
                self.collection_rename_id = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(format!("Created collection {}", collection.name));
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn rename_collection_from_dialog(&mut self) {
        let (Some(name), Some(collection_id)) = (
            self.collection_dialog.clone(),
            self.collection_rename_id.clone(),
        ) else {
            return;
        };
        let root = match &self.workspace {
            Ok(workspace) => workspace.root.clone(),
            Err(_) => {
                self.workspace_error = Some("Workspace is unavailable".into());
                return;
            }
        };
        match pocketfox_core::rename_collection(root, &collection_id, &name) {
            Ok(collection) => {
                self.collection_dialog = None;
                self.collection_rename_id = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(format!("Renamed collection to {}", collection.name));
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn open_request_rename_dialog(
        &mut self,
        collection_id: &str,
        request_id: &str,
        name: &str,
    ) {
        self.request_rename_dialog = Some(RequestRenameDialog {
            collection_id: collection_id.to_owned(),
            request_id: request_id.to_owned(),
            name: name.to_owned(),
        });
        self.dialog_input_focus = true;
        self.workspace_error = None;
    }

    pub(in crate::ui) fn rename_request_from_dialog(&mut self) {
        let Some(dialog) = self.request_rename_dialog.clone() else {
            return;
        };
        let collection_path = match &self.workspace {
            Ok(workspace) => workspace
                .collections
                .iter()
                .find(|collection| collection.id == dialog.collection_id)
                .map(|collection| collection.path.clone()),
            Err(_) => None,
        };
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match rename_collection_request(&collection_path, &dialog.request_id, &dialog.name) {
            Ok(renamed) => {
                let mut dirty_draft = false;
                for document in self.documents.iter_mut().filter(|document| {
                    document.saved_collection_id.as_deref() == Some(&dialog.collection_id)
                        && document.saved_request_id.as_deref() == Some(&dialog.request_id)
                }) {
                    if document.is_dirty() {
                        dirty_draft = true;
                    }
                    document.title = renamed.name.clone();
                    document.saved_snapshot = Some(renamed.snapshot.clone());
                    document.saved_baseline = Some(renamed.clone());
                    document.refresh_saved_source_path();
                }
                self.request_rename_dialog = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(if dirty_draft {
                    "Request renamed. An open draft has unsaved changes and may need reloading."
                        .into()
                } else {
                    format!("Renamed request to {}", renamed.name)
                });
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn create_request_in_collection(
        &mut self,
        collection_id: &str,
        folder_id: Option<&str>,
    ) {
        let Some((path, names, ids)) = self
            .workspace
            .as_ref()
            .ok()
            .and_then(|workspace| {
                workspace
                    .collections
                    .iter()
                    .find(|item| item.id == collection_id)
            })
            .map(|collection| {
                (
                    collection.path.clone(),
                    collection
                        .requests
                        .iter()
                        .map(|request| request.name.to_lowercase())
                        .collect::<std::collections::HashSet<_>>(),
                    collection
                        .requests
                        .iter()
                        .map(|request| request.id.clone())
                        .collect::<std::collections::HashSet<_>>(),
                )
            })
        else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        let mut name = "New Request".to_owned();
        let mut suffix = 2;
        while names.contains(&name.to_lowercase()) || ids.contains(&request_slug(&name)) {
            name = format!("New Request {suffix}");
            suffix += 1;
        }
        let application = Arc::clone(&self.documents[self.active_document].application);
        let document = self.new_request_document(0, application);
        let draft = match document.to_saved_request(request_slug(&name), name, String::new()) {
            Ok(draft) => draft,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        match pocketfox_core::create_collection_request_in_folder(&path, &draft, folder_id) {
            Ok(_) => {
                self.refresh_workspace();
                self.workspace_error = None;
                self.open_saved_request(collection_id, &draft.id);
                self.sidebar_search.clear();
                self.sidebar_reveal_selection = true;
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn duplicate_request_from_sidebar(
        &mut self,
        collection_id: &str,
        request_id: &str,
        name: &str,
    ) {
        let collection_path = match &self.workspace {
            Ok(workspace) => workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .map(|collection| collection.path.clone()),
            Err(_) => None,
        };
        let Some(collection_path) = collection_path else {
            self.workspace_error = Some("Collection is not available in this workspace".into());
            return;
        };
        match duplicate_collection_request(&collection_path, request_id, name) {
            Ok(duplicate) => {
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some(format!("Duplicated request {}", duplicate.name));
                self.open_saved_request(collection_id, &duplicate.id);
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn move_request_to_collection(
        &mut self,
        source_collection_id: &str,
        request_id: &str,
        destination_collection_id: &str,
    ) {
        let collections = match &self.workspace {
            Ok(workspace) => &workspace.collections,
            Err(error) => {
                self.workspace_error = Some(error.clone());
                return;
            }
        };
        let source_path = collections
            .iter()
            .find(|collection| collection.id == source_collection_id)
            .map(|collection| collection.path.clone());
        let destination_path = collections
            .iter()
            .find(|collection| collection.id == destination_collection_id)
            .map(|collection| collection.path.clone());
        let (Some(source_path), Some(destination_path)) = (source_path, destination_path) else {
            self.workspace_error = Some("Source or destination collection is unavailable".into());
            return;
        };
        match move_collection_request(&source_path, &destination_path, request_id) {
            Ok(moved) => {
                let destination_environments = match list_collection_environments(&destination_path)
                {
                    Ok(environments) => environments,
                    Err(error) => {
                        self.workspace_error = Some(error);
                        Vec::new()
                    }
                };
                for document in self.documents.iter_mut().filter(|document| {
                    document.saved_collection_id.as_deref() == Some(source_collection_id)
                        && document.saved_request_id.as_deref() == Some(request_id)
                }) {
                    document.saved_collection_id = Some(destination_collection_id.to_owned());
                    document.execution_history_loaded = false;
                    document.collection_path = Some(destination_path.clone());
                    document.saved_snapshot = Some(moved.snapshot.clone());
                    document.saved_baseline = Some(moved.clone());
                    document.refresh_saved_source_path();
                    document.environments = destination_environments.clone();
                    document.selected_environment = None;
                }
                self.refresh_workspace();
                if self.workspace_error.is_none() {
                    self.save_notice = Some(format!("Moved request {}", moved.name));
                }
            }
            Err(error) => self.workspace_error = Some(error),
        }
    }

    pub(in crate::ui) fn save_as_new(&mut self) {
        let Some(dialog) = self.save_dialog.clone() else {
            return;
        };
        let collection = match &self.workspace {
            Ok(workspace) => workspace
                .collections
                .iter()
                .find(|item| item.id == dialog.collection_id),
            Err(_) => None,
        };
        let Some((path, existing_ids)) = collection.map(|item| {
            (
                item.path.clone(),
                item.requests
                    .iter()
                    .map(|request| request.id.clone())
                    .collect::<std::collections::HashSet<_>>(),
            )
        }) else {
            self.workspace_error = Some("Select a collection in this workspace".into());
            return;
        };
        let base_id = request_slug(&dialog.name);
        let mut id = base_id.clone();
        let mut suffix = 2;
        while existing_ids.contains(&id) {
            id = format!("{base_id}-{suffix}");
            suffix += 1;
        }
        let document = &self.documents[self.active_document];
        let mut draft = match document.to_saved_request(id, dialog.name.clone(), String::new()) {
            Ok(draft) => draft,
            Err(error) => {
                self.workspace_error = Some(error);
                return;
            }
        };
        draft.description = dialog.description.clone();
        if self.review_secret_leaks_before_save(&draft, true) {
            return;
        }
        match pocketfox_core::create_collection_request_in_folder(
            &path,
            &draft,
            dialog.folder_id.as_deref(),
        ) {
            Ok(snapshot) => {
                let document = &mut self.documents[self.active_document];
                let mut baseline = draft.clone();
                baseline.snapshot = snapshot.clone();
                document.title = dialog.name;
                document.description = dialog.description;
                document.saved_collection_id =
                    Some(self.save_dialog.as_ref().unwrap().collection_id.clone());
                document.saved_request_id = Some(draft.id);
                document.execution_history_loaded = false;
                document.saved_snapshot = Some(snapshot);
                document.saved_baseline = Some(baseline);
                document.external_change = None;
                document.confirm_external_reload = false;
                document.collection_path = Some(path.to_path_buf());
                document.refresh_saved_source_path();
                self.save_dialog = None;
                self.refresh_workspace();
                self.workspace_error = None;
                self.save_notice = Some("Saved as new request".into());
                self.secret_leak_acknowledged_request = None;
                self.secret_leak_review = None;
                if let Some(id) = self.close_after_save.take() {
                    self.request_close_document(id);
                }
            }
            Err(error) => {
                self.workspace_error = Some(error);
                self.save_notice = None;
            }
        }
    }

    fn review_secret_leaks_before_save(
        &mut self,
        request: &pocketfox_core::SavedRequest,
        save_as_new: bool,
    ) -> bool {
        let findings = pocketfox_core::scan_saved_request_secret_leaks(request, &[]);
        if findings.is_empty() {
            self.secret_leak_acknowledged_request = None;
            return false;
        }
        if self.secret_leak_acknowledged_request.as_ref() == Some(request) {
            return false;
        }
        self.secret_leak_review = Some(super::SecretLeakReview {
            request: request.clone(),
            confirmed_false_positives: vec![false; findings.len()],
            findings,
            save_as_new,
        });
        true
    }

    pub(in crate::ui) fn confirm_secret_leak_review(&mut self) {
        let Some(review) = self.secret_leak_review.as_ref() else {
            return;
        };
        if review
            .confirmed_false_positives
            .iter()
            .any(|confirmed| !confirmed)
        {
            self.workspace_error = Some("Review every finding before saving this request".into());
            return;
        }
        let save_as_new = review.save_as_new;
        self.secret_leak_acknowledged_request = Some(review.request.clone());
        self.secret_leak_review = None;
        self.workspace_error = None;
        if save_as_new {
            self.save_as_new();
        } else {
            self.save_active();
        }
    }

    pub(in crate::ui) fn refresh_workspace(&mut self) {
        let root = self
            .workspace
            .as_ref()
            .ok()
            .map(|workspace| workspace.root.clone());
        if let Some(root) = root {
            self.workspace = open_workspace(root);
        }
    }
}

fn variables_match_snapshot(variables: &[pocketfox_core::NameValue], snapshot: &str) -> bool {
    let Ok(snapshot) = serde_json::from_str::<Value>(snapshot) else {
        return false;
    };
    let current = json!(
        variables
            .iter()
            .map(|variable| json!({
                "name": variable.name,
                "value": variable.value,
                "description": variable.description,
                "enabled": variable.enabled,
            }))
            .collect::<Vec<_>>()
    );
    current == snapshot
}

fn parse_optional_positive_history_limit(value: &str) -> Result<Option<u64>, &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let parsed = value
        .parse::<u64>()
        .map_err(|_| "enter a positive integer or leave blank for unlimited")?;
    if parsed == 0 {
        return Err("value must be greater than zero");
    }
    Ok(Some(parsed))
}

fn request_slug(name: &str) -> String {
    let slug = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        "request".into()
    } else {
        slug
    }
}

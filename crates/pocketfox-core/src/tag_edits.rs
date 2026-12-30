use crate::{
    WorkspaceSearchEntityType, load_collection_entity_metadata, load_collection_request,
    load_response_example, open_workspace, workspace,
};
use std::{collections::HashSet, path::Path};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceTagEditTarget {
    pub entity_type: WorkspaceSearchEntityType,
    pub collection_id: String,
    pub id: String,
    pub owner_request_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceTagEditItem {
    pub target: WorkspaceTagEditTarget,
    pub name: String,
    pub previous_tags: Vec<String>,
    pub updated_tags: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceTagEditPreview {
    pub changes: Vec<WorkspaceTagEditItem>,
}

/// Previews tag changes for explicitly selected workspace entities.
pub fn preview_workspace_tag_edit(
    workspace_root: impl AsRef<Path>,
    targets: &[WorkspaceTagEditTarget],
    add_tags: &[String],
    remove_tags: &[String],
) -> Result<WorkspaceTagEditPreview, String> {
    if targets.is_empty() {
        return Err("select at least one entity to edit".into());
    }
    let add_tags = normalize_edit_tags(add_tags)?;
    let remove_tags = normalize_edit_tags(remove_tags)?;
    if add_tags.is_empty() && remove_tags.is_empty() {
        return Err("add or remove at least one tag".into());
    }
    let removed = remove_tags
        .iter()
        .map(|tag| tag.to_ascii_lowercase())
        .collect::<HashSet<_>>();
    if add_tags
        .iter()
        .any(|tag| removed.contains(&tag.to_ascii_lowercase()))
    {
        return Err("the same tag cannot be added and removed in one edit".into());
    }

    let workspace = open_workspace(workspace_root)?;
    let mut seen = HashSet::new();
    let mut changes = Vec::new();
    for target in targets {
        let key = format!(
            "{:?}:{}:{}:{}",
            target.entity_type,
            target.collection_id,
            target.owner_request_id.as_deref().unwrap_or_default(),
            target.id
        );
        if !seen.insert(key) {
            return Err("an entity was selected more than once".into());
        }
        let collection = workspace
            .collections
            .iter()
            .find(|collection| collection.id == target.collection_id)
            .ok_or_else(|| format!("collection `{}` is unavailable", target.collection_id))?;
        let (name, previous_tags) = match target.entity_type {
            WorkspaceSearchEntityType::Collection => {
                if target.id != collection.id {
                    return Err("collection target ID does not match its collection".into());
                }
                (collection.name.clone(), collection.tags.clone())
            }
            WorkspaceSearchEntityType::Folder => {
                let folder = find_folder(&collection.items, &target.id)
                    .ok_or_else(|| format!("folder `{}` was not found", target.id))?;
                let metadata = load_collection_entity_metadata(&collection.path, Some(&target.id))?;
                (folder.name.clone(), metadata.tags)
            }
            WorkspaceSearchEntityType::Request => {
                let request = load_collection_request(&collection.path, &target.id)?;
                (request.name, request.tags)
            }
            WorkspaceSearchEntityType::ResponseExample => {
                let request_id = target
                    .owner_request_id
                    .as_deref()
                    .ok_or("response example target requires its owner request ID")?;
                let example = load_response_example(&collection.path, request_id, &target.id)?;
                (example.name, example.tags)
            }
            WorkspaceSearchEntityType::Environment => {
                return Err("environments do not support tags".into());
            }
        };
        let mut updated_tags = previous_tags
            .iter()
            .filter(|tag| !removed.contains(&tag.to_ascii_lowercase()))
            .cloned()
            .collect::<Vec<_>>();
        updated_tags.extend(add_tags.iter().cloned());
        let updated_tags = workspace::normalize_tags(&updated_tags);
        let previous_tags = workspace::normalize_tags(&previous_tags);
        if updated_tags != previous_tags {
            changes.push(WorkspaceTagEditItem {
                target: target.clone(),
                name,
                previous_tags,
                updated_tags,
            });
        }
    }
    Ok(WorkspaceTagEditPreview { changes })
}

/// Applies a previously reviewed preview only while every selected entity still has its old tags.
pub fn apply_workspace_tag_edit(
    workspace_root: impl AsRef<Path>,
    preview: &WorkspaceTagEditPreview,
) -> Result<Vec<WorkspaceTagEditTarget>, String> {
    if preview.changes.is_empty() {
        return Ok(Vec::new());
    }
    let workspace = open_workspace(workspace_root.as_ref())?;
    for item in &preview.changes {
        let current = read_tags(&workspace, &item.target)?;
        if workspace::normalize_tags(&current) != item.previous_tags {
            return Err(format!(
                "tags for `{}` changed after the edit preview; refresh and retry",
                item.name
            ));
        }
    }

    let mut applied = Vec::new();
    for item in &preview.changes {
        match write_tags(
            &workspace,
            &item.target,
            &item.previous_tags,
            &item.updated_tags,
        ) {
            Ok(()) => applied.push(item),
            Err(error) => {
                let rollback_errors = applied
                    .iter()
                    .filter_map(|applied_item: &&WorkspaceTagEditItem| {
                        write_tags(
                            &workspace,
                            &applied_item.target,
                            &applied_item.updated_tags,
                            &applied_item.previous_tags,
                        )
                        .err()
                        .map(|rollback| format!("{}: {rollback}", applied_item.name))
                    })
                    .collect::<Vec<_>>();
                return Err(if rollback_errors.is_empty() {
                    format!("tag edit stopped and earlier changes were rolled back: {error}")
                } else {
                    format!(
                        "tag edit stopped: {error}; rollback also failed for {}",
                        rollback_errors.join(", ")
                    )
                });
            }
        }
    }
    Ok(preview
        .changes
        .iter()
        .map(|item| item.target.clone())
        .collect())
}

fn read_tags(
    workspace: &crate::WorkspaceSummary,
    target: &WorkspaceTagEditTarget,
) -> Result<Vec<String>, String> {
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == target.collection_id)
        .ok_or_else(|| format!("collection `{}` is unavailable", target.collection_id))?;
    match target.entity_type {
        WorkspaceSearchEntityType::Collection => Ok(collection.tags.clone()),
        WorkspaceSearchEntityType::Folder => {
            Ok(load_collection_entity_metadata(&collection.path, Some(&target.id))?.tags)
        }
        WorkspaceSearchEntityType::Request => {
            Ok(load_collection_request(&collection.path, &target.id)?.tags)
        }
        WorkspaceSearchEntityType::ResponseExample => Ok(load_response_example(
            &collection.path,
            target
                .owner_request_id
                .as_deref()
                .ok_or("response example target requires its owner request ID")?,
            &target.id,
        )?
        .tags),
        WorkspaceSearchEntityType::Environment => Err("environments do not support tags".into()),
    }
}

fn write_tags(
    workspace: &crate::WorkspaceSummary,
    target: &WorkspaceTagEditTarget,
    expected_tags: &[String],
    tags: &[String],
) -> Result<(), String> {
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == target.collection_id)
        .ok_or_else(|| format!("collection `{}` is unavailable", target.collection_id))?;
    match target.entity_type {
        WorkspaceSearchEntityType::Collection => {
            crate::collection_folders::update_collection_entity_tags(
                &collection.path,
                None,
                expected_tags,
                tags,
            )
        }
        WorkspaceSearchEntityType::Folder => {
            crate::collection_folders::update_collection_entity_tags(
                &collection.path,
                Some(&target.id),
                expected_tags,
                tags,
            )
        }
        WorkspaceSearchEntityType::Request => {
            let mut request = load_collection_request(&collection.path, &target.id)?;
            if workspace::normalize_tags(&request.tags) != expected_tags {
                return Err(format!(
                    "request `{}` tags changed after preview",
                    target.id
                ));
            }
            request.tags = tags.to_vec();
            let snapshot = request.snapshot.clone();
            crate::save_collection_request(&collection.path, &request, Some(&snapshot))?;
            Ok(())
        }
        WorkspaceSearchEntityType::ResponseExample => {
            crate::response_examples::update_response_example_tags(
                &collection.path,
                target
                    .owner_request_id
                    .as_deref()
                    .ok_or("response example target requires its owner request ID")?,
                &target.id,
                expected_tags,
                tags,
            )
            .map(|_| ())
        }
        WorkspaceSearchEntityType::Environment => Err("environments do not support tags".into()),
    }
}

fn normalize_edit_tags(tags: &[String]) -> Result<Vec<String>, String> {
    if tags.iter().any(|tag| tag.trim().is_empty()) {
        return Err("tags must not be empty".into());
    }
    Ok(workspace::normalize_tags(tags))
}

fn find_folder<'a>(
    items: &'a [crate::CollectionItemSummary],
    folder_id: &str,
) -> Option<&'a crate::CollectionFolderSummary> {
    for item in items {
        if let crate::CollectionItemSummary::Folder(folder) = item {
            if folder.id == folder_id {
                return Some(folder);
            }
            if let Some(found) = find_folder(&folder.items, folder_id) {
                return Some(found);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AuthorizationDraft, NameValue, SavedRequest, SavedRequestBody, create_collection,
        create_collection_folder_with_id, open_or_create_workspace, save_collection_request,
    };
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
        time::SystemTime,
    };

    static FIXTURE_ID: AtomicU64 = AtomicU64::new(0);

    fn fixture() -> (std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-tag-edit-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let workspace = open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&workspace.root, "API").unwrap();
        create_collection_folder_with_id(&collection.path, None, "Auth", "auth").unwrap();
        let request = SavedRequest {
            id: "login".into(),
            name: "Login".into(),
            description: String::new(),
            tags: vec!["old".into()],
            method: "POST".into(),
            url: "https://api.example.test/login".into(),
            query_params: Vec::<NameValue>::new(),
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
            authorization: AuthorizationDraft::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        (workspace.root, collection.path)
    }

    #[test]
    fn preview_and_apply_update_only_selected_tags_across_collections_folders_and_requests() {
        let (root, collection_path) = fixture();
        crate::save_collection_entity_metadata(
            &collection_path,
            None,
            "API documentation",
            &["old".into()],
        )
        .unwrap();
        crate::save_collection_entity_metadata(
            &collection_path,
            Some("auth"),
            "Auth documentation",
            &["old".into()],
        )
        .unwrap();
        let targets = [
            WorkspaceTagEditTarget {
                entity_type: WorkspaceSearchEntityType::Collection,
                collection_id: "api".into(),
                id: "api".into(),
                owner_request_id: None,
            },
            WorkspaceTagEditTarget {
                entity_type: WorkspaceSearchEntityType::Folder,
                collection_id: "api".into(),
                id: "auth".into(),
                owner_request_id: None,
            },
            WorkspaceTagEditTarget {
                entity_type: WorkspaceSearchEntityType::Request,
                collection_id: "api".into(),
                id: "login".into(),
                owner_request_id: None,
            },
        ];
        let preview =
            preview_workspace_tag_edit(&root, &targets, &[" api ".into()], &["old".into()])
                .unwrap();
        assert_eq!(preview.changes.len(), 3);
        assert!(
            preview
                .changes
                .iter()
                .all(|item| item.updated_tags == ["api"])
        );

        let applied = apply_workspace_tag_edit(&root, &preview).unwrap();
        assert_eq!(applied.len(), 3);
        assert_eq!(open_workspace(&root).unwrap().collections[0].tags, ["api"]);
        assert_eq!(
            load_collection_entity_metadata(&collection_path, Some("auth"))
                .unwrap()
                .tags,
            ["api"]
        );
        assert_eq!(
            load_collection_request(&collection_path, "login")
                .unwrap()
                .tags,
            ["api"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn apply_rejects_stale_preview_before_changing_any_target() {
        let (root, collection_path) = fixture();
        crate::save_collection_entity_metadata(
            &collection_path,
            None,
            "API documentation",
            &["old".into()],
        )
        .unwrap();
        let preview = preview_workspace_tag_edit(
            &root,
            &[
                WorkspaceTagEditTarget {
                    entity_type: WorkspaceSearchEntityType::Collection,
                    collection_id: "api".into(),
                    id: "api".into(),
                    owner_request_id: None,
                },
                WorkspaceTagEditTarget {
                    entity_type: WorkspaceSearchEntityType::Request,
                    collection_id: "api".into(),
                    id: "login".into(),
                    owner_request_id: None,
                },
            ],
            &["new".into()],
            &[],
        )
        .unwrap();
        let mut request = load_collection_request(&collection_path, "login").unwrap();
        request.tags = vec!["changed externally".into()];
        let snapshot = request.snapshot.clone();
        crate::save_collection_request(&collection_path, &request, Some(&snapshot)).unwrap();

        assert!(apply_workspace_tag_edit(&root, &preview).is_err());
        assert_eq!(open_workspace(&root).unwrap().collections[0].tags, ["old"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preview_rejects_ambiguous_and_unsupported_tag_edits() {
        let (root, _) = fixture();
        let target = WorkspaceTagEditTarget {
            entity_type: WorkspaceSearchEntityType::Request,
            collection_id: "api".into(),
            id: "login".into(),
            owner_request_id: None,
        };
        assert!(
            preview_workspace_tag_edit(
                &root,
                std::slice::from_ref(&target),
                &["smoke".into()],
                &[" SMOKE ".into()]
            )
            .is_err()
        );
        assert!(
            preview_workspace_tag_edit(&root, &[target.clone(), target], &["smoke".into()], &[])
                .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }
}

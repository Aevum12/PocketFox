use crate::{
    SavedRequest, clear_execution_history, collection_folders::append_collection_tree_request,
    collection_folders::remove_collection_tree_item, list_execution_history, workspace,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestChildKind {
    RequestFile,
    LatestResponse,
    HistoryEntry,
    ResponseExample,
}

impl RequestChildKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::RequestFile => "Request file",
            Self::LatestResponse => "Latest response",
            Self::HistoryEntry => "History entry",
            Self::ResponseExample => "Response example",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestChildArtifact {
    pub kind: RequestChildKind,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestDeletionPreview {
    pub request: SavedRequest,
    pub children: Vec<RequestChildArtifact>,
    collection_path: PathBuf,
    workspace_root: PathBuf,
    collection_id: String,
    request_file: PathBuf,
    child_roots: Vec<PathBuf>,
    asset_files_to_delete: Vec<PathBuf>,
    manifest_snapshot: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderDeletionPreview {
    folder_id: String,
    folder_name: String,
    nested_folders: Vec<String>,
    requests: Vec<RequestDeletionPreview>,
    shared_asset_files: Vec<PathBuf>,
    collection_path: PathBuf,
    workspace_root: PathBuf,
    manifest_snapshot: String,
}

impl FolderDeletionPreview {
    pub fn folder_id(&self) -> &str {
        &self.folder_id
    }

    pub fn folder_name(&self) -> &str {
        &self.folder_name
    }

    pub fn nested_folders(&self) -> &[String] {
        &self.nested_folders
    }

    pub fn requests(&self) -> &[RequestDeletionPreview] {
        &self.requests
    }

    pub fn shared_asset_files(&self) -> &[PathBuf] {
        &self.shared_asset_files
    }

    pub fn folder_count(&self) -> usize {
        self.nested_folders.len() + 1
    }

    pub fn request_count(&self) -> usize {
        self.requests.len()
    }

    pub fn child_count(&self) -> usize {
        self.requests
            .iter()
            .map(RequestDeletionPreview::child_count)
            .sum::<usize>()
            + self.shared_asset_files.len()
    }
}

impl RequestDeletionPreview {
    pub fn child_count(&self) -> usize {
        self.children.len()
    }
}

/// Lists files that will be removed when a saved request is deleted.
pub fn preview_collection_request_deletion(
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
    request_id: &str,
) -> Result<RequestDeletionPreview, String> {
    let workspace_root = fs::canonicalize(workspace_root.as_ref())
        .map_err(|error| format!("{}: {error}", workspace_root.as_ref().display()))?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let manifest = read_collection_manifest(&manifest_path)?;
    let collection_id = workspace::required_string(&manifest, "id", "collection.json")?;
    let entries = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    if entries
        .iter()
        .filter(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id))
        .count()
        != 1
    {
        return Err(format!(
            "request `{request_id}` must have exactly one index entry"
        ));
    }
    let entry = entries
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id))
        .ok_or_else(|| format!("request `{request_id}` is not indexed in this collection"))?;
    let relative_file = workspace::required_string(entry, "file", "request index entry")?;
    let relative_file = safe_relative_path(&relative_file)?;
    let request_file = collection_path.join(relative_file);
    let resolved_request_file = fs::canonicalize(&request_file)
        .map_err(|error| format!("{}: {error}", request_file.display()))?;
    if !resolved_request_file.starts_with(&collection_path) {
        return Err("request path escapes collection".into());
    }
    let request = workspace::load_collection_request(&collection_path, request_id)?;

    let artifact_groups = [
        ("responses", RequestChildKind::LatestResponse),
        ("history", RequestChildKind::HistoryEntry),
        ("examples", RequestChildKind::ResponseExample),
    ];
    let mut children = Vec::new();
    let mut child_roots = Vec::new();
    for (directory, kind) in artifact_groups {
        let path = collection_path.join(directory).join(request_id);
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                let resolved = fs::canonicalize(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                if !resolved.starts_with(&collection_path) || !metadata.is_dir() {
                    return Err(format!(
                        "request child path is not a directory inside the collection: {}",
                        path.display()
                    ));
                }
                let paths = collect_artifact_paths(&collection_path, &path)?;
                if paths.is_empty() {
                    children.push(RequestChildArtifact {
                        kind,
                        path: path
                            .strip_prefix(&collection_path)
                            .map_err(|error| error.to_string())?
                            .to_path_buf(),
                    });
                } else {
                    children.extend(
                        paths
                            .into_iter()
                            .map(|path| RequestChildArtifact { kind, path }),
                    );
                }
                child_roots.push(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    let asset_files_to_delete = collection_asset_files_to_delete(
        &collection_path,
        &manifest,
        std::slice::from_ref(&request),
    )?;
    children.extend(
        asset_files_to_delete
            .iter()
            .cloned()
            .map(|path| RequestChildArtifact {
                kind: RequestChildKind::RequestFile,
                path,
            }),
    );
    let request_asset_root = collection_path.join("request-files").join(request_id);
    if let Ok(metadata) = fs::symlink_metadata(&request_asset_root)
        && metadata.is_dir()
        && collect_artifact_paths(&collection_path, &request_asset_root)?.is_empty()
    {
        children.push(RequestChildArtifact {
            kind: RequestChildKind::RequestFile,
            path: request_asset_root
                .strip_prefix(&collection_path)
                .map_err(|error| error.to_string())?
                .to_path_buf(),
        });
        child_roots.push(request_asset_root);
    }
    for entry in list_execution_history(&workspace_root, Some(&collection_id), Some(request_id))? {
        children.push(RequestChildArtifact {
            kind: RequestChildKind::HistoryEntry,
            path: PathBuf::from("runtime/history")
                .join(&collection_id)
                .join(request_id)
                .join(format!("{}.json", entry.execution_id)),
        });
    }
    children.sort_by(|left, right| left.path.cmp(&right.path));

    Ok(RequestDeletionPreview {
        request,
        children,
        collection_path,
        workspace_root,
        collection_id,
        request_file,
        child_roots,
        asset_files_to_delete,
        manifest_snapshot: serde_json::to_string(&manifest).map_err(|error| error.to_string())?,
    })
}

/// Removes the saved request and all request-owned collection artifacts after explicit confirmation.
pub fn delete_collection_request(
    collection_path: impl AsRef<Path>,
    preview: &RequestDeletionPreview,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    if collection_path != preview.collection_path {
        return Err("request deletion preview belongs to a different collection".into());
    }
    let current_preview = preview_collection_request_deletion(
        &preview.workspace_root,
        &collection_path,
        &preview.request.id,
    )?;
    if current_preview.request.snapshot != preview.request.snapshot
        || current_preview.manifest_snapshot != preview.manifest_snapshot
        || current_preview.children != preview.children
        || current_preview.asset_files_to_delete != preview.asset_files_to_delete
    {
        return Err("request or its child artifacts changed; refresh the deletion preview".into());
    }

    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_collection_manifest(&manifest_path)?;
    let original_manifest = serde_json::to_string(&manifest).map_err(|error| error.to_string())?;
    remove_collection_tree_item(&mut manifest, &preview.request.id)?;
    let entries = requests_mut(&mut manifest)?;
    let index = entries
        .iter()
        .position(|entry| {
            entry.get("id").and_then(Value::as_str) == Some(preview.request.id.as_str())
        })
        .ok_or_else(|| format!("request `{}` is no longer indexed", preview.request.id))?;
    entries.remove(index);
    let current_manifest = read_collection_manifest(&manifest_path)?;
    if serde_json::to_string(&current_manifest).map_err(|error| error.to_string())?
        != original_manifest
    {
        return Err("collection changed while deleting request; retry".into());
    }
    workspace::atomic_write_json(&manifest_path, &manifest)?;

    let mut errors = Vec::new();
    if let Err(error) = fs::remove_file(&preview.request_file)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        errors.push(format!("{}: {error}", preview.request_file.display()));
    }
    for path in &preview.child_roots {
        if let Err(error) = fs::remove_dir_all(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            errors.push(format!("{}: {error}", path.display()));
        }
    }
    if let Err(error) =
        remove_collection_asset_files(&collection_path, &preview.asset_files_to_delete)
    {
        errors.push(format!("request assets: {error}"));
    }
    if let Err(error) = clear_execution_history(
        &preview.workspace_root,
        Some(&preview.collection_id),
        Some(&preview.request.id),
    ) {
        errors.push(format!("runtime execution history: {error}"));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "request was removed from the collection, but child cleanup failed: {}",
            errors.join("; ")
        ))
    }
}

/// Previews deleting a folder and every saved request and owned artifact below it.
pub fn preview_collection_folder_deletion(
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
    folder_id: &str,
) -> Result<FolderDeletionPreview, String> {
    let workspace_root = fs::canonicalize(workspace_root.as_ref())
        .map_err(|error| format!("{}: {error}", workspace_root.as_ref().display()))?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let manifest = read_collection_manifest(&manifest_path)?;
    let items = manifest
        .get("items")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its items array")?;
    let folder = find_tree_item(items, folder_id)
        .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
    if folder.get("kind").and_then(Value::as_str) != Some("folder") {
        return Err(format!("item `{folder_id}` is not a folder"));
    }
    let folder_name = workspace::required_string(folder, "name", "collection folder")?;
    let mut request_ids = Vec::new();
    let mut nested_folders = Vec::new();
    collect_folder_request_ids(folder, &mut request_ids)?;
    collect_nested_folder_paths(folder, "", &mut nested_folders)?;
    let requests = request_ids
        .iter()
        .map(|request_id| {
            preview_collection_request_deletion(&workspace_root, &collection_path, request_id)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let folder_requests = requests
        .iter()
        .map(|request| request.request.clone())
        .collect::<Vec<_>>();
    let folder_asset_files =
        collection_asset_files_to_delete(&collection_path, &manifest, &folder_requests)?;
    let individual_asset_files = requests
        .iter()
        .flat_map(|request| request.asset_files_to_delete.iter().cloned())
        .collect::<HashSet<_>>();
    let shared_asset_files = folder_asset_files
        .into_iter()
        .filter(|path| !individual_asset_files.contains(path))
        .collect();
    Ok(FolderDeletionPreview {
        folder_id: folder_id.to_owned(),
        folder_name,
        nested_folders,
        requests,
        shared_asset_files,
        collection_path,
        workspace_root,
        manifest_snapshot: serde_json::to_string(&manifest).map_err(|error| error.to_string())?,
    })
}

/// Deletes a folder, descendant requests, and request-owned artifacts after explicit confirmation.
pub fn delete_collection_folder(
    collection_path: impl AsRef<Path>,
    preview: &FolderDeletionPreview,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    if collection_path != preview.collection_path {
        return Err("folder deletion preview belongs to a different collection".into());
    }
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_collection_manifest(&manifest_path)?;
    if serde_json::to_string(&manifest).map_err(|error| error.to_string())?
        != preview.manifest_snapshot
    {
        return Err("collection changed; refresh the folder deletion preview".into());
    }
    for request_preview in &preview.requests {
        let current = preview_collection_request_deletion(
            &preview.workspace_root,
            &collection_path,
            &request_preview.request.id,
        )?;
        if current != *request_preview {
            return Err("folder contents changed; refresh the deletion preview".into());
        }
    }
    let deleting_requests = preview
        .requests
        .iter()
        .map(|request| request.request.clone())
        .collect::<Vec<_>>();
    let current_folder_assets =
        collection_asset_files_to_delete(&collection_path, &manifest, &deleting_requests)?;
    let expected_folder_assets = preview
        .requests
        .iter()
        .flat_map(|request| request.asset_files_to_delete.iter().cloned())
        .chain(preview.shared_asset_files.iter().cloned())
        .collect::<BTreeSet<_>>();
    if current_folder_assets.into_iter().collect::<BTreeSet<_>>() != expected_folder_assets {
        return Err("folder request assets changed; refresh the deletion preview".into());
    }
    remove_collection_tree_item(&mut manifest, &preview.folder_id)?;
    let request_ids = preview
        .requests
        .iter()
        .map(|request| request.request.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    requests_mut(&mut manifest)?.retain(|entry| {
        !entry
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| request_ids.contains(id))
    });
    let current = read_collection_manifest(&manifest_path)?;
    if serde_json::to_string(&current).map_err(|error| error.to_string())?
        != preview.manifest_snapshot
    {
        return Err("collection changed while deleting folder; retry".into());
    }
    workspace::atomic_write_json(&manifest_path, &manifest)?;

    let mut errors = Vec::new();
    let mut asset_files_to_delete = preview
        .requests
        .iter()
        .flat_map(|request| request.asset_files_to_delete.iter().cloned())
        .chain(preview.shared_asset_files.iter().cloned())
        .collect::<BTreeSet<_>>();
    for request in &preview.requests {
        if let Err(error) = fs::remove_file(&request.request_file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            errors.push(format!("{}: {error}", request.request_file.display()));
        }
        for path in &request.child_roots {
            if let Err(error) = fs::remove_dir_all(path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                errors.push(format!("{}: {error}", path.display()));
            }
        }
        asset_files_to_delete.extend(request.asset_files_to_delete.iter().cloned());
        if let Err(error) = clear_execution_history(
            &preview.workspace_root,
            Some(&request.collection_id),
            Some(&request.request.id),
        ) {
            errors.push(format!("{} runtime history: {error}", request.request.id));
        }
    }
    if let Err(error) = remove_collection_asset_files(
        &collection_path,
        &asset_files_to_delete.into_iter().collect::<Vec<_>>(),
    ) {
        errors.push(format!("request assets: {error}"));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "folder and requests were removed from the collection, but child cleanup failed: {}",
            errors.join("; ")
        ))
    }
}

fn find_tree_item<'a>(items: &'a [Value], item_id: &str) -> Option<&'a Value> {
    for item in items {
        if item.get("id").and_then(Value::as_str) == Some(item_id) {
            return Some(item);
        }
        if item.get("kind").and_then(Value::as_str) == Some("folder")
            && let Some(children) = item.get("items").and_then(Value::as_array)
            && let Some(found) = find_tree_item(children, item_id)
        {
            return Some(found);
        }
    }
    None
}

fn collect_folder_request_ids(folder: &Value, request_ids: &mut Vec<String>) -> Result<(), String> {
    let children = folder
        .get("items")
        .and_then(Value::as_array)
        .ok_or("collection folder is missing its items array")?;
    for child in children {
        match child.get("kind").and_then(Value::as_str) {
            Some("request") => request_ids.push(workspace::required_string(
                child,
                "id",
                "collection request item",
            )?),
            Some("folder") => collect_folder_request_ids(child, request_ids)?,
            _ => return Err("collection folder contains an unknown item kind".into()),
        }
    }
    Ok(())
}

fn collect_nested_folder_paths(
    folder: &Value,
    parent_path: &str,
    paths: &mut Vec<String>,
) -> Result<(), String> {
    for child in folder
        .get("items")
        .and_then(Value::as_array)
        .ok_or("collection folder is missing its items array")?
    {
        if child.get("kind").and_then(Value::as_str) == Some("folder") {
            let name = workspace::required_string(child, "name", "collection folder")?;
            let path = if parent_path.is_empty() {
                name
            } else {
                format!("{parent_path}/{name}")
            };
            paths.push(path.clone());
            collect_nested_folder_paths(child, &path, paths)?;
        }
    }
    Ok(())
}

fn collect_artifact_paths(
    collection_path: &Path,
    directory: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in
            fs::read_dir(&current).map_err(|error| format!("{}: {error}", current.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if kind.is_dir() {
                pending.push(path);
            } else {
                paths.push(
                    path.strip_prefix(collection_path)
                        .map_err(|error| error.to_string())?
                        .to_path_buf(),
                );
            }
        }
    }
    paths.sort();
    Ok(paths)
}

fn collection_asset_files_to_delete(
    collection_path: &Path,
    manifest: &Value,
    deleting_requests: &[SavedRequest],
) -> Result<Vec<PathBuf>, String> {
    let entries = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    let deleting_ids = deleting_requests
        .iter()
        .map(|request| request.id.as_str())
        .collect::<HashSet<_>>();
    let mut candidates = BTreeSet::new();
    for request in deleting_requests {
        let owned_root = collection_path.join("request-files").join(&request.id);
        match fs::symlink_metadata(&owned_root) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(format!(
                    "request asset path is not a directory inside the collection: {}",
                    owned_root.display()
                ));
            }
            Ok(_) => candidates.extend(collect_artifact_paths(collection_path, &owned_root)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", owned_root.display())),
        }
        for asset in collection_asset_references(request)? {
            if collection_asset_file_exists(collection_path, &asset)? {
                candidates.insert(asset);
            }
        }
    }

    let mut remaining_references = HashSet::new();
    for entry in entries {
        let request_id = workspace::required_string(entry, "id", "request index entry")?;
        if deleting_ids.contains(request_id.as_str()) {
            continue;
        }
        let request = workspace::load_collection_request(collection_path, &request_id)?;
        remaining_references.extend(collection_asset_references(&request)?);
    }

    let mut files = Vec::new();
    for relative in candidates {
        if !remaining_references.contains(&relative)
            && collection_asset_file_exists(collection_path, &relative)?
        {
            files.push(relative);
        }
    }
    Ok(files)
}

fn collection_asset_references(request: &SavedRequest) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let mut add = |reference: &crate::RequestFileReference| -> Result<(), String> {
        let crate::RequestFileReference::CollectionAsset { path } = reference else {
            return Ok(());
        };
        paths.push(normalize_collection_asset_path(path)?);
        Ok(())
    };
    match &request.body {
        crate::SavedRequestBody::BinaryFile { reference, .. } => add(reference)?,
        crate::SavedRequestBody::Multipart(parts) => {
            for part in parts {
                if let crate::MultipartFieldValue::File { reference, .. } = &part.value {
                    add(reference)?;
                }
            }
        }
        crate::SavedRequestBody::Empty
        | crate::SavedRequestBody::Raw { .. }
        | crate::SavedRequestBody::Graphql { .. }
        | crate::SavedRequestBody::FormUrlEncoded(_) => {}
    }
    Ok(paths)
}

fn normalize_collection_asset_path(path: &str) -> Result<PathBuf, String> {
    let relative = safe_relative_path(path)?;
    let components = relative.components().collect::<Vec<_>>();
    if components.len() < 2
        || !matches!(components.first(), Some(std::path::Component::Normal(root)) if *root == "request-files")
        || components
            .iter()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err("request contains an invalid collection asset reference".into());
    }
    Ok(components
        .iter()
        .fold(PathBuf::new(), |mut path, component| {
            if let std::path::Component::Normal(name) = component {
                path.push(name);
            }
            path
        }))
}

fn rewrite_collection_asset_references(
    value: &mut Value,
    replacements: &BTreeMap<PathBuf, PathBuf>,
) -> Result<(), String> {
    match value {
        Value::Object(object) => {
            if object.get("kind").and_then(Value::as_str) == Some("collection_asset")
                && let Some(path) = object.get("path").and_then(Value::as_str)
                && let Some(replacement) = replacements.get(&normalize_collection_asset_path(path)?)
            {
                object.insert(
                    "path".into(),
                    Value::String(path_to_forward_slashes(replacement)),
                );
            }
            for child in object.values_mut() {
                rewrite_collection_asset_references(child, replacements)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                rewrite_collection_asset_references(child, replacements)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn path_to_forward_slashes(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn unique_asset_file_name(directory: &Path, original: &str) -> Result<String, String> {
    let original_path = Path::new(original);
    let stem = original_path
        .file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .ok_or("request asset has an invalid file name")?;
    let extension = original_path.extension().and_then(|value| value.to_str());
    let candidate = |suffix: Option<u32>| match (suffix, extension) {
        (None, _) => original.to_owned(),
        (Some(suffix), Some(extension)) => format!("{stem}-{suffix}.{extension}"),
        (Some(suffix), None) => format!("{stem}-{suffix}"),
    };
    let first = candidate(None);
    if !directory.join(&first).exists() {
        return Ok(first);
    }
    for suffix in 2_u32.. {
        let name = candidate(Some(suffix));
        if !directory.join(&name).exists() {
            return Ok(name);
        }
    }
    Err("too many request assets with the same file name".into())
}

fn collection_asset_file_exists(collection_path: &Path, relative: &Path) -> Result<bool, String> {
    let parts = relative.components().collect::<Vec<_>>();
    if parts.len() < 2
        || !matches!(parts.first(), Some(std::path::Component::Normal(root)) if *root == "request-files")
        || parts
            .iter()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err("request contains an invalid collection asset path".into());
    }
    let assets_root = collection_path.join("request-files");
    let canonical_assets_root = match fs::canonicalize(&assets_root) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("{}: {error}", assets_root.display())),
    };
    let path = collection_path.join(relative);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if metadata.is_dir() {
        return Err(format!(
            "request asset path is a directory: {}",
            path.display()
        ));
    }
    let parent = path.parent().ok_or("request asset path has no parent")?;
    let canonical_parent =
        fs::canonicalize(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    if !canonical_parent.starts_with(&canonical_assets_root) {
        return Err(format!(
            "request asset path escapes request-files: {}",
            path.display()
        ));
    }
    if metadata.is_file() || metadata.file_type().is_symlink() {
        Ok(true)
    } else {
        Err(format!(
            "request asset is not a regular file: {}",
            path.display()
        ))
    }
}

fn remove_collection_asset_files(collection_path: &Path, files: &[PathBuf]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let manifest = read_collection_manifest(&collection_path.join("collection.json"))?;
    let remaining_requests = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    let mut remaining_references = HashSet::new();
    for entry in remaining_requests {
        let request_id = workspace::required_string(entry, "id", "request index entry")?;
        let request = workspace::load_collection_request(collection_path, &request_id)?;
        remaining_references.extend(collection_asset_references(&request)?);
    }
    let mut errors = Vec::new();
    for relative in files {
        if remaining_references.contains(relative)
            || !collection_asset_file_exists(collection_path, relative)?
        {
            continue;
        }
        let path = collection_path.join(relative);
        if let Err(error) = fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            errors.push(format!("{}: {error}", path.display()));
            continue;
        }
        let assets_root = collection_path.join("request-files");
        let mut parent = path.parent();
        while let Some(directory) = parent {
            if directory == assets_root {
                break;
            }
            match fs::symlink_metadata(directory) {
                Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
                _ => break,
            }
            let is_empty = fs::read_dir(directory)
                .map_err(|error| format!("{}: {error}", directory.display()))?
                .next()
                .is_none();
            if !is_empty || fs::remove_dir(directory).is_err() {
                break;
            }
            parent = directory.parent();
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Reorders a request in the collection index using a zero-based position.
pub fn reorder_collection_request(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    new_position: usize,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_collection_manifest(&manifest_path)?;
    crate::collection_folders::ensure_collection_tree(&mut manifest)?;
    let original_manifest = manifest.clone();
    let entries = requests_mut(&mut manifest)?;
    if new_position >= entries.len() {
        return Err(format!(
            "request position {} is outside the collection order",
            new_position + 1
        ));
    }
    let current_position = entries
        .iter()
        .position(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id))
        .ok_or_else(|| format!("request `{request_id}` is not indexed in this collection"))?;
    if current_position == new_position {
        return Ok(());
    }
    let request = entries.remove(current_position);
    entries.insert(new_position, request);
    crate::collection_folders::reorder_flat_collection_request(
        &mut manifest,
        request_id,
        new_position,
    )?;
    if read_collection_manifest(&manifest_path)? != original_manifest {
        return Err("collection changed while reordering request; retry".into());
    }
    workspace::atomic_write_json(&manifest_path, &manifest)
}

/// Moves an indexed request between collections while retaining its stable ID.
pub fn move_collection_request(
    source_collection_path: impl AsRef<Path>,
    destination_collection_path: impl AsRef<Path>,
    request_id: &str,
) -> Result<SavedRequest, String> {
    let source_collection = fs::canonicalize(source_collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", source_collection_path.as_ref().display()))?;
    let destination_collection =
        fs::canonicalize(destination_collection_path.as_ref()).map_err(|error| {
            format!(
                "{}: {error}",
                destination_collection_path.as_ref().display()
            )
        })?;
    if source_collection == destination_collection {
        return Err("source and destination collections are the same".into());
    }
    let _source_lock = crate::storage_lock::collection_write_lock(&source_collection)?;
    let _destination_lock = crate::storage_lock::collection_write_lock(&destination_collection)?;

    let source = workspace::load_collection_request(&source_collection, request_id)?;
    let expected: Value = serde_json::from_str(&source.snapshot)
        .map_err(|error| format!("invalid saved request snapshot: {error}"))?;
    let source_manifest_path = source_collection.join("collection.json");
    let destination_manifest_path = destination_collection.join("collection.json");
    let mut source_manifest = read_collection_manifest(&source_manifest_path)?;
    let mut destination_manifest = read_collection_manifest(&destination_manifest_path)?;
    let original_source_manifest = source_manifest.clone();
    let original_destination_manifest = destination_manifest.clone();
    let source_asset_files_to_delete = collection_asset_files_to_delete(
        &source_collection,
        &original_source_manifest,
        std::slice::from_ref(&source),
    )?;
    let source_entries = requests_mut(&mut source_manifest)?;
    let source_index = source_entries
        .iter()
        .position(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id))
        .ok_or_else(|| format!("request `{request_id}` is no longer indexed"))?;
    let source_entry = source_entries[source_index].clone();
    let source_file = workspace::required_string(&source_entry, "file", "request index entry")?;
    let source_relative = safe_relative_path(&source_file)?;
    let source_request_path = source_collection.join(source_relative);
    let resolved_source_request = fs::canonicalize(&source_request_path)
        .map_err(|error| format!("{}: {error}", source_request_path.display()))?;
    if !resolved_source_request.starts_with(&source_collection) {
        return Err("request path escapes source collection".into());
    }
    if workspace::read_json(&resolved_source_request)? != expected {
        return Err("request changed on disk since it was opened; reload before moving".into());
    }

    let destination_has_id = requests_mut(&mut destination_manifest)?
        .iter()
        .any(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id));
    if destination_has_id {
        return Err(format!(
            "destination collection already has request ID `{request_id}`"
        ));
    }

    let destination_requests = destination_collection.join("requests");
    fs::create_dir_all(&destination_requests)
        .map_err(|error| format!("{}: {error}", destination_requests.display()))?;
    let destination_requests = fs::canonicalize(&destination_requests)
        .map_err(|error| format!("{}: {error}", destination_requests.display()))?;
    if !destination_requests.starts_with(&destination_collection) {
        return Err("requests directory escapes destination collection".into());
    }
    let destination_request_path = destination_requests.join(format!("{request_id}.json"));
    if destination_request_path.exists() {
        return Err(format!(
            "destination request file already exists: {}",
            destination_request_path.display()
        ));
    }

    let source_assets = source_collection.join("request-files").join(request_id);
    let destination_assets = destination_collection
        .join("request-files")
        .join(request_id);
    if destination_assets.exists() {
        return Err(format!(
            "destination request asset directory already exists: {}",
            destination_assets.display()
        ));
    }
    let request_asset_root = Path::new("request-files").join(request_id);
    let external_asset_references = collection_asset_references(&source)?
        .into_iter()
        .filter(|path| !path.starts_with(&request_asset_root))
        .filter_map(
            |path| match collection_asset_file_exists(&source_collection, &path) {
                Ok(true) => Some(Ok(path)),
                Ok(false) => None,
                Err(error) => Some(Err(error)),
            },
        )
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut staged_assets = if source_assets.exists() {
        let resolved_assets = fs::canonicalize(&source_assets)
            .map_err(|error| format!("{}: {error}", source_assets.display()))?;
        if !resolved_assets.starts_with(&source_collection) || !resolved_assets.is_dir() {
            return Err("request asset directory is invalid or escapes source collection".into());
        }
        let destination_assets_root = destination_collection.join("request-files");
        fs::create_dir_all(&destination_assets_root)
            .map_err(|error| format!("{}: {error}", destination_assets_root.display()))?;
        let resolved_assets_root = fs::canonicalize(&destination_assets_root)
            .map_err(|error| format!("{}: {error}", destination_assets_root.display()))?;
        if !resolved_assets_root.starts_with(&destination_collection) {
            return Err("request-files directory escapes destination collection".into());
        }
        let stage = resolved_assets_root.join(format!(
            ".move-{request_id}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        if let Err(error) = copy_directory(&resolved_assets, &stage) {
            remove_staged_assets(Some(&stage));
            return Err(error);
        }
        Some(stage)
    } else {
        None
    };

    let mut asset_replacements = BTreeMap::new();
    if !external_asset_references.is_empty() {
        if staged_assets.is_none() {
            let destination_assets_root = destination_collection.join("request-files");
            fs::create_dir_all(&destination_assets_root)
                .map_err(|error| format!("{}: {error}", destination_assets_root.display()))?;
            let resolved_assets_root = fs::canonicalize(&destination_assets_root)
                .map_err(|error| format!("{}: {error}", destination_assets_root.display()))?;
            if !resolved_assets_root.starts_with(&destination_collection) {
                return Err("request-files directory escapes destination collection".into());
            }
            let stage = resolved_assets_root.join(format!(
                ".move-{request_id}-{}",
                uuid::Uuid::new_v4().simple()
            ));
            fs::create_dir(&stage).map_err(|error| format!("{}: {error}", stage.display()))?;
            staged_assets = Some(stage);
        }
        let copy_result = (|| -> Result<(), String> {
            let stage = staged_assets
                .as_ref()
                .ok_or("request asset staging directory is unavailable")?;
            for source_relative in external_asset_references {
                let source_path = source_collection.join(&source_relative);
                let metadata = fs::symlink_metadata(&source_path)
                    .map_err(|error| format!("{}: {error}", source_path.display()))?;
                if !metadata.is_file() || metadata.file_type().is_symlink() {
                    return Err(format!(
                        "request asset must be a regular file, not a symlink: {}",
                        source_path.display()
                    ));
                }
                let original_name = source_relative
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or("request asset has an invalid file name")?;
                let destination_name = unique_asset_file_name(stage, original_name)?;
                let destination_file = stage.join(&destination_name);
                fs::copy(&source_path, &destination_file)
                    .map_err(|error| format!("{}: {error}", destination_file.display()))?;
                asset_replacements
                    .insert(source_relative, request_asset_root.join(destination_name));
            }
            Ok(())
        })();
        if let Err(error) = copy_result {
            remove_staged_assets(staged_assets.as_deref());
            return Err(error);
        }
    }

    let mut payload = expected.clone();
    if let Err(error) = rewrite_collection_asset_references(&mut payload, &asset_replacements) {
        remove_staged_assets(staged_assets.as_deref());
        return Err(error);
    }
    let mut destination_entry = source_entry;
    destination_entry["file"] = Value::String(format!("requests/{request_id}.json"));
    requests_mut(&mut destination_manifest)?.push(destination_entry);
    append_collection_tree_request(&mut destination_manifest, request_id)?;

    if let Err(error) = workspace::atomic_create_json(&destination_request_path, &payload) {
        remove_staged_assets(staged_assets.as_deref());
        return Err(error);
    }
    if let Some(stage) = &staged_assets
        && let Err(error) = fs::rename(stage, &destination_assets)
    {
        let _ = fs::remove_file(&destination_request_path);
        remove_staged_assets(Some(stage));
        return Err(format!("{}: {error}", destination_assets.display()));
    }
    let current_destination_manifest = match read_collection_manifest(&destination_manifest_path) {
        Ok(manifest) => manifest,
        Err(error) => {
            let cleanup = cleanup_destination_files(
                &destination_request_path,
                &destination_assets,
                staged_assets.is_some(),
            );
            return Err(merge_cleanup_error(error, cleanup));
        }
    };
    if current_destination_manifest != original_destination_manifest {
        let cleanup = cleanup_destination_files(
            &destination_request_path,
            &destination_assets,
            staged_assets.is_some(),
        );
        return Err(merge_cleanup_error(
            "destination collection changed while moving request; retry".into(),
            cleanup,
        ));
    }
    if let Err(error) =
        workspace::atomic_write_json(&destination_manifest_path, &destination_manifest)
    {
        let cleanup = cleanup_destination_files(
            &destination_request_path,
            &destination_assets,
            staged_assets.is_some(),
        );
        return Err(merge_cleanup_error(error, cleanup));
    }

    let source_is_unchanged = (|| -> Result<bool, String> {
        Ok(
            read_collection_manifest(&source_manifest_path)? == original_source_manifest
                && workspace::read_json(&resolved_source_request)? == expected,
        )
    })();
    let source_is_unchanged = match source_is_unchanged {
        Ok(unchanged) => unchanged,
        Err(error) => {
            let rollback = rollback_destination(
                &destination_manifest_path,
                &original_destination_manifest,
                &destination_request_path,
                &destination_assets,
                staged_assets.is_some(),
            );
            return Err(merge_cleanup_error(error, rollback));
        }
    };
    if !source_is_unchanged {
        let rollback = rollback_destination(
            &destination_manifest_path,
            &original_destination_manifest,
            &destination_request_path,
            &destination_assets,
            staged_assets.is_some(),
        );
        return match rollback {
            Ok(()) => Err("source request or collection changed while moving; retry".into()),
            Err(rollback_error) => Err(format!(
                "source request or collection changed while moving; destination rollback failed: {rollback_error}"
            )),
        };
    }
    remove_collection_tree_item(&mut source_manifest, request_id)?;
    requests_mut(&mut source_manifest)?.remove(source_index);
    if let Err(error) = workspace::atomic_write_json(&source_manifest_path, &source_manifest) {
        let rollback = rollback_destination(
            &destination_manifest_path,
            &original_destination_manifest,
            &destination_request_path,
            &destination_assets,
            staged_assets.is_some(),
        );
        return Err(merge_cleanup_error(error, rollback));
    }

    fs::remove_file(&resolved_source_request).map_err(|error| {
        format!(
            "request moved, but source file cleanup failed at {}: {error}",
            resolved_source_request.display()
        )
    })?;
    if let Err(error) =
        remove_collection_asset_files(&source_collection, &source_asset_files_to_delete)
    {
        return Err(format!(
            "request moved, but source asset cleanup failed: {error}"
        ));
    }
    workspace::load_collection_request(&destination_collection, request_id)
}

fn read_collection_manifest(path: &Path) -> Result<Value, String> {
    let value = workspace::read_json(path)?;
    if value.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err(format!("{} has an unsupported kind", path.display()));
    }
    Ok(value)
}

fn requests_mut(manifest: &mut Value) -> Result<&mut Vec<Value>, String> {
    manifest
        .get_mut("requests")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "collection.json is missing its requests array".into())
}

fn safe_relative_path(path: &str) -> Result<PathBuf, String> {
    let path = Path::new(path);
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err("request index contains an unsafe file path".into());
    }
    Ok(path.to_path_buf())
}

fn copy_directory(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir(destination).map_err(|error| format!("{}: {error}", destination.display()))?;
    for entry in fs::read_dir(source).map_err(|error| format!("{}: {error}", source.display()))? {
        let entry = entry.map_err(|error| error.to_string())?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|error| format!("{}: {error}", source_path.display()))?;
        if kind.is_dir() {
            copy_directory(&source_path, &destination_path)?;
        } else if kind.is_file() {
            fs::copy(&source_path, &destination_path)
                .map_err(|error| format!("{}: {error}", destination_path.display()))?;
        } else {
            return Err(format!(
                "unsupported file in request assets: {}",
                source_path.display()
            ));
        }
    }
    Ok(())
}

fn remove_staged_assets(path: Option<&Path>) {
    if let Some(path) = path {
        let _ = fs::remove_dir_all(path);
    }
}

fn rollback_destination(
    manifest_path: &Path,
    original_manifest: &Value,
    request_path: &Path,
    asset_path: &Path,
    has_assets: bool,
) -> Result<(), String> {
    workspace::atomic_write_json(manifest_path, original_manifest)?;
    cleanup_destination_files(request_path, asset_path, has_assets)
}

fn cleanup_destination_files(
    request_path: &Path,
    asset_path: &Path,
    has_assets: bool,
) -> Result<(), String> {
    let mut errors = Vec::new();
    if let Err(error) = fs::remove_file(request_path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        errors.push(format!("{}: {error}", request_path.display()));
    }
    if has_assets
        && let Err(error) = fs::remove_dir_all(asset_path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        errors.push(format!("{}: {error}", asset_path.display()));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn merge_cleanup_error(primary: String, cleanup: Result<(), String>) -> String {
    match cleanup {
        Ok(()) => primary,
        Err(cleanup_error) => format!("{primary}; rollback/cleanup also failed: {cleanup_error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RequestChildKind, delete_collection_folder, delete_collection_request,
        move_collection_request, preview_collection_folder_deletion,
        preview_collection_request_deletion, reorder_collection_request,
    };
    use crate::workspace;
    use crate::{
        ExecutionHistoryResult, ExecutionHistorySummary, NameValue, RequestFileReference,
        SavedRequest, SavedRequestBody, create_collection, create_collection_folder,
        duplicate_collection_request, list_execution_history, load_collection_request,
        record_execution_history, save_collection_request,
    };
    use std::{
        fs,
        path::Path,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn moves_saved_request_and_owned_assets_between_collections() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-move-request-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = create_collection(&root, "Source").unwrap();
        let occupied = create_collection(&root, "Occupied").unwrap();
        let destination = create_collection(&root, "Destination").unwrap();
        let request = SavedRequest {
            id: "saved-item".into(),
            name: "Saved item".into(),
            description: String::new(),
            tags: vec!["portable".into()],
            method: "POST".into(),
            url: "https://example.test/items".into(),
            query_params: vec![NameValue::new("mode", "fast")],
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Multipart(vec![
                crate::MultipartField {
                    name: "owned".into(),
                    enabled: true,
                    value: crate::MultipartFieldValue::File {
                        reference: RequestFileReference::CollectionAsset {
                            path: "request-files/saved-item/payload.bin".into(),
                        },
                        content_type: Some("application/octet-stream".into()),
                    },
                    headers: Vec::new(),
                },
                crate::MultipartField {
                    name: "shared-path".into(),
                    enabled: true,
                    value: crate::MultipartFieldValue::File {
                        reference: RequestFileReference::CollectionAsset {
                            path: "request-files/shared/external.bin".into(),
                        },
                        content_type: Some("application/octet-stream".into()),
                    },
                    headers: Vec::new(),
                },
            ]),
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
        save_collection_request(&source.path, &request, None).unwrap();
        fs::create_dir_all(source.path.join("request-files/saved-item")).unwrap();
        fs::write(
            source.path.join("request-files/saved-item/payload.bin"),
            b"payload",
        )
        .unwrap();
        fs::create_dir_all(source.path.join("request-files/shared")).unwrap();
        fs::write(
            source.path.join("request-files/shared/external.bin"),
            b"external payload",
        )
        .unwrap();
        let duplicate =
            duplicate_collection_request(&source.path, "saved-item", "Saved item copy").unwrap();
        save_collection_request(&occupied.path, &request, None).unwrap();
        assert!(move_collection_request(&source.path, &occupied.path, "saved-item").is_err());
        assert!(load_collection_request(&source.path, "saved-item").is_ok());

        let moved = move_collection_request(&source.path, &destination.path, "saved-item").unwrap();
        assert_eq!(moved.id, "saved-item");
        assert_eq!(moved.name, "Saved item");
        assert_eq!(moved.tags, ["portable"]);
        assert_eq!(moved.query_params, [NameValue::new("mode", "fast")]);
        let SavedRequestBody::Multipart(parts) = &moved.body else {
            panic!("moved request should retain its multipart body");
        };
        let crate::MultipartFieldValue::File {
            reference:
                RequestFileReference::CollectionAsset {
                    path: external_path,
                },
            ..
        } = &parts[1].value
        else {
            panic!("external asset reference should remain a file part");
        };
        assert_eq!(external_path, "request-files/saved-item/external.bin");
        assert_eq!(
            fs::read(
                destination
                    .path
                    .join("request-files/saved-item/payload.bin")
            )
            .unwrap(),
            b"payload"
        );
        assert_eq!(
            fs::read(destination.path.join(external_path)).unwrap(),
            b"external payload"
        );
        assert_eq!(
            fs::read(source.path.join("request-files/saved-item/payload.bin")).unwrap(),
            b"payload"
        );
        assert_eq!(
            load_collection_request(&source.path, &duplicate.id)
                .unwrap()
                .id,
            duplicate.id
        );
        assert!(!source.path.join("requests/saved-item.json").exists());
        assert!(load_collection_request(&destination.path, "saved-item").is_ok());
        let duplicate_preview =
            preview_collection_request_deletion(&root, &source.path, &duplicate.id).unwrap();
        delete_collection_request(&source.path, &duplicate_preview).unwrap();
        assert!(
            !source
                .path
                .join("request-files/saved-item/payload.bin")
                .exists()
        );
        assert!(
            !source
                .path
                .join("request-files/shared/external.bin")
                .exists()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reorders_requests_only_in_the_collection_index() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-reorder-request-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Order").unwrap();
        for id in ["first", "second", "third"] {
            let request = SavedRequest {
                id: id.into(),
                name: id.into(),
                description: String::new(),
                tags: Vec::new(),
                method: "GET".into(),
                url: format!("https://example.test/{id}"),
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
            crate::save_collection_request(&collection.path, &request, None).unwrap();
        }
        let original_request = fs::read(collection.path.join("requests/second.json")).unwrap();
        reorder_collection_request(&collection.path, "third", 0).unwrap();
        let manifest = workspace::read_json(&collection.path.join("collection.json")).unwrap();
        let ids = manifest["requests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["third", "first", "second"]);
        assert_eq!(
            fs::read(collection.path.join("requests/second.json")).unwrap(),
            original_request
        );
        assert!(reorder_collection_request(&collection.path, "first", 3).is_err());
        assert!(reorder_collection_request(&collection.path, "missing", 0).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn previews_and_deletes_all_request_owned_artifacts() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-delete-request-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Delete").unwrap();
        let request = SavedRequest {
            id: "remove-me".into(),
            name: "Remove me".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/items".into(),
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
        for (directory, file) in [
            ("request-files", "payload.bin"),
            ("responses", "latest.response.json"),
            ("history", "run.execution.json"),
            ("examples", "success.example.json"),
        ] {
            let folder = collection.path.join(directory).join(&request.id);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(file), b"child artifact").unwrap();
        }
        crate::set_execution_history_retention(
            &root,
            &crate::ExecutionHistoryRetention {
                max_age_days: None,
                ..Default::default()
            },
        )
        .unwrap();
        record_execution_history(
            &root,
            &collection.id,
            &request.id,
            ExecutionHistorySummary {
                execution_id: "runtime-run".into(),
                executed_at: "2026-11-24T00:00:00.000Z".into(),
                environment_id: None,
                duration_ms: Some(5),
                result: ExecutionHistoryResult::Response,
                status_code: Some(200),
                size_bytes: 0,
            },
        )
        .unwrap();

        let preview =
            preview_collection_request_deletion(&root, &collection.path, "remove-me").unwrap();
        assert_eq!(preview.child_count(), 5);
        assert!(
            preview
                .children
                .iter()
                .any(|child| child.kind == RequestChildKind::RequestFile)
        );
        assert!(
            preview
                .children
                .iter()
                .any(|child| child.kind == RequestChildKind::LatestResponse)
        );
        assert!(
            preview
                .children
                .iter()
                .any(|child| child.kind == RequestChildKind::HistoryEntry)
        );
        assert!(
            preview
                .children
                .iter()
                .any(|child| child.kind == RequestChildKind::ResponseExample)
        );
        delete_collection_request(&collection.path, &preview).unwrap();
        assert!(load_collection_request(&collection.path, "remove-me").is_err());
        for directory in ["request-files", "responses", "history", "examples"] {
            assert!(!collection.path.join(directory).join("remove-me").exists());
        }
        assert!(
            list_execution_history(&root, Some(&collection.id), Some("remove-me"))
                .unwrap()
                .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_a_request_preserves_shared_assets_until_the_last_reference_is_removed() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-delete-shared-asset-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Shared asset").unwrap();
        let request = SavedRequest {
            id: "upload".into(),
            name: "Upload".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::BinaryFile {
                reference: RequestFileReference::CollectionAsset {
                    path: "request-files/upload/payload.bin".into(),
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
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let asset = collection.path.join("request-files/upload/payload.bin");
        fs::create_dir_all(asset.parent().unwrap()).unwrap();
        fs::write(&asset, b"still used by the duplicate").unwrap();
        let duplicate =
            duplicate_collection_request(&collection.path, "upload", "Upload copy").unwrap();
        assert_eq!(duplicate.id, "upload-copy");

        let original_preview =
            preview_collection_request_deletion(&root, &collection.path, "upload").unwrap();
        assert!(
            original_preview
                .children
                .iter()
                .all(|child| child.path != Path::new("request-files/upload/payload.bin"))
        );
        delete_collection_request(&collection.path, &original_preview).unwrap();
        assert_eq!(fs::read(&asset).unwrap(), b"still used by the duplicate");

        let duplicate_preview =
            preview_collection_request_deletion(&root, &collection.path, "upload-copy").unwrap();
        assert!(duplicate_preview.children.iter().any(|child| {
            child.kind == RequestChildKind::RequestFile
                && child.path == Path::new("request-files/upload/payload.bin")
        }));
        delete_collection_request(&collection.path, &duplicate_preview).unwrap();
        assert!(!asset.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn request_deletion_rejects_a_preview_when_a_shared_asset_is_added() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-delete-shared-asset-stale-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Shared asset stale preview").unwrap();
        let request = SavedRequest {
            id: "upload".into(),
            name: "Upload".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::BinaryFile {
                reference: RequestFileReference::CollectionAsset {
                    path: "request-files/upload/payload.bin".into(),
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
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let asset = collection.path.join("request-files/upload/payload.bin");
        fs::create_dir_all(asset.parent().unwrap()).unwrap();
        fs::write(&asset, b"shared after preview").unwrap();
        let preview =
            preview_collection_request_deletion(&root, &collection.path, "upload").unwrap();
        assert!(preview.children.iter().any(|child| {
            child.kind == RequestChildKind::RequestFile
                && child.path == Path::new("request-files/upload/payload.bin")
        }));

        duplicate_collection_request(&collection.path, "upload", "Upload copy").unwrap();
        assert!(delete_collection_request(&collection.path, &preview).is_err());
        assert!(load_collection_request(&collection.path, "upload").is_ok());
        assert_eq!(fs::read(&asset).unwrap(), b"shared after preview");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_a_folder_removes_assets_shared_only_by_requests_in_that_folder() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-delete-folder-shared-asset-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Shared folder asset").unwrap();
        let folder_id = create_collection_folder(&collection.path, None, "Uploads").unwrap();
        let request = SavedRequest {
            id: "upload".into(),
            name: "Upload".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::BinaryFile {
                reference: RequestFileReference::CollectionAsset {
                    path: "request-files/upload/payload.bin".into(),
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
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        crate::move_collection_request_to_folder(&collection.path, "upload", Some(&folder_id))
            .unwrap();
        let asset = collection.path.join("request-files/upload/payload.bin");
        fs::create_dir_all(asset.parent().unwrap()).unwrap();
        fs::write(&asset, b"folder scoped asset").unwrap();
        duplicate_collection_request(&collection.path, "upload", "Upload copy").unwrap();

        let preview =
            preview_collection_folder_deletion(&root, &collection.path, &folder_id).unwrap();
        assert_eq!(preview.request_count(), 2);
        assert_eq!(preview.child_count(), 1);
        delete_collection_folder(&collection.path, &preview).unwrap();
        assert!(!asset.exists());
        assert!(load_collection_request(&collection.path, "upload").is_err());
        assert!(load_collection_request(&collection.path, "upload-copy").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_a_folder_preserves_assets_referenced_outside_its_tree() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-delete-folder-external-asset-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "External asset reference").unwrap();
        let folder_id = create_collection_folder(&collection.path, None, "Uploads").unwrap();
        let request = SavedRequest {
            id: "upload".into(),
            name: "Upload".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::BinaryFile {
                reference: RequestFileReference::CollectionAsset {
                    path: "request-files/upload/payload.bin".into(),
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
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        crate::move_collection_request_to_folder(&collection.path, "upload", Some(&folder_id))
            .unwrap();
        let asset = collection.path.join("request-files/upload/payload.bin");
        fs::create_dir_all(asset.parent().unwrap()).unwrap();
        fs::write(&asset, b"used outside the folder").unwrap();
        let duplicate =
            duplicate_collection_request(&collection.path, "upload", "Upload copy").unwrap();
        crate::move_collection_request_to_folder(&collection.path, &duplicate.id, None).unwrap();

        let preview =
            preview_collection_folder_deletion(&root, &collection.path, &folder_id).unwrap();
        assert_eq!(preview.request_count(), 1);
        assert_eq!(preview.child_count(), 0);
        delete_collection_folder(&collection.path, &preview).unwrap();
        assert_eq!(fs::read(&asset).unwrap(), b"used outside the folder");
        assert!(load_collection_request(&collection.path, &duplicate.id).is_ok());

        let duplicate_preview =
            preview_collection_request_deletion(&root, &collection.path, &duplicate.id).unwrap();
        delete_collection_request(&collection.path, &duplicate_preview).unwrap();
        assert!(!asset.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folder_preview_and_deletion_include_nested_requests_and_owned_data() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-delete-folder-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Folder delete").unwrap();
        let folder_id = create_collection_folder(&collection.path, None, "Auth").unwrap();
        let nested_id =
            create_collection_folder(&collection.path, Some(&folder_id), "Login").unwrap();
        for id in ["sign-in", "refresh"] {
            let request = SavedRequest {
                id: id.into(),
                name: id.into(),
                description: String::new(),
                tags: Vec::new(),
                method: "GET".into(),
                url: format!("https://example.test/{id}"),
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
            let artifact = collection.path.join("examples").join(id);
            fs::create_dir_all(&artifact).unwrap();
            fs::write(artifact.join("example.json"), b"example").unwrap();
        }
        crate::move_collection_request_to_folder(&collection.path, "sign-in", Some(&nested_id))
            .unwrap();
        crate::move_collection_request_to_folder(&collection.path, "refresh", Some(&folder_id))
            .unwrap();

        let preview =
            preview_collection_folder_deletion(&root, &collection.path, &folder_id).unwrap();
        assert_eq!(preview.folder_name, "Auth");
        assert_eq!(preview.nested_folders, ["Login"]);
        assert_eq!(preview.request_count(), 2);
        assert_eq!(preview.child_count(), 2);
        delete_collection_folder(&collection.path, &preview).unwrap();

        assert!(load_collection_request(&collection.path, "sign-in").is_err());
        assert!(load_collection_request(&collection.path, "refresh").is_err());
        assert!(!collection.path.join("examples/sign-in").exists());
        assert!(!collection.path.join("examples/refresh").exists());
        let manifest = workspace::read_json(&collection.path.join("collection.json")).unwrap();
        assert!(manifest["requests"].as_array().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deletion_rejects_a_stale_preview() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-delete-conflict-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Delete conflict").unwrap();
        let request = SavedRequest {
            id: "request-one".into(),
            name: "Request one".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/items".into(),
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
        let preview =
            preview_collection_request_deletion(&root, &collection.path, "request-one").unwrap();
        fs::write(
            collection.path.join("requests/request-one.json"),
            r#"{"kind":"request","schema_version":1,"id":"request-one","name":"Changed","request":{"method":"GET","url":"https://example.test/changed","query_params":[],"headers":[],"body":{"kind":"empty"}}}"#,
        )
        .unwrap();
        assert!(delete_collection_request(&collection.path, &preview).is_err());
        assert!(collection.path.join("requests/request-one.json").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

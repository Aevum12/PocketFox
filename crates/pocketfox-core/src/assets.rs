use crate::{
    CollectionAvailability, ExampleBody, MultipartFieldValue, SavedRequestBody,
    list_response_examples, load_collection_request, open_workspace,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Component, Path},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkspaceAssetKind {
    RequestFile,
    ResponseExampleBody,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WorkspaceAssetStatus {
    Available,
    #[default]
    Missing,
    Unsafe,
    IntegrityMismatch,
    Unreadable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceAssetUsage {
    pub request_id: String,
    pub request_name: String,
    pub description: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceAsset {
    pub collection_id: String,
    pub collection_name: String,
    pub path: String,
    pub kind: WorkspaceAssetKind,
    pub status: WorkspaceAssetStatus,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    pub usages: Vec<WorkspaceAssetUsage>,
}

#[derive(Default)]
struct AssetEntry {
    kind: Option<WorkspaceAssetKind>,
    status: WorkspaceAssetStatus,
    size_bytes: Option<u64>,
    sha256: Option<String>,
    expected_integrity: Option<(u64, String)>,
    usages: Vec<WorkspaceAssetUsage>,
}

/// Lists collection-owned request files and saved response-example body assets.
/// Paths are collection-relative; local runtime file paths are never exposed.
pub fn list_workspace_assets(
    workspace_root: impl AsRef<Path>,
) -> Result<Vec<WorkspaceAsset>, String> {
    let workspace = open_workspace(workspace_root)?;
    let mut assets = Vec::new();
    for collection in &workspace.collections {
        if collection.availability != CollectionAvailability::Available {
            continue;
        }
        assets.extend(list_collection_assets(collection)?);
    }
    assets.sort_by(|left, right| {
        (&left.collection_id, &left.path).cmp(&(&right.collection_id, &right.path))
    });
    Ok(assets)
}

/// Restores a missing collection-owned asset at its existing collection-relative path.
/// Response-example bodies must match the checksum and size recorded in their metadata.
pub fn restore_missing_workspace_asset(
    workspace_root: impl AsRef<Path>,
    collection_id: &str,
    asset_path: &str,
    source_file: impl AsRef<Path>,
    confirm_large_file: bool,
) -> Result<(), String> {
    let workspace = open_workspace(workspace_root)?;
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` was not found"))?;
    let _write_lock = crate::storage_lock::collection_write_lock(&collection.path)?;
    if collection.availability != CollectionAvailability::Available {
        return Err("collection is unavailable".into());
    }
    let asset = list_collection_assets(collection)?
        .into_iter()
        .find(|asset| asset.path == asset_path)
        .ok_or_else(|| "asset reference was not found in this collection".to_owned())?;
    if asset.status != WorkspaceAssetStatus::Missing {
        return Err("only a missing asset can be restored".into());
    }

    let relative = validated_asset_relative_path(asset_path, asset.kind)?;
    let source = canonical_regular_file(source_file.as_ref())?;
    enforce_large_file_confirmation(&workspace.root, &source, confirm_large_file)?;
    let expected_integrity = if asset.kind == WorkspaceAssetKind::ResponseExampleBody {
        let components = relative.components().collect::<Vec<_>>();
        let request_id = components[1].as_os_str().to_string_lossy();
        let example_id = components[2].as_os_str().to_string_lossy();
        let example = crate::load_response_example(&collection.path, &request_id, &example_id)?;
        let ExampleBody::Asset {
            file,
            sha256,
            size_bytes,
        } = example.response.body
        else {
            return Err("response example no longer contains a file asset".into());
        };
        let relative_file = components[3..]
            .iter()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if file != relative_file {
            return Err("response example asset path does not match its metadata".into());
        }
        let (size, hash) = sha256_file(&source)?;
        if size != size_bytes || hash != sha256 {
            return Err("selected file does not match the response example checksum".into());
        }
        Some((size_bytes, sha256))
    } else {
        None
    };

    let collection_root = fs::canonicalize(&collection.path)
        .map_err(|error| format!("{}: {error}", collection.path.display()))?;
    let target = ensure_asset_parent(&collection_root, &relative)?
        .join(relative.file_name().ok_or("asset path has no file name")?);
    let actual_integrity = copy_file_exclusive(&source, &target)?;
    if let Some((expected_size, expected_hash)) = expected_integrity
        && actual_integrity != (expected_size, expected_hash)
    {
        let _ = fs::remove_file(&target);
        return Err("restored response example body failed its checksum check".into());
    }
    Ok(())
}

/// Explicitly copies a local file into a collection-owned request-files path.
/// The source path is used only for this call and is never stored in the workspace.
pub fn add_workspace_asset(
    workspace_root: impl AsRef<Path>,
    collection_id: &str,
    asset_path: &str,
    source_file: impl AsRef<Path>,
    confirm_large_file: bool,
) -> Result<(), String> {
    let workspace = open_workspace(workspace_root)?;
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` was not found"))?;
    let _write_lock = crate::storage_lock::collection_write_lock(&collection.path)?;
    if collection.availability != CollectionAvailability::Available {
        return Err("collection is unavailable".into());
    }
    let relative = validated_asset_relative_path(asset_path, WorkspaceAssetKind::RequestFile)?;
    let source = canonical_regular_file(source_file.as_ref())?;
    enforce_large_file_confirmation(&workspace.root, &source, confirm_large_file)?;
    let collection_root = fs::canonicalize(&collection.path)
        .map_err(|error| format!("{}: {error}", collection.path.display()))?;
    let target = ensure_asset_parent(&collection_root, &relative)?
        .join(relative.file_name().ok_or("asset path has no file name")?);
    copy_file_exclusive(&source, &target)?;
    Ok(())
}

/// Moves a request file within its collection and updates every saved request reference.
pub fn move_workspace_asset(
    workspace_root: impl AsRef<Path>,
    collection_id: &str,
    source_path: &str,
    destination_path: &str,
) -> Result<Vec<String>, String> {
    let workspace = open_workspace(workspace_root)?;
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` was not found"))?;
    let _write_lock = crate::storage_lock::collection_write_lock(&collection.path)?;
    if collection.availability != CollectionAvailability::Available {
        return Err("collection is unavailable".into());
    }
    let asset = list_collection_assets(collection)?
        .into_iter()
        .find(|asset| asset.path == source_path)
        .ok_or("source asset is not referenced in this collection")?;
    let usages = asset
        .usages
        .into_iter()
        .map(|usage| usage.request_id)
        .collect::<std::collections::BTreeSet<_>>();
    if asset.kind == WorkspaceAssetKind::ResponseExampleBody {
        if asset.status != WorkspaceAssetStatus::Available {
            return Err("only an available response-example body can be moved".into());
        }
        let source_components =
            validated_asset_relative_path(source_path, WorkspaceAssetKind::ResponseExampleBody)?
                .components()
                .map(|component| component.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>();
        let destination_components = validated_asset_relative_path(
            destination_path,
            WorkspaceAssetKind::ResponseExampleBody,
        )?
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>();
        if source_components[..3] != destination_components[..3] {
            return Err("response-example body files can move only within the same example".into());
        }
        let request_id = &source_components[1];
        let example_id = &source_components[2];
        let destination_file = destination_components[3..].join("/");
        crate::move_response_example_body_asset(
            &collection.path,
            request_id,
            example_id,
            &destination_file,
        )?;
        return Ok(usages.into_iter().collect());
    }
    let source_relative =
        validated_asset_relative_path(source_path, WorkspaceAssetKind::RequestFile)?;
    let destination_relative =
        validated_asset_relative_path(destination_path, WorkspaceAssetKind::RequestFile)?;
    if source_relative == destination_relative {
        return Err("source and destination asset paths are the same".into());
    }
    if usages.is_empty() {
        return Err("unreferenced assets cannot be moved through this operation".into());
    }

    let collection_root = fs::canonicalize(&collection.path)
        .map_err(|error| format!("{}: {error}", collection.path.display()))?;
    let source = collection_root.join(&source_relative);
    let source_metadata =
        fs::symlink_metadata(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    if !source_metadata.is_file() || source_metadata.file_type().is_symlink() {
        return Err("source asset must be a regular file, not a symlink".into());
    }
    let source_canonical =
        fs::canonicalize(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    if !source_canonical.starts_with(&collection_root) || !source_canonical.is_file() {
        return Err("source asset is not a regular file inside the collection".into());
    }
    let destination_parent = ensure_asset_parent(&collection_root, &destination_relative)?;
    let destination = destination_parent.join(
        destination_relative
            .file_name()
            .ok_or("destination has no file name")?,
    );
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(format!(
                "destination asset already exists: {}",
                destination.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{}: {error}", destination.display())),
    }

    let manifest: Value = crate::workspace::read_json(&collection_root.join("collection.json"))?;
    let entries = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    let mut updates = Vec::<(std::path::PathBuf, Value, Value)>::new();
    for request_id in &usages {
        let entry = entries
            .iter()
            .find(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id))
            .ok_or("asset usage request is no longer indexed")?;
        let relative = entry
            .get("file")
            .and_then(Value::as_str)
            .ok_or("request index entry is missing file")?;
        let request_path = collection_root.join(relative);
        let canonical = fs::canonicalize(&request_path)
            .map_err(|error| format!("{}: {error}", request_path.display()))?;
        if !canonical.starts_with(&collection_root) {
            return Err("request path escapes collection".into());
        }
        let original: Value = crate::workspace::read_json(&canonical)?;
        let mut updated = original.clone();
        let body = updated
            .pointer_mut("/request/body")
            .ok_or("saved request is missing request.body")?;
        let mut changed = false;
        if body.get("kind").and_then(Value::as_str) == Some("binary_file")
            && let Some(reference) = body.get_mut("reference")
        {
            changed |= update_asset_reference(reference, source_path, destination_path);
        }
        if body.get("kind").and_then(Value::as_str) == Some("multipart")
            && let Some(fields) = body.get_mut("fields").and_then(Value::as_array_mut)
        {
            for field in fields {
                if let Some(reference) = field.pointer_mut("/value/reference") {
                    changed |= update_asset_reference(reference, source_path, destination_path);
                }
            }
        }
        if !changed {
            return Err(format!(
                "request `{request_id}` no longer references the source asset"
            ));
        }
        updates.push((canonical, original, updated));
    }

    for (written, (path, _, updated)) in updates.iter().enumerate() {
        if let Err(error) = crate::workspace::atomic_write_json(path, updated) {
            for (rollback_path, original, _) in updates[..written].iter().rev() {
                let _ = crate::workspace::atomic_write_json(rollback_path, original);
            }
            return Err(error);
        }
    }
    if let Err(error) = fs::rename(&source_canonical, &destination) {
        for (path, original, _) in updates.iter().rev() {
            let _ = crate::workspace::atomic_write_json(path, original);
        }
        return Err(format!("{}: {error}", destination.display()));
    }
    Ok(usages.into_iter().collect())
}

/// Copies all collection-owned files needed by a duplicated request and rewrites its references.
pub(crate) fn duplicate_request_assets(
    collection_root: &Path,
    source_id: &str,
    destination_id: &str,
    payload: &mut Value,
) -> Result<Option<std::path::PathBuf>, String> {
    let source_assets = collection_root.join("request-files").join(source_id);
    let destination_assets = collection_root.join("request-files").join(destination_id);
    match fs::symlink_metadata(&destination_assets) {
        Ok(_) => {
            return Err(format!(
                "destination request asset directory already exists: {}",
                destination_assets.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{}: {error}", destination_assets.display())),
    }

    let mut destination_created = false;
    let request_files_root = collection_root.join("request-files");
    let request_files_metadata = match fs::symlink_metadata(&request_files_root) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err("request-files root is not a safe directory".into());
        }
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(format!("{}: {error}", request_files_root.display())),
    };
    if request_files_metadata {
        match fs::symlink_metadata(&source_assets) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err("request-owned asset path is not a safe directory".into());
            }
            Ok(_) => {
                copy_request_asset_directory(&source_assets, &destination_assets)?;
                destination_created = true;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", source_assets.display())),
        }
    }

    let result = (|| -> Result<(), String> {
        let mut references = std::collections::BTreeSet::new();
        collect_collection_asset_references(payload, &mut references)?;
        let source_prefix = format!("request-files/{source_id}/");
        let mut replacements = BTreeMap::new();
        for reference in references {
            let relative =
                validated_asset_relative_path(&reference, WorkspaceAssetKind::RequestFile)?;
            if let Some(rest) = reference.strip_prefix(&source_prefix) {
                existing_collection_asset_file(collection_root, &relative)?;
                if !destination_created {
                    return Err("request-owned asset directory is missing".into());
                }
                let replacement = format!("request-files/{destination_id}/{rest}");
                replacements.insert(reference, replacement);
                continue;
            }

            let source_file = existing_collection_asset_file(collection_root, &relative)?;
            if !destination_created {
                let destination_directory = Path::new("request-files").join(destination_id);
                ensure_asset_parent(collection_root, &destination_directory.join("placeholder"))?;
                destination_created = true;
            }
            let original_name = relative
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("request asset has an invalid file name")?;
            let destination_name = unique_asset_file_name(&destination_assets, original_name)?;
            let destination_relative = Path::new("request-files")
                .join(destination_id)
                .join(&destination_name);
            let destination_parent = ensure_asset_parent(collection_root, &destination_relative)?;
            let destination_file = destination_parent.join(&destination_name);
            copy_file_exclusive(&source_file, &destination_file)?;
            replacements.insert(
                reference,
                format!("request-files/{destination_id}/{destination_name}"),
            );
        }
        rewrite_collection_asset_references(payload, &replacements);
        Ok(())
    })();

    if let Err(error) = result {
        if destination_created {
            let _ = fs::remove_dir_all(&destination_assets);
        }
        return Err(error);
    }
    Ok(destination_created.then_some(destination_assets))
}

fn collect_collection_asset_references(
    value: &Value,
    references: &mut std::collections::BTreeSet<String>,
) -> Result<(), String> {
    match value {
        Value::Object(object) => {
            if object.get("kind").and_then(Value::as_str) == Some("collection_asset") {
                references.insert(
                    object
                        .get("path")
                        .and_then(Value::as_str)
                        .ok_or("collection asset reference has no path")?
                        .to_owned(),
                );
            }
            for child in object.values() {
                collect_collection_asset_references(child, references)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_collection_asset_references(child, references)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn existing_collection_asset_file(
    collection_root: &Path,
    relative: &Path,
) -> Result<std::path::PathBuf, String> {
    let components = relative.components().collect::<Vec<_>>();
    let mut current = collection_root.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(name) = component else {
            return Err("request asset path contains an unsafe component".into());
        };
        current.push(name);
        let metadata = fs::symlink_metadata(&current)
            .map_err(|error| format!("{}: {error}", current.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "request asset cannot be a symlink: {}",
                current.display()
            ));
        }
        if index + 1 < components.len() && !metadata.is_dir() {
            return Err(format!(
                "request asset path is not a file: {}",
                current.display()
            ));
        }
        if index + 1 == components.len() && !metadata.is_file() {
            return Err(format!(
                "request asset is not a regular file: {}",
                current.display()
            ));
        }
    }
    Ok(current)
}

fn unique_asset_file_name(directory: &Path, original: &str) -> Result<String, String> {
    let original = crate::request_files::safe_file_name(original);
    let original_path = Path::new(&original);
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
    unreachable!("u32 suffix range is finite")
}

fn rewrite_collection_asset_references(value: &mut Value, replacements: &BTreeMap<String, String>) {
    match value {
        Value::Object(object) => {
            if object.get("kind").and_then(Value::as_str) == Some("collection_asset")
                && let Some(path) = object.get("path").and_then(Value::as_str)
                && let Some(replacement) = replacements.get(path)
            {
                object.insert("path".into(), Value::String(replacement.clone()));
            }
            for child in object.values_mut() {
                rewrite_collection_asset_references(child, replacements);
            }
        }
        Value::Array(items) => {
            for child in items {
                rewrite_collection_asset_references(child, replacements);
            }
        }
        _ => {}
    }
}

fn copy_request_asset_directory(source: &Path, destination: &Path) -> Result<(), String> {
    let metadata =
        fs::symlink_metadata(source).map_err(|error| format!("{}: {error}", source.display()))?;
    if metadata.file_type().is_symlink() {
        return Err("request assets cannot contain symlinks".into());
    }
    if metadata.is_dir() {
        fs::create_dir(destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
        let result: Result<(), String> = (|| {
            for entry in
                fs::read_dir(source).map_err(|error| format!("{}: {error}", source.display()))?
            {
                let entry = entry.map_err(|error| error.to_string())?;
                copy_request_asset_directory(&entry.path(), &destination.join(entry.file_name()))?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(destination);
        }
        result?;
    } else if metadata.is_file() {
        fs::copy(source, destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
    } else {
        return Err("request assets contain an unsupported filesystem entry".into());
    }
    Ok(())
}

fn update_asset_reference(
    reference: &mut Value,
    source_path: &str,
    destination_path: &str,
) -> bool {
    if reference.get("kind").and_then(Value::as_str) != Some("collection_asset")
        || reference.get("path").and_then(Value::as_str) != Some(source_path)
    {
        return false;
    }
    reference["path"] = Value::String(destination_path.into());
    true
}

fn canonical_regular_file(source: &Path) -> Result<std::path::PathBuf, String> {
    let canonical =
        fs::canonicalize(source).map_err(|error| format!("{}: {error}", source.display()))?;
    let metadata =
        fs::metadata(&canonical).map_err(|error| format!("{}: {error}", canonical.display()))?;
    if !metadata.is_file() {
        return Err("selected asset source is not a regular file".into());
    }
    Ok(canonical)
}

fn enforce_large_file_confirmation(
    workspace_root: &Path,
    source: &Path,
    confirm_large_file: bool,
) -> Result<(), String> {
    let metadata =
        fs::metadata(source).map_err(|error| format!("{}: {error}", source.display()))?;
    let policy = crate::asset_warning_policy(workspace_root)?;
    let threshold_bytes = policy.threshold_mib.saturating_mul(1024 * 1024);
    if !confirm_large_file && threshold_bytes > 0 && metadata.len() >= threshold_bytes {
        return Err(format!(
            "selected file is {} bytes; explicit confirmation is required at the workspace threshold of {} MiB",
            metadata.len(),
            policy.threshold_mib
        ));
    }
    Ok(())
}

fn copy_file_exclusive(source: &Path, target: &Path) -> Result<(u64, String), String> {
    crate::storage_lock::check_target_case(target)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|error| format!("{}: {error}", target.display()))?;
    let copy_result = (|| {
        let mut input = File::open(source).map_err(|error| error.to_string())?;
        std::io::copy(&mut input, &mut output).map_err(|error| error.to_string())?;
        output.sync_all().map_err(|error| error.to_string())?;
        sha256_file(target)
    })();
    match copy_result {
        Ok(result) => Ok(result),
        Err(error) => {
            let _ = fs::remove_file(target);
            Err(format!("{}: {error}", target.display()))
        }
    }
}

fn validated_asset_relative_path(
    value: &str,
    kind: WorkspaceAssetKind,
) -> Result<std::path::PathBuf, String> {
    let path = Path::new(value);
    let components = path.components().collect::<Vec<_>>();
    let expected_root = match kind {
        WorkspaceAssetKind::RequestFile => "request-files",
        WorkspaceAssetKind::ResponseExampleBody => "examples",
    };
    if components.len()
        < if kind == WorkspaceAssetKind::RequestFile {
            2
        } else {
            4
        }
        || !matches!(components.first(), Some(Component::Normal(root)) if *root == expected_root)
        || components
            .iter()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("asset path contains an unsafe component or unsupported layout".into());
    }
    Ok(path.to_path_buf())
}

fn ensure_asset_parent(
    collection_root: &Path,
    relative: &Path,
) -> Result<std::path::PathBuf, String> {
    let mut current = collection_root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        if components.peek().is_none() {
            break;
        }
        let Component::Normal(name) = component else {
            return Err("asset path contains an unsafe component".into());
        };
        current.push(name);
        crate::storage_lock::check_target_case(&current)?;
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err("asset destination contains an unsafe directory".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)
                    .map_err(|error| format!("{}: {error}", current.display()))?;
            }
            Err(error) => return Err(format!("{}: {error}", current.display())),
        }
    }
    Ok(current)
}

fn list_collection_assets(
    collection: &crate::CollectionSummary,
) -> Result<Vec<WorkspaceAsset>, String> {
    let mut entries = BTreeMap::<String, AssetEntry>::new();
    for request in &collection.requests {
        let saved = load_collection_request(&collection.path, &request.id)?;
        match &saved.body {
            SavedRequestBody::BinaryFile { reference, .. } => {
                if let crate::RequestFileReference::CollectionAsset { path } = reference {
                    add_usage(
                        &mut entries,
                        path,
                        WorkspaceAssetKind::RequestFile,
                        &request.id,
                        &request.name,
                        "Request body".into(),
                    );
                }
            }
            SavedRequestBody::Multipart(parts) => {
                for (index, part) in parts.iter().enumerate() {
                    if let MultipartFieldValue::File {
                        reference: crate::RequestFileReference::CollectionAsset { path },
                        ..
                    } = &part.value
                    {
                        add_usage(
                            &mut entries,
                            path,
                            WorkspaceAssetKind::RequestFile,
                            &request.id,
                            &request.name,
                            format!("Multipart field {} ({})", index + 1, part.name),
                        );
                    }
                }
            }
            SavedRequestBody::Empty
            | SavedRequestBody::Raw { .. }
            | SavedRequestBody::Graphql { .. }
            | SavedRequestBody::FormUrlEncoded(_) => {}
        }

        for example in list_response_examples(&collection.path, &request.id)? {
            if let ExampleBody::Asset {
                file,
                sha256,
                size_bytes,
            } = example.response.body
            {
                let path = format!("examples/{}/{}/{}", request.id, example.id, file);
                let entry = entries.entry(path).or_default();
                entry.kind = Some(WorkspaceAssetKind::ResponseExampleBody);
                entry.expected_integrity = Some((size_bytes, sha256));
                entry.usages.push(WorkspaceAssetUsage {
                    request_id: request.id.clone(),
                    request_name: request.name.clone(),
                    description: format!("Response example: {}", example.name),
                });
            }
        }
    }

    let mut root_assets = HashMap::new();
    for (directory, kind) in [
        ("request-files", WorkspaceAssetKind::RequestFile),
        ("examples", WorkspaceAssetKind::ResponseExampleBody),
    ] {
        let root = collection.path.join(directory);
        collect_files(&collection.path, &root, kind, &mut root_assets)?;
    }
    for (path, mut scanned) in root_assets {
        if let Some(referenced) = entries.remove(&path) {
            scanned.usages = referenced.usages;
            if let Some((expected_size, expected_hash)) = referenced.expected_integrity {
                scanned.expected_integrity = Some((expected_size, expected_hash));
            }
        }
        entries.insert(path, scanned);
    }

    Ok(entries
        .into_iter()
        .map(|(path, mut entry)| {
            if entry.kind.is_none() {
                entry.kind = Some(WorkspaceAssetKind::RequestFile);
            }
            if let Some((expected_size, expected_hash)) = entry.expected_integrity
                && (entry.size_bytes != Some(expected_size)
                    || entry.sha256.as_deref() != Some(expected_hash.as_str()))
                && entry.status == WorkspaceAssetStatus::Available
            {
                entry.status = WorkspaceAssetStatus::IntegrityMismatch;
            }
            WorkspaceAsset {
                collection_id: collection.id.clone(),
                collection_name: collection.name.clone(),
                path,
                kind: entry.kind.unwrap_or(WorkspaceAssetKind::RequestFile),
                status: entry.status,
                size_bytes: entry.size_bytes,
                sha256: entry.sha256,
                usages: entry.usages,
            }
        })
        .collect())
}

fn add_usage(
    entries: &mut BTreeMap<String, AssetEntry>,
    path: &str,
    kind: WorkspaceAssetKind,
    request_id: &str,
    request_name: &str,
    description: String,
) {
    let safe_path = if is_safe_asset_reference(path) {
        path.to_owned()
    } else {
        format!("request-files/<unsafe-reference:{}>", request_id)
    };
    let entry = entries.entry(safe_path).or_default();
    entry.kind = Some(kind);
    if !is_safe_asset_reference(path) {
        entry.status = WorkspaceAssetStatus::Unsafe;
    }
    entry.usages.push(WorkspaceAssetUsage {
        request_id: request_id.to_owned(),
        request_name: request_name.to_owned(),
        description,
    });
}

fn is_safe_asset_reference(path: &str) -> bool {
    let mut components = Path::new(path).components();
    matches!(components.next(), Some(Component::Normal(part)) if part == "request-files")
        && components.all(|component| matches!(component, Component::Normal(_)))
}

fn collect_files(
    collection_root: &Path,
    directory: &Path,
    kind: WorkspaceAssetKind,
    entries: &mut HashMap<String, AssetEntry>,
) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", directory.display())),
    };
    if metadata.file_type().is_symlink() {
        let relative = relative_asset_path(collection_root, directory)?;
        let entry = entries.entry(relative).or_default();
        entry.kind = Some(kind);
        entry.status = WorkspaceAssetStatus::Unsafe;
        return Ok(());
    }
    if !metadata.is_dir() {
        let relative = relative_asset_path(collection_root, directory)?;
        let entry = entries.entry(relative).or_default();
        entry.kind = Some(kind);
        entry.status = WorkspaceAssetStatus::Unsafe;
        return Ok(());
    }
    for item in
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?
    {
        let item = item.map_err(|error| error.to_string())?;
        let path = item.path();
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if matches!(
            path.file_name().and_then(|name| name.to_str()),
            Some("index.json" | "example.json")
        ) {
            continue;
        }
        if metadata.file_type().is_symlink() {
            let relative = relative_asset_path(collection_root, &path)?;
            let entry = entries.entry(relative).or_default();
            entry.kind = Some(kind);
            entry.status = WorkspaceAssetStatus::Unsafe;
        } else if metadata.is_dir() {
            collect_files(collection_root, &path, kind, entries)?;
        } else if metadata.is_file() {
            let relative = relative_asset_path(collection_root, &path)?;
            let entry = entries.entry(relative).or_default();
            entry.kind = Some(kind);
            match sha256_file(&path) {
                Ok((size_bytes, sha256)) => {
                    entry.status = WorkspaceAssetStatus::Available;
                    entry.size_bytes = Some(size_bytes);
                    entry.sha256 = Some(sha256);
                }
                Err(_) => entry.status = WorkspaceAssetStatus::Unreadable,
            }
        }
    }
    Ok(())
}

fn relative_asset_path(collection_root: &Path, path: &Path) -> Result<String, String> {
    let relative = path
        .strip_prefix(collection_root)
        .map_err(|error| error.to_string())?;
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("asset path contains an unsafe component".into());
    }
    Ok(relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/"))
}

pub(crate) fn sha256_file(path: &Path) -> Result<(u64, String), String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        size = size
            .checked_add(count as u64)
            .ok_or("asset size exceeds supported range")?;
        hasher.update(&buffer[..count]);
    }
    Ok((size, format!("{:x}", hasher.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AuthorizationDraft, HttpHeader, HttpMethod, HttpRequest, ManualExampleResponseDraft,
        MultipartField, NameValue, RequestFileReference, ResponseExampleDraft,
        ResponseExampleVariant, SavedRequest, create_collection, create_manual_response_example,
        save_collection_request,
    };
    use std::path::PathBuf;

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "pocketfox-assets-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ))
    }

    fn request(id: &str, body: SavedRequestBody) -> SavedRequest {
        SavedRequest {
            id: id.into(),
            name: format!("Request {id}"),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::<NameValue>::new(),
            authorization: AuthorizationDraft::None,
            body,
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
        }
    }

    #[test]
    fn lists_request_assets_with_checksum_and_all_usages() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        let asset_path = collection.path.join("request-files/shared/payload.bin");
        fs::create_dir_all(asset_path.parent().unwrap()).unwrap();
        fs::write(&asset_path, b"shared bytes").unwrap();
        let reference = RequestFileReference::CollectionAsset {
            path: "request-files/shared/payload.bin".into(),
        };
        save_collection_request(
            &collection.path,
            &request(
                "upload-one",
                SavedRequestBody::BinaryFile {
                    reference: reference.clone(),
                    content_type: "application/octet-stream".into(),
                },
            ),
            None,
        )
        .unwrap();
        save_collection_request(
            &collection.path,
            &request(
                "upload-two",
                SavedRequestBody::Multipart(vec![MultipartField {
                    name: "attachment".into(),
                    enabled: true,
                    value: MultipartFieldValue::File {
                        reference,
                        content_type: None,
                    },
                    headers: Vec::new(),
                }]),
            ),
            None,
        )
        .unwrap();

        let assets = list_workspace_assets(&root).unwrap();
        let asset = assets
            .iter()
            .find(|asset| asset.path == "request-files/shared/payload.bin")
            .unwrap();
        assert_eq!(asset.kind, WorkspaceAssetKind::RequestFile);
        assert_eq!(asset.status, WorkspaceAssetStatus::Available);
        assert_eq!(asset.size_bytes, Some(12));
        assert_eq!(asset.usages.len(), 2);
        assert!(
            asset
                .usages
                .iter()
                .any(|usage| usage.description == "Request body")
        );
        assert!(
            asset
                .usages
                .iter()
                .any(|usage| usage.description == "Multipart field 1 (attachment)")
        );
        assert_eq!(
            asset.sha256.as_deref(),
            Some("98aa966a36056043cbb7e279cadf62728507e9101f2db4797e4461345fda7a88")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn moves_request_file_and_updates_binary_and_multipart_references() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        let source_path = "request-files/shared/payload.bin";
        let destination_path = "request-files/archive/payload.bin";
        let source_file = collection.path.join(source_path);
        fs::create_dir_all(source_file.parent().unwrap()).unwrap();
        fs::write(&source_file, b"shared bytes").unwrap();
        let reference = RequestFileReference::CollectionAsset {
            path: source_path.into(),
        };
        save_collection_request(
            &collection.path,
            &request(
                "upload-one",
                SavedRequestBody::BinaryFile {
                    reference: reference.clone(),
                    content_type: "application/octet-stream".into(),
                },
            ),
            None,
        )
        .unwrap();
        save_collection_request(
            &collection.path,
            &request(
                "upload-two",
                SavedRequestBody::Multipart(vec![MultipartField {
                    name: "attachment".into(),
                    enabled: true,
                    value: MultipartFieldValue::File {
                        reference,
                        content_type: None,
                    },
                    headers: Vec::new(),
                }]),
            ),
            None,
        )
        .unwrap();

        let updated =
            move_workspace_asset(&root, &collection.id, source_path, destination_path).unwrap();

        assert_eq!(updated, vec!["upload-one", "upload-two"]);
        assert!(!collection.path.join(source_path).exists());
        assert_eq!(
            fs::read(collection.path.join(destination_path)).unwrap(),
            b"shared bytes"
        );
        for request_id in ["upload-one", "upload-two"] {
            let saved = crate::load_collection_request(&collection.path, request_id).unwrap();
            match saved.body {
                SavedRequestBody::BinaryFile { reference, .. } => assert!(
                    matches!(reference, RequestFileReference::CollectionAsset { path } if path == destination_path)
                ),
                SavedRequestBody::Multipart(parts) => assert!(
                    matches!(&parts[0].value, MultipartFieldValue::File { reference: RequestFileReference::CollectionAsset { path }, .. } if path == destination_path)
                ),
                _ => panic!("unexpected request body"),
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folder_duplicate_copies_external_request_assets_and_rewrites_all_references() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        let first_source = collection.path.join("request-files/shared/payload.bin");
        fs::create_dir_all(first_source.parent().unwrap()).unwrap();
        fs::write(&first_source, b"shared asset").unwrap();
        let second_source = collection.path.join("request-files/archive/payload.bin");
        fs::create_dir_all(second_source.parent().unwrap()).unwrap();
        fs::write(&second_source, b"other asset").unwrap();
        let mut payload = serde_json::json!({
            "id": "source-request",
            "request": {
                "body": {
                    "kind": "multipart",
                    "fields": [
                        {"value": {"kind": "file", "reference": {"kind": "collection_asset", "path": "request-files/shared/payload.bin"}}},
                        {"value": {"kind": "file", "reference": {"kind": "collection_asset", "path": "request-files/shared/payload.bin"}}},
                        {"value": {"kind": "file", "reference": {"kind": "collection_asset", "path": "request-files/archive/payload.bin"}}}
                    ]
                }
            }
        });

        let copied_assets = duplicate_request_assets(
            &collection.path,
            "source-request",
            "copied-request",
            &mut payload,
        )
        .unwrap()
        .unwrap();

        assert_eq!(
            payload["request"]["body"]["fields"][0]["value"]["reference"]["path"],
            payload["request"]["body"]["fields"][1]["value"]["reference"]["path"]
        );
        let shared_destination =
            payload["request"]["body"]["fields"][0]["value"]["reference"]["path"]
                .as_str()
                .unwrap();
        let other_destination =
            payload["request"]["body"]["fields"][2]["value"]["reference"]["path"]
                .as_str()
                .unwrap();
        assert_ne!(other_destination, shared_destination);
        assert_eq!(
            fs::read(collection.path.join(other_destination)).unwrap(),
            b"other asset"
        );
        assert_eq!(
            fs::read(collection.path.join(shared_destination)).unwrap(),
            b"shared asset"
        );
        assert_eq!(
            copied_assets,
            collection.path.join("request-files/copied-request")
        );
        assert_eq!(fs::read(first_source).unwrap(), b"shared asset");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folder_duplicate_rolls_back_copied_assets_when_a_reference_is_missing() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        let existing = collection.path.join("request-files/a/existing.bin");
        fs::create_dir_all(existing.parent().unwrap()).unwrap();
        fs::write(&existing, b"existing asset").unwrap();
        let mut payload = serde_json::json!({
            "request": {
                "body": {
                    "references": [
                        {"kind": "collection_asset", "path": "request-files/a/existing.bin"},
                        {"kind": "collection_asset", "path": "request-files/z/missing.bin"}
                    ]
                }
            }
        });

        assert!(
            duplicate_request_assets(
                &collection.path,
                "source-request",
                "copied-request",
                &mut payload
            )
            .is_err()
        );
        assert!(
            !collection
                .path
                .join("request-files/copied-request")
                .exists()
        );
        assert_eq!(fs::read(existing).unwrap(), b"existing asset");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn request_file_move_rejects_orphans_and_occupied_destinations_without_changes() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        let orphan_path = "request-files/orphan.bin";
        fs::create_dir_all(collection.path.join("request-files")).unwrap();
        fs::write(collection.path.join(orphan_path), b"orphan").unwrap();
        assert!(
            move_workspace_asset(
                &root,
                &collection.id,
                orphan_path,
                "request-files/archive/orphan.bin"
            )
            .is_err()
        );
        assert_eq!(
            fs::read(collection.path.join(orphan_path)).unwrap(),
            b"orphan"
        );

        let source_path = "request-files/upload/payload.bin";
        let destination_path = "request-files/archive/payload.bin";
        fs::create_dir_all(collection.path.join("request-files/upload")).unwrap();
        fs::create_dir_all(collection.path.join("request-files/archive")).unwrap();
        fs::write(collection.path.join(source_path), b"source bytes").unwrap();
        fs::write(collection.path.join(destination_path), b"destination bytes").unwrap();
        save_collection_request(
            &collection.path,
            &request(
                "upload",
                SavedRequestBody::BinaryFile {
                    reference: RequestFileReference::CollectionAsset {
                        path: source_path.into(),
                    },
                    content_type: "application/octet-stream".into(),
                },
            ),
            None,
        )
        .unwrap();

        assert!(
            move_workspace_asset(&root, &collection.id, source_path, destination_path).is_err()
        );

        let saved = crate::load_collection_request(&collection.path, "upload").unwrap();
        assert!(matches!(
            saved.body,
            SavedRequestBody::BinaryFile {
                reference: RequestFileReference::CollectionAsset { ref path },
                ..
            } if path == source_path
        ));
        assert_eq!(
            fs::read(collection.path.join(source_path)).unwrap(),
            b"source bytes"
        );
        assert_eq!(
            fs::read(collection.path.join(destination_path)).unwrap(),
            b"destination bytes"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reports_missing_references_and_unreferenced_files_without_absolute_paths() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        let missing = RequestFileReference::CollectionAsset {
            path: "request-files/upload/missing.bin".into(),
        };
        save_collection_request(
            &collection.path,
            &request(
                "upload",
                SavedRequestBody::BinaryFile {
                    reference: missing,
                    content_type: "application/octet-stream".into(),
                },
            ),
            None,
        )
        .unwrap();
        let unused_path = collection.path.join("request-files/unused/orphan.bin");
        fs::create_dir_all(unused_path.parent().unwrap()).unwrap();
        fs::write(&unused_path, b"orphan").unwrap();

        let assets = list_workspace_assets(&root).unwrap();
        let missing = assets
            .iter()
            .find(|asset| asset.path.ends_with("missing.bin"))
            .unwrap();
        assert_eq!(missing.status, WorkspaceAssetStatus::Missing);
        assert_eq!(missing.usages.len(), 1);
        let unused = assets
            .iter()
            .find(|asset| asset.path.ends_with("orphan.bin"))
            .unwrap();
        assert!(unused.usages.is_empty());
        assert!(
            assets
                .iter()
                .all(|asset| !asset.path.contains(root.to_string_lossy().as_ref()))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restores_missing_request_asset_at_its_referenced_path() {
        let root = temp_path();
        let source = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        save_collection_request(
            &collection.path,
            &request(
                "upload",
                SavedRequestBody::BinaryFile {
                    reference: RequestFileReference::CollectionAsset {
                        path: "request-files/upload/payload.bin".into(),
                    },
                    content_type: "application/octet-stream".into(),
                },
            ),
            None,
        )
        .unwrap();
        fs::write(&source, b"restored bytes").unwrap();

        restore_missing_workspace_asset(
            &root,
            &collection.id,
            "request-files/upload/payload.bin",
            &source,
            false,
        )
        .unwrap();

        assert_eq!(
            fs::read(collection.path.join("request-files/upload/payload.bin")).unwrap(),
            b"restored bytes"
        );
        let assets = list_workspace_assets(&root).unwrap();
        assert_eq!(assets[0].status, WorkspaceAssetStatus::Available);
        fs::remove_file(source).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn adds_request_asset_only_at_explicit_relative_destination() {
        let root = temp_path();
        let source = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        fs::write(&source, b"explicit copy").unwrap();
        add_workspace_asset(
            &root,
            &collection.id,
            "request-files/shared/payload.bin",
            &source,
            false,
        )
        .unwrap();
        let target = collection.path.join("request-files/shared/payload.bin");
        assert_eq!(fs::read(&target).unwrap(), b"explicit copy");
        assert!(
            add_workspace_asset(
                &root,
                &collection.id,
                "request-files/shared/payload.bin",
                &source,
                false,
            )
            .is_err()
        );
        assert_eq!(fs::read(&target).unwrap(), b"explicit copy");
        let assets = list_workspace_assets(&root).unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].path, "request-files/shared/payload.bin");
        assert_eq!(assets[0].status, WorkspaceAssetStatus::Available);
        assert!(assets[0].usages.is_empty());
        assert!(
            assets
                .iter()
                .all(|asset| !asset.path.contains(&source.to_string_lossy().to_string()))
        );
        fs::remove_file(source).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_unsafe_or_existing_asset_restore_targets() {
        let root = temp_path();
        let source = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        save_collection_request(
            &collection.path,
            &request(
                "upload",
                SavedRequestBody::BinaryFile {
                    reference: RequestFileReference::CollectionAsset {
                        path: "request-files/upload/payload.bin".into(),
                    },
                    content_type: "application/octet-stream".into(),
                },
            ),
            None,
        )
        .unwrap();
        fs::write(&source, b"restored bytes").unwrap();
        assert!(
            restore_missing_workspace_asset(
                &root,
                &collection.id,
                "request-files/../../outside.bin",
                &source,
                false,
            )
            .is_err()
        );
        let existing = collection.path.join("request-files/upload/payload.bin");
        fs::create_dir_all(existing.parent().unwrap()).unwrap();
        fs::write(&existing, b"do not replace").unwrap();
        assert!(
            restore_missing_workspace_asset(
                &root,
                &collection.id,
                "request-files/upload/payload.bin",
                &source,
                false,
            )
            .is_err()
        );
        assert_eq!(fs::read(existing).unwrap(), b"do not replace");
        fs::remove_file(source).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn requires_large_file_confirmation_before_restoring() {
        let root = temp_path();
        let source = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        save_collection_request(
            &collection.path,
            &request(
                "upload",
                SavedRequestBody::BinaryFile {
                    reference: RequestFileReference::CollectionAsset {
                        path: "request-files/upload/payload.bin".into(),
                    },
                    content_type: "application/octet-stream".into(),
                },
            ),
            None,
        )
        .unwrap();
        crate::set_asset_warning_threshold(&root, 1).unwrap();
        fs::write(&source, vec![7_u8; 1024 * 1024]).unwrap();
        assert!(
            restore_missing_workspace_asset(
                &root,
                &collection.id,
                "request-files/upload/payload.bin",
                &source,
                false,
            )
            .unwrap_err()
            .contains("explicit confirmation")
        );
        restore_missing_workspace_asset(
            &root,
            &collection.id,
            "request-files/upload/payload.bin",
            &source,
            true,
        )
        .unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restores_response_example_asset_only_when_checksum_matches() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        save_collection_request(
            &collection.path,
            &request("response", SavedRequestBody::Empty),
            None,
        )
        .unwrap();
        let body = vec![b'x'; 1024 * 1024 + 1];
        let example = create_manual_response_example(
            &collection.path,
            "response",
            &ResponseExampleDraft {
                name: "Binary response".into(),
                description: String::new(),
                tags: Vec::new(),
                variant: ResponseExampleVariant::Success,
                environment_id: None,
                make_default: false,
                acknowledge_response_body_secrets: true,
            },
            &HttpRequest::new(HttpMethod::Get, "https://example.test/"),
            &ManualExampleResponseDraft {
                status: 200,
                reason: None,
                version: "HTTP/1.1".into(),
                headers: vec![HttpHeader::new(
                    "Content-Type",
                    b"application/octet-stream".to_vec(),
                )],
                body: body.clone(),
            },
        )
        .unwrap();
        let asset_path = format!("examples/response/{}/body.bin", example.id);
        let stored_path = collection.path.join(&asset_path);
        fs::remove_file(&stored_path).unwrap();
        let wrong = temp_path();
        fs::write(&wrong, b"wrong bytes").unwrap();
        assert!(
            restore_missing_workspace_asset(&root, &collection.id, &asset_path, &wrong, false,)
                .unwrap_err()
                .contains("checksum")
        );
        let correct = temp_path();
        fs::write(&correct, body).unwrap();
        restore_missing_workspace_asset(&root, &collection.id, &asset_path, &correct, false)
            .unwrap();
        assert_eq!(
            list_workspace_assets(&root).unwrap()[0].status,
            WorkspaceAssetStatus::Available
        );
        fs::remove_file(wrong).unwrap();
        fs::remove_file(correct).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reports_saved_response_body_assets_and_detects_integrity_mismatch() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        save_collection_request(
            &collection.path,
            &request("response", SavedRequestBody::Empty),
            None,
        )
        .unwrap();
        let http_request = HttpRequest::new(HttpMethod::Get, "https://example.test/");
        let example = create_manual_response_example(
            &collection.path,
            "response",
            &ResponseExampleDraft {
                name: "Binary response".into(),
                description: String::new(),
                tags: Vec::new(),
                variant: ResponseExampleVariant::Success,
                environment_id: None,
                make_default: false,
                acknowledge_response_body_secrets: true,
            },
            &http_request,
            &ManualExampleResponseDraft {
                status: 200,
                reason: None,
                version: "HTTP/1.1".into(),
                headers: vec![HttpHeader::new(
                    "Content-Type",
                    b"application/octet-stream".to_vec(),
                )],
                body: vec![b'x'; 1024 * 1024 + 1],
            },
        )
        .unwrap();

        let path = format!("examples/response/{}/body.bin", example.id);
        let assets = list_workspace_assets(&root).unwrap();
        let asset = assets.iter().find(|asset| asset.path == path).unwrap();
        assert_eq!(asset.kind, WorkspaceAssetKind::ResponseExampleBody);
        assert_eq!(asset.status, WorkspaceAssetStatus::Available);
        assert_eq!(asset.usages.len(), 1);
        assert_eq!(
            asset.usages[0].description,
            "Response example: Binary response"
        );

        fs::write(collection.path.join(path), b"modified").unwrap();
        let assets = list_workspace_assets(&root).unwrap();
        let asset = assets
            .iter()
            .find(|asset| asset.path.ends_with("body.bin"))
            .unwrap();
        assert_eq!(asset.status, WorkspaceAssetStatus::IntegrityMismatch);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn moves_response_example_body_within_its_example_and_keeps_integrity() {
        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        save_collection_request(
            &collection.path,
            &request("response", SavedRequestBody::Empty),
            None,
        )
        .unwrap();
        let body = vec![b'x'; 1024 * 1024 + 1];
        let example = create_manual_response_example(
            &collection.path,
            "response",
            &ResponseExampleDraft {
                name: "Binary response".into(),
                description: String::new(),
                tags: Vec::new(),
                variant: ResponseExampleVariant::Success,
                environment_id: None,
                make_default: false,
                acknowledge_response_body_secrets: true,
            },
            &HttpRequest::new(HttpMethod::Get, "https://example.test/"),
            &ManualExampleResponseDraft {
                status: 200,
                reason: None,
                version: "HTTP/1.1".into(),
                headers: vec![HttpHeader::new(
                    "Content-Type",
                    b"application/octet-stream".to_vec(),
                )],
                body: body.clone(),
            },
        )
        .unwrap();
        let source_path = format!("examples/response/{}/body.bin", example.id);
        let destination_path = format!("examples/response/{}/payload/body.bin", example.id);

        let updated =
            move_workspace_asset(&root, &collection.id, &source_path, &destination_path).unwrap();

        assert_eq!(updated, vec!["response"]);
        assert!(!collection.path.join(&source_path).exists());
        assert_eq!(
            crate::read_response_example_body(&collection.path, "response", &example.id).unwrap(),
            body
        );
        assert_eq!(
            list_workspace_assets(&root).unwrap()[0].path,
            destination_path
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_symlinks_outside_a_collection() {
        use std::os::unix::fs::symlink;

        let root = temp_path();
        let collection = create_collection(&root, "Assets").unwrap();
        let outside = root.join("private.txt");
        fs::write(&outside, b"private bytes").unwrap();
        let link = collection.path.join("request-files/linked.txt");
        symlink(&outside, &link).unwrap();

        let assets = list_workspace_assets(&root).unwrap();
        let asset = assets
            .iter()
            .find(|asset| asset.path == "request-files/linked.txt")
            .unwrap();
        assert_eq!(asset.status, WorkspaceAssetStatus::Unsafe);
        assert_eq!(asset.sha256, None);
        assert_eq!(asset.size_bytes, None);
        assert!(!asset.path.contains(root.to_string_lossy().as_ref()));
        fs::remove_dir_all(root).unwrap();
    }
}

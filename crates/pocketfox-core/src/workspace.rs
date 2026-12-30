use crate::scripts::RequestScriptPlan;
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceSummary {
    pub root: PathBuf,
    pub name: String,
    pub collections: Vec<CollectionSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub path: PathBuf,
    pub requests: Vec<RequestSummary>,
    pub items: Vec<CollectionItemSummary>,
    pub availability: CollectionAvailability,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CollectionItemSummary {
    Request(RequestSummary),
    Folder(CollectionFolderSummary),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionFolderSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub items: Vec<CollectionItemSummary>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CollectionEntityMetadata {
    pub description: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollectionAvailability {
    Available,
    Missing,
    Invalid,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestSummary {
    pub id: String,
    pub name: String,
    pub method: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SavedRequestBody {
    Empty,
    Raw {
        text: String,
        content_type: String,
    },
    Graphql {
        document: String,
        variables: String,
        operation_name: Option<String>,
    },
    FormUrlEncoded(Vec<crate::NameValue>),
    Multipart(Vec<crate::MultipartField>),
    BinaryFile {
        reference: crate::RequestFileReference,
        content_type: String,
    },
}

pub fn default_workspace_path() -> Option<PathBuf> {
    let (primary, fallback) = if cfg!(windows) {
        ("USERPROFILE", "HOME")
    } else {
        ("HOME", "USERPROFILE")
    };
    workspace_path_from_homes(std::env::var_os(primary), std::env::var_os(fallback))
}

fn workspace_path_from_homes(
    primary: Option<std::ffi::OsString>,
    fallback: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    [primary, fallback]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .find(|home| home.is_absolute())
        .map(|home| home.join("PocketFox"))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedRequest {
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub method: String,
    pub url: String,
    pub path_params: Vec<crate::NameValue>,
    pub query_params: Vec<crate::NameValue>,
    pub headers: Vec<crate::NameValue>,
    pub authorization: crate::AuthorizationDraft,
    pub body: SavedRequestBody,
    pub pre_request_script: String,
    pub post_response_script: String,
    pub timeout_ms: Option<u64>,
    pub follow_redirects: Option<bool>,
    pub max_redirects: Option<usize>,
    pub verify_tls_certificates: Option<bool>,
    pub strip_sensitive_headers_on_cross_origin: Option<bool>,
    pub additional_sensitive_headers: Vec<String>,
    pub record_history: bool,
    pub snapshot: String,
}

struct SavedRequestSettings {
    timeout_ms: Option<u64>,
    follow_redirects: Option<bool>,
    max_redirects: Option<usize>,
    verify_tls_certificates: Option<bool>,
    strip_sensitive_headers_on_cross_origin: Option<bool>,
    additional_sensitive_headers: Vec<String>,
    record_history: bool,
}

impl Default for SavedRequestSettings {
    fn default() -> Self {
        Self {
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: true,
        }
    }
}

pub fn open_or_create_workspace(root: impl AsRef<Path>) -> Result<WorkspaceSummary, String> {
    let root = root.as_ref();
    if root.exists() && !root.is_dir() {
        return Err(format!(
            "workspace path is not a directory: {}",
            root.display()
        ));
    }
    fs::create_dir_all(root).map_err(|error| format!("{}: {error}", root.display()))?;
    validate_workspace_writable(root)?;

    let workspace_file = root.join("workspace.json");
    let collections_file = root.join("collections.json");
    let has_workspace_file = workspace_file.exists();
    let has_collections_file = collections_file.exists();
    if has_workspace_file != has_collections_file
        || (!has_workspace_file
            && fs::read_dir(root)
                .map_err(|error| format!("{}: {error}", root.display()))?
                .next()
                .is_some())
    {
        return Err(
            "No PocketFox workspace found here. Choose another directory or select an empty directory to create one.".into(),
        );
    }

    if !has_workspace_file {
        let mut created_directories = Vec::new();
        let mut created_files = Vec::new();
        let result = (|| {
            for directory in ["collections", "temp", "settings"] {
                let path = root.join(directory);
                fs::create_dir(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                created_directories.push(path);
            }
            atomic_create_json(
                &workspace_file,
                &serde_json::json!({
                    "kind": "workspace",
                    "schema_version": 1,
                    "id": "main",
                    "name": "Default workspace",
                }),
            )?;
            created_files.push(workspace_file.clone());
            atomic_create_json(
                &collections_file,
                &serde_json::json!({
                    "kind": "workspace_collections",
                    "schema_version": 1,
                    "collections": [],
                }),
            )?;
            created_files.push(collections_file.clone());
            Ok(())
        })();
        if let Err(error) = result {
            for file in created_files.into_iter().rev() {
                let _ = fs::remove_file(file);
            }
            for directory in created_directories.into_iter().rev() {
                let _ = fs::remove_dir(directory);
            }
            return Err(error);
        }
    } else {
        for directory in ["collections", "temp", "settings"] {
            fs::create_dir_all(root.join(directory))
                .map_err(|error| format!("{}: {error}", root.join(directory).display()))?;
        }
    }
    open_workspace(root)
}

pub fn open_workspace(root: impl AsRef<Path>) -> Result<WorkspaceSummary, String> {
    let root = fs::canonicalize(root.as_ref())
        .map_err(|error| format!("{}: {error}", root.as_ref().display()))?;
    let workspace: Value = read_json(&root.join("workspace.json"))?;
    if workspace.get("kind").and_then(Value::as_str) != Some("workspace") {
        return Err("workspace.json has an unsupported kind".into());
    }
    if let Some(schema_version) = workspace.get("schema_version")
        && schema_version.as_u64() != Some(1)
    {
        return Err(format!(
            "workspace.json has unsupported schema_version `{schema_version}`; expected 1"
        ));
    }
    let name = required_string(&workspace, "name", "workspace.json")?;
    let registry: Value = read_json(&root.join("collections.json"))?;
    if registry.get("kind").and_then(Value::as_str) != Some("workspace_collections") {
        return Err("collections.json has an unsupported kind".into());
    }
    if let Some(schema_version) = registry.get("schema_version")
        && schema_version.as_u64() != Some(1)
    {
        return Err(format!(
            "collections.json has unsupported schema_version `{schema_version}`; expected 1"
        ));
    }
    let entries = registry
        .get("collections")
        .and_then(Value::as_array)
        .ok_or("collections.json is missing its collections array")?;
    let mut collections = Vec::with_capacity(entries.len());
    for entry in entries {
        let id = required_string(entry, "id", "collection registry entry")?;
        let registry_name = required_string(entry, "name", "collection registry entry")?;
        let path = required_string(entry, "path", "collection registry entry")?;
        match entry.get("path_kind").and_then(Value::as_str) {
            Some("workspace_relative") => {
                let relative_path = Path::new(&path);
                if relative_path.is_absolute()
                    || relative_path
                        .components()
                        .any(|component| matches!(component, std::path::Component::ParentDir))
                {
                    return Err(format!("unsafe workspace-relative path `{path}`"));
                }
                let unresolved_path = root.join(relative_path);
                let resolved_path = fs::canonicalize(&unresolved_path)
                    .map_err(|error| format!("{}: {error}", unresolved_path.display()))?;
                if !resolved_path.starts_with(&root) {
                    return Err(format!(
                        "collection path escapes workspace: {}",
                        unresolved_path.display()
                    ));
                }
                collections.push(read_collection_summary(
                    &resolved_path,
                    Some(&id),
                    &registry_name,
                )?);
            }
            Some("absolute") => {
                let linked_path = PathBuf::from(path);
                let summary = if !linked_path.is_absolute() {
                    unavailable_collection(
                        id,
                        registry_name,
                        linked_path,
                        "linked collection path must be absolute".into(),
                        CollectionAvailability::Invalid,
                    )
                } else {
                    match fs::canonicalize(&linked_path) {
                        Ok(resolved_path) => {
                            match read_collection_summary(&resolved_path, Some(&id), &registry_name)
                            {
                                Ok(summary) => summary,
                                Err(error) => unavailable_collection(
                                    id,
                                    registry_name,
                                    resolved_path,
                                    error,
                                    CollectionAvailability::Invalid,
                                ),
                            }
                        }
                        Err(error) => unavailable_collection(
                            id,
                            registry_name,
                            linked_path.clone(),
                            format!("{}: {error}", linked_path.display()),
                            if error.kind() == std::io::ErrorKind::NotFound {
                                CollectionAvailability::Missing
                            } else {
                                CollectionAvailability::Invalid
                            },
                        ),
                    }
                };
                collections.push(summary);
            }
            _ => collections.push(unavailable_collection(
                id,
                registry_name,
                PathBuf::from(path),
                "unsupported collection path kind".into(),
                CollectionAvailability::Invalid,
            )),
        }
    }
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for collection in &collections {
        if !ids.insert(collection.id.to_lowercase()) {
            return Err(format!(
                "Collection ID conflict: `{}`. Rename one collection.",
                collection.id
            ));
        }
        if !paths.insert(collection.path.to_string_lossy().to_lowercase()) {
            return Err(format!(
                "Collection path conflict: {}. Remove the duplicate link.",
                collection.path.display()
            ));
        }
    }
    Ok(WorkspaceSummary {
        root: root.to_path_buf(),
        name,
        collections,
    })
}

fn validate_workspace_writable(root: &Path) -> Result<(), String> {
    tempfile::NamedTempFile::new_in(root).map_err(|error| {
        format!(
            "workspace is not writable: {}. Choose a folder with write access ({error})",
            root.display()
        )
    })?;
    Ok(())
}

fn unavailable_collection(
    id: String,
    name: String,
    path: PathBuf,
    error: String,
    availability: CollectionAvailability,
) -> CollectionSummary {
    CollectionSummary {
        id,
        name,
        description: String::new(),
        tags: Vec::new(),
        path,
        requests: Vec::new(),
        items: Vec::new(),
        availability,
        error: Some(error),
    }
}

fn read_collection_summary(
    path: &Path,
    expected_id: Option<&str>,
    registry_name: &str,
) -> Result<CollectionSummary, String> {
    if !path.is_dir() {
        return Err(format!(
            "collection path is not a directory: {}",
            path.display()
        ));
    }
    for directory in [
        path.to_path_buf(),
        path.join("requests"),
        path.join("environments"),
        path.join("request-files"),
        path.join("examples"),
    ] {
        crate::storage_lock::check_directory_case(&directory)?;
    }
    let manifest: Value = read_json(&path.join("collection.json"))?;
    if manifest.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err(format!(
            "{} has an unsupported collection manifest",
            path.display()
        ));
    }
    if let Some(schema_version) = manifest.get("schema_version")
        && schema_version.as_u64() != Some(1)
    {
        return Err(format!(
            "{} has unsupported schema_version `{schema_version}`; expected 1",
            path.join("collection.json").display()
        ));
    }
    let id = required_string(&manifest, "id", "collection.json")?;
    if expected_id.is_some_and(|expected_id| expected_id != id) {
        return Err(format!("collection ID mismatch in {}", path.display()));
    }
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(registry_name)
        .to_owned();
    let (description, tags) = parse_entity_metadata(&manifest, "collection.json")?;
    let indexed_requests = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{} is missing its requests array", path.display()))?
        .iter()
        .map(|request| {
            Ok::<RequestSummary, String>(RequestSummary {
                id: required_string(request, "id", "request index entry")?,
                name: required_string(request, "name", "request index entry")?,
                method: request
                    .get("method")
                    .and_then(Value::as_str)
                    .filter(|method| !method.trim().is_empty())
                    .map(str::to_ascii_uppercase)
                    .or_else(|| request_method_from_file(path, request)),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut request_ids = HashSet::new();
    for request in &indexed_requests {
        if !request_ids.insert(request.id.to_lowercase()) {
            return Err(format!(
                "Request ID conflict in {}: `{}`. Rename one request.",
                path.display(),
                request.id
            ));
        }
    }
    let requests_by_id = indexed_requests
        .iter()
        .map(|request| (request.id.as_str(), request))
        .collect::<std::collections::HashMap<_, _>>();
    let items = match manifest.get("items") {
        Some(raw_items) => {
            let raw_items = raw_items
                .as_array()
                .ok_or("collection.json items must be an array")?;
            let mut item_ids = HashSet::new();
            let tree = parse_collection_items(raw_items, &requests_by_id, &mut item_ids)?;
            if item_ids.len() != indexed_requests.len() + tree_folder_count(&tree) {
                return Err("collection tree contains missing or duplicate item IDs".into());
            }
            if indexed_requests
                .iter()
                .any(|request| !item_ids.contains(&request.id))
            {
                return Err("collection tree does not contain every indexed request".into());
            }
            tree
        }
        None => indexed_requests
            .iter()
            .cloned()
            .map(CollectionItemSummary::Request)
            .collect(),
    };
    let requests = flatten_collection_requests(&items);
    Ok(CollectionSummary {
        id,
        name,
        description,
        tags,
        path: path.to_path_buf(),
        requests,
        items,
        availability: CollectionAvailability::Available,
        error: None,
    })
}

fn flatten_collection_requests(items: &[CollectionItemSummary]) -> Vec<RequestSummary> {
    let mut requests = Vec::new();
    for item in items {
        match item {
            CollectionItemSummary::Request(request) => requests.push(request.clone()),
            CollectionItemSummary::Folder(folder) => {
                requests.extend(flatten_collection_requests(&folder.items));
            }
        }
    }
    requests
}

/// Returns the ordered request IDs below a folder in a collection item tree.
pub fn collection_folder_request_ids(
    items: &[CollectionItemSummary],
    folder_id: &str,
) -> Result<(String, Vec<String>), String> {
    let folder = find_collection_folder(items, folder_id)
        .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
    let mut request_ids = Vec::new();
    collect_collection_request_ids(&folder.items, &mut request_ids);
    Ok((folder.name.clone(), request_ids))
}

fn find_collection_folder<'a>(
    items: &'a [CollectionItemSummary],
    folder_id: &str,
) -> Option<&'a CollectionFolderSummary> {
    for item in items {
        if let CollectionItemSummary::Folder(folder) = item {
            if folder.id == folder_id {
                return Some(folder);
            }
            if let Some(found) = find_collection_folder(&folder.items, folder_id) {
                return Some(found);
            }
        }
    }
    None
}

fn collect_collection_request_ids(items: &[CollectionItemSummary], request_ids: &mut Vec<String>) {
    for item in items {
        match item {
            CollectionItemSummary::Request(request) => request_ids.push(request.id.clone()),
            CollectionItemSummary::Folder(folder) => {
                collect_collection_request_ids(&folder.items, request_ids);
            }
        }
    }
}

fn parse_collection_items(
    items: &[Value],
    requests: &std::collections::HashMap<&str, &RequestSummary>,
    item_ids: &mut HashSet<String>,
) -> Result<Vec<CollectionItemSummary>, String> {
    items
        .iter()
        .map(|item| {
            let kind = required_string(item, "kind", "collection item")?;
            let id = required_string(item, "id", "collection item")?;
            if item_ids
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&id))
                || !item_ids.insert(id.clone())
            {
                return Err(format!("collection item ID `{id}` is duplicated"));
            }
            match kind.as_str() {
                "request" => requests
                    .get(id.as_str())
                    .map(|request| CollectionItemSummary::Request((*request).clone()))
                    .ok_or_else(|| format!("collection tree references unknown request `{id}`")),
                "folder" => {
                    let name = required_string(item, "name", "collection folder")?;
                    if name.trim().is_empty() {
                        return Err(format!("collection folder `{id}` has an empty name"));
                    }
                    let nested = item.get("items").and_then(Value::as_array).ok_or_else(|| {
                        format!("collection folder `{id}` is missing its items array")
                    })?;
                    let (description, tags) = parse_entity_metadata(item, "collection folder")?;
                    Ok(CollectionItemSummary::Folder(CollectionFolderSummary {
                        description,
                        tags,
                        id,
                        name,
                        items: parse_collection_items(nested, requests, item_ids)?,
                    }))
                }
                _ => Err(format!(
                    "collection item `{id}` has unsupported kind `{kind}`"
                )),
            }
        })
        .collect()
}

fn tree_folder_count(items: &[CollectionItemSummary]) -> usize {
    items
        .iter()
        .map(|item| match item {
            CollectionItemSummary::Request(_) => 0,
            CollectionItemSummary::Folder(folder) => 1 + tree_folder_count(&folder.items),
        })
        .sum()
}

fn ensure_collection_root_items(manifest: &mut Value) -> Result<(), String> {
    if manifest.get("items").is_some() {
        if manifest.get("items").and_then(Value::as_array).is_none() {
            return Err("collection.json items must be an array".into());
        }
        return Ok(());
    }
    let requests = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    manifest["items"] = Value::Array(
        requests
            .iter()
            .map(|request| {
                Ok(serde_json::json!({
                    "kind": "request",
                    "id": required_string(request, "id", "request index entry")?
                }))
            })
            .collect::<Result<Vec<_>, String>>()?,
    );
    Ok(())
}

fn request_method_from_file(collection_path: &Path, entry: &Value) -> Option<String> {
    let relative = Path::new(entry.get("file")?.as_str()?);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return None;
    }
    let path = fs::canonicalize(collection_path.join(relative)).ok()?;
    if !path.starts_with(collection_path) {
        return None;
    }
    let payload = read_json(&path).ok()?;
    if payload.get("kind")?.as_str()? != "request"
        || payload.get("id")?.as_str()? != entry.get("id")?.as_str()?
    {
        return None;
    }
    payload
        .get("request")?
        .get("method")?
        .as_str()
        .filter(|method| !method.trim().is_empty())
        .map(str::to_ascii_uppercase)
}

pub fn create_collection(
    workspace_path: impl AsRef<Path>,
    requested_name: &str,
) -> Result<CollectionSummary, String> {
    let root = workspace_path.as_ref();
    let workspace = if root.join("workspace.json").exists() {
        open_workspace(root)?
    } else {
        open_or_create_workspace(root)?
    };
    let _write_lock = crate::storage_lock::workspace_write_lock(&workspace.root)?;
    let workspace = open_workspace(&workspace.root)?;
    let name = requested_name.trim();
    if name.is_empty() {
        return Err("collection name must not be empty".into());
    }
    let mut registry = read_json(&workspace.root.join("collections.json"))?;
    let entries = registry
        .get("collections")
        .and_then(Value::as_array)
        .ok_or("collections.json is missing its collections array")?;
    let existing_names = entries
        .iter()
        .filter_map(|entry| entry.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect::<Vec<_>>();
    let existing_ids = entries
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect::<Vec<_>>();
    let name = deduplicate_name(name, &existing_names);
    let base_id = collection_slug(&name)?;
    let id = deduplicate_id(&base_id, &existing_ids);
    let relative_path = format!("collections/{id}.pfox");
    let collections_dir = workspace.root.join("collections");
    fs::create_dir_all(&collections_dir)
        .map_err(|error| format!("{}: {error}", collections_dir.display()))?;
    let target = collections_dir.join(format!("{id}.pfox"));
    crate::storage_lock::check_target_case(&target)?;
    if target.exists() {
        return Err(format!(
            "collection path already exists: {}",
            target.display()
        ));
    }
    let temp = collections_dir.join(format!(".{id}.{}.tmp", std::process::id()));
    fs::create_dir(&temp).map_err(|error| format!("{}: {error}", temp.display()))?;
    let mut published = false;
    let create_result: Result<(), String> = (|| {
        for directory in ["requests", "request-files"] {
            fs::create_dir(temp.join(directory))
                .map_err(|error| format!("{}: {error}", temp.join(directory).display()))?;
        }
        fs::write(
            temp.join(".gitignore"),
            "# Local execution history. Uncomment if this collection is stored in git.\n# /history/\n",
        )
        .map_err(|error| format!("{}: {error}", temp.join(".gitignore").display()))?;
        atomic_write_json(
            &temp.join("collection.json"),
            &serde_json::json!({
                "kind": "collection",
                "schema_version": 1,
                "id": id,
                "name": name,
                "requests": [],
                "items": [],
            }),
        )?;
        fs::rename(&temp, &target).map_err(|error| format!("{}: {error}", target.display()))?;
        published = true;
        registry
            .get_mut("collections")
            .and_then(Value::as_array_mut)
            .ok_or("collections.json is missing its collections array")?
            .push(serde_json::json!({
                "id": id,
                "name": name,
                "path": relative_path,
                "path_kind": "workspace_relative",
                "storage": "workspace",
            }));
        atomic_write_json(&workspace.root.join("collections.json"), &registry)?;
        Ok(())
    })();
    if create_result.is_err() {
        let _ = fs::remove_dir_all(&temp);
        if published {
            let _ = fs::remove_dir_all(&target);
        }
    }
    create_result?;
    Ok(CollectionSummary {
        id,
        name,
        description: String::new(),
        tags: Vec::new(),
        path: target,
        requests: Vec::new(),
        items: Vec::new(),
        availability: CollectionAvailability::Available,
        error: None,
    })
}

pub fn link_collection(
    workspace_path: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
) -> Result<CollectionSummary, String> {
    let root = workspace_path.as_ref();
    let workspace = if root.join("workspace.json").exists() {
        open_workspace(root)?
    } else {
        open_or_create_workspace(root)?
    };
    let _write_lock = crate::storage_lock::workspace_write_lock(&workspace.root)?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    if workspace.root.starts_with(&collection_path)
        || ["runtime", "temp", "settings"]
            .iter()
            .any(|dir| collection_path.starts_with(workspace.root.join(dir)))
    {
        return Err("collection path overlaps a reserved workspace directory".into());
    }
    let collection = read_collection_summary(&collection_path, None, "")?;
    if collection.name.trim().is_empty() {
        return Err(format!(
            "{} has no collection name",
            collection_path.display()
        ));
    }
    let registry_path = workspace.root.join("collections.json");
    let mut registry = read_json(&registry_path)?;
    let entries = registry
        .get_mut("collections")
        .and_then(Value::as_array_mut)
        .ok_or("collections.json is missing its collections array")?;
    for entry in entries.iter() {
        if entry
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| id.eq_ignore_ascii_case(&collection.id))
        {
            return Err(format!(
                "collection ID `{}` is already registered",
                collection.id
            ));
        }
        let existing = entry.get("path").and_then(Value::as_str);
        let existing_kind = entry.get("path_kind").and_then(Value::as_str);
        let existing_path = match (existing_kind, existing) {
            (Some("absolute"), Some(path)) => Some(PathBuf::from(path)),
            (Some("workspace_relative"), Some(path)) => Some(workspace.root.join(path)),
            _ => None,
        };
        if let Some(existing) = existing_path.and_then(|path| fs::canonicalize(path).ok()) {
            let existing_folded = existing.to_string_lossy().to_lowercase();
            let new_folded = collection_path.to_string_lossy().to_lowercase();
            if existing_folded == new_folded
                || existing.starts_with(&collection_path)
                || collection_path.starts_with(&existing)
            {
                return Err(format!(
                    "collection path overlaps a registered collection: {}",
                    collection_path.display()
                ));
            }
        }
    }
    entries.push(serde_json::json!({
        "id": collection.id,
        "name": collection.name,
        "path": collection_path,
        "path_kind": "absolute",
        "storage": "linked",
    }));
    atomic_write_json(&registry_path, &registry)?;
    open_workspace(&workspace.root)?
        .collections
        .into_iter()
        .find(|registered| registered.id == collection.id)
        .ok_or_else(|| {
            format!(
                "linked collection `{}` was not visible after registration",
                collection.id
            )
        })
}

pub fn rename_collection(
    workspace_path: impl AsRef<Path>,
    collection_id: &str,
    requested_name: &str,
) -> Result<CollectionSummary, String> {
    let workspace = open_workspace(workspace_path)?;
    let _write_lock = crate::storage_lock::workspace_write_lock(&workspace.root)?;
    let workspace = open_workspace(&workspace.root)?;
    let name = requested_name.trim();
    if name.is_empty() {
        return Err("collection name must not be empty".into());
    }
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
    let _collection_lock = crate::storage_lock::collection_write_lock(&collection.path)?;
    let normalized_name = name.to_lowercase();
    if workspace.collections.iter().any(|candidate| {
        candidate.id != collection_id && candidate.name.trim().to_lowercase() == normalized_name
    }) {
        return Err(format!("collection name `{name}` is already in use"));
    }

    let manifest_path = collection.path.join("collection.json");
    let registry_path = workspace.root.join("collections.json");
    let mut manifest = read_json(&manifest_path)?;
    let mut registry = read_json(&registry_path)?;
    let manifest_name = manifest
        .get_mut("name")
        .ok_or("collection.json is missing its name")?;
    *manifest_name = Value::String(name.to_owned());
    let entries = registry
        .get_mut("collections")
        .and_then(Value::as_array_mut)
        .ok_or("collections.json is missing its collections array")?;
    let registry_entry = entries
        .iter_mut()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(collection_id))
        .ok_or_else(|| format!("collection `{collection_id}` is no longer registered"))?;
    let registry_name = registry_entry
        .get_mut("name")
        .ok_or("collection registry entry is missing its name")?;
    *registry_name = Value::String(name.to_owned());

    let original_manifest = read_json(&manifest_path)?;
    atomic_write_json(&manifest_path, &manifest)?;
    if let Err(error) = atomic_write_json(&registry_path, &registry) {
        if let Err(rollback_error) = atomic_write_json(&manifest_path, &original_manifest) {
            return Err(format!(
                "{error}; restoring collection manifest also failed: {rollback_error}"
            ));
        }
        return Err(error);
    }

    let mut renamed = collection.clone();
    renamed.name = name.to_owned();
    Ok(renamed)
}

fn collection_slug(name: &str) -> Result<String, String> {
    let slug = name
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
    let slug = if slug.is_empty() {
        "collection".into()
    } else {
        slug
    };
    Ok(if is_windows_reserved_stem(&slug) {
        format!("collection-{slug}")
    } else {
        slug
    })
}

pub(crate) fn is_windows_reserved_stem(stem: &str) -> bool {
    let stem = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
    ) || ["com", "lpt"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(suffix.as_bytes(), [b'1'..=b'9']) || matches!(suffix, "¹" | "²" | "³")
        })
    })
}

fn deduplicate_name(name: &str, existing: &[String]) -> String {
    if !existing
        .iter()
        .any(|candidate| candidate.to_lowercase() == name.to_lowercase())
    {
        return name.to_owned();
    }
    let mut suffix = 2;
    loop {
        let candidate = format!("{name} {suffix}");
        if !existing
            .iter()
            .any(|existing| existing.to_lowercase() == candidate.to_lowercase())
        {
            return candidate;
        }
        suffix += 1;
    }
}

fn deduplicate_id(base: &str, existing: &[String]) -> String {
    if !existing
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(base))
    {
        return base.to_owned();
    }
    let mut suffix = 2;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !existing
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
        suffix += 1;
    }
}

pub fn load_collection_request(
    collection_path: impl AsRef<Path>,
    request_id: &str,
) -> Result<SavedRequest, String> {
    let resolved_request_path = collection_request_source_path(collection_path, request_id)?;
    let payload: Value = read_json(&resolved_request_path)?;
    parse_saved_request(payload, request_id)
}

/// Restores a previously saved request snapshot without reading its current file.
pub fn parse_saved_request_snapshot(
    snapshot: &str,
    request_id: &str,
) -> Result<SavedRequest, String> {
    let payload = serde_json::from_str(snapshot)
        .map_err(|error| format!("invalid saved request snapshot: {error}"))?;
    parse_saved_request(payload, request_id)
}

fn parse_saved_request(payload: Value, request_id: &str) -> Result<SavedRequest, String> {
    if payload.get("kind").and_then(Value::as_str) != Some("request")
        || payload.get("schema_version").and_then(Value::as_u64) != Some(1)
        || payload.get("id").and_then(Value::as_str) != Some(request_id)
    {
        return Err("request file kind, schema version, or ID is invalid".into());
    }
    let name = required_string(&payload, "name", "request file")?;
    let request = payload
        .get("request")
        .ok_or("request file is missing its request object")?;
    let method = required_string(request, "method", "request")?.to_ascii_uppercase();
    let url = required_string(request, "url", "request")?;
    let path_params = parse_fields(request.get("path_params"), "request.path_params")?;
    let query_params = parse_fields(request.get("query_params"), "request.query_params")?;
    let headers = parse_fields(request.get("headers"), "request.headers")?;
    let authorization = parse_saved_authorization(request.get("authorization"))?;
    let body = parse_saved_body(request.get("body"))?;
    let settings = parse_saved_request_settings(request.get("settings"))?;
    let (description, tags) = parse_request_metadata(&payload)?;
    Ok(SavedRequest {
        id: request_id.to_owned(),
        name,
        description,
        tags,
        method,
        url,
        path_params,
        query_params,
        headers,
        authorization,
        body,
        pre_request_script: request
            .get("scripts")
            .and_then(|scripts| scripts.get("pre_request"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        post_response_script: request
            .get("scripts")
            .and_then(|scripts| scripts.get("post_response"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        timeout_ms: settings.timeout_ms,
        follow_redirects: settings.follow_redirects,
        max_redirects: settings.max_redirects,
        verify_tls_certificates: settings.verify_tls_certificates,
        strip_sensitive_headers_on_cross_origin: settings.strip_sensitive_headers_on_cross_origin,
        additional_sensitive_headers: settings.additional_sensitive_headers,
        record_history: settings.record_history,
        snapshot: serde_json::to_string(&payload).map_err(|error| error.to_string())?,
    })
}

/// Resolves the current canonical source file for a request ID in a collection.
pub fn collection_request_source_path(
    collection_path: impl AsRef<Path>,
    request_id: &str,
) -> Result<PathBuf, String> {
    validate_request_id(request_id)?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest: Value = read_json(&collection_path.join("collection.json"))?;
    if manifest.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err("collection.json has an unsupported kind".into());
    }
    let entries = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    let entry = entries
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id))
        .ok_or_else(|| format!("request `{request_id}` is not indexed in this collection"))?;
    let request_file = required_string(entry, "file", "request index entry")?;
    let relative_file = Path::new(&request_file);
    if relative_file.is_absolute()
        || relative_file
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(format!("unsafe request file path `{request_file}`"));
    }
    let request_path = collection_path.join(relative_file);
    crate::storage_lock::check_relative_case(&collection_path, relative_file)?;
    let resolved_request_path = fs::canonicalize(&request_path)
        .map_err(|error| format!("{}: {error}", request_path.display()))?;
    if !resolved_request_path.starts_with(&collection_path) {
        return Err(format!(
            "request path escapes collection: {}",
            request_path.display()
        ));
    }
    Ok(resolved_request_path)
}

/// Loads collection and ancestor-folder scripts for a request, in Postman execution order.
pub fn load_inherited_script_plan(
    collection_path: impl AsRef<Path>,
    request_id: &str,
) -> Result<RequestScriptPlan, String> {
    validate_request_id(request_id)?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest = read_json(&collection_path.join("collection.json"))?;
    if manifest.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err("collection.json has an unsupported kind".into());
    }
    let entry_exists = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?
        .iter()
        .any(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id));
    if !entry_exists {
        return Err(format!(
            "request `{request_id}` is not indexed in this collection"
        ));
    }
    let collection_name = manifest
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Collection");
    let mut plan = RequestScriptPlan::default();
    append_item_scripts(&manifest, "collection", collection_name, &mut plan)?;
    if let Some(items) = manifest.get("items") {
        let items = items
            .as_array()
            .ok_or("collection.json items must be an array")?;
        if !find_request_script_path(items, request_id, &mut plan)? {
            return Err(format!(
                "collection tree does not contain indexed request `{request_id}`"
            ));
        }
    }
    Ok(plan)
}

fn find_request_script_path(
    items: &[Value],
    request_id: &str,
    plan: &mut RequestScriptPlan,
) -> Result<bool, String> {
    for item in items {
        match item.get("kind").and_then(Value::as_str) {
            Some("request") if item.get("id").and_then(Value::as_str) == Some(request_id) => {
                return Ok(true);
            }
            Some("folder") => {
                let mut nested_plan = plan.clone();
                let folder_id = required_string(item, "id", "collection folder")?;
                let folder_name = required_string(item, "name", "collection folder")?;
                append_item_scripts(
                    item,
                    &format!("folder:{folder_id}"),
                    &folder_name,
                    &mut nested_plan,
                )?;
                let children = item
                    .get("items")
                    .and_then(Value::as_array)
                    .ok_or_else(|| format!("collection folder `{folder_id}` is missing items"))?;
                if find_request_script_path(children, request_id, &mut nested_plan)? {
                    *plan = nested_plan;
                    return Ok(true);
                }
            }
            _ => {}
        }
    }
    Ok(false)
}

fn append_item_scripts(
    item: &Value,
    scope: &str,
    name: &str,
    plan: &mut RequestScriptPlan,
) -> Result<(), String> {
    let Some(scripts) = item.get("scripts") else {
        return Ok(());
    };
    if !scripts.is_object() {
        return Err(format!("{scope} scripts must be an object"));
    }
    let read_stage = |key: &str| -> Result<String, String> {
        match scripts.get(key) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(source)) => Ok(source.clone()),
            Some(_) => Err(format!("{scope} script `{key}` must be a string")),
        }
    };
    plan.append(
        scope,
        name,
        read_stage("pre_request")?,
        read_stage("post_response")?,
    );
    Ok(())
}

pub fn save_collection_request(
    collection_path: impl AsRef<Path>,
    request: &SavedRequest,
    expected_snapshot: Option<&str>,
) -> Result<String, String> {
    save_collection_request_at(collection_path.as_ref(), request, expected_snapshot, None)
}

/// Creates a request in a folder, or at the collection root when no folder is given.
pub fn create_collection_request_in_folder(
    collection_path: impl AsRef<Path>,
    request: &SavedRequest,
    folder_id: Option<&str>,
) -> Result<String, String> {
    save_collection_request_at(collection_path.as_ref(), request, None, folder_id)
}

fn save_collection_request_at(
    collection_path: &Path,
    request: &SavedRequest,
    expected_snapshot: Option<&str>,
    folder_id: Option<&str>,
) -> Result<String, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path)?;
    validate_request_id(&request.id)?;
    if !matches!(
        request.authorization,
        crate::AuthorizationDraft::Unsupported { .. }
    ) {
        crate::auth::validate_saved_authorization(&request.authorization)?;
    }
    if request.name.trim().is_empty() {
        return Err("request name must not be empty".into());
    }
    if request.method.is_empty()
        || request
            .method
            .bytes()
            .any(|byte| !byte.is_ascii_alphanumeric() && !b"!#$%&'*+-.^_`|~".contains(&byte))
    {
        return Err("request method must be an HTTP token".into());
    }
    if request.url.contains('?') {
        return Err("request URL must not contain query parameters".into());
    }
    let collection_path = fs::canonicalize(collection_path)
        .map_err(|error| format!("{}: {error}", collection_path.display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_json(&manifest_path)?;
    let original_manifest = manifest.clone();
    if manifest.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err("collection.json has an unsupported kind".into());
    }
    ensure_collection_root_items(&mut manifest)?;
    let entries = manifest
        .get_mut("requests")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its requests array")?;
    if entries.iter().any(|entry| {
        entry
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| id != request.id && id.eq_ignore_ascii_case(&request.id))
    }) {
        return Err(format!(
            "Request ID conflict: `{}`. Rename the existing request.",
            request.id
        ));
    }
    let existing_index = entries
        .iter()
        .position(|entry| entry.get("id").and_then(Value::as_str) == Some(request.id.as_str()));
    let requests_dir = collection_path.join("requests");
    fs::create_dir_all(&requests_dir)
        .map_err(|error| format!("{}: {error}", requests_dir.display()))?;
    let requests_dir = fs::canonicalize(&requests_dir)
        .map_err(|error| format!("{}: {error}", requests_dir.display()))?;
    if !requests_dir.starts_with(&collection_path) {
        return Err("requests directory escapes collection".into());
    }
    let request_path = requests_dir.join(format!("{}.json", request.id));
    let mut previous_request = None;
    if let Some(expected) = expected_snapshot {
        let index = existing_index
            .ok_or_else(|| format!("request `{}` is no longer indexed", request.id))?;
        let indexed_file = required_string(&entries[index], "file", "request index entry")?;
        let indexed_path = Path::new(&indexed_file);
        if indexed_path.is_absolute()
            || indexed_path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(format!("unsafe request file path `{indexed_file}`"));
        }
        let current_path = collection_path.join(indexed_path);
        let resolved_current = fs::canonicalize(&current_path)
            .map_err(|error| format!("{}: {error}", current_path.display()))?;
        if !resolved_current.starts_with(&collection_path) {
            return Err("request path escapes collection".into());
        }
        if resolved_current != request_path {
            return Err("indexed request file does not match its canonical path".into());
        }
        let current = read_json(&resolved_current)?;
        let expected: Value = serde_json::from_str(expected)
            .map_err(|error| format!("invalid saved snapshot: {error}"))?;
        if current != expected {
            return Err(
                "request changed on disk since it was opened; reload or save a copy".into(),
            );
        }
        previous_request = Some(current);
    } else {
        if existing_index.is_some() || request_path.exists() {
            return Err(format!("request ID `{}` already exists", request.id));
        }
    }
    let payload = saved_request_value(request);
    let snapshot = serde_json::to_string(&payload).map_err(|error| error.to_string())?;
    let entry = serde_json::json!({
        "id": request.id,
        "name": request.name,
        "method": request.method.to_ascii_uppercase(),
        "file": format!("requests/{}.json", request.id),
    });
    if let Some(index) = existing_index {
        entries[index] = entry;
    } else {
        entries.push(entry);
        crate::collection_folders::target_items(&mut manifest, folder_id)?
            .push(serde_json::json!({"kind":"request", "id": request.id}));
    }
    let request_changed = previous_request.as_ref() != Some(&payload);
    let manifest_changed = manifest != original_manifest;
    if request_changed {
        if expected_snapshot.is_some() {
            atomic_write_json(&request_path, &payload)?;
        } else {
            atomic_create_json(&request_path, &payload)?;
        }
    }
    if manifest_changed && let Err(error) = atomic_write_json(&manifest_path, &manifest) {
        if request_changed {
            let rollback = match previous_request {
                Some(previous) => atomic_write_json(&request_path, &previous),
                None => fs::remove_file(&request_path).map_err(|e| e.to_string()),
            };
            if let Err(rollback_error) = rollback {
                return Err(format!(
                    "{error}; request rollback failed: {rollback_error}"
                ));
            }
        }
        return Err(error);
    }
    Ok(snapshot)
}

pub fn rename_collection_request(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    requested_name: &str,
) -> Result<SavedRequest, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let name = requested_name.trim();
    if name.is_empty() {
        return Err("request name must not be empty".into());
    }
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let request = load_collection_request(&collection_path, request_id)?;
    let expected: Value = serde_json::from_str(&request.snapshot)
        .map_err(|error| format!("invalid saved request snapshot: {error}"))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_json(&manifest_path)?;
    if manifest.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err("collection.json has an unsupported kind".into());
    }
    crate::collection_folders::ensure_collection_tree(&mut manifest)?;
    let entries = manifest
        .get_mut("requests")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its requests array")?;
    let entry = entries
        .iter_mut()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id))
        .ok_or_else(|| format!("request `{request_id}` is no longer indexed"))?;
    let relative_file = required_string(entry, "file", "request index entry")?;
    let relative_path = Path::new(&relative_file);
    if relative_path.is_absolute()
        || relative_path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(format!("unsafe request file path `{relative_file}`"));
    }
    let request_path = collection_path.join(relative_path);
    let resolved_request_path = fs::canonicalize(&request_path)
        .map_err(|error| format!("{}: {error}", request_path.display()))?;
    if !resolved_request_path.starts_with(&collection_path) {
        return Err(format!(
            "request path escapes collection: {}",
            request_path.display()
        ));
    }
    let mut payload = read_json(&resolved_request_path)?;
    if payload != expected {
        return Err("request changed on disk since it was opened; reload before renaming".into());
    }
    let original_payload = payload.clone();
    let original_manifest = read_json(&manifest_path)?;
    let payload_name = payload
        .get_mut("name")
        .ok_or("request file is missing its name")?;
    *payload_name = Value::String(name.to_owned());
    entry["name"] = Value::String(name.to_owned());
    atomic_write_json(&resolved_request_path, &payload)?;
    if let Err(error) = atomic_write_json(&manifest_path, &manifest) {
        if let Err(rollback_error) = atomic_write_json(&resolved_request_path, &original_payload) {
            return Err(format!(
                "{error}; restoring request file also failed: {rollback_error}"
            ));
        }
        if let Err(rollback_error) = atomic_write_json(&manifest_path, &original_manifest) {
            return Err(format!(
                "{error}; restoring collection index also failed: {rollback_error}"
            ));
        }
        return Err(error);
    }
    load_collection_request(&collection_path, request_id)
}

pub fn duplicate_collection_request(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    requested_name: &str,
) -> Result<SavedRequest, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let requested_name = requested_name.trim();
    if requested_name.is_empty() {
        return Err("request name must not be empty".into());
    }
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let source = load_collection_request(&collection_path, request_id)?;
    let expected: Value = serde_json::from_str(&source.snapshot)
        .map_err(|error| format!("invalid saved request snapshot: {error}"))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_json(&manifest_path)?;
    if manifest.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err("collection.json has an unsupported kind".into());
    }
    crate::collection_folders::ensure_collection_tree(&mut manifest)?;
    let entries = manifest
        .get_mut("requests")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its requests array")?;
    let source_index = entries
        .iter()
        .position(|entry| entry.get("id").and_then(Value::as_str) == Some(request_id))
        .ok_or_else(|| format!("request `{request_id}` is no longer indexed"))?;
    let source_entry = entries[source_index].clone();
    let source_file = required_string(&source_entry, "file", "request index entry")?;
    let source_relative = Path::new(&source_file);
    if source_relative.is_absolute()
        || source_relative
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(format!("unsafe request file path `{source_file}`"));
    }
    let source_path = collection_path.join(source_relative);
    let resolved_source_path = fs::canonicalize(&source_path)
        .map_err(|error| format!("{}: {error}", source_path.display()))?;
    if !resolved_source_path.starts_with(&collection_path) {
        return Err("request path escapes collection".into());
    }
    let mut payload = read_json(&resolved_source_path)?;
    if payload != expected {
        return Err(
            "request changed on disk since it was opened; reload before duplicating".into(),
        );
    }

    let names = entries
        .iter()
        .filter_map(|entry| entry.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect::<Vec<_>>();
    let ids = entries
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect::<Vec<_>>();
    let name = deduplicate_name(requested_name, &names);
    let base_id = collection_slug(&name)?;
    let id = deduplicate_id(&base_id, &ids);
    let requests_dir = collection_path.join("requests");
    let resolved_requests_dir = fs::canonicalize(&requests_dir)
        .map_err(|error| format!("{}: {error}", requests_dir.display()))?;
    if !resolved_requests_dir.starts_with(&collection_path) {
        return Err("requests directory escapes collection".into());
    }
    let destination = resolved_requests_dir.join(format!("{id}.json"));
    payload["id"] = Value::String(id.clone());
    payload["name"] = Value::String(name.clone());
    let mut entry = source_entry;
    entry["id"] = Value::String(id.clone());
    entry["name"] = Value::String(name);
    entry["file"] = Value::String(format!("requests/{id}.json"));
    entries.push(entry);
    crate::collection_folders::duplicate_collection_tree_item(&mut manifest, request_id, &id)?;

    atomic_create_json(&destination, &payload)?;
    if let Err(error) = atomic_write_json(&manifest_path, &manifest) {
        if let Err(rollback_error) = fs::remove_file(&destination) {
            return Err(format!(
                "{error}; removing unindexed duplicate also failed: {rollback_error}"
            ));
        }
        return Err(error);
    }
    load_collection_request(&collection_path, &id)
}

/// Copies a folder subtree with new item and request IDs, along with request assets and examples.
/// Runtime file references remain shared; run history and latest responses are not copied.
pub fn duplicate_collection_folder(
    collection_path: impl AsRef<Path>,
    folder_id: &str,
) -> Result<String, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let original_manifest = read_json(&manifest_path)?;
    let mut manifest = original_manifest.clone();
    let (duplicate_id, _duplicate_tree, id_map) =
        crate::collection_folders::duplicate_collection_folder_tree(&mut manifest, folder_id)?;
    let original_items = original_manifest
        .get("items")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its items array")?;
    let source_folder = find_value_item(original_items, folder_id)
        .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
    let mut source_request_ids = Vec::new();
    collect_value_request_ids(source_folder, &mut source_request_ids);
    manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    let source_entries = original_manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    let mut created_files = Vec::new();
    let result = (|| {
        for source_id in &source_request_ids {
            let destination_id = id_map
                .get(source_id)
                .ok_or_else(|| format!("request `{source_id}` was not assigned a new ID"))?;
            validate_request_id(source_id)?;
            validate_request_id(destination_id)?;
            if !source_entries
                .iter()
                .any(|entry| entry.get("id").and_then(Value::as_str) == Some(source_id))
            {
                continue;
            }
            let source_entry = source_entries
                .iter()
                .find(|entry| entry.get("id").and_then(Value::as_str) == Some(source_id))
                .ok_or_else(|| format!("request `{source_id}` is not indexed"))?;
            let source_file = required_string(source_entry, "file", "request index entry")?;
            let source_path = collection_path.join(&source_file);
            let resolved_source = fs::canonicalize(&source_path)
                .map_err(|error| format!("{}: {error}", source_path.display()))?;
            if !resolved_source.starts_with(&collection_path) {
                return Err("request path escapes collection".into());
            }
            let mut payload = read_json(&resolved_source)?;
            payload["id"] = Value::String(destination_id.clone());
            let relative = format!("requests/{destination_id}.json");
            let destination_path = collection_path.join(&relative);
            if let Some(destination_assets) = crate::assets::duplicate_request_assets(
                &collection_path,
                source_id,
                destination_id,
                &mut payload,
            )? {
                created_files.push(destination_assets);
            }
            atomic_create_json(&destination_path, &payload)?;
            created_files.push(destination_path);
            crate::response_examples::clone_response_examples_for_request(
                &collection_path,
                source_id,
                destination_id,
            )?;
            let examples_path = collection_path.join("examples").join(destination_id);
            if examples_path.exists() {
                created_files.push(examples_path);
            }
            let mut entry = source_entry.clone();
            entry["id"] = Value::String(destination_id.clone());
            entry["file"] = Value::String(relative);
            manifest
                .get_mut("requests")
                .and_then(Value::as_array_mut)
                .ok_or("collection.json is missing its requests array")?
                .push(entry);
        }
        atomic_write_json(&manifest_path, &manifest)
    })();
    if let Err(error) = result {
        for path in created_files.iter().rev() {
            if path.is_dir() {
                let _ = fs::remove_dir_all(path);
            } else {
                let _ = fs::remove_file(path);
            }
        }
        return Err(error);
    }
    Ok(duplicate_id)
}

fn find_value_item<'a>(items: &'a [Value], id: &str) -> Option<&'a Value> {
    for item in items {
        if item.get("id").and_then(Value::as_str) == Some(id) {
            return Some(item);
        }
        if let Some(children) = item.get("items").and_then(Value::as_array)
            && let Some(found) = find_value_item(children, id)
        {
            return Some(found);
        }
    }
    None
}

fn collect_value_request_ids(item: &Value, result: &mut Vec<String>) {
    match item.get("kind").and_then(Value::as_str) {
        Some("request") => {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                result.push(id.to_owned());
            }
        }
        Some("folder") => {
            if let Some(children) = item.get("items").and_then(Value::as_array) {
                for child in children {
                    collect_value_request_ids(child, result);
                }
            }
        }
        _ => {}
    }
}

fn validate_request_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err("request ID must contain only lowercase letters, digits, and hyphens".into());
    }
    if is_windows_reserved_stem(id) {
        return Err("request ID is a reserved Windows file name".into());
    }
    Ok(())
}

pub fn scan_saved_request_secret_leaks(
    request: &SavedRequest,
    known_secrets: &[String],
) -> Vec<crate::SecretLeakFinding> {
    crate::scan_secret_leaks(&saved_request_value(request), known_secrets)
}

fn saved_request_value(request: &SavedRequest) -> Value {
    let fields = |fields: &[crate::NameValue]| {
        fields
            .iter()
            .map(|field| {
                serde_json::json!({
                    "name": field.name,
                    "value": field.value,
                    "enabled": field.enabled,
                    "description": field.description,
                })
            })
            .collect::<Vec<_>>()
    };
    let body = match &request.body {
        SavedRequestBody::Empty => serde_json::json!({ "kind": "empty" }),
        SavedRequestBody::Raw { text, content_type } => serde_json::json!({
            "kind": "raw",
            "text": text,
            "content_type": if content_type.is_empty() { Value::Null } else { Value::String(content_type.clone()) },
        }),
        SavedRequestBody::Graphql {
            document,
            variables,
            operation_name,
        } => serde_json::json!({
            "kind": "graphql",
            "document": document,
            "variables": variables,
            "operation_name": operation_name,
        }),
        SavedRequestBody::FormUrlEncoded(fields_value) => serde_json::json!({
            "kind": "form_urlencoded",
            "fields": fields(fields_value),
        }),
        SavedRequestBody::Multipart(parts) => serde_json::json!({
            "kind": "multipart",
            "fields": parts.iter().map(|field| {
                let value = match &field.value {
                    crate::MultipartFieldValue::Text(value) => serde_json::json!({"kind":"text", "value":value}),
                    crate::MultipartFieldValue::File { reference, content_type } => match reference {
                        crate::RequestFileReference::Runtime { id } => serde_json::json!({"kind":"file", "reference":{"kind":"runtime", "id":id}, "content_type":content_type}),
                        crate::RequestFileReference::CollectionAsset { path } => serde_json::json!({"kind":"file", "reference":{"kind":"collection_asset", "path":path}, "content_type":content_type}),
                    }
                };
                serde_json::json!({"name":field.name, "enabled":field.enabled, "value":value, "headers":fields(&field.headers)})
            }).collect::<Vec<_>>(),
        }),
        SavedRequestBody::BinaryFile {
            reference,
            content_type,
        } => {
            let reference = match reference {
                crate::RequestFileReference::Runtime { id } => {
                    serde_json::json!({"kind":"runtime", "id":id})
                }
                crate::RequestFileReference::CollectionAsset { path } => {
                    serde_json::json!({"kind":"collection_asset", "path":path})
                }
            };
            serde_json::json!({"kind":"binary_file", "reference":reference, "content_type":content_type})
        }
    };
    serde_json::json!({
        "kind": "request",
        "schema_version": 1,
        "id": request.id,
        "name": request.name,
        "description": request.description,
        "tags": normalize_tags(&request.tags),
        "request": {
            "method": request.method,
            "url": request.url,
            "path_params": fields(&request.path_params),
            "query_params": fields(&request.query_params),
            "headers": fields(&request.headers),
            "authorization": saved_authorization_value(&request.authorization),
            "body": body,
            "scripts": {
                "pre_request": request.pre_request_script,
                "post_response": request.post_response_script,
            },
            "settings": {
                "timeout_ms": request.timeout_ms,
                "follow_redirects": request.follow_redirects,
                "max_redirects": request.max_redirects,
                "verify_tls_certificates": request.verify_tls_certificates,
                "strip_sensitive_headers_on_cross_origin": request.strip_sensitive_headers_on_cross_origin,
                "additional_sensitive_headers": request.additional_sensitive_headers,
                "record_history": request.record_history,
            },
        },
    })
}

fn parse_request_metadata(payload: &Value) -> Result<(String, Vec<String>), String> {
    parse_entity_metadata(payload, "request")
}

fn parse_entity_metadata(payload: &Value, context: &str) -> Result<(String, Vec<String>), String> {
    let description = payload
        .get("description")
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{context} description must be a string"))
        })
        .transpose()?
        .unwrap_or_default();
    let tags = payload
        .get("tags")
        .map(|value| {
            value
                .as_array()
                .ok_or_else(|| format!("{context} tags must be an array"))?
                .iter()
                .map(|tag| {
                    tag.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| format!("{context} tags must contain only strings"))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .unwrap_or_default();
    Ok((description, normalize_tags(&tags)))
}

pub(crate) fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    tags.iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty())
        .filter(|tag| seen.insert(tag.to_lowercase()))
        .map(str::to_owned)
        .collect()
}

fn parse_saved_request_settings(settings: Option<&Value>) -> Result<SavedRequestSettings, String> {
    let Some(settings) = settings else {
        return Ok(SavedRequestSettings::default());
    };
    let settings = settings
        .as_object()
        .ok_or("request.settings must be an object")?;
    let timeout_ms = settings
        .get("timeout_ms")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_u64()
                .ok_or("request.settings.timeout_ms must be a non-negative integer")
        })
        .transpose()?;
    let follow_redirects = settings
        .get("follow_redirects")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_bool()
                .ok_or("request.settings.follow_redirects must be a boolean")
        })
        .transpose()?;
    let max_redirects = settings
        .get("max_redirects")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .ok_or("request.settings.max_redirects must be a non-negative integer")
        })
        .transpose()?;
    let verify_tls_certificates = settings
        .get("verify_tls_certificates")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_bool()
                .ok_or("request.settings.verify_tls_certificates must be a boolean")
        })
        .transpose()?;
    let strip_sensitive_headers = settings
        .get("strip_sensitive_headers_on_cross_origin")
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_bool()
                .ok_or("request.settings.strip_sensitive_headers_on_cross_origin must be a boolean")
        })
        .transpose()?;
    let additional_sensitive_headers = settings
        .get("additional_sensitive_headers")
        .map(|value| {
            value
                .as_array()
                .ok_or("request.settings.additional_sensitive_headers must be an array")?
                .iter()
                .map(|name| {
                    name.as_str()
                        .filter(|name| !name.trim().is_empty())
                        .map(str::to_owned)
                        .ok_or("request.settings contains an invalid sensitive header name")
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .unwrap_or_default();
    let record_history = settings
        .get("record_history")
        .map(|value| {
            value
                .as_bool()
                .ok_or("request.settings.record_history must be a boolean")
        })
        .transpose()?
        .unwrap_or(true);
    Ok(SavedRequestSettings {
        timeout_ms,
        follow_redirects,
        max_redirects,
        verify_tls_certificates,
        strip_sensitive_headers_on_cross_origin: strip_sensitive_headers,
        additional_sensitive_headers,
        record_history,
    })
}

pub(crate) fn atomic_write_json(path: &Path, value: &Value) -> Result<(), String> {
    atomic_write_json_inner(path, value, false)
}

pub(crate) fn atomic_create_json(path: &Path, value: &Value) -> Result<(), String> {
    atomic_write_json_inner(path, value, true)
}

fn atomic_write_json_inner(path: &Path, value: &Value, create_only: bool) -> Result<(), String> {
    use std::io::Write;
    static TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = path.parent().ok_or("target path has no parent directory")?;
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    crate::storage_lock::cleanup_atomic_temps(parent);
    crate::storage_lock::check_target_case(path)?;
    let (temp_path, mut file) = loop {
        let temp_path = parent.join(format!(
            ".{}.{}.{}.tmp",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("request"),
            std::process::id(),
            TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => break (temp_path, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{}: {error}", temp_path.display())),
        }
    };
    let result = (|| {
        serde_json::to_writer_pretty(&mut file, value).map_err(|error| error.to_string())?;
        file.write_all(b"\n").map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        if create_only {
            fs::hard_link(&temp_path, path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let _ = fs::remove_file(&temp_path);
            Ok(())
        } else {
            fs::rename(&temp_path, path).map_err(|error| format!("{}: {error}", path.display()))
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result?;
    #[cfg(unix)]
    // The rename has already committed. Some filesystems do not support
    // directory sync; reporting an uncommitted write here would break rollback.
    let _ = fs::File::open(parent).and_then(|directory| directory.sync_all());
    Ok(())
}

fn parse_fields(value: Option<&Value>, source: &str) -> Result<Vec<crate::NameValue>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    value
        .as_array()
        .ok_or_else(|| format!("{source} must be an array"))?
        .iter()
        .map(|field| {
            Ok(crate::NameValue {
                name: required_string(field, "name", source)?,
                value: required_string(field, "value", source)?,
                description: field
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                enabled: field
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            })
        })
        .collect()
}

fn parse_saved_authorization(value: Option<&Value>) -> Result<crate::AuthorizationDraft, String> {
    let Some(value) = value else {
        return Ok(crate::AuthorizationDraft::None);
    };
    let authorization = match value.get("kind").and_then(Value::as_str) {
        Some("none") => crate::AuthorizationDraft::None,
        Some("bearer") => crate::AuthorizationDraft::Bearer {
            token: required_string(value, "token", "request.authorization")?,
        },
        Some("basic") => crate::AuthorizationDraft::Basic {
            username: required_string(value, "username", "request.authorization")?,
            password: required_string(value, "password", "request.authorization")?,
        },
        Some("api_key") => crate::AuthorizationDraft::ApiKey {
            name: required_string(value, "name", "request.authorization")?,
            value: required_string(value, "value", "request.authorization")?,
            placement: parse_auth_placement(value)?,
        },
        Some("custom") => crate::AuthorizationDraft::Custom {
            name: required_string(value, "name", "request.authorization")?,
            value: required_string(value, "value", "request.authorization")?,
            placement: parse_auth_placement(value)?,
        },
        Some(kind) => crate::AuthorizationDraft::Unsupported {
            kind: kind.to_owned(),
            raw: value.clone(),
        },
        None => return Err("request.authorization is missing its kind".into()),
    };
    if !matches!(authorization, crate::AuthorizationDraft::Unsupported { .. }) {
        crate::auth::validate_saved_authorization(&authorization)?;
    }
    Ok(authorization)
}

fn parse_auth_placement(value: &Value) -> Result<crate::AuthPlacement, String> {
    match value.get("placement").and_then(Value::as_str) {
        Some("header") => Ok(crate::AuthPlacement::Header),
        Some("query") => Ok(crate::AuthPlacement::Query),
        _ => Err("request.authorization.placement must be `header` or `query`".into()),
    }
}

fn saved_authorization_value(authorization: &crate::AuthorizationDraft) -> Value {
    match authorization {
        crate::AuthorizationDraft::None => serde_json::json!({ "kind": "none" }),
        crate::AuthorizationDraft::Bearer { token } => {
            serde_json::json!({ "kind": "bearer", "token": token })
        }
        crate::AuthorizationDraft::Basic { username, password } => {
            serde_json::json!({ "kind": "basic", "username": username, "password": password })
        }
        crate::AuthorizationDraft::ApiKey {
            name,
            value,
            placement,
        } => serde_json::json!({
            "kind": "api_key",
            "name": name,
            "value": value,
            "placement": auth_placement_name(*placement),
        }),
        crate::AuthorizationDraft::Custom {
            name,
            value,
            placement,
        } => serde_json::json!({
            "kind": "custom",
            "name": name,
            "value": value,
            "placement": auth_placement_name(*placement),
        }),
        crate::AuthorizationDraft::Unsupported { raw, .. } => raw.clone(),
    }
}

fn auth_placement_name(placement: crate::AuthPlacement) -> &'static str {
    match placement {
        crate::AuthPlacement::Header => "header",
        crate::AuthPlacement::Query => "query",
    }
}

fn parse_saved_body(value: Option<&Value>) -> Result<SavedRequestBody, String> {
    let body = value.ok_or("request is missing body")?;
    match body.get("kind").and_then(Value::as_str) {
        Some("empty") => Ok(SavedRequestBody::Empty),
        Some("raw") => Ok(SavedRequestBody::Raw {
            text: required_string(body, "text", "request.body")?,
            content_type: body
                .get("content_type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        }),
        Some("graphql") => Ok(SavedRequestBody::Graphql {
            document: required_string(body, "document", "request.body")?,
            variables: body
                .get("variables")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            operation_name: body
                .get("operation_name")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }),
        Some("form_urlencoded") => Ok(SavedRequestBody::FormUrlEncoded(parse_fields(
            body.get("fields"),
            "request.body.fields",
        )?)),
        Some("multipart") => {
            let fields = body
                .get("fields")
                .and_then(Value::as_array)
                .ok_or("request.body.fields must be an array")?;
            let parts = fields
                .iter()
                .map(|field| {
                    let value = field
                        .get("value")
                        .ok_or("multipart field is missing value")?;
                    let parsed = match value.get("kind").and_then(Value::as_str) {
                        Some("text") => crate::MultipartFieldValue::Text(required_string(
                            value,
                            "value",
                            "multipart field",
                        )?),
                        Some("file") => {
                            let reference = value
                                .get("reference")
                                .ok_or("multipart file is missing reference")?;
                            let reference = match reference.get("kind").and_then(Value::as_str) {
                                Some("runtime") => crate::RequestFileReference::Runtime {
                                    id: required_string(
                                        reference,
                                        "id",
                                        "multipart file reference",
                                    )?,
                                },
                                Some("collection_asset") => {
                                    crate::RequestFileReference::CollectionAsset {
                                        path: required_string(
                                            reference,
                                            "path",
                                            "multipart file reference",
                                        )?,
                                    }
                                }
                                _ => return Err("multipart file reference kind is invalid".into()),
                            };
                            crate::MultipartFieldValue::File {
                                reference,
                                content_type: value
                                    .get("content_type")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                            }
                        }
                        _ => return Err("multipart field value kind is invalid".into()),
                    };
                    Ok(crate::MultipartField {
                        name: required_string(field, "name", "multipart field")?,
                        enabled: field
                            .get("enabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                        value: parsed,
                        headers: field
                            .get("headers")
                            .map(|headers| parse_fields(Some(headers), "multipart headers"))
                            .transpose()?
                            .unwrap_or_default(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(SavedRequestBody::Multipart(parts))
        }
        Some("binary_file") => {
            let reference = body
                .get("reference")
                .ok_or("binary file body is missing reference")?;
            let reference = match reference.get("kind").and_then(Value::as_str) {
                Some("runtime") => crate::RequestFileReference::Runtime {
                    id: required_string(reference, "id", "binary file reference")?,
                },
                Some("collection_asset") => crate::RequestFileReference::CollectionAsset {
                    path: required_string(reference, "path", "binary file reference")?,
                },
                _ => return Err("binary file reference kind is invalid".into()),
            };
            Ok(SavedRequestBody::BinaryFile {
                reference,
                content_type: body
                    .get("content_type")
                    .and_then(Value::as_str)
                    .unwrap_or("application/octet-stream")
                    .to_owned(),
            })
        }
        Some(other) => Err(format!(
            "request body kind `{other}` is not supported by the editor yet"
        )),
        None => Err("request.body.kind is missing".into()),
    }
}

pub(crate) fn read_json(path: &Path) -> Result<Value, String> {
    let contents =
        fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&contents).map_err(|error| format!("{}: {error}", path.display()))
}

pub(crate) fn required_string(value: &Value, key: &str, source: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{source} is missing string field `{key}`"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn default_workspace_uses_first_absolute_home_without_writing_to_current_directory() {
        let home = std::env::temp_dir().join("PocketFox home");
        let fallback = std::env::temp_dir().join("Fallback home");
        assert_eq!(
            workspace_path_from_homes(
                Some(home.clone().into_os_string()),
                Some(fallback.clone().into_os_string())
            ),
            Some(home.join("PocketFox"))
        );
        for invalid in ["", "relative/home"] {
            assert_eq!(
                workspace_path_from_homes(
                    Some(invalid.into()),
                    Some(fallback.clone().into_os_string())
                ),
                Some(fallback.join("PocketFox"))
            );
        }
        assert_eq!(workspace_path_from_homes(None, None), None);
        assert_eq!(
            workspace_path_from_homes(Some("".into()), Some(".".into())),
            None
        );
    }

    #[test]
    fn generated_collection_names_and_request_ids_are_portable() {
        for name in ["CON", "aux.txt", "LPT9", "COM¹.log", "CONOUT$"] {
            assert!(is_windows_reserved_stem(name), "{name}");
        }
        assert_eq!(collection_slug("CON").unwrap(), "collection-con");
        assert!(validate_request_id("con").is_err());
        assert!(validate_request_id("request-con").is_ok());
    }

    #[test]
    fn unknown_authorization_scheme_round_trips_without_exposing_or_rewriting_its_fields() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-unknown-auth-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Unknown auth").unwrap();
        let raw = serde_json::json!({
            "kind": "oauth2",
            "access_token": "keep-this-imported-value",
            "custom": { "audience": "https://api.example.test" }
        });
        let request = SavedRequest {
            id: "unknown-auth".into(),
            name: "Unknown auth".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test".into(),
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
            authorization: crate::AuthorizationDraft::Unsupported {
                kind: "oauth2".into(),
                raw: raw.clone(),
            },
            record_history: true,
            snapshot: String::new(),
        };

        save_collection_request(&collection.path, &request, None).unwrap();
        let mut loaded = load_collection_request(&collection.path, &request.id).unwrap();
        assert_eq!(loaded.authorization, request.authorization);
        let error = loaded
            .clone()
            .prepare_http_request_with_variables(&crate::VariableScopes::default())
            .unwrap_err();
        assert!(error.contains("oauth2"));
        loaded.description = "Edited without replacing imported auth".into();
        save_collection_request(&collection.path, &loaded, Some(&loaded.snapshot)).unwrap();
        assert_eq!(
            read_json(&collection.path.join("requests/unknown-auth.json"))
                .unwrap()
                .get("request")
                .unwrap()
                .get("authorization")
                .unwrap(),
            &raw
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn json_storage_is_stable_utf8_pretty_lf_terminated_and_preserves_array_order() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-json-format-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let first: Value =
            serde_json::from_str(r#"{"z":"last","items":["second","first"],"a":"тест"}"#).unwrap();
        let second: Value =
            serde_json::from_str(r#"{"a":"тест","items":["second","first"],"z":"last"}"#).unwrap();
        let first_path = root.join("first.json");
        let second_path = root.join("second.json");

        atomic_write_json(&first_path, &first).unwrap();
        atomic_write_json(&second_path, &second).unwrap();

        let first_bytes = fs::read(&first_path).unwrap();
        let second_bytes = fs::read(&second_path).unwrap();
        assert_eq!(first_bytes, second_bytes);
        assert!(first_bytes.ends_with(b"\n"));
        assert!(!first_bytes.contains(&b'\r'));
        let serialized = std::str::from_utf8(&first_bytes).unwrap();
        assert!(serialized.contains("\"a\": \"тест\""));
        assert!(serialized.find("\"a\"").unwrap() < serialized.find("\"items\"").unwrap());
        assert!(serialized.find("\"items\"").unwrap() < serialized.find("\"z\"").unwrap());
        assert_eq!(
            serde_json::from_slice::<Value>(&first_bytes).unwrap()["items"],
            serde_json::json!(["second", "first"])
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn core_entity_files_use_the_canonical_json_representation() {
        fn collect_json_files(directory: &Path, files: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    collect_json_files(&path, files);
                } else if path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    files.push(path);
                }
            }
        }

        let root = std::env::temp_dir().join(format!(
            "pocketfox-canonical-entities-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Canonical entities").unwrap();
        let request = SavedRequest {
            id: "request-one".into(),
            name: "Request one".into(),
            description: String::new(),
            tags: vec![],
            method: "GET".into(),
            url: "https://example.test/items".into(),
            query_params: vec![],
            path_params: vec![],
            headers: vec![],
            authorization: Default::default(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: vec![],
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let mut environment =
            crate::create_collection_environment(&collection.path, "Test").unwrap();
        environment
            .profile
            .variables
            .push(crate::NameValue::new("base_url", "https://example.test"));
        crate::save_collection_environment(
            &collection.path,
            &environment.profile,
            &environment.snapshot,
        )
        .unwrap();
        crate::save_response_example(
            &collection.path,
            &request.id,
            &crate::ResponseExampleDraft {
                name: "Expected".into(),
                description: String::new(),
                tags: vec![],
                variant: crate::ResponseExampleVariant::Success,
                environment_id: Some(environment.profile.id),
                make_default: true,
                acknowledge_response_body_secrets: true,
            },
            &crate::HttpRequest::new(crate::HttpMethod::Get, request.url),
            &crate::HttpResponse {
                status: 200,
                reason: Some("OK".into()),
                version: "HTTP/1.1".into(),
                headers: vec![],
                request_headers: vec![],
                body: br#"{"ok":true}"#.to_vec().into(),
                elapsed: std::time::Duration::ZERO,
                timing: Default::default(),
                final_url: "https://example.test/items".into(),
                redirect_chain: vec!["https://example.test/items".into()],
                warnings: vec![],
            },
        )
        .unwrap();

        let mut files = Vec::new();
        collect_json_files(&root, &mut files);
        assert!(
            files.len() >= 7,
            "expected workspace, collection, request, environment, and response-example JSON files"
        );
        for (index, path) in files.iter().enumerate() {
            let bytes = fs::read(path).unwrap();
            assert!(bytes.ends_with(b"\n"), "{} has no final LF", path.display());
            assert!(
                !bytes.starts_with(&[0xef, 0xbb, 0xbf]),
                "{} has a UTF-8 BOM",
                path.display()
            );
            assert!(
                !bytes.contains(&b'\r'),
                "{} contains CR line endings",
                path.display()
            );
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            let canonical_path = root.join(format!("canonical-{index}.json"));
            atomic_write_json(&canonical_path, &value).unwrap();
            assert_eq!(
                bytes,
                fs::read(canonical_path).unwrap(),
                "{} is not canonical",
                path.display()
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saving_one_request_leaves_unrelated_request_bytes_unchanged() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-unrelated-request-bytes-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Storage isolation").unwrap();
        let request = |id: &str, name: &str| SavedRequest {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test".into(),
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
        let mut secret_candidate = request("secret-scan", "Secret scan");
        secret_candidate.description =
            "mongodb://pocketfox:long-password@db.example.test/app".into();
        let findings = scan_saved_request_secret_leaks(&secret_candidate, &[]);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].path, "$/description");
        assert_eq!(findings[0].rule_id, "database-connection-password");
        save_collection_request(&collection.path, &request("first", "First"), None).unwrap();
        save_collection_request(&collection.path, &request("second", "Second"), None).unwrap();
        let unrelated_path = collection.path.join("requests/second.json");
        let unrelated_bytes = fs::read(&unrelated_path).unwrap();

        let mut updated = load_collection_request(&collection.path, "first").unwrap();
        updated.name = "Renamed first".into();
        save_collection_request(&collection.path, &updated, Some(&updated.snapshot)).unwrap();

        assert_eq!(fs::read(unrelated_path).unwrap(), unrelated_bytes);
        let manifest_path = collection.path.join("collection.json");
        #[cfg(unix)]
        let manifest_inode = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(&manifest_path).unwrap().ino()
        };
        let mut updated = load_collection_request(&collection.path, "first").unwrap();
        updated.description = "Changed without changing the index".into();
        let snapshot =
            save_collection_request(&collection.path, &updated, Some(&updated.snapshot)).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(&manifest_path).unwrap().ino(), manifest_inode);
            let request_path = collection.path.join("requests/first.json");
            let inode = fs::metadata(&request_path).unwrap().ino();
            save_collection_request(&collection.path, &updated, Some(&snapshot)).unwrap();
            assert_eq!(fs::metadata(request_path).unwrap().ino(), inode);
        }
        #[cfg(not(unix))]
        let _ = snapshot;
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn inherited_scripts_follow_collection_folder_request_order() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-inherited-scripts-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let manifest = serde_json::json!({
            "kind": "collection",
            "id": "api",
            "name": "API",
            "scripts": { "pre_request": "collection-before()", "post_response": "collection-after()" },
            "requests": [{ "id": "login", "name": "Login", "file": "requests/login.json" }],
            "items": [{
                "kind": "folder", "id": "auth", "name": "Auth",
                "scripts": { "pre_request": "auth-before()", "post_response": "auth-after()" },
                "items": [{
                    "kind": "folder", "id": "login-flow", "name": "Login flow",
                    "scripts": { "pre_request": "flow-before()", "post_response": "flow-after()" },
                    "items": [{ "kind": "request", "id": "login" }]
                }]
            }]
        });
        fs::write(
            root.join("collection.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        let plan = load_inherited_script_plan(&root, "login").unwrap();

        assert_eq!(
            plan.pre_request
                .iter()
                .map(|script| script.source.as_str())
                .collect::<Vec<_>>(),
            ["collection-before()", "auth-before()", "flow-before()"]
        );
        assert_eq!(
            plan.post_response
                .iter()
                .map(|script| script.source.as_str())
                .collect::<Vec<_>>(),
            ["collection-after()", "auth-after()", "flow-after()"]
        );
        assert_eq!(
            plan.pre_request_source()
                .matches("PocketFox script:")
                .count(),
            3
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folder_request_ids_follow_nested_collection_tree_order() {
        let items = vec![CollectionItemSummary::Folder(CollectionFolderSummary {
            id: "auth".into(),
            name: "Auth".into(),
            description: String::new(),
            tags: Vec::new(),
            items: vec![
                CollectionItemSummary::Folder(CollectionFolderSummary {
                    id: "login".into(),
                    name: "Login".into(),
                    description: String::new(),
                    tags: Vec::new(),
                    items: vec![CollectionItemSummary::Request(RequestSummary {
                        id: "sign-in".into(),
                        name: "Sign in".into(),
                        method: Some("POST".into()),
                    })],
                }),
                CollectionItemSummary::Request(RequestSummary {
                    id: "refresh".into(),
                    name: "Refresh".into(),
                    method: Some("POST".into()),
                }),
            ],
        })];

        assert_eq!(
            collection_folder_request_ids(&items, "auth").unwrap(),
            ("Auth".into(), vec!["sign-in".into(), "refresh".into()])
        );
        assert!(collection_folder_request_ids(&items, "missing").is_err());
    }

    #[test]
    fn initializes_a_missing_workspace_and_reuses_it() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-core-init-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let workspace = open_or_create_workspace(&root).unwrap();
        assert_eq!(workspace.name, "Default workspace");
        assert!(root.join("collections").is_dir());
        assert!(root.join("temp").is_dir());
        assert!(root.join("settings").is_dir());
        assert_eq!(open_or_create_workspace(&root).unwrap(), workspace);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn writable_workspace_check_leaves_no_probe_file() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-workspace-write-check-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();

        validate_workspace_writable(&root).unwrap();

        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn writable_workspace_check_explains_probe_failure() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-workspace-write-check-file-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::write(&root, "not a directory").unwrap();

        let error = validate_workspace_writable(&root).unwrap_err();

        assert!(error.contains("workspace is not writable"));
        assert!(error.contains(&root.display().to_string()));
        fs::remove_file(root).unwrap();
    }

    #[test]
    fn rejects_an_explicit_unsupported_workspace_schema_version() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-workspace-version-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("workspace.json"),
            r#"{"kind":"workspace","schema_version":2,"name":"Future workspace"}"#,
        )
        .unwrap();

        let error = open_workspace(&root).unwrap_err();

        assert_eq!(
            error,
            "workspace.json has unsupported schema_version `2`; expected 1"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_an_explicit_unsupported_collection_registry_schema_version() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-collections-registry-version-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        open_or_create_workspace(&root).unwrap();
        let registry_path = root.join("collections.json");
        let mut registry: Value = read_json(&registry_path).unwrap();
        registry["schema_version"] = Value::from(2);
        atomic_write_json(&registry_path, &registry).unwrap();

        let error = open_workspace(&root).unwrap_err();

        assert!(error.contains("collections.json has unsupported schema_version `2`"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn multipart_request_files_round_trip_without_source_paths() {
        let request = SavedRequest {
            id: "upload".into(),
            name: "Upload".into(),
            description: String::new(),
            tags: vec![],
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: vec![],
            path_params: vec![crate::NameValue::new("user_id", "42")],
            headers: vec![],
            body: SavedRequestBody::Multipart(vec![crate::MultipartField {
                name: "upload".into(),
                enabled: true,
                value: crate::MultipartFieldValue::File {
                    reference: crate::RequestFileReference::Runtime {
                        id: "abc123".into(),
                    },
                    content_type: Some("application/octet-stream".into()),
                },
                headers: vec![crate::NameValue::new("X-Upload-Mode", "fast")],
            }]),
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: vec![],
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        let serialized = saved_request_value(&request);
        assert!(!serialized.to_string().contains("/Users/"));
        assert_eq!(serialized["request"]["path_params"][0]["name"], "user_id");
        assert_eq!(
            parse_saved_body(
                serialized
                    .get("request")
                    .and_then(|request| request.get("body"))
            )
            .unwrap(),
            request.body,
        );
    }

    #[test]
    fn graphql_request_body_round_trips_document_variables_and_operation_name() {
        let body = SavedRequestBody::Graphql {
            document: "query User($id: ID!) { user(id: $id) { name } }".into(),
            variables: r#"{"id":"42"}"#.into(),
            operation_name: Some("User".into()),
        };
        let serialized = saved_request_value(&SavedRequest {
            id: "graphql-user".into(),
            name: "GraphQL user".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test/graphql".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: body.clone(),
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
        });

        assert_eq!(
            parse_saved_body(
                serialized
                    .get("request")
                    .and_then(|request| request.get("body"))
            )
            .unwrap(),
            body
        );
    }

    #[test]
    fn refuses_to_initialize_a_nonempty_non_workspace_directory() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-core-conflict-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("keep.txt"), "untouched").unwrap();
        let error = open_or_create_workspace(&root).unwrap_err();
        assert_eq!(
            error,
            "No PocketFox workspace found here. Choose another directory or select an empty directory to create one."
        );
        assert_eq!(
            fs::read_to_string(root.join("keep.txt")).unwrap(),
            "untouched"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opens_workspace_and_preserves_collection_order() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-workspace-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("collections/example.pfox/requests")).unwrap();
        fs::write(
            root.join("workspace.json"),
            r#"{"kind":"workspace","name":"Test"}"#,
        )
        .unwrap();
        fs::write(root.join("collections.json"), r#"{"kind":"workspace_collections","collections":[{"id":"example","name":"Example","path":"collections/example.pfox","path_kind":"workspace_relative"}]}"#).unwrap();
        fs::write(root.join("collections/example.pfox/collection.json"), r#"{"kind":"collection","id":"example","name":"Example API","requests":[{"id":"first","name":"First","file":"requests/first.json"},{"id":"second","name":"Second","file":"requests/second.json"}]}"#).unwrap();
        fs::write(root.join("collections/example.pfox/requests/first.json"), r#"{"kind":"request","schema_version":1,"id":"first","name":"First","request":{"method":"POST","url":"https://example.test/items","query_params":[{"name":"tag","value":"a","enabled":false,"description":"kept"}],"headers":[],"body":{"kind":"raw","text":"{\"x\":1}","content_type":"application/json"}},"future_extension":{"preserve":true}}"#).unwrap();

        let workspace = open_workspace(&root).unwrap();
        assert_eq!(workspace.name, "Test");
        assert_eq!(workspace.collections[0].requests[0].name, "First");
        assert_eq!(
            workspace.collections[0].requests[0].method.as_deref(),
            Some("POST")
        );
        let collection_path = root.join("collections/example.pfox");
        let mut request = load_collection_request(&collection_path, "first").unwrap();
        assert_eq!(request.timeout_ms, None);
        assert_eq!(request.follow_redirects, None);
        assert_eq!(request.max_redirects, None);
        assert_eq!(request.authorization, crate::AuthorizationDraft::None);
        assert!(request.additional_sensitive_headers.is_empty());
        assert_eq!(request.query_params[0].description, "kept");
        assert!(!request.query_params[0].enabled);
        assert_eq!(
            request.body,
            SavedRequestBody::Raw {
                text: "{\"x\":1}".into(),
                content_type: "application/json".into()
            }
        );
        let renamed =
            rename_collection_request(&collection_path, "first", " Renamed first ").unwrap();
        assert_eq!(renamed.id, "first");
        assert_eq!(renamed.name, "Renamed first");
        assert_eq!(
            read_json(&collection_path.join("requests/first.json"))
                .unwrap()
                .get("future_extension")
                .and_then(|value| value.get("preserve"))
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            load_collection_request(&collection_path, "first")
                .unwrap()
                .name,
            "Renamed first"
        );
        let duplicate =
            duplicate_collection_request(&collection_path, "first", "First copy").unwrap();
        assert_eq!(duplicate.id, "first-copy");
        assert_eq!(duplicate.name, "First copy");
        let duplicate_payload =
            read_json(&collection_path.join("requests/first-copy.json")).unwrap();
        assert_eq!(duplicate_payload["future_extension"]["preserve"], true);
        assert_eq!(
            duplicate_payload["request"]["url"],
            "https://example.test/items"
        );
        let repeated =
            duplicate_collection_request(&collection_path, "first", "First copy").unwrap();
        assert_eq!(repeated.id, "first-copy-2");
        assert_eq!(repeated.name, "First copy 2");
        let folder_id =
            crate::collection_folders::create_collection_folder(&collection_path, None, "Auth")
                .unwrap();
        crate::collection_folders::move_collection_request_to_folder(
            &collection_path,
            "first",
            Some(&folder_id),
        )
        .unwrap();
        let example_id = uuid::Uuid::new_v4().to_string();
        let example_root = collection_path.join("examples/first").join(&example_id);
        fs::create_dir_all(&example_root).unwrap();
        fs::write(example_root.join("body.bin"), b"saved response").unwrap();
        fs::write(
            collection_path.join("examples/first/index.json"),
            serde_json::json!({
                "kind": "response_example_index",
                "schema_version": 1,
                "request_id": "first",
                "example_ids": [example_id],
                "default_example_id": example_id
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            example_root.join("example.json"),
            serde_json::json!({
                "id": example_id,
                "request_id": "first",
                "name": "Example",
                "response": {"body": {"kind": "asset", "file": "body.bin"}}
            })
            .to_string(),
        )
        .unwrap();
        let original_request_payload =
            read_json(&collection_path.join("requests/first.json")).unwrap();
        let source_asset_path = collection_path.join("request-files/first/payload.bin");
        fs::create_dir_all(source_asset_path.parent().unwrap()).unwrap();
        fs::write(&source_asset_path, b"request asset").unwrap();
        let latest_response = collection_path.join("responses/first/latest.response.json");
        fs::create_dir_all(latest_response.parent().unwrap()).unwrap();
        fs::write(&latest_response, b"latest response").unwrap();
        let runtime_history = root.join("runtime/history/example/first/run.json");
        fs::create_dir_all(runtime_history.parent().unwrap()).unwrap();
        fs::write(&runtime_history, b"runtime history").unwrap();
        let mut asset_request_payload = original_request_payload.clone();
        asset_request_payload["request"]["body"] = serde_json::json!({
            "kind": "binary_file",
            "reference": {
                "kind": "collection_asset",
                "path": "request-files/first/payload.bin"
            },
            "content_type": "application/octet-stream"
        });
        atomic_write_json(
            &collection_path.join("requests/first.json"),
            &asset_request_payload,
        )
        .unwrap();
        let duplicated_folder = duplicate_collection_folder(&collection_path, &folder_id).unwrap();
        assert_ne!(duplicated_folder, folder_id);
        let duplicated_workspace = open_workspace(&root).unwrap();
        let copied_request_id = collection_folder_request_ids(
            &duplicated_workspace.collections[0].items,
            &duplicated_folder,
        )
        .unwrap()
        .1[0]
            .clone();
        assert_ne!(copied_request_id, "first");
        assert!(
            collection_path
                .join("requests")
                .join(format!("{copied_request_id}.json"))
                .is_file()
        );
        let copied_request_payload = read_json(
            &collection_path
                .join("requests")
                .join(format!("{copied_request_id}.json")),
        )
        .unwrap();
        assert_eq!(
            copied_request_payload["request"]["body"]["reference"]["path"],
            format!("request-files/{copied_request_id}/payload.bin")
        );
        assert_eq!(
            fs::read(
                collection_path
                    .join("request-files")
                    .join(&copied_request_id)
                    .join("payload.bin")
            )
            .unwrap(),
            b"request asset"
        );
        assert!(
            !collection_path
                .join("responses")
                .join(&copied_request_id)
                .exists()
        );
        assert!(
            !root
                .join("runtime/history/example")
                .join(&copied_request_id)
                .exists()
        );
        let copied_examples_path = collection_path.join("examples").join(&copied_request_id);
        let copied_index: Value = read_json(&copied_examples_path.join("index.json")).unwrap();
        let copied_example_id = copied_index["example_ids"][0].as_str().unwrap();
        assert_ne!(copied_example_id, example_id);
        assert_eq!(copied_index["request_id"], copied_request_id);
        assert_eq!(copied_index["default_example_id"], copied_example_id);
        let copied_example: Value = read_json(
            &copied_examples_path
                .join(copied_example_id)
                .join("example.json"),
        )
        .unwrap();
        assert_eq!(copied_example["id"], copied_example_id);
        assert_eq!(copied_example["request_id"], copied_request_id);
        assert_eq!(
            fs::read(
                copied_examples_path
                    .join(copied_example_id)
                    .join("body.bin")
            )
            .unwrap(),
            b"saved response"
        );
        atomic_write_json(
            &collection_path.join("requests/first.json"),
            &original_request_payload,
        )
        .unwrap();
        assert!(rename_collection_request(&collection_path, "first", " ").is_err());
        request = renamed;
        let first_collection = create_collection(&root, "Demo").unwrap();
        let second_collection = create_collection(&root, "Demo").unwrap();
        assert_eq!(first_collection.id, "demo");
        assert_eq!(second_collection.id, "demo-2");
        assert_eq!(second_collection.name, "Demo 2");
        assert!(first_collection.path.join("requests").is_dir());
        assert!(first_collection.path.join("request-files").is_dir());
        let renamed = rename_collection(&root, "demo", "  Renamed Demo  ").unwrap();
        assert_eq!(renamed.id, "demo");
        assert_eq!(renamed.path, first_collection.path);
        assert_eq!(renamed.name, "Renamed Demo");
        assert!(rename_collection(&root, "demo", "  DEMO 2 ").is_err());
        assert!(rename_collection(&root, "demo", " ").is_err());
        let reopened = open_workspace(&root).unwrap();
        assert_eq!(reopened.collections[1].id, "demo");
        assert_eq!(reopened.collections[1].name, "Renamed Demo");
        let original_snapshot = request.snapshot.clone();
        request.name = "Updated First".into();
        request.description = "  Creates a widget.\n\nUses **JSON**.".into();
        request.tags = vec![" smoke ".into(), "Smoke".into(), "api".into(), " ".into()];
        request.url = "https://example.test/updated".into();
        request.timeout_ms = Some(4_000);
        request.follow_redirects = Some(false);
        request.max_redirects = Some(3);
        request.verify_tls_certificates = Some(false);
        request.strip_sensitive_headers_on_cross_origin = Some(false);
        request.additional_sensitive_headers = vec!["X-Private".into()];
        request.authorization = crate::AuthorizationDraft::Bearer {
            token: "{{access_token}}".into(),
        };
        let updated_snapshot = save_collection_request(
            root.join("collections/example.pfox"),
            &request,
            Some(&original_snapshot),
        )
        .unwrap();
        let round_trip =
            load_collection_request(root.join("collections/example.pfox"), "first").unwrap();
        assert_eq!(round_trip.timeout_ms, Some(4_000));
        assert_eq!(
            round_trip.description,
            "  Creates a widget.\n\nUses **JSON**."
        );
        assert_eq!(round_trip.tags, ["smoke", "api"]);
        assert_eq!(round_trip.follow_redirects, Some(false));
        assert_eq!(round_trip.max_redirects, Some(3));
        assert_eq!(round_trip.verify_tls_certificates, Some(false));
        assert_eq!(
            round_trip.strip_sensitive_headers_on_cross_origin,
            Some(false)
        );
        assert_eq!(round_trip.additional_sensitive_headers, ["X-Private"]);
        assert_eq!(
            round_trip.authorization,
            crate::AuthorizationDraft::Bearer {
                token: "{{access_token}}".into(),
            }
        );
        let mut scopes = crate::VariableScopes::default();
        scopes.environment.insert(
            "access_token".into(),
            crate::VariableDefinition::new("private-value"),
        );
        let prepared = round_trip
            .clone()
            .prepare_http_request_with_variables(&scopes)
            .unwrap();
        assert!(prepared.request.headers.iter().any(|header| {
            header.name == "Authorization" && header.value == b"Bearer private-value"
        }));
        request.authorization = crate::AuthorizationDraft::Bearer {
            token: "plaintext-secret".into(),
        };
        assert!(
            save_collection_request(
                root.join("collections/example.pfox"),
                &request,
                Some(&updated_snapshot),
            )
            .unwrap_err()
            .contains("literal credentials are kept only in the local draft")
        );
        let saved_payload =
            read_json(&root.join("collections/example.pfox/requests/first.json")).unwrap();
        assert!(!saved_payload.to_string().contains("plaintext-secret"));
        request.authorization = round_trip.authorization.clone();
        assert!(
            save_collection_request(
                root.join("collections/example.pfox"),
                &request,
                Some(&original_snapshot),
            )
            .unwrap_err()
            .contains("changed on disk")
        );
        let new_request = SavedRequest {
            id: "new-request".into(),
            name: "New request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/new".into(),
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
        save_collection_request(root.join("collections/example.pfox"), &new_request, None).unwrap();
        let updated_index: Value =
            read_json(&root.join("collections/example.pfox/collection.json")).unwrap();
        assert_eq!(updated_index["requests"][0]["name"], "Updated First");
        assert_eq!(updated_index["requests"][0]["method"], "POST");
        let saved_new_request = updated_index["requests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "new-request")
            .unwrap();
        assert_eq!(saved_new_request["method"], "GET");
        assert_eq!(updated_index["requests"][1]["id"], "second");
        assert_eq!(saved_new_request["id"], "new-request");
        assert!(!updated_snapshot.is_empty());
        let mut manifest: Value =
            read_json(&root.join("collections/example.pfox/collection.json")).unwrap();
        manifest["requests"][0]["file"] = Value::String("../outside.json".into());
        manifest["requests"][0]
            .as_object_mut()
            .unwrap()
            .remove("method");
        fs::write(
            root.join("collections/example.pfox/collection.json"),
            manifest.to_string(),
        )
        .unwrap();
        assert!(
            load_collection_request(root.join("collections/example.pfox"), "first")
                .unwrap_err()
                .contains("unsafe request file path")
        );
        let reopened = open_workspace(&root).unwrap();
        assert_eq!(
            reopened.collections[0]
                .requests
                .iter()
                .find(|request| request.id == "first")
                .unwrap()
                .method,
            None
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn links_external_collections_and_keeps_missing_or_invalid_entries_visible() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!(
            "pocketfox-link-workspace-{}-{stamp}",
            std::process::id()
        ));
        let collection = std::env::temp_dir().join(format!(
            "pocketfox-link-collection-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&collection).unwrap();
        fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","schema_version":1,"id":"linked-api","name":"Linked API","requests":[]}"#,
        )
        .unwrap();

        let linked = link_collection(&workspace, &collection).unwrap();
        assert_eq!(linked.id, "linked-api");
        assert_eq!(linked.availability, CollectionAvailability::Available);
        assert_eq!(linked.path, fs::canonicalize(&collection).unwrap());
        assert!(link_collection(&workspace, &collection).is_err());

        fs::remove_dir_all(&collection).unwrap();
        let reopened = open_workspace(&workspace).unwrap();
        assert_eq!(reopened.collections.len(), 1);
        assert_eq!(
            reopened.collections[0].availability,
            CollectionAvailability::Missing
        );
        assert!(reopened.collections[0].error.is_some());

        fs::create_dir_all(&collection).unwrap();
        fs::write(
            collection.join("collection.json"),
            r#"{"kind":"not-a-collection"}"#,
        )
        .unwrap();
        let reopened = open_workspace(&workspace).unwrap();
        assert_eq!(
            reopened.collections[0].availability,
            CollectionAvailability::Invalid
        );
        assert!(reopened.collections[0].error.is_some());

        fs::write(
            collection.join("collection.json"),
            r#"{"kind":"collection","schema_version":2,"id":"linked-api","name":"Linked API","requests":[]}"#,
        )
        .unwrap();
        let reopened = open_workspace(&workspace).unwrap();
        assert_eq!(
            reopened.collections[0].availability,
            CollectionAvailability::Invalid
        );
        assert!(
            reopened.collections[0]
                .error
                .as_deref()
                .unwrap()
                .contains("unsupported schema_version `2`")
        );

        fs::remove_dir_all(workspace).unwrap();
        fs::remove_dir_all(collection).unwrap();
    }
}

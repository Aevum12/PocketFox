use crate::workspace;
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CollectionScripts {
    pub pre_request: String,
    pub post_response: String,
}

/// Loads collection or folder documentation metadata from the canonical collection manifest.
pub fn load_collection_entity_metadata(
    collection_path: impl AsRef<Path>,
    folder_id: Option<&str>,
) -> Result<crate::CollectionEntityMetadata, String> {
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest = read_manifest(&collection_path.join("collection.json"))?;
    let entity = metadata_entity(&manifest, folder_id)?;
    Ok(crate::CollectionEntityMetadata {
        description: entity
            .get("description")
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or("description must be a string")
            })
            .transpose()?
            .unwrap_or_default(),
        tags: entity
            .get("tags")
            .map(|value| {
                value
                    .as_array()
                    .ok_or_else(|| "tags must be an array".to_owned())?
                    .iter()
                    .map(|tag| {
                        tag.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| "tags must contain only strings".to_owned())
                    })
                    .collect::<Result<Vec<String>, String>>()
            })
            .transpose()?
            .map(|tags| workspace::normalize_tags(&tags))
            .unwrap_or_default(),
    })
}

/// Saves collection or folder documentation metadata while preserving unrelated manifest data.
pub fn save_collection_entity_metadata(
    collection_path: impl AsRef<Path>,
    folder_id: Option<&str>,
    description: &str,
    tags: &[String],
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    let entity = metadata_entity_mut(&mut manifest, folder_id)?;
    entity["description"] = Value::String(description.trim().to_owned());
    entity["tags"] = Value::Array(
        workspace::normalize_tags(tags)
            .into_iter()
            .map(Value::String)
            .collect(),
    );
    write_if_unchanged(&manifest_path, &original, &manifest)
}

pub(crate) fn update_collection_entity_tags(
    collection_path: impl AsRef<Path>,
    folder_id: Option<&str>,
    expected_tags: &[String],
    tags: &[String],
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    let entity = metadata_entity_mut(&mut manifest, folder_id)?;
    let current = entity
        .get("tags")
        .map(|value| {
            value
                .as_array()
                .ok_or_else(|| "tags must be an array".to_owned())?
                .iter()
                .map(|tag| {
                    tag.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| "tags must contain only strings".to_owned())
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?
        .map(|tags| workspace::normalize_tags(&tags))
        .unwrap_or_default();
    if current != workspace::normalize_tags(expected_tags) {
        return Err("entity tags changed after the edit preview; refresh and retry".into());
    }
    entity["tags"] = Value::Array(
        workspace::normalize_tags(tags)
            .into_iter()
            .map(Value::String)
            .collect(),
    );
    write_if_unchanged(&manifest_path, &original, &manifest)
}

fn metadata_entity<'a>(manifest: &'a Value, folder_id: Option<&str>) -> Result<&'a Value, String> {
    match folder_id {
        Some(id) => manifest
            .get("items")
            .and_then(Value::as_array)
            .and_then(|items| find_item(items, id))
            .filter(|item| item.get("kind").and_then(Value::as_str) == Some("folder"))
            .ok_or_else(|| format!("folder `{id}` was not found")),
        None => Ok(manifest),
    }
}

fn metadata_entity_mut<'a>(
    manifest: &'a mut Value,
    folder_id: Option<&str>,
) -> Result<&'a mut Value, String> {
    match folder_id {
        Some(id) => manifest
            .get_mut("items")
            .and_then(Value::as_array_mut)
            .and_then(|items| find_item_mut(items, id))
            .filter(|item| item.get("kind").and_then(Value::as_str) == Some("folder"))
            .ok_or_else(|| format!("folder `{id}` was not found")),
        None => Ok(manifest),
    }
}

/// Reads the scripts attached to a collection or folder (`folder_id: None` means the collection).
pub fn load_collection_scripts(
    collection_path: impl AsRef<Path>,
    folder_id: Option<&str>,
) -> Result<CollectionScripts, String> {
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest = read_manifest(&collection_path.join("collection.json"))?;
    let item = if let Some(folder_id) = folder_id {
        let root = manifest
            .get("items")
            .and_then(Value::as_array)
            .ok_or("collection.json is missing its items array")?;
        let item = find_item(root, folder_id)
            .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
        if item.get("kind").and_then(Value::as_str) != Some("folder") {
            return Err(format!("item `{folder_id}` is not a folder"));
        }
        item
    } else {
        &manifest
    };
    read_collection_scripts(item)
}

/// Replaces scripts attached to a collection or folder without changing other manifest data.
pub fn save_collection_scripts(
    collection_path: impl AsRef<Path>,
    folder_id: Option<&str>,
    scripts: &CollectionScripts,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    let item = if let Some(folder_id) = folder_id {
        let root = manifest
            .get_mut("items")
            .and_then(Value::as_array_mut)
            .ok_or("collection.json is missing its items array")?;
        let item = find_item_mut(root, folder_id)
            .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
        if item.get("kind").and_then(Value::as_str) != Some("folder") {
            return Err(format!("item `{folder_id}` is not a folder"));
        }
        item
    } else {
        &mut manifest
    };
    item["scripts"] = serde_json::json!({
        "pre_request": scripts.pre_request,
        "post_response": scripts.post_response,
    });
    write_if_unchanged(&manifest_path, &original, &manifest)
}

fn read_collection_scripts(item: &Value) -> Result<CollectionScripts, String> {
    let Some(scripts) = item.get("scripts") else {
        return Ok(CollectionScripts::default());
    };
    if !scripts.is_object() {
        return Err("scripts must be an object".into());
    }
    let read = |key: &str| match scripts.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(value)) => Ok(value.clone()),
        Some(_) => Err(format!("script `{key}` must be a string")),
    };
    Ok(CollectionScripts {
        pre_request: read("pre_request")?,
        post_response: read("post_response")?,
    })
}

/// Creates a folder in a collection root or inside an existing folder.
pub fn create_collection_folder(
    collection_path: impl AsRef<Path>,
    parent_folder_id: Option<&str>,
    name: &str,
) -> Result<String, String> {
    create_collection_folder_with_id(
        collection_path,
        parent_folder_id,
        name,
        &uuid::Uuid::new_v4().simple().to_string(),
    )
}

/// Creates a folder with a caller-provided stable ID.
pub fn create_collection_folder_with_id(
    collection_path: impl AsRef<Path>,
    parent_folder_id: Option<&str>,
    name: &str,
    id: &str,
) -> Result<String, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let name = validate_folder_name(name)?;
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err("folder ID must contain only lowercase letters, digits, and hyphens".into());
    }
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    ensure_root_items(&mut manifest)?;
    if collection_has_id(&manifest, id) {
        return Err(format!("folder ID `{id}` already exists in the collection"));
    }
    let items = target_items(&mut manifest, parent_folder_id)?;
    ensure_unique_name(items, &name, None)?;
    items.push(json!({"kind": "folder", "id": id, "name": name, "items": []}));
    write_if_unchanged(&manifest_path, &original, &manifest)?;
    Ok(id.to_owned())
}

/// Renames a folder without changing its identity or contents.
pub fn rename_collection_folder(
    collection_path: impl AsRef<Path>,
    folder_id: &str,
    name: &str,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let name = validate_folder_name(name)?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    ensure_root_items(&mut manifest)?;
    let items = target_items_containing(&mut manifest, folder_id)?;
    ensure_unique_name(items, &name, Some(folder_id))?;
    let folder = find_item_mut(items, folder_id)
        .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
    if folder.get("kind").and_then(Value::as_str) != Some("folder") {
        return Err(format!("item `{folder_id}` is not a folder"));
    }
    folder["name"] = Value::String(name);
    write_if_unchanged(&manifest_path, &original, &manifest)
}

/// Moves a request between folders, or to the collection root, without moving its file.
pub fn move_collection_request_to_folder(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    destination_folder_id: Option<&str>,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    ensure_root_items(&mut manifest)?;
    let requests = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    if !requests
        .iter()
        .any(|request| request.get("id").and_then(Value::as_str) == Some(request_id))
    {
        return Err(format!(
            "request `{request_id}` is not indexed in this collection"
        ));
    }
    let root = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    let request = remove_item(root, request_id)
        .ok_or_else(|| format!("request `{request_id}` is missing from the collection tree"))?;
    let root = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    let destination = if let Some(folder_id) = destination_folder_id {
        let folder = find_item_mut(root, folder_id)
            .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
        if folder.get("kind").and_then(Value::as_str) != Some("folder") {
            return Err(format!("item `{folder_id}` is not a folder"));
        }
        folder
            .get_mut("items")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| format!("folder `{folder_id}` is missing its items array"))?
    } else {
        root
    };
    destination.push(request);
    write_if_unchanged(&manifest_path, &original, &manifest)
}

/// Moves a folder under another folder or to the collection root.
pub fn move_collection_folder(
    collection_path: impl AsRef<Path>,
    folder_id: &str,
    destination_folder_id: Option<&str>,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    ensure_root_items(&mut manifest)?;
    let root = manifest
        .get("items")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its items array")?;
    let source =
        find_item(root, folder_id).ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
    if source.get("kind").and_then(Value::as_str) != Some("folder") {
        return Err(format!("item `{folder_id}` is not a folder"));
    }
    if let Some(destination_id) = destination_folder_id {
        if destination_id == folder_id
            || tree_has_id(
                source
                    .get("items")
                    .and_then(Value::as_array)
                    .map_or(&[], |items| items),
                destination_id,
            )
        {
            return Err("a folder cannot be moved inside itself or one of its descendants".into());
        }
        if find_item(root, destination_id)
            .is_none_or(|item| item.get("kind").and_then(Value::as_str) != Some("folder"))
        {
            return Err(format!(
                "destination folder `{destination_id}` was not found"
            ));
        }
    }
    let moved = remove_item(
        manifest
            .get_mut("items")
            .and_then(Value::as_array_mut)
            .ok_or("collection.json is missing its items array")?,
        folder_id,
    )
    .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
    let name = moved
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("folder `{folder_id}` has no name"))?
        .to_owned();
    let destination = target_items(&mut manifest, destination_folder_id)?;
    ensure_unique_name(destination, &name, None)?;
    destination.push(moved);
    write_if_unchanged(&manifest_path, &original, &manifest)
}

/// Reorders an immediate child item within the collection root or one folder.
pub fn reorder_collection_item(
    collection_path: impl AsRef<Path>,
    parent_folder_id: Option<&str>,
    item_id: &str,
    new_position: usize,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    ensure_root_items(&mut manifest)?;
    let items = target_items(&mut manifest, parent_folder_id)?;
    if new_position >= items.len() {
        return Err(format!(
            "item position {} is outside the folder order",
            new_position + 1
        ));
    }
    let current_position = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(item_id))
        .ok_or_else(|| format!("item `{item_id}` is not in the requested folder"))?;
    if current_position == new_position {
        return Ok(());
    }
    let item = items.remove(current_position);
    items.insert(new_position, item);
    write_if_unchanged(&manifest_path, &original, &manifest)
}

/// Deletes an empty folder. Non-empty folders must be emptied explicitly first.
pub fn delete_empty_collection_folder(
    collection_path: impl AsRef<Path>,
    folder_id: &str,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = fs::canonicalize(collection_path.as_ref())
        .map_err(|error| format!("{}: {error}", collection_path.as_ref().display()))?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = read_manifest(&manifest_path)?;
    let original = manifest.clone();
    ensure_root_items(&mut manifest)?;
    let items = target_items_containing(&mut manifest, folder_id)?;
    let index = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(folder_id))
        .ok_or_else(|| format!("folder `{folder_id}` was not found"))?;
    let children = items[index]
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("folder `{folder_id}` is missing its items array"))?;
    if !children.is_empty() {
        return Err("folder is not empty; move or delete its children first".into());
    }
    items.remove(index);
    write_if_unchanged(&manifest_path, &original, &manifest)
}

fn validate_folder_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("folder name must not be empty".into());
    }
    Ok(name.to_owned())
}

fn read_manifest(path: &Path) -> Result<Value, String> {
    let manifest = workspace::read_json(path)?;
    if manifest.get("kind").and_then(Value::as_str) != Some("collection") {
        return Err("collection.json has an unsupported kind".into());
    }
    Ok(manifest)
}

fn ensure_root_items(manifest: &mut Value) -> Result<(), String> {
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
                Ok(json!({
                    "kind": "request",
                    "id": workspace::required_string(request, "id", "request index entry")?
                }))
            })
            .collect::<Result<Vec<_>, String>>()?,
    );
    Ok(())
}

pub(crate) fn ensure_collection_tree(manifest: &mut Value) -> Result<(), String> {
    ensure_root_items(manifest)
}

pub(crate) fn remove_collection_tree_item(
    manifest: &mut Value,
    item_id: &str,
) -> Result<(), String> {
    ensure_root_items(manifest)?;
    let root = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    remove_item(root, item_id)
        .map(|_| ())
        .ok_or_else(|| format!("item `{item_id}` is missing from the collection tree"))
}

pub(crate) fn append_collection_tree_request(
    manifest: &mut Value,
    request_id: &str,
) -> Result<(), String> {
    ensure_root_items(manifest)?;
    let items = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    if find_parent_of_item(items, request_id).is_none() {
        items.push(json!({"kind": "request", "id": request_id}));
    }
    Ok(())
}

pub(crate) fn duplicate_collection_tree_item(
    manifest: &mut Value,
    source_id: &str,
    duplicate_id: &str,
) -> Result<(), String> {
    ensure_root_items(manifest)?;
    let root = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    let parent = find_parent_of_item(root, source_id)
        .ok_or_else(|| format!("request `{source_id}` is missing from the collection tree"))?;
    let index = parent
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(source_id))
        .ok_or_else(|| format!("request `{source_id}` is missing from the collection tree"))?;
    let mut duplicate = parent[index].clone();
    duplicate["id"] = Value::String(duplicate_id.to_owned());
    parent.insert(index + 1, duplicate);
    Ok(())
}

pub(crate) fn duplicate_collection_folder_tree(
    manifest: &mut Value,
    source_id: &str,
) -> Result<(String, Value, std::collections::HashMap<String, String>), String> {
    ensure_root_items(manifest)?;
    let root = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    let parent = find_parent_of_item(root, source_id)
        .ok_or_else(|| format!("folder `{source_id}` is missing from the collection tree"))?;
    let index = parent
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(source_id))
        .ok_or_else(|| format!("folder `{source_id}` is missing from the collection tree"))?;
    if parent[index].get("kind").and_then(Value::as_str) != Some("folder") {
        return Err(format!("item `{source_id}` is not a folder"));
    }
    let mut duplicate = parent[index].clone();
    let mut ids = std::collections::HashMap::new();
    remap_tree_ids(&mut duplicate, &mut ids)?;
    let base_name = format!(
        "{} copy",
        parent[index]
            .get("name")
            .and_then(Value::as_str)
            .ok_or("folder has no name")?
    );
    let sibling_names = parent
        .iter()
        .filter_map(|item| item.get("name").and_then(Value::as_str))
        .collect::<std::collections::HashSet<_>>();
    let mut name = base_name.clone();
    let mut suffix = 2;
    while sibling_names.contains(name.as_str()) {
        name = format!("{base_name} {suffix}");
        suffix += 1;
    }
    duplicate["name"] = Value::String(name);
    let duplicate_id = duplicate["id"]
        .as_str()
        .ok_or("duplicated folder has no ID")?
        .to_owned();
    parent.insert(index + 1, duplicate.clone());
    Ok((duplicate_id, duplicate, ids))
}

fn remap_tree_ids(
    item: &mut Value,
    ids: &mut std::collections::HashMap<String, String>,
) -> Result<(), String> {
    let old_id = item
        .get("id")
        .and_then(Value::as_str)
        .ok_or("collection item has no ID")?
        .to_owned();
    let new_id = uuid::Uuid::new_v4().simple().to_string();
    ids.insert(old_id, new_id.clone());
    item["id"] = Value::String(new_id);
    if let Some(children) = item.get_mut("items").and_then(Value::as_array_mut) {
        for child in children {
            remap_tree_ids(child, ids)?;
        }
    }
    Ok(())
}

pub(crate) fn reorder_flat_collection_request(
    manifest: &mut Value,
    request_id: &str,
    new_position: usize,
) -> Result<(), String> {
    ensure_root_items(manifest)?;
    let items = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    if items
        .iter()
        .any(|item| item.get("kind").and_then(Value::as_str) != Some("request"))
    {
        return Err(
            "request ordering in nested collections requires reorder_collection_item".into(),
        );
    }
    if new_position >= items.len() {
        return Err(format!(
            "request position {} is outside the collection order",
            new_position + 1
        ));
    }
    let current_position = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(request_id))
        .ok_or_else(|| format!("request `{request_id}` is not at the collection root"))?;
    let item = items.remove(current_position);
    items.insert(new_position, item);
    Ok(())
}

pub(crate) fn target_items<'a>(
    manifest: &'a mut Value,
    parent_folder_id: Option<&str>,
) -> Result<&'a mut Vec<Value>, String> {
    let items = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    match parent_folder_id {
        Some(id) => {
            let folder =
                find_item_mut(items, id).ok_or_else(|| format!("folder `{id}` was not found"))?;
            if folder.get("kind").and_then(Value::as_str) != Some("folder") {
                return Err(format!("item `{id}` is not a folder"));
            }
            folder
                .get_mut("items")
                .and_then(Value::as_array_mut)
                .ok_or_else(|| format!("folder `{id}` is missing its items array"))
        }
        None => Ok(items),
    }
}

fn target_items_containing<'a>(
    manifest: &'a mut Value,
    item_id: &str,
) -> Result<&'a mut Vec<Value>, String> {
    let root = manifest
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("collection.json is missing its items array")?;
    find_parent_of_item(root, item_id).ok_or_else(|| format!("item `{item_id}` was not found"))
}

fn find_parent_of_item<'a>(items: &'a mut Vec<Value>, item_id: &str) -> Option<&'a mut Vec<Value>> {
    if items
        .iter()
        .any(|item| item.get("id").and_then(Value::as_str) == Some(item_id))
    {
        return Some(items);
    }
    for item in items {
        if item.get("kind").and_then(Value::as_str) == Some("folder")
            && let Some(children) = item.get_mut("items").and_then(Value::as_array_mut)
            && let Some(parent) = find_parent_of_item(children, item_id)
        {
            return Some(parent);
        }
    }
    None
}

fn remove_item(items: &mut Vec<Value>, item_id: &str) -> Option<Value> {
    if let Some(index) = items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(item_id))
    {
        return Some(items.remove(index));
    }
    for item in items {
        if item.get("kind").and_then(Value::as_str) == Some("folder")
            && let Some(children) = item.get_mut("items").and_then(Value::as_array_mut)
            && let Some(found) = remove_item(children, item_id)
        {
            return Some(found);
        }
    }
    None
}

fn find_item_mut<'a>(items: &'a mut [Value], item_id: &str) -> Option<&'a mut Value> {
    for item in items {
        if item.get("id").and_then(Value::as_str) == Some(item_id) {
            return Some(item);
        }
        if item.get("kind").and_then(Value::as_str) == Some("folder")
            && let Some(children) = item.get_mut("items").and_then(Value::as_array_mut)
            && let Some(found) = find_item_mut(children, item_id)
        {
            return Some(found);
        }
    }
    None
}

fn find_item<'a>(items: &'a [Value], item_id: &str) -> Option<&'a Value> {
    for item in items {
        if item.get("id").and_then(Value::as_str) == Some(item_id) {
            return Some(item);
        }
        if item.get("kind").and_then(Value::as_str) == Some("folder")
            && let Some(children) = item.get("items").and_then(Value::as_array)
            && let Some(found) = find_item(children, item_id)
        {
            return Some(found);
        }
    }
    None
}

fn ensure_unique_name(items: &[Value], name: &str, except_id: Option<&str>) -> Result<(), String> {
    if items.iter().any(|item| {
        item.get("kind").and_then(Value::as_str) == Some("folder")
            && item.get("id").and_then(Value::as_str) != except_id
            && item
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|existing| existing.eq_ignore_ascii_case(name))
    }) {
        return Err(format!("folder `{name}` already exists in this location"));
    }
    Ok(())
}

fn collection_has_id(manifest: &Value, item_id: &str) -> bool {
    manifest
        .get("requests")
        .and_then(Value::as_array)
        .is_some_and(|requests| {
            requests.iter().any(|request| {
                request
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.eq_ignore_ascii_case(item_id))
            })
        })
        || manifest
            .get("items")
            .and_then(Value::as_array)
            .is_some_and(|items| tree_has_id(items, item_id))
}

fn tree_has_id(items: &[Value], item_id: &str) -> bool {
    items.iter().any(|item| {
        item.get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| id.eq_ignore_ascii_case(item_id))
            || item
                .get("items")
                .and_then(Value::as_array)
                .is_some_and(|children| tree_has_id(children, item_id))
    })
}

fn write_if_unchanged(path: &Path, original: &Value, manifest: &Value) -> Result<(), String> {
    let current = workspace::read_json(path)?;
    if &current != original {
        return Err("collection changed while updating folder; retry".into());
    }
    workspace::atomic_write_json(path, manifest)
}

#[cfg(test)]
mod tests {
    use super::{
        CollectionScripts, create_collection_folder, delete_empty_collection_folder,
        load_collection_entity_metadata, load_collection_scripts, move_collection_folder,
        rename_collection_folder, reorder_collection_item, save_collection_entity_metadata,
        save_collection_scripts,
    };
    use crate::workspace;
    use crate::{CollectionItemSummary, create_collection, open_workspace};
    use crate::{
        NameValue, SavedRequest, SavedRequestBody, move_collection_request_to_folder,
        save_collection_request,
    };
    use serde_json::Value;

    fn collection() -> (std::path::PathBuf, std::path::PathBuf, String) {
        let root = std::env::temp_dir().join(format!("pocketfox-folders-{}", uuid::Uuid::new_v4()));
        let collection = create_collection(&root, "Folder test").unwrap();
        (root, collection.path, collection.id)
    }

    #[test]
    fn collection_and_folder_metadata_round_trip_and_appear_in_workspace_summary() {
        let (root, path, collection_id) = collection();
        let folder_id = create_collection_folder(&path, None, "Auth").unwrap();
        let tags = vec![" Smoke ".into(), "smoke".into(), "critical".into()];
        save_collection_entity_metadata(&path, None, "  Collection docs  ", &tags).unwrap();
        save_collection_entity_metadata(&path, Some(&folder_id), "  Folder docs  ", &tags).unwrap();

        assert_eq!(
            load_collection_entity_metadata(&path, None).unwrap(),
            crate::CollectionEntityMetadata {
                description: "Collection docs".into(),
                tags: vec!["Smoke".into(), "critical".into()],
            }
        );
        let summary = open_workspace(&root).unwrap();
        let collection = summary
            .collections
            .iter()
            .find(|item| item.id == collection_id)
            .unwrap();
        assert_eq!(collection.description, "Collection docs");
        assert_eq!(collection.tags, ["Smoke", "critical"]);
        let CollectionItemSummary::Folder(folder) = &collection.items[0] else {
            panic!("expected folder summary");
        };
        assert_eq!(folder.description, "Folder docs");
        assert_eq!(folder.tags, ["Smoke", "critical"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn request() -> SavedRequest {
        SavedRequest {
            id: "health".into(),
            name: "Health".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/health".into(),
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
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        }
    }

    #[test]
    fn nested_folder_operations_preserve_identity_and_order() {
        let (root, path, collection_id) = collection();
        let first = create_collection_folder(&path, None, "Auth").unwrap();
        let second = create_collection_folder(&path, None, "Users").unwrap();
        let nested = create_collection_folder(&path, Some(&first), "Login").unwrap();

        rename_collection_folder(&path, &nested, "Sign in").unwrap();
        reorder_collection_item(&path, None, &second, 0).unwrap();
        assert!(delete_empty_collection_folder(&path, &first).is_err());
        delete_empty_collection_folder(&path, &nested).unwrap();

        let workspace = open_workspace(&root).unwrap();
        let collection = workspace
            .collections
            .iter()
            .find(|collection| collection.id == collection_id)
            .unwrap();
        assert!(matches!(
            &collection.items[0],
            CollectionItemSummary::Folder(folder) if folder.id == second
        ));
        assert!(matches!(
            &collection.items[1],
            CollectionItemSummary::Folder(folder) if folder.id == first && folder.items.is_empty()
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reorder_changes_only_item_order_and_repeating_it_is_a_noop() {
        let (root, path, _) = collection();
        let first = create_collection_folder(&path, None, "Auth").unwrap();
        let second = create_collection_folder(&path, None, "Users").unwrap();
        save_collection_request(&path, &request(), None).unwrap();
        let manifest_path = path.join("collection.json");
        let request_path = path.join("requests/health.json");
        let manifest_before_bytes = std::fs::read(&manifest_path).unwrap();
        let request_before_bytes = std::fs::read(&request_path).unwrap();
        let manifest_before: Value = serde_json::from_slice(&manifest_before_bytes).unwrap();

        reorder_collection_item(&path, None, &second, 0).unwrap();

        let manifest_after_bytes = std::fs::read(&manifest_path).unwrap();
        let mut manifest_after: Value = serde_json::from_slice(&manifest_after_bytes).unwrap();
        let mut manifest_before_without_items = manifest_before.clone();
        manifest_before_without_items
            .as_object_mut()
            .unwrap()
            .remove("items");
        manifest_after.as_object_mut().unwrap().remove("items");
        assert_eq!(manifest_after, manifest_before_without_items);
        let manifest_after: Value = serde_json::from_slice(&manifest_after_bytes).unwrap();
        assert_eq!(manifest_after["items"][0]["id"], second);
        assert_eq!(manifest_after["items"][1]["id"], first);
        assert_eq!(manifest_after["items"][2]["id"], "health");
        assert_eq!(std::fs::read(&request_path).unwrap(), request_before_bytes);

        reorder_collection_item(&path, None, &second, 0).unwrap();

        assert_eq!(std::fs::read(&manifest_path).unwrap(), manifest_after_bytes);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn collection_and_folder_scripts_round_trip_without_replacing_other_data() {
        let (root, path, _) = collection();
        let folder = create_collection_folder(&path, None, "Auth").unwrap();
        let collection_scripts = CollectionScripts {
            pre_request: "collection-pre".into(),
            post_response: "collection-post".into(),
        };
        save_collection_scripts(&path, None, &collection_scripts).unwrap();
        let folder_scripts = CollectionScripts {
            pre_request: "folder-pre".into(),
            post_response: "folder-post".into(),
        };
        save_collection_scripts(&path, Some(&folder), &folder_scripts).unwrap();

        assert_eq!(
            load_collection_scripts(&path, None).unwrap(),
            collection_scripts
        );
        assert_eq!(
            load_collection_scripts(&path, Some(&folder)).unwrap(),
            folder_scripts
        );
        assert!(load_collection_scripts(&path, Some("missing")).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn moving_request_changes_only_its_tree_location() {
        let (root, path, collection_id) = collection();
        let folder_id = create_collection_folder(&path, None, "Health checks").unwrap();
        save_collection_request(&path, &request(), None).unwrap();
        let request_path = path.join("requests/health.json");

        move_collection_request_to_folder(&path, "health", Some(&folder_id)).unwrap();

        assert!(request_path.is_file());
        let workspace = open_workspace(&root).unwrap();
        let collection = workspace
            .collections
            .iter()
            .find(|collection| collection.id == collection_id)
            .unwrap();
        assert!(matches!(
            &collection.items[0],
            CollectionItemSummary::Folder(folder)
                if folder.id == folder_id
                    && matches!(&folder.items[0], CollectionItemSummary::Request(request) if request.id == "health")
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn creating_request_in_nested_folder_validates_destination_before_writing() {
        let (root, path, _) = collection();
        let parent = create_collection_folder(&path, None, "Parent").unwrap();
        let child = create_collection_folder(&path, Some(&parent), "Child").unwrap();
        let manifest = std::fs::read(path.join("collection.json")).unwrap();
        assert!(
            crate::create_collection_request_in_folder(&path, &request(), Some("missing")).is_err()
        );
        assert_eq!(
            std::fs::read(path.join("collection.json")).unwrap(),
            manifest
        );
        assert!(!path.join("requests/health.json").exists());
        crate::create_collection_request_in_folder(&path, &request(), Some(&child)).unwrap();
        let workspace = open_workspace(&root).unwrap();
        let CollectionItemSummary::Folder(parent) = &workspace.collections[0].items[0] else {
            panic!("expected parent folder");
        };
        let CollectionItemSummary::Folder(child) = &parent.items[0] else {
            panic!("expected child folder");
        };
        assert!(
            matches!(&child.items[0], CollectionItemSummary::Request(item) if item.id == "health")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn moving_folder_preserves_subtree_and_rejects_descendant_destination() {
        let (root, path, collection_id) = collection();
        let auth = create_collection_folder(&path, None, "Auth").unwrap();
        let login = create_collection_folder(&path, Some(&auth), "Login").unwrap();
        let target = create_collection_folder(&path, None, "Services").unwrap();

        assert!(move_collection_folder(&path, &auth, Some(&login)).is_err());
        move_collection_folder(&path, &auth, Some(&target)).unwrap();

        let workspace = open_workspace(&root).unwrap();
        let collection = workspace
            .collections
            .iter()
            .find(|collection| collection.id == collection_id)
            .unwrap();
        assert!(matches!(
            &collection.items[0],
            CollectionItemSummary::Folder(parent)
                if parent.id == target
                    && matches!(&parent.items[0], CollectionItemSummary::Folder(child) if child.id == auth
                        && matches!(&child.items[0], CollectionItemSummary::Folder(grandchild) if grandchild.id == login))
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn legacy_flat_collection_is_read_as_a_root_request_list() {
        let (root, path, collection_id) = collection();
        let manifest_path = path.join("collection.json");
        let mut manifest: Value = workspace::read_json(&manifest_path).unwrap();
        manifest.as_object_mut().unwrap().remove("items");
        manifest["requests"] = serde_json::json!([{
            "id": "legacy-request",
            "name": "Legacy request",
            "file": "requests/legacy-request.json"
        }]);
        workspace::atomic_write_json(&manifest_path, &manifest).unwrap();

        let summary = open_workspace(root.clone()).unwrap();
        let collection = summary
            .collections
            .iter()
            .find(|collection| collection.id == collection_id)
            .unwrap();
        assert!(matches!(
            &collection.items[0],
            CollectionItemSummary::Request(request) if request.id == "legacy-request"
        ));
        let _ = std::fs::remove_dir_all(root);
    }
}

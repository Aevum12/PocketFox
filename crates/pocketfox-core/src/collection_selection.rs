use crate::{
    CollectionItemSummary, SavedRequest, collection_folder_request_ids, load_collection_request,
    workspace::{self, read_json},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    path::{Component, Path},
};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CollectionRequestSelector {
    pub request_ids: Vec<String>,
    pub relative_paths: Vec<String>,
    pub tags: Vec<String>,
    pub folder_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SelectedCollectionRequest {
    pub id: String,
    pub name: String,
    pub method: String,
    pub relative_path: String,
    pub tags: Vec<String>,
}

/// Resolves request selectors in collection order without executing requests.
pub fn select_collection_requests(
    collection_path: impl AsRef<Path>,
    items: &[CollectionItemSummary],
    selector: &CollectionRequestSelector,
) -> Result<Vec<SelectedCollectionRequest>, String> {
    if selector.folder_id.is_some()
        && (!selector.request_ids.is_empty()
            || !selector.relative_paths.is_empty()
            || !selector.tags.is_empty())
    {
        return Err("--folder cannot be combined with request selectors".into());
    }

    let collection_path = collection_path.as_ref();
    let manifest: Value = read_json(&collection_path.join("collection.json"))?;
    let requests = manifest
        .get("requests")
        .and_then(Value::as_array)
        .ok_or("collection.json is missing its requests array")?;
    let mut ordered = Vec::with_capacity(requests.len());
    let mut by_id = HashMap::with_capacity(requests.len());
    let mut by_path = HashMap::<String, Vec<String>>::new();
    let mut indexed_paths = Vec::with_capacity(requests.len());
    for entry in requests {
        let id = workspace::required_string(entry, "id", "request index entry")?;
        let relative_path = normalize_relative_path(&workspace::required_string(
            entry,
            "file",
            "request index entry",
        )?)?;
        by_path
            .entry(relative_path.clone())
            .or_default()
            .push(id.clone());
        indexed_paths.push((id, relative_path));
    }
    for requested_path in &selector.relative_paths {
        let path = normalize_relative_path(requested_path).map_err(|_| {
            format!("request path `{requested_path}` must be a collection-relative path")
        })?;
        let matches = by_path
            .get(&path)
            .ok_or_else(|| format!("request path `{path}` was not found in this collection"))?;
        if matches.len() > 1 {
            return Err(format!(
                "request path `{path}` is ambiguous; matching request IDs: {}",
                matches.join(", ")
            ));
        }
    }
    for (id, relative_path) in indexed_paths {
        let request = load_collection_request(collection_path, &id)?;
        let selected = summarize(request, relative_path.clone());
        by_id.insert(id, selected.clone());
        ordered.push(selected);
    }

    let mut selected_ids = BTreeSet::new();
    if let Some(folder_id) = &selector.folder_id {
        selected_ids.extend(collection_folder_request_ids(items, folder_id)?.1);
    }
    let mut explicit_seen = BTreeSet::new();
    for id in &selector.request_ids {
        if !explicit_seen.insert(id) {
            return Err(format!(
                "request `{id}` appears more than once in the selection"
            ));
        }
        if !by_id.contains_key(id) {
            return Err(format!("request `{id}` was not found in this collection"));
        }
        selected_ids.insert(id.clone());
    }
    for requested_path in &selector.relative_paths {
        let path = normalize_relative_path(requested_path).map_err(|_| {
            format!("request path `{requested_path}` must be a collection-relative path")
        })?;
        let matches = by_path
            .get(&path)
            .ok_or_else(|| format!("request path `{path}` was not found in this collection"))?;
        if matches.len() > 1 {
            return Err(format!(
                "request path `{path}` is ambiguous; matching request IDs: {}",
                matches.join(", ")
            ));
        }
        selected_ids.insert(matches[0].clone());
    }
    let tags = selector
        .tags
        .iter()
        .map(|tag| tag.trim().to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect::<BTreeSet<_>>();
    for tag in tags {
        let matches = ordered
            .iter()
            .filter(|request| {
                request
                    .tags
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(&tag))
            })
            .map(|request| request.id.clone())
            .collect::<Vec<_>>();
        if matches.is_empty() {
            return Err(format!("tag `{tag}` did not match any saved request"));
        }
        selected_ids.extend(matches);
    }

    if selector.folder_id.is_none()
        && selector.relative_paths.is_empty()
        && selector.tags.is_empty()
    {
        return selector
            .request_ids
            .iter()
            .map(|id| {
                by_id
                    .get(id)
                    .cloned()
                    .ok_or_else(|| format!("request `{id}` was not found in this collection"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|selected| {
                if selector.request_ids.is_empty() {
                    ordered.clone()
                } else {
                    selected
                }
            });
    }
    Ok(ordered
        .into_iter()
        .filter(|request| selected_ids.contains(&request.id))
        .collect())
}

fn summarize(request: SavedRequest, relative_path: String) -> SelectedCollectionRequest {
    SelectedCollectionRequest {
        id: request.id,
        name: request.name,
        method: request.method,
        relative_path,
        tags: request.tags,
    }
}

fn normalize_relative_path(path: &str) -> Result<String, String> {
    let mut parts = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part) => parts.push(
                part.to_str()
                    .ok_or_else(|| "request path is not valid Unicode".to_owned())?,
            ),
            _ => return Err("request path must be collection-relative".into()),
        }
    }
    if parts.is_empty() {
        return Err("request path must not be empty".into());
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::{CollectionRequestSelector, select_collection_requests};
    use crate::{SavedRequest, SavedRequestBody, create_collection, save_collection_request};

    fn request(id: &str, tags: &[&str]) -> SavedRequest {
        SavedRequest {
            id: id.into(),
            name: format!("Request {id}"),
            description: String::new(),
            tags: tags.iter().map(|tag| (*tag).into()).collect(),
            method: "GET".into(),
            url: "https://example.test/".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: false,
            snapshot: String::new(),
        }
    }

    fn temp_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("pocketfox-selection-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn selection_by_tag_and_path_returns_collection_order_without_duplicates() {
        let root = temp_path();
        let collection = create_collection(&root, "Selection").unwrap();
        save_collection_request(&collection.path, &request("first", &["smoke"]), None).unwrap();
        save_collection_request(&collection.path, &request("second", &["write"]), None).unwrap();
        save_collection_request(&collection.path, &request("third", &["smoke"]), None).unwrap();
        let workspace = crate::open_workspace(&root).unwrap();
        let selector = CollectionRequestSelector {
            relative_paths: vec!["requests/third.json".into()],
            tags: vec!["SMOKE".into()],
            ..Default::default()
        };

        let selected = select_collection_requests(
            &collection.path,
            &workspace.collections[0].items,
            &selector,
        )
        .unwrap();

        assert_eq!(
            selected
                .iter()
                .map(|request| request.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "third"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn selection_preview_returns_explicit_ids_in_requested_order_and_rejects_empty_matches() {
        let root = temp_path();
        let collection = create_collection(&root, "Selection").unwrap();
        save_collection_request(&collection.path, &request("first", &[]), None).unwrap();
        save_collection_request(&collection.path, &request("second", &[]), None).unwrap();
        let workspace = crate::open_workspace(&root).unwrap();
        let selector = CollectionRequestSelector {
            request_ids: vec!["second".into(), "first".into()],
            ..Default::default()
        };
        let selected = select_collection_requests(
            &collection.path,
            &workspace.collections[0].items,
            &selector,
        )
        .unwrap();
        assert_eq!(
            selected
                .iter()
                .map(|request| request.id.as_str())
                .collect::<Vec<_>>(),
            ["second", "first"]
        );
        assert!(
            select_collection_requests(
                &collection.path,
                &workspace.collections[0].items,
                &CollectionRequestSelector {
                    request_ids: vec!["missing".into()],
                    ..Default::default()
                },
            )
            .unwrap_err()
            .contains("was not found")
        );
        assert!(
            select_collection_requests(
                &collection.path,
                &workspace.collections[0].items,
                &CollectionRequestSelector {
                    relative_paths: vec!["../outside.json".into()],
                    ..Default::default()
                },
            )
            .unwrap_err()
            .contains("collection-relative")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ambiguous_relative_path_reports_all_matching_request_ids() {
        let root = temp_path();
        let collection = create_collection(&root, "Selection").unwrap();
        save_collection_request(&collection.path, &request("first", &[]), None).unwrap();
        save_collection_request(&collection.path, &request("second", &[]), None).unwrap();
        let workspace = crate::open_workspace(&root).unwrap();
        let manifest_path = collection.path.join("collection.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        let requests = manifest["requests"].as_array_mut().unwrap();
        requests[1]["file"] = requests[0]["file"].clone();
        std::fs::write(
            &manifest_path,
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let error = select_collection_requests(
            &collection.path,
            &workspace.collections[0].items,
            &CollectionRequestSelector {
                relative_paths: vec!["requests/first.json".into()],
                ..Default::default()
            },
        )
        .unwrap_err();

        assert!(error.contains("is ambiguous"));
        assert!(error.contains("first, second"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

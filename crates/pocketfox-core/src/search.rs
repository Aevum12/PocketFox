use crate::{
    CollectionAvailability, CollectionItemSummary, EnvironmentSummary, SavedRequest,
    list_collection_environments, list_response_examples, load_collection_request, open_workspace,
    workspace::WorkspaceSummary,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[path = "search/index.rs"]
mod index;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceSearchCriteria {
    pub text: String,
    pub collection_id: Option<String>,
    pub entity_type: Option<WorkspaceSearchEntityType>,
    pub protocol: Option<String>,
    pub method: Option<String>,
    pub tag: Option<String>,
    pub include_body_and_scripts: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum WorkspaceSearchEntityType {
    Collection,
    Folder,
    Request,
    Environment,
    ResponseExample,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceSearchMatch {
    pub field: String,
    pub fragment: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceSearchResult {
    pub entity_type: WorkspaceSearchEntityType,
    pub collection_id: Option<String>,
    pub id: String,
    pub owner_request_id: Option<String>,
    pub name: String,
    pub path: PathBuf,
    pub matches: Vec<WorkspaceSearchMatch>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceSearchResponse {
    pub results: Vec<WorkspaceSearchResult>,
    pub warnings: Vec<String>,
}

/// Searches workspace metadata through an ignored local index unless body/script search is opted in.
pub fn search_workspace(
    root: impl AsRef<Path>,
    criteria: &WorkspaceSearchCriteria,
) -> Result<WorkspaceSearchResponse, String> {
    if criteria.text.trim().is_empty()
        && criteria.collection_id.is_none()
        && criteria.entity_type.is_none()
        && criteria.protocol.is_none()
        && criteria.method.is_none()
        && criteria.tag.is_none()
    {
        return Err("workspace search requires text or at least one filter".into());
    }
    if criteria.include_body_and_scripts {
        return search_workspace_from_files(root, criteria);
    }

    let workspace = open_workspace(root.as_ref())?;
    let fingerprint = match index::fingerprint(&workspace) {
        Ok(fingerprint) => fingerprint,
        Err(error) => {
            let mut response = search_workspace_from_files(root, criteria)?;
            response.warnings.push(format!(
                "Search index was unavailable; current files were searched: {error}"
            ));
            return Ok(response);
        }
    };
    let mut cache_warning = None;
    let (snapshot, should_save) = match index::load(&workspace.root, &fingerprint) {
        Ok(Some(snapshot)) => (snapshot, false),
        Ok(None) => (build_search_index(&workspace, fingerprint), true),
        Err(error) => {
            cache_warning = Some(format!("Search index could not be read: {error}"));
            (build_search_index(&workspace, fingerprint), false)
        }
    };
    if should_save && let Err(error) = index::save(&workspace.root, &snapshot) {
        cache_warning = Some(format!("Search index could not be saved: {error}"));
    }
    let mut response = search_index(&snapshot, criteria);
    filter_entity_type(&mut response, criteria.entity_type);
    if let Some(warning) = cache_warning {
        response.warnings.push(warning);
    }
    Ok(response)
}

fn search_workspace_from_files(
    root: impl AsRef<Path>,
    criteria: &WorkspaceSearchCriteria,
) -> Result<WorkspaceSearchResponse, String> {
    if criteria.text.trim().is_empty()
        && criteria.collection_id.is_none()
        && criteria.entity_type.is_none()
        && criteria.protocol.is_none()
        && criteria.method.is_none()
        && criteria.tag.is_none()
    {
        return Err("workspace search requires text or at least one filter".into());
    }

    let workspace = open_workspace(root)?;
    let query = criteria.text.trim();
    let mut response = WorkspaceSearchResponse::default();

    for collection in &workspace.collections {
        if criteria
            .collection_id
            .as_deref()
            .is_some_and(|id| id != collection.id)
        {
            continue;
        }
        if collection.availability != CollectionAvailability::Available
            && let Some(error) = &collection.error
        {
            response
                .warnings
                .push(format!("Collection `{}`: {error}", collection.id));
        }

        let request_filters_active = criteria.protocol.is_some() || criteria.method.is_some();
        let mut collection_fields = vec![
            ("name", collection.name.as_str()),
            ("description", collection.description.as_str()),
        ];
        collection_fields.extend(collection.tags.iter().map(|tag| ("tag", tag.as_str())));
        let collection_matches = search_fields(query, collection_fields);
        if !request_filters_active
            && tag_matches(&collection.tags, criteria.tag.as_deref())
            && (query.is_empty() || !collection_matches.is_empty())
        {
            response.results.push(WorkspaceSearchResult {
                entity_type: WorkspaceSearchEntityType::Collection,
                collection_id: Some(collection.id.clone()),
                id: collection.id.clone(),
                owner_request_id: None,
                name: collection.name.clone(),
                path: collection.path.clone(),
                matches: collection_matches,
            });
        }

        if collection.availability != CollectionAvailability::Available {
            continue;
        }
        if !request_filters_active {
            append_folder_results(
                &mut response.results,
                &collection.id,
                &collection.path,
                &collection.items,
                query,
                criteria.tag.as_deref(),
            );
        }
        for request_summary in &collection.requests {
            let request = match load_collection_request(&collection.path, &request_summary.id) {
                Ok(request) => request,
                Err(error) => {
                    response.warnings.push(format!(
                        "Request `{}` in collection `{}`: {error}",
                        request_summary.id, collection.id
                    ));
                    continue;
                }
            };
            if !request_matches_protocol_method_filters(&request, criteria) {
                continue;
            }
            let folder_names =
                request_folder_names(&collection.items, &request.id, &mut Vec::new())
                    .unwrap_or_default();
            let matches = request_matches(
                &request,
                query,
                &folder_names,
                criteria.include_body_and_scripts,
            );
            if !query.is_empty()
                || criteria.tag.is_some()
                || criteria.entity_type == Some(WorkspaceSearchEntityType::ResponseExample)
            {
                match list_response_examples(&collection.path, &request.id) {
                    Ok(examples) => {
                        for example in examples {
                            let example_matches = response_example_matches(&example, query);
                            if tag_matches(&example.tags, criteria.tag.as_deref())
                                && (query.is_empty() || !example_matches.is_empty())
                            {
                                let example_id = example.id.clone();
                                response.results.push(WorkspaceSearchResult {
                                    entity_type: WorkspaceSearchEntityType::ResponseExample,
                                    collection_id: Some(collection.id.clone()),
                                    id: example_id.clone(),
                                    owner_request_id: Some(request.id.clone()),
                                    name: example.name,
                                    path: collection
                                        .path
                                        .join("examples")
                                        .join(&request.id)
                                        .join(example_id)
                                        .join("example.json"),
                                    matches: example_matches,
                                });
                            }
                        }
                    }
                    Err(error) => response.warnings.push(format!(
                        "Response examples for request `{}` in collection `{}`: {error}",
                        request.id, collection.id
                    )),
                }
            }
            if !tag_matches(&request.tags, criteria.tag.as_deref()) {
                continue;
            }
            if !query.is_empty() && matches.is_empty() {
                continue;
            }
            let path = match indexed_request_path(&collection.path, &request.id) {
                Ok(path) => path,
                Err(error) => {
                    response.warnings.push(format!(
                        "Request `{}` in collection `{}`: {error}",
                        request.id, collection.id
                    ));
                    continue;
                }
            };
            response.results.push(WorkspaceSearchResult {
                entity_type: WorkspaceSearchEntityType::Request,
                collection_id: Some(collection.id.clone()),
                id: request.id,
                owner_request_id: None,
                name: request.name,
                path,
                matches,
            });
        }

        if request_filters_active || criteria.tag.is_some() {
            continue;
        }
        match list_collection_environments(&collection.path) {
            Ok(environments) => {
                for environment in environments {
                    let matches = search_fields(query, [("name", environment.name.as_str())]);
                    if criteria.tag.is_none() && (query.is_empty() || !matches.is_empty()) {
                        response.results.push(environment_result(
                            &collection.id,
                            &collection.path,
                            environment,
                            matches,
                        ));
                    }
                }
            }
            Err(error) => response
                .warnings
                .push(format!("Environments in `{}`: {error}", collection.id)),
        }
    }

    response.results.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.entity_type.cmp(&right.entity_type))
    });
    filter_entity_type(&mut response, criteria.entity_type);
    Ok(response)
}

fn filter_entity_type(
    response: &mut WorkspaceSearchResponse,
    entity_type: Option<WorkspaceSearchEntityType>,
) {
    if let Some(entity_type) = entity_type {
        response
            .results
            .retain(|result| result.entity_type == entity_type);
    }
}

fn build_search_index(
    workspace: &WorkspaceSummary,
    fingerprint: String,
) -> index::SearchIndexSnapshot {
    let mut entities = Vec::new();
    let mut warnings = Vec::new();
    for collection in &workspace.collections {
        entities.push(index::SearchIndexEntity {
            entity_type: index::SearchIndexEntityType::Collection,
            collection_id: Some(collection.id.clone()),
            id: collection.id.clone(),
            owner_request_id: None,
            name: collection.name.clone(),
            path: collection.path.clone(),
            fields: [
                vec![index_field("name", &collection.name)],
                (!collection.description.is_empty())
                    .then(|| index_field("description", &collection.description))
                    .into_iter()
                    .collect(),
                collection
                    .tags
                    .iter()
                    .map(|tag| index_field("tag", tag))
                    .collect(),
            ]
            .concat(),
            method: None,
            protocol: None,
            tags: collection.tags.clone(),
        });
        if collection.availability != CollectionAvailability::Available {
            if let Some(error) = &collection.error {
                warnings.push(format!("Collection `{}`: {error}", collection.id));
            }
            continue;
        }

        append_indexed_folder_entities(
            &mut entities,
            &collection.id,
            &collection.path,
            &collection.items,
            &mut Vec::new(),
        );
        for request_summary in &collection.requests {
            let request = match load_collection_request(&collection.path, &request_summary.id) {
                Ok(request) => request,
                Err(error) => {
                    warnings.push(format!(
                        "Request `{}` in collection `{}`: {error}",
                        request_summary.id, collection.id
                    ));
                    continue;
                }
            };
            let folder_names =
                request_folder_names(&collection.items, &request.id, &mut Vec::new())
                    .unwrap_or_default();
            let path = match indexed_request_path(&collection.path, &request.id) {
                Ok(path) => Some(path),
                Err(error) => {
                    warnings.push(format!(
                        "Request `{}` in collection `{}`: {error}",
                        request.id, collection.id
                    ));
                    None
                }
            };
            if let Some(path) = path {
                entities.push(index::SearchIndexEntity {
                    entity_type: index::SearchIndexEntityType::Request,
                    collection_id: Some(collection.id.clone()),
                    id: request.id.clone(),
                    owner_request_id: None,
                    name: request.name.clone(),
                    path,
                    fields: request_index_fields(&request, &folder_names),
                    method: Some(request.method.clone()),
                    protocol: request
                        .url
                        .split_once("://")
                        .map(|(scheme, _)| scheme.to_ascii_lowercase()),
                    tags: request.tags.clone(),
                });
            }

            match list_response_examples(&collection.path, &request.id) {
                Ok(examples) => {
                    for example in examples {
                        let example_path = collection
                            .path
                            .join("examples")
                            .join(&request.id)
                            .join(&example.id)
                            .join("example.json");
                        entities.push(index::SearchIndexEntity {
                            entity_type: index::SearchIndexEntityType::ResponseExample,
                            collection_id: Some(collection.id.clone()),
                            id: example.id.clone(),
                            owner_request_id: Some(request.id.clone()),
                            name: example.name.clone(),
                            path: example_path,
                            fields: response_example_index_fields(&example),
                            method: Some(request.method.clone()),
                            protocol: request
                                .url
                                .split_once("://")
                                .map(|(scheme, _)| scheme.to_ascii_lowercase()),
                            tags: example.tags.clone(),
                        });
                    }
                }
                Err(error) => warnings.push(format!(
                    "Response examples for request `{}` in collection `{}`: {error}",
                    request.id, collection.id
                )),
            }
        }

        match list_collection_environments(&collection.path) {
            Ok(environments) => {
                for environment in environments {
                    entities.push(index::SearchIndexEntity {
                        entity_type: index::SearchIndexEntityType::Environment,
                        collection_id: Some(collection.id.clone()),
                        id: environment.id.clone(),
                        owner_request_id: None,
                        name: environment.name.clone(),
                        path: collection
                            .path
                            .join("environments")
                            .join(format!("{}.json", environment.id)),
                        fields: vec![index_field("name", &environment.name)],
                        method: None,
                        protocol: None,
                        tags: Vec::new(),
                    });
                }
            }
            Err(error) => warnings.push(format!("Environments in `{}`: {error}", collection.id)),
        }
    }
    index::SearchIndexSnapshot::new(fingerprint, entities, warnings)
}

fn append_indexed_folder_entities(
    entities: &mut Vec<index::SearchIndexEntity>,
    collection_id: &str,
    collection_path: &Path,
    items: &[CollectionItemSummary],
    folder_names: &mut Vec<String>,
) {
    for item in items {
        if let CollectionItemSummary::Folder(folder) = item {
            entities.push(index::SearchIndexEntity {
                entity_type: index::SearchIndexEntityType::Folder,
                collection_id: Some(collection_id.to_owned()),
                id: folder.id.clone(),
                owner_request_id: None,
                name: folder.name.clone(),
                path: collection_path.join("collection.json"),
                fields: [
                    vec![index_field("name", &folder.name)],
                    (!folder.description.is_empty())
                        .then(|| index_field("description", &folder.description))
                        .into_iter()
                        .collect(),
                    folder
                        .tags
                        .iter()
                        .map(|tag| index_field("tag", tag))
                        .collect(),
                ]
                .concat(),
                method: None,
                protocol: None,
                tags: folder.tags.clone(),
            });
            folder_names.push(folder.name.clone());
            append_indexed_folder_entities(
                entities,
                collection_id,
                collection_path,
                &folder.items,
                folder_names,
            );
            folder_names.pop();
        }
    }
}

fn request_index_fields(
    request: &SavedRequest,
    folder_names: &[String],
) -> Vec<index::SearchIndexField> {
    let mut fields = vec![
        index_field("name", &request.name),
        index_field("description", &request.description),
        index_field("method", &request.method),
    ];
    if let Some(url) = searchable_url(&request.url) {
        fields.push(index_field("url", &url));
    }
    fields.extend(request.tags.iter().map(|tag| index_field("tag", tag)));
    fields.extend(request.query_params.iter().flat_map(|field| {
        [
            index_field("query parameter name", &field.name),
            index_field("query parameter description", &field.description),
        ]
    }));
    fields.extend(request.headers.iter().flat_map(|field| {
        [
            index_field("header name", &field.name),
            index_field("header description", &field.description),
        ]
    }));
    fields.extend(folder_names.iter().map(|name| index_field("folder", name)));
    fields
}

fn response_example_index_fields(example: &crate::ResponseExample) -> Vec<index::SearchIndexField> {
    let variant = match &example.variant {
        crate::ResponseExampleVariant::Success => "success",
        crate::ResponseExampleVariant::Error => "error",
    };
    let mut fields = vec![
        index_field("example name", &example.name),
        index_field("example description", &example.description),
        index_field("example variant", variant),
        index_field(
            "example response status",
            &example.response.status.to_string(),
        ),
    ];
    fields.extend(example.tags.iter().map(|tag| index_field("tag", tag)));
    if let Some(media_type) = example.response.media_type.as_deref() {
        fields.push(index_field("example media type", media_type));
    }
    fields.extend(
        example
            .response
            .headers
            .iter()
            .map(|header| index_field("example response header name", &header.name)),
    );
    fields
}

fn index_field(name: &str, value: &str) -> index::SearchIndexField {
    index::SearchIndexField {
        name: name.to_owned(),
        value: value.to_owned(),
    }
}

fn search_index(
    snapshot: &index::SearchIndexSnapshot,
    criteria: &WorkspaceSearchCriteria,
) -> WorkspaceSearchResponse {
    use index::SearchIndexEntityType as IndexedType;

    let query = criteria.text.trim();
    let request_filters_active = criteria.protocol.is_some() || criteria.method.is_some();
    let mut response = WorkspaceSearchResponse {
        results: Vec::new(),
        warnings: snapshot.warnings.clone(),
    };
    for entity in &snapshot.entities {
        if criteria
            .collection_id
            .as_deref()
            .is_some_and(|id| entity.collection_id.as_deref() != Some(id))
        {
            continue;
        }
        let matches = search_fields(
            query,
            entity
                .fields
                .iter()
                .map(|field| (field.name.as_str(), field.value.as_str())),
        );
        let tag_matches_entity = criteria.tag.as_deref().is_none_or(|tag| {
            entity
                .tags
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(tag.trim()))
        });
        let include = match entity.entity_type {
            IndexedType::Collection | IndexedType::Folder => {
                !request_filters_active
                    && tag_matches_entity
                    && (query.is_empty() || !matches.is_empty())
            }
            IndexedType::Environment => {
                !request_filters_active
                    && criteria.tag.is_none()
                    && (query.is_empty() || !matches.is_empty())
            }
            IndexedType::Request => {
                request_index_matches_filters(entity, criteria)
                    && (query.is_empty() || !matches.is_empty())
            }
            IndexedType::ResponseExample => {
                (query.is_empty() || !matches.is_empty())
                    && request_index_matches_filters(entity, criteria)
            }
        };
        if !include {
            continue;
        }
        let entity_type = match entity.entity_type {
            IndexedType::Collection => WorkspaceSearchEntityType::Collection,
            IndexedType::Folder => WorkspaceSearchEntityType::Folder,
            IndexedType::Request => WorkspaceSearchEntityType::Request,
            IndexedType::Environment => WorkspaceSearchEntityType::Environment,
            IndexedType::ResponseExample => WorkspaceSearchEntityType::ResponseExample,
        };
        response.results.push(WorkspaceSearchResult {
            entity_type,
            collection_id: entity.collection_id.clone(),
            id: entity.id.clone(),
            owner_request_id: entity.owner_request_id.clone(),
            name: entity.name.clone(),
            path: entity.path.clone(),
            matches,
        });
    }
    response.results.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.entity_type.cmp(&right.entity_type))
    });
    response
}

fn request_index_matches_filters(
    entity: &index::SearchIndexEntity,
    criteria: &WorkspaceSearchCriteria,
) -> bool {
    criteria.method.as_deref().is_none_or(|method| {
        entity
            .method
            .as_deref()
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(method.trim()))
    }) && criteria.protocol.as_deref().is_none_or(|protocol| {
        let scheme = entity.protocol.as_deref().unwrap_or_default();
        match protocol.trim().to_ascii_lowercase().as_str() {
            "rest" => matches!(scheme, "http" | "https"),
            selected => scheme.eq_ignore_ascii_case(selected),
        }
    }) && criteria.tag.as_deref().is_none_or(|tag| {
        entity
            .tags
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(tag.trim()))
    })
}

fn append_folder_results(
    results: &mut Vec<WorkspaceSearchResult>,
    collection_id: &str,
    collection_path: &Path,
    items: &[CollectionItemSummary],
    query: &str,
    tag: Option<&str>,
) {
    for item in items {
        if let CollectionItemSummary::Folder(folder) = item {
            let mut fields = vec![
                ("name", folder.name.as_str()),
                ("description", folder.description.as_str()),
            ];
            fields.extend(folder.tags.iter().map(|tag| ("tag", tag.as_str())));
            let matches = search_fields(query, fields);
            if tag_matches(&folder.tags, tag) && (query.is_empty() || !matches.is_empty()) {
                results.push(WorkspaceSearchResult {
                    entity_type: WorkspaceSearchEntityType::Folder,
                    collection_id: Some(collection_id.to_owned()),
                    id: folder.id.clone(),
                    owner_request_id: None,
                    name: folder.name.clone(),
                    path: collection_path.join("collection.json"),
                    matches,
                });
            }
            append_folder_results(
                results,
                collection_id,
                collection_path,
                &folder.items,
                query,
                tag,
            );
        }
    }
}

fn environment_result(
    collection_id: &str,
    collection_path: &Path,
    environment: EnvironmentSummary,
    matches: Vec<WorkspaceSearchMatch>,
) -> WorkspaceSearchResult {
    WorkspaceSearchResult {
        entity_type: WorkspaceSearchEntityType::Environment,
        collection_id: Some(collection_id.to_owned()),
        path: collection_path
            .join("environments")
            .join(format!("{}.json", environment.id)),
        id: environment.id,
        owner_request_id: None,
        name: environment.name,
        matches,
    }
}

fn response_example_matches(
    example: &crate::ResponseExample,
    query: &str,
) -> Vec<WorkspaceSearchMatch> {
    let variant = match &example.variant {
        crate::ResponseExampleVariant::Success => "success",
        crate::ResponseExampleVariant::Error => "error",
    };
    let status = example.response.status.to_string();
    let mut fields = vec![
        ("example name", example.name.as_str()),
        ("example description", example.description.as_str()),
        ("example variant", variant),
        ("example response status", status.as_str()),
    ];
    fields.extend(example.tags.iter().map(|tag| ("tag", tag.as_str())));
    if let Some(media_type) = example.response.media_type.as_deref() {
        fields.push(("example media type", media_type));
    }
    fields.extend(
        example
            .response
            .headers
            .iter()
            .map(|header| ("example response header name", header.name.as_str())),
    );
    search_fields(query, fields)
}

fn request_matches_protocol_method_filters(
    request: &SavedRequest,
    criteria: &WorkspaceSearchCriteria,
) -> bool {
    criteria
        .method
        .as_deref()
        .is_none_or(|method| request.method.eq_ignore_ascii_case(method.trim()))
        && criteria
            .protocol
            .as_deref()
            .is_none_or(|protocol| protocol_matches(protocol, &request.url))
}

fn tag_matches(tags: &[String], tag: Option<&str>) -> bool {
    tag.is_none_or(|tag| {
        tags.iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(tag.trim()))
    })
}

fn protocol_matches(protocol: &str, url: &str) -> bool {
    let Some((scheme, _)) = url.split_once("://") else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    match protocol.trim().to_ascii_lowercase().as_str() {
        "rest" => matches!(scheme.as_str(), "http" | "https"),
        selected => scheme == selected,
    }
}

fn request_matches(
    request: &SavedRequest,
    query: &str,
    folder_names: &[String],
    include_body_and_scripts: bool,
) -> Vec<WorkspaceSearchMatch> {
    let mut fields = vec![
        ("name", request.name.as_str()),
        ("description", request.description.as_str()),
        ("method", request.method.as_str()),
    ];
    let safe_url = searchable_url(&request.url);
    if let Some(url) = safe_url.as_deref() {
        fields.push(("url", url));
    }
    fields.extend(request.tags.iter().map(|tag| ("tag", tag.as_str())));
    fields.extend(request.query_params.iter().flat_map(|field| {
        [
            ("query parameter name", field.name.as_str()),
            ("query parameter description", field.description.as_str()),
        ]
    }));
    fields.extend(request.headers.iter().flat_map(|field| {
        [
            ("header name", field.name.as_str()),
            ("header description", field.description.as_str()),
        ]
    }));
    if include_body_and_scripts {
        fields.extend(request_searchable_content(request));
    }
    let mut matches = search_fields(query, fields);
    matches.extend(search_fields(
        query,
        folder_names.iter().map(|name| ("folder", name.as_str())),
    ));
    matches
}

fn request_searchable_content(request: &SavedRequest) -> Vec<(&'static str, &str)> {
    let mut fields = vec![
        ("pre-request script", request.pre_request_script.as_str()),
        (
            "post-response script",
            request.post_response_script.as_str(),
        ),
    ];
    match &request.body {
        crate::SavedRequestBody::Empty | crate::SavedRequestBody::BinaryFile { .. } => {}
        crate::SavedRequestBody::Raw { text, .. } => fields.push(("body", text)),
        crate::SavedRequestBody::Graphql {
            document,
            variables,
            ..
        } => {
            fields.push(("GraphQL document", document));
            fields.push(("GraphQL variables", variables));
        }
        crate::SavedRequestBody::FormUrlEncoded(parts) => {
            fields.extend(parts.iter().flat_map(|part| {
                [
                    ("body field name", part.name.as_str()),
                    ("body", part.value.as_str()),
                ]
            }));
        }
        crate::SavedRequestBody::Multipart(parts) => {
            fields.extend(parts.iter().filter_map(|part| match &part.value {
                crate::MultipartFieldValue::Text(value) => Some(("body", value.as_str())),
                crate::MultipartFieldValue::File { .. } => None,
            }));
        }
    }
    fields
}

fn request_folder_names(
    items: &[CollectionItemSummary],
    request_id: &str,
    folder_path: &mut Vec<String>,
) -> Option<Vec<String>> {
    for item in items {
        match item {
            CollectionItemSummary::Request(request) if request.id == request_id => {
                return Some(folder_path.clone());
            }
            CollectionItemSummary::Folder(folder) => {
                folder_path.push(folder.name.clone());
                let found = request_folder_names(&folder.items, request_id, folder_path);
                folder_path.pop();
                if found.is_some() {
                    return found;
                }
            }
            CollectionItemSummary::Request(_) => {}
        }
    }
    None
}

fn searchable_url(url: &str) -> Option<String> {
    let (scheme, remainder) = url.split_once("://")?;
    let without_query = remainder.split(['?', '#']).next()?;
    let authority_end = without_query.find('/').unwrap_or(without_query.len());
    let authority = without_query[..authority_end].rsplit('@').next()?;
    Some(format!("{scheme}://{authority}"))
}

fn search_fields<'a>(
    query: &str,
    fields: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<WorkspaceSearchMatch> {
    if query.is_empty() {
        return Vec::new();
    }
    let query_lower = query.to_lowercase();
    fields
        .into_iter()
        .filter_map(|(field, value)| {
            let fragment = matching_fragment(value, &query_lower)?;
            Some(WorkspaceSearchMatch {
                field: field.to_owned(),
                fragment,
            })
        })
        .collect()
}

fn matching_fragment(value: &str, query: &str) -> Option<String> {
    let mut normalized = String::new();
    let mut char_by_byte = Vec::new();
    for (char_index, character) in value.chars().enumerate() {
        let lowered = character.to_lowercase().collect::<String>();
        normalized.push_str(&lowered);
        char_by_byte.extend(std::iter::repeat_n(char_index, lowered.len()));
    }
    let start_byte = normalized.find(query)?;
    let end_byte = start_byte + query.len().saturating_sub(1);
    let value_chars: Vec<_> = value.chars().collect();
    let start_char = *char_by_byte.get(start_byte)?;
    let end_char = char_by_byte.get(end_byte).copied().unwrap_or(start_char) + 1;
    let fragment_start = start_char.saturating_sub(48);
    let fragment_end = (end_char + 72).min(value_chars.len());
    let mut fragment = value_chars[fragment_start..fragment_end]
        .iter()
        .collect::<String>();
    if fragment_start > 0 {
        fragment.insert(0, '…');
    }
    if fragment_end < value_chars.len() {
        fragment.push('…');
    }
    Some(fragment)
}

fn indexed_request_path(collection_path: &Path, request_id: &str) -> Result<PathBuf, String> {
    let manifest_path = collection_path.join("collection.json");
    let manifest = fs::read(&manifest_path)
        .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
    let manifest: serde_json::Value = serde_json::from_slice(&manifest)
        .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
    let request_file = manifest
        .get("requests")
        .and_then(serde_json::Value::as_array)
        .and_then(|requests| {
            requests.iter().find(|request| {
                request.get("id").and_then(serde_json::Value::as_str) == Some(request_id)
            })
        })
        .and_then(|request| request.get("file"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("request `{request_id}` has no indexed file path"))?;
    let relative_path = Path::new(request_file);
    if relative_path.is_absolute()
        || relative_path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(format!("request `{request_id}` has an unsafe file path"));
    }
    let candidate = collection_path.join(relative_path);
    let resolved = fs::canonicalize(&candidate)
        .map_err(|error| format!("{}: {error}", candidate.display()))?;
    if !resolved.starts_with(collection_path) {
        return Err(format!("request `{request_id}` escapes its collection"));
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::{
        WorkspaceSearchCriteria, WorkspaceSearchEntityType, search_workspace,
        search_workspace_from_files,
    };
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::SystemTime,
    };

    static FIXTURE_ID: AtomicU64 = AtomicU64::new(0);

    fn fixture() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-search-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let collection = root.join("collections/demo.pfox");
        fs::create_dir_all(collection.join("requests")).unwrap();
        fs::create_dir_all(collection.join("environments")).unwrap();
        fs::write(
            root.join("workspace.json"),
            r#"{"kind":"workspace","name":"Search test"}"#,
        )
        .unwrap();
        fs::write(root.join("collections.json"), r#"{"kind":"workspace_collections","collections":[{"id":"demo","name":"Demo API","path":"collections/demo.pfox","path_kind":"workspace_relative"}]}"#).unwrap();
        fs::write(collection.join("collection.json"), r#"{"kind":"collection","id":"demo","name":"Demo API","requests":[{"id":"health","name":"Health check","file":"requests/health.json"}],"items":[{"kind":"folder","id":"api","name":"API","items":[{"kind":"folder","id":"health-checks","name":"Health checks","items":[{"kind":"request","id":"health"}]}]}]}"#).unwrap();
        fs::write(collection.join("requests/health.json"), r#"{"kind":"request","schema_version":1,"id":"health","name":"Health check","description":"Checks the public status","tags":["smoke"],"request":{"method":"GET","url":"https://user:pass@api.example.test/v1/health?token=private-token","query_params":[{"name":"include-details","value":"private-token","description":"mode","enabled":false}],"headers":[{"name":"X-Trace","value":"private-token","description":"trace header","enabled":true}],"body":{"kind":"raw","text":"private-token","content_type":"text/plain"},"scripts":{"pre_request":"private-token","post_response":""}}}"#).unwrap();
        fs::write(collection.join("environments/local.json"), r#"{"kind":"environment","schema_version":1,"id":"local","name":"Local","variables":[{"name":"ACCESS_TOKEN","value":"private-token","description":"","enabled":true}]}"#).unwrap();
        root
    }

    #[test]
    fn searches_metadata_and_applies_collection_protocol_method_and_tag_filters() {
        let root = fixture();
        let response = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "SMOKE".into(),
                collection_id: Some("demo".into()),
                protocol: Some("rest".into()),
                method: Some("get".into()),
                tag: Some("Smoke".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(response.results.len(), 1);
        let result = &response.results[0];
        assert_eq!(result.entity_type, WorkspaceSearchEntityType::Request);
        assert_eq!(
            result.path,
            fs::canonicalize(root.join("collections/demo.pfox/requests/health.json")).unwrap()
        );
        assert_eq!(result.matches[0].field, "tag");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn searches_collection_and_folder_descriptions_and_tags() {
        let root = fixture();
        let collection_path = root.join("collections/demo.pfox");
        crate::save_collection_entity_metadata(
            &collection_path,
            None,
            "Workspace collection notes",
            &["internal".into()],
        )
        .unwrap();
        crate::save_collection_entity_metadata(
            &collection_path,
            Some("api"),
            "Nested folder guide",
            &["auth".into()],
        )
        .unwrap();

        let collection_criteria = WorkspaceSearchCriteria {
            text: "collection notes".into(),
            entity_type: Some(WorkspaceSearchEntityType::Collection),
            ..Default::default()
        };
        let collection_matches = search_workspace(&root, &collection_criteria).unwrap();
        let collection_fallback = search_workspace_from_files(&root, &collection_criteria).unwrap();
        assert_eq!(collection_matches.results.len(), 1);
        assert_eq!(collection_fallback.results, collection_matches.results);
        assert_eq!(
            collection_matches.results[0].matches[0].field,
            "description"
        );

        let criteria = WorkspaceSearchCriteria {
            tag: Some("AUTH".into()),
            entity_type: Some(WorkspaceSearchEntityType::Folder),
            ..Default::default()
        };
        let folder_matches = search_workspace(&root, &criteria).unwrap();
        let fallback_matches = search_workspace_from_files(&root, &criteria).unwrap();
        assert_eq!(folder_matches.results.len(), 1);
        assert_eq!(folder_matches.results[0].name, "API");
        assert_eq!(fallback_matches.results, folder_matches.results);
        let folder_description_criteria = WorkspaceSearchCriteria {
            text: "Nested folder guide".into(),
            entity_type: Some(WorkspaceSearchEntityType::Folder),
            ..Default::default()
        };
        let indexed = search_workspace(&root, &folder_description_criteria).unwrap();
        let fallback = search_workspace_from_files(&root, &folder_description_criteria).unwrap();
        assert_eq!(indexed.results.len(), 1);
        assert_eq!(fallback.results, indexed.results);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn entity_type_filter_can_be_used_without_search_text() {
        let root = fixture();
        let response = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                entity_type: Some(WorkspaceSearchEntityType::Request),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(response.results.len(), 1);
        assert_eq!(
            response.results[0].entity_type,
            WorkspaceSearchEntityType::Request
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn does_not_match_secret_values_or_url_paths() {
        let root = fixture();
        for text in ["private-token", "v1/health"] {
            let response = search_workspace(
                &root,
                &WorkspaceSearchCriteria {
                    text: text.into(),
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(response.results.is_empty());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn searches_bodies_and_scripts_only_when_explicitly_enabled() {
        let root = fixture();
        let response = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "private-token".into(),
                include_body_and_scripts: true,
                entity_type: Some(WorkspaceSearchEntityType::Request),
                ..Default::default()
            },
        )
        .unwrap();

        let request = response
            .results
            .iter()
            .find(|result| result.entity_type == WorkspaceSearchEntityType::Request)
            .unwrap();
        assert!(
            request
                .matches
                .iter()
                .any(|matched| matched.field == "body")
        );
        assert!(
            response
                .results
                .iter()
                .all(|result| result.entity_type == WorkspaceSearchEntityType::Request)
        );
        assert!(
            request
                .matches
                .iter()
                .any(|matched| matched.field == "pre-request script")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn searches_environment_names_and_disabled_parameter_names_without_values() {
        let root = fixture();
        let environment = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "local".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(environment.results.iter().any(|result| {
            result.entity_type == WorkspaceSearchEntityType::Environment && result.name == "Local"
        }));

        let disabled_parameter = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "include-details".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(disabled_parameter.results.iter().any(|result| {
            result.entity_type == WorkspaceSearchEntityType::Request
                && result
                    .matches
                    .iter()
                    .any(|matched| matched.field == "query parameter name")
        }));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn searches_response_example_metadata_without_searching_its_body() {
        let root = fixture();
        let collection = root.join("collections/demo.pfox");
        let example_id = uuid::Uuid::new_v4().to_string();
        let example_root = collection.join("examples/health").join(&example_id);
        fs::create_dir_all(&example_root).unwrap();
        fs::write(
            collection.join("examples/health/index.json"),
            serde_json::json!({
                "kind": "response_example_index",
                "schema_version": 1,
                "request_id": "health",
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
                "request_id": "health",
                "name": "Needs second factor",
                "description": "Authentication challenge response",
                "tags": ["security"],
                "variant": "error",
                "environment_id": null,
                "is_default": true,
                "created_at_unix_ms": 1,
                "request": {
                    "method": "GET",
                    "url": "https://api.example.test/health?token=private-token",
                    "query": [],
                    "headers": [],
                    "body_size_bytes": 0,
                    "body_redacted": false
                },
                "response": {
                    "status": 401,
                    "reason": "Unauthorized",
                    "version": "HTTP/1.1",
                    "headers": [],
                    "media_type": "application/json",
                    "body": {"kind": "inline_text", "text": "response-private-secret"},
                    "elapsed_ms": 1
                }
            })
            .to_string(),
        )
        .unwrap();

        let response = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "second factor".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let example = response
            .results
            .iter()
            .find(|result| result.entity_type == WorkspaceSearchEntityType::ResponseExample)
            .unwrap();
        assert_eq!(example.id, example_id);
        assert_eq!(example.owner_request_id.as_deref(), Some("health"));
        assert_eq!(example.matches[0].field, "example name");

        let examples_only = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                entity_type: Some(WorkspaceSearchEntityType::ResponseExample),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(examples_only.results.len(), 1);
        assert_eq!(examples_only.results[0].id, example_id);

        let uncached_examples = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                entity_type: Some(WorkspaceSearchEntityType::ResponseExample),
                include_body_and_scripts: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(uncached_examples.results.len(), 1);
        assert_eq!(uncached_examples.results[0].id, example_id);

        let tag_criteria = WorkspaceSearchCriteria {
            tag: Some("SECURITY".into()),
            entity_type: Some(WorkspaceSearchEntityType::ResponseExample),
            ..Default::default()
        };
        let indexed = search_workspace(&root, &tag_criteria).unwrap();
        let fallback = search_workspace_from_files(&root, &tag_criteria).unwrap();
        assert_eq!(indexed.results.len(), 1);
        assert_eq!(indexed.results[0].id, example_id);
        assert_eq!(fallback.results, indexed.results);

        let secret_response = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "response-private-secret".into(),
                include_body_and_scripts: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(secret_response.results.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn searches_nested_collection_folder_names_and_returns_the_contained_request() {
        let root = fixture();
        let response = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "health checks".into(),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(response.results.len(), 2);
        let folder = response
            .results
            .iter()
            .find(|result| result.entity_type == WorkspaceSearchEntityType::Folder)
            .unwrap();
        assert_eq!(folder.name, "Health checks");
        assert_eq!(folder.id, "health-checks");
        assert_eq!(folder.matches[0].field, "name");
        let request = response
            .results
            .iter()
            .find(|result| result.entity_type == WorkspaceSearchEntityType::Request)
            .unwrap();
        assert_eq!(request.name, "Health check");
        assert_eq!(request.matches[0].field, "folder");
        assert!(request.matches[0].fragment.contains("Health checks"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_an_empty_query_without_filters() {
        let root = fixture();
        let error = search_workspace(&root, &WorkspaceSearchCriteria::default()).unwrap_err();
        assert!(error.contains("requires text or at least one filter"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn metadata_index_is_persisted_without_secret_values_and_rebuilt_after_edits() {
        let root = fixture();
        let criteria = WorkspaceSearchCriteria {
            text: "Health check".into(),
            ..Default::default()
        };
        let first = search_workspace(&root, &criteria).unwrap();
        assert!(!first.results.is_empty());
        let reused = search_workspace(&root, &criteria).unwrap();
        assert_eq!(reused, first);
        assert!(reused.warnings.is_empty());
        let cache_path = root.join("runtime/search-index-v2.json");
        let cached = fs::read_to_string(&cache_path).unwrap();
        assert!(cached.contains("Health check"));
        for secret in ["private-token", "ACCESS_TOKEN", "response-private-secret"] {
            assert!(!cached.contains(secret));
        }

        let request_path = root.join("collections/demo.pfox/requests/health.json");
        let request = fs::read_to_string(&request_path).unwrap();
        fs::write(
            &request_path,
            request.replace("Health check", "Readiness probe"),
        )
        .unwrap();
        let updated = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "Readiness probe".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            updated
                .results
                .iter()
                .any(|result| result.name == "Readiness probe")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn body_and_script_opt_in_does_not_write_search_cache() {
        let root = fixture();
        let response = search_workspace(
            &root,
            &WorkspaceSearchCriteria {
                text: "private-token".into(),
                include_body_and_scripts: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!response.results.is_empty());
        assert!(!root.join("runtime/search-index-v2.json").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

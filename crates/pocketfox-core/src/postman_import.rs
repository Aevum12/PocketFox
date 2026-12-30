use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const POSTMAN_SCRIPT_COMPATIBILITY_PROFILE_VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct PostmanCollectionPreview {
    pub name: String,
    pub description: String,
    pub request_count: usize,
    pub folder_count: usize,
    pub imported_collection_variable_count: usize,
    pub script_compatibility_profile_version: u32,
    pub unsupported: Vec<PostmanImportIssue>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct PostmanImportIssue {
    pub path: String,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PostmanCollectionImportResult {
    pub collection: crate::CollectionSummary,
    pub imported_requests: usize,
    pub imported_folders: usize,
    pub imported_collection_variables: usize,
    pub issues: Vec<PostmanImportIssue>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct PostmanEnvironmentPreview {
    pub name: String,
    pub imported_variable_count: usize,
    pub unsupported: Vec<PostmanImportIssue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PostmanEnvironmentImportResult {
    pub environment: crate::EnvironmentSummary,
    pub imported_variable_count: usize,
    pub issues: Vec<PostmanImportIssue>,
}

/// Validates a Postman Collection Format v2.1 JSON document without writing files.
pub fn preview_postman_collection(source: &str) -> Result<PostmanCollectionPreview, String> {
    let document: Value = serde_json::from_str(source)
        .map_err(|error| format!("invalid Postman collection JSON: {error}"))?;
    let collection = document
        .get("collection")
        .filter(|value| value.is_object())
        .unwrap_or(&document);
    let schema = collection
        .get("info")
        .and_then(|info| info.get("schema"))
        .and_then(Value::as_str)
        .ok_or("Postman collection is missing info.schema")?;
    if !schema.contains("/collection/v2.1.0/collection.json") {
        return Err(format!(
            "unsupported Postman collection schema `{schema}`; expected Collection Format v2.1.0"
        ));
    }
    let info = collection
        .get("info")
        .and_then(Value::as_object)
        .ok_or("Postman collection info must be an object")?;
    let name = info
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or("Postman collection info.name must be a non-empty string")?
        .to_owned();
    let description = description_text(info.get("description"));
    let has_description = !description.is_empty();
    let items = collection
        .get("item")
        .and_then(Value::as_array)
        .ok_or("Postman collection item must be an array")?;
    validate_import_items(items, "item")?;

    let mut preview = PostmanCollectionPreview {
        name,
        description,
        request_count: 0,
        folder_count: 0,
        imported_collection_variable_count: 0,
        script_compatibility_profile_version: POSTMAN_SCRIPT_COMPATIBILITY_PROFILE_VERSION,
        unsupported: Vec::new(),
    };
    if has_description {
        preview.unsupported.push(PostmanImportIssue {
            path: "info.description".into(),
            message: "collection description is not stored by the current collection model".into(),
        });
    }
    inspect_auth(collection.get("auth"), "auth", &mut preview);
    inspect_events(collection.get("event"), "event", &mut preview);
    inspect_items(items, "item", &mut preview)?;
    let (variables, variable_issues) = parse_collection_variables(collection.get("variable"));
    preview.imported_collection_variable_count = variables.len();
    preview.unsupported.extend(variable_issues);
    preview.unsupported.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.message.cmp(&right.message))
    });
    preview.unsupported.dedup();
    Ok(preview)
}

/// Validates a Postman environment export without writing files.
pub fn preview_postman_environment(source: &str) -> Result<PostmanEnvironmentPreview, String> {
    let document: Value = serde_json::from_str(source)
        .map_err(|error| format!("invalid Postman environment JSON: {error}"))?;
    let scope = document
        .get("_postman_variable_scope")
        .and_then(Value::as_str)
        .ok_or("Postman environment is missing _postman_variable_scope")?;
    if scope != "environment" {
        return Err(format!(
            "unsupported Postman variable scope `{scope}`; expected `environment`"
        ));
    }
    let name = document
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or("Postman environment name must be a non-empty string")?
        .to_owned();
    document
        .get("values")
        .and_then(Value::as_array)
        .ok_or("Postman environment values must be an array")?;
    let (variables, mut unsupported) = parse_collection_variables(document.get("values"));
    for issue in &mut unsupported {
        if let Some(index) = issue.path.strip_prefix("variable[") {
            issue.path = format!("values[{index}");
        }
    }
    unsupported.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.message.cmp(&right.message))
    });
    Ok(PostmanEnvironmentPreview {
        name,
        imported_variable_count: variables.len(),
        unsupported,
    })
}

/// Imports a Postman environment export as an environment owned by the target collection.
pub fn import_postman_environment(
    collection_path: impl AsRef<std::path::Path>,
    source: &str,
) -> Result<PostmanEnvironmentImportResult, String> {
    let preview = preview_postman_environment(source)?;
    let document: Value = serde_json::from_str(source)
        .map_err(|error| format!("invalid Postman environment JSON: {error}"))?;
    let (variables, _) = parse_collection_variables(document.get("values"));
    let collection_path = collection_path.as_ref();
    let mut environment = crate::create_collection_environment(collection_path, &preview.name)?;
    environment.profile.variables = variables;
    crate::save_collection_environment(
        collection_path,
        &environment.profile,
        &environment.snapshot,
    )?;
    Ok(PostmanEnvironmentImportResult {
        environment: crate::EnvironmentSummary {
            id: environment.profile.id,
            name: environment.profile.name,
        },
        imported_variable_count: preview.imported_variable_count,
        issues: preview.unsupported,
    })
}

/// Imports the HTTP-compatible portion of a v2.1 collection into a new workspace collection.
/// Unsupported fields are returned as issues and sensitive values are never copied.
pub fn import_postman_collection(
    workspace_path: impl AsRef<std::path::Path>,
    source: &str,
    confirm_secret_findings: bool,
) -> Result<PostmanCollectionImportResult, String> {
    let document: Value = serde_json::from_str(source)
        .map_err(|error| format!("invalid Postman collection JSON: {error}"))?;
    let collection = document
        .get("collection")
        .filter(|value| value.is_object())
        .unwrap_or(&document);
    let mut preview = preview_postman_collection(source)?;
    let secret_findings = preview
        .unsupported
        .iter()
        .filter(|issue| {
            issue.path.starts_with("item[") && issue.message.starts_with("possible secret pattern ")
        })
        .collect::<Vec<_>>();
    if !secret_findings.is_empty() && !confirm_secret_findings {
        let locations = secret_findings
            .iter()
            .map(|issue| issue.path.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "Postman import blocked by possible secret findings at {locations}; review the preview and explicitly confirm before importing"
        ));
    }
    let workspace_path = workspace_path.as_ref().to_path_buf();
    let collection_result = crate::create_collection(&workspace_path, &preview.name)?;
    persist_script_compatibility_profile_version(
        &collection_result.path,
        preview.script_compatibility_profile_version,
    )?;
    let collection_id = collection_result.id.clone();
    let imported_collection_variables =
        import_collection_variables(&collection_result.path, collection.get("variable"))?;
    let import_seed = collection
        .get("info")
        .and_then(|info| info.get("_postman_id").or_else(|| info.get("id")))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .unwrap_or(&preview.name)
        .to_owned();
    let items = collection
        .get("item")
        .and_then(Value::as_array)
        .ok_or("Postman collection item must be an array")?;
    let mut import_context = ImportContext {
        collection_path: &collection_result.path,
        import_seed: &import_seed,
        imported_requests: 0,
        imported_folders: 0,
        issues: Vec::new(),
    };

    if let Some(description) = collection
        .get("info")
        .and_then(|info| info.get("description"))
    {
        let description = description_text(Some(description));
        if !description.is_empty() {
            preview.unsupported.push(PostmanImportIssue {
                path: "info.description".into(),
                message: "collection description is not stored by the current collection model"
                    .into(),
            });
        }
    }
    if collection.get("auth").is_some() {
        preview.unsupported.push(PostmanImportIssue {
            path: "auth".into(),
            message: "collection authorization inheritance is not supported; configure auth on requests after import".into(),
        });
    }
    if let Some(events) = collection.get("event") {
        let scripts = parse_event_scripts(events, "event", &mut import_context.issues);
        crate::save_collection_scripts(&collection_result.path, None, &scripts)?;
    }
    import_items(items, None, "item", &mut import_context)?;
    preview.unsupported.extend(import_context.issues);
    let collection = crate::open_workspace(&workspace_path)?
        .collections
        .into_iter()
        .find(|collection| collection.id == collection_id)
        .ok_or("imported collection disappeared from the workspace")?;
    preview.unsupported.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.message.cmp(&right.message))
    });
    preview.unsupported.dedup();
    Ok(PostmanCollectionImportResult {
        collection,
        imported_requests: import_context.imported_requests,
        imported_folders: import_context.imported_folders,
        imported_collection_variables,
        issues: preview.unsupported,
    })
}

fn persist_script_compatibility_profile_version(
    collection_path: &std::path::Path,
    version: u32,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path)?;
    let manifest_path = collection_path.join("collection.json");
    let mut manifest = crate::workspace::read_json(&manifest_path)?;
    manifest["postman_import"] = serde_json::json!({
        "script_compatibility_profile_version": version,
    });
    crate::workspace::atomic_write_json(&manifest_path, &manifest)
}

fn parse_collection_variables(
    variables: Option<&Value>,
) -> (Vec<crate::NameValue>, Vec<PostmanImportIssue>) {
    let Some(variables) = variables else {
        return (Vec::new(), Vec::new());
    };
    let Some(variables) = variables.as_array() else {
        return (
            Vec::new(),
            vec![PostmanImportIssue {
                path: "variable".into(),
                message: "collection variables must be an array".into(),
            }],
        );
    };
    let mut imported = Vec::new();
    let mut issues = Vec::new();
    let mut names = BTreeSet::new();
    for (index, variable) in variables.iter().enumerate() {
        let path = format!("variable[{index}]");
        let name = variable
            .get("key")
            .or_else(|| variable.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if variable.get("type").and_then(Value::as_str) == Some("secret") || is_sensitive_name(name)
        {
            issues.push(PostmanImportIssue {
                path,
                message: format!("sensitive collection variable `{name}` was excluded"),
            });
        } else {
            let Some(field) = parse_name_value(variable) else {
                issues.push(PostmanImportIssue {
                    path,
                    message: "collection variable without a valid name was skipped".into(),
                });
                continue;
            };
            let leak_findings =
                crate::scan_secret_leaks(&serde_json::json!({"value": field.value.as_str()}), &[]);
            if let Some(finding) = leak_findings.first() {
                issues.push(PostmanImportIssue {
                    path,
                    message: format!(
                        "possible secret pattern {} at bytes {}–{}; variable value was excluded",
                        finding.rule_id, finding.start, finding.end
                    ),
                });
                continue;
            }
            if field.name.trim().is_empty() || field.name != field.name.trim() {
                issues.push(PostmanImportIssue {
                    path,
                    message: "collection variable name is empty or has surrounding whitespace and was skipped".into(),
                });
                continue;
            }
            if !names.insert(field.name.clone()) {
                issues.push(PostmanImportIssue {
                    path,
                    message: format!("duplicate collection variable `{}` was skipped", field.name),
                });
                continue;
            }
            imported.push(field);
        }
    }
    (imported, issues)
}

fn import_collection_variables(
    collection_path: &std::path::Path,
    variables: Option<&Value>,
) -> Result<usize, String> {
    let (variables, _) = parse_collection_variables(variables);
    if variables.is_empty() {
        return Ok(0);
    }
    let saved = crate::load_collection_variable_values(collection_path)?;
    crate::save_collection_variable_values(collection_path, &variables, &saved.snapshot)?;
    Ok(variables.len())
}

struct ImportContext<'a> {
    collection_path: &'a std::path::Path,
    import_seed: &'a str,
    imported_requests: usize,
    imported_folders: usize,
    issues: Vec<PostmanImportIssue>,
}

fn import_items(
    items: &[Value],
    parent_id: Option<&str>,
    source_path: &str,
    context: &mut ImportContext<'_>,
) -> Result<(), String> {
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{source_path}[{index}]");
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or("Imported item");
        if let Some(children) = item.get("item").and_then(Value::as_array) {
            let folder_id = stable_import_id(context.import_seed, &item_path);
            crate::create_collection_folder_with_id(
                context.collection_path,
                parent_id,
                name,
                &folder_id,
            )?;
            context.imported_folders += 1;
            if item.get("auth").is_some() {
                context.issues.push(PostmanImportIssue {
                    path: format!("{item_path}.auth"),
                    message: "folder authorization inheritance is not imported".into(),
                });
            }
            if let Some(events) = item.get("event") {
                let scripts =
                    parse_event_scripts(events, &format!("{item_path}.event"), &mut context.issues);
                crate::save_collection_scripts(
                    context.collection_path,
                    Some(&folder_id),
                    &scripts,
                )?;
            }
            import_items(
                children,
                Some(&folder_id),
                &format!("{item_path}.item"),
                context,
            )?;
        } else if let Some(request) = item.get("request") {
            if let Some(mut saved) =
                convert_request(item, request, &item_path, &mut context.issues)?
            {
                saved.id = stable_import_id(context.import_seed, &item_path);
                crate::save_collection_request(context.collection_path, &saved, None)?;
                if let Some(parent_id) = parent_id {
                    crate::move_collection_request_to_folder(
                        context.collection_path,
                        &saved.id,
                        Some(parent_id),
                    )?;
                }
                context.imported_requests += 1;
            }
        } else {
            context.issues.push(PostmanImportIssue {
                path: item_path,
                message: "item has neither a request nor nested items and was skipped".into(),
            });
        }
    }
    Ok(())
}

fn validate_import_items(items: &[Value], source_path: &str) -> Result<(), String> {
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{source_path}[{index}]");
        let object = item
            .as_object()
            .ok_or_else(|| format!("{item_path} must be an object"))?;
        if let Some(children) = object.get("item") {
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Imported item")
                .trim();
            if name.is_empty() {
                return Err(format!("{item_path}.name must not be empty"));
            }
            let children = children
                .as_array()
                .ok_or_else(|| format!("{item_path}.item must be an array"))?;
            validate_import_items(children, &format!("{item_path}.item"))?;
        } else if let Some(request) = object.get("request") {
            let mut ignored_issues = Vec::new();
            let saved = convert_request(item, request, &item_path, &mut ignored_issues)?;
            if let Some(saved) = saved {
                if saved.method.is_empty()
                    || saved.method.bytes().any(|byte| {
                        !byte.is_ascii_alphanumeric() && !b"!#$%&'*+-.^_`|~".contains(&byte)
                    })
                {
                    return Err(format!("{item_path}.request.method is not an HTTP token"));
                }
                if !saved.url.starts_with("http://") && !saved.url.starts_with("https://") {
                    return Err(format!("{item_path}.request.url must use HTTP or HTTPS"));
                }
            }
        }
    }
    Ok(())
}

fn stable_import_id(seed: &str, source_path: &str) -> String {
    let digest = Sha256::digest(format!("{seed}\0{source_path}").as_bytes());
    format!(
        "postman-{}",
        digest[..12]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    )
}

fn convert_request(
    item: &Value,
    request: &Value,
    item_path: &str,
    issues: &mut Vec<PostmanImportIssue>,
) -> Result<Option<crate::SavedRequest>, String> {
    let request_path = format!("{item_path}.request");
    let Some(request_object) = request.as_object() else {
        issues.push(PostmanImportIssue {
            path: request_path,
            message: "URL-only request form is not imported yet".into(),
        });
        return Ok(None);
    };
    let url_value = request_object
        .get("url")
        .ok_or_else(|| format!("{request_path}.url is missing"))?;
    let raw_url = if let Some(url) = url_value.as_str() {
        url.to_owned()
    } else {
        url_value
            .get("raw")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("{request_path}.url.raw is missing"))?
    };
    let method = request_object
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    let (url, parsed_query) = split_url_query(&raw_url)?;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        issues.push(PostmanImportIssue {
            path: format!("{request_path}.url"),
            message: "non-HTTP request was skipped; this import currently supports HTTP and HTTPS"
                .into(),
        });
        return Ok(None);
    }
    let query = request_object
        .get("url")
        .and_then(|url| url.get("query"))
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(parse_name_value).collect())
        .unwrap_or(parsed_query)
        .into_iter()
        .filter(|field| {
            if is_sensitive_name(&field.name) {
                issues.push(PostmanImportIssue {
                    path: format!("{request_path}.url.query"),
                    message: format!("sensitive query parameter `{}` was excluded", field.name),
                });
                false
            } else {
                true
            }
        })
        .collect();
    let headers = request_object
        .get("header")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(parse_name_value)
                .filter(|field| {
                    if is_sensitive_name(&field.name) {
                        issues.push(PostmanImportIssue {
                            path: format!("{request_path}.header"),
                            message: format!("sensitive header `{}` was excluded", field.name),
                        });
                        false
                    } else {
                        true
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let body = convert_body(request_object.get("body"), &request_path, issues);
    let mut pre_request_script = String::new();
    let mut post_response_script = String::new();
    collect_scripts(
        item.get("event"),
        &mut pre_request_script,
        &mut post_response_script,
        &format!("{item_path}.event"),
        issues,
    );
    Ok(Some(crate::SavedRequest {
        id: String::new(),
        name: item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Imported request")
            .to_owned(),
        description: description_text(
            item.get("request")
                .and_then(|request| request.get("description")),
        ),
        tags: Vec::new(),
        method,
        url,
        path_params: Vec::new(),
        query_params: query,
        headers,
        authorization: crate::AuthorizationDraft::None,
        body,
        pre_request_script,
        post_response_script,
        timeout_ms: None,
        follow_redirects: None,
        max_redirects: None,
        verify_tls_certificates: None,
        strip_sensitive_headers_on_cross_origin: None,
        additional_sensitive_headers: Vec::new(),
        record_history: true,
        snapshot: String::new(),
    }))
}

fn split_url_query(raw: &str) -> Result<(String, Vec<crate::NameValue>), String> {
    let mut escaped = raw.to_owned();
    let mut replacements = Vec::new();
    let mut cursor = 0;
    while let Some(start) = escaped[cursor..].find("{{") {
        let start = cursor + start;
        let Some(end_offset) = escaped[start + 2..].find("}}") else {
            break;
        };
        let end = start + 2 + end_offset + 2;
        let original = escaped[start..end].to_owned();
        let placeholder = format!("pocketfoxvar{}x", replacements.len());
        escaped.replace_range(start..end, &placeholder);
        cursor = start + placeholder.len();
        replacements.push((placeholder, original));
    }
    let (mut url, mut query) = crate::parse_url_query(&escaped)?;
    for (placeholder, original) in replacements {
        url = url.replace(&placeholder, &original);
        for field in &mut query {
            field.name = field.name.replace(&placeholder, &original);
            field.value = field.value.replace(&placeholder, &original);
        }
    }
    Ok((url, query))
}

fn parse_name_value(value: &Value) -> Option<crate::NameValue> {
    let name = value.get("key").or_else(|| value.get("name"))?.as_str()?;
    let raw_value = match value.get("value") {
        Some(Value::String(value)) => value.clone(),
        Some(Value::Null) | None => String::new(),
        Some(value) => value.to_string(),
    };
    let mut field = crate::NameValue::new(name, raw_value);
    field.enabled = value.get("disabled").and_then(Value::as_bool) != Some(true)
        && value.get("enabled").and_then(Value::as_bool) != Some(false);
    field.description = description_text(value.get("description"));
    Some(field)
}

fn convert_body(
    body: Option<&Value>,
    request_path: &str,
    issues: &mut Vec<PostmanImportIssue>,
) -> crate::SavedRequestBody {
    let Some(body) = body else {
        return crate::SavedRequestBody::Empty;
    };
    match body.get("mode").and_then(Value::as_str).unwrap_or_default() {
        "raw" => {
            let content_type = body
                .get("options")
                .and_then(|options| options.get("raw"))
                .and_then(|raw| raw.get("language"))
                .and_then(Value::as_str)
                .map(|language| match language {
                    "json" => "application/json",
                    "xml" => "application/xml",
                    "javascript" => "application/javascript",
                    "html" => "text/html",
                    _ => "text/plain",
                })
                .unwrap_or("text/plain");
            crate::SavedRequestBody::Raw {
                text: body
                    .get("raw")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                content_type: content_type.into(),
            }
        }
        "graphql" => {
            let graphql = body.get("graphql").unwrap_or(&Value::Null);
            let query = graphql
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let variables = graphql.get("variables").and_then(|value| {
                let parsed = match value {
                    Value::String(source) => serde_json::from_str::<Value>(source).ok(),
                    value => Some(value.clone()),
                };
                match parsed.filter(Value::is_object) {
                    Some(variables) => Some(variables),
                    None => {
                        issues.push(PostmanImportIssue {
                            path: format!("{request_path}.body.graphql.variables"),
                            message: "GraphQL variables were skipped because they are not a valid JSON object".into(),
                        });
                        None
                    }
                }
            });
            crate::SavedRequestBody::Graphql {
                document: query.to_owned(),
                variables: variables
                    .and_then(|value| serde_json::to_string(&value).ok())
                    .unwrap_or_default(),
                operation_name: None,
            }
        }
        "urlencoded" => crate::SavedRequestBody::FormUrlEncoded(
            body.get("urlencoded")
                .and_then(Value::as_array)
                .map(|values| values.iter().filter_map(parse_name_value).collect())
                .unwrap_or_default(),
        ),
        "formdata" => {
            let mut fields = Vec::new();
            for (index, field) in body
                .get("formdata")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                if field.get("type").and_then(Value::as_str) == Some("file") {
                    issues.push(PostmanImportIssue {
                        path: format!("{request_path}.body.formdata[{index}]"),
                        message: "file field was skipped; choose the local file again or explicitly copy it into the collection".into(),
                    });
                    continue;
                }
                if let Some(parsed) = parse_name_value(field) {
                    let value = crate::MultipartFieldValue::Text(parsed.value);
                    fields.push(crate::MultipartField {
                        name: parsed.name,
                        enabled: parsed.enabled,
                        value,
                        headers: Vec::new(),
                    });
                }
            }
            crate::SavedRequestBody::Multipart(fields)
        }
        mode => {
            issues.push(PostmanImportIssue {
                path: format!("{request_path}.body.mode"),
                message: format!("body mode `{mode}` was skipped during import"),
            });
            crate::SavedRequestBody::Empty
        }
    }
}

fn collect_scripts(
    events: Option<&Value>,
    pre_request: &mut String,
    post_response: &mut String,
    path: &str,
    issues: &mut Vec<PostmanImportIssue>,
) {
    let scripts = events
        .map(|events| parse_event_scripts(events, path, issues))
        .unwrap_or_default();
    *pre_request = scripts.pre_request;
    *post_response = scripts.post_response;
}

fn parse_event_scripts(
    events: &Value,
    path: &str,
    issues: &mut Vec<PostmanImportIssue>,
) -> crate::CollectionScripts {
    let mut scripts = crate::CollectionScripts::default();
    let Some(events) = events.as_array() else {
        return scripts;
    };
    for (index, event) in events.iter().enumerate() {
        let listen = event
            .get("listen")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let script = event.get("script");
        let Some(script) = script else { continue };
        let language = script.get("type").and_then(Value::as_str);
        if !matches!(listen, "prerequest" | "test")
            || language.is_some_and(|language| language != "text/javascript")
        {
            continue;
        }
        let source = match script.get("exec") {
            Some(Value::Array(lines)) => lines
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
            Some(Value::String(source)) => source.clone(),
            _ => {
                issues.push(PostmanImportIssue {
                    path: format!("{path}[{index}].script.exec"),
                    message: "script source is missing or malformed and was skipped".into(),
                });
                continue;
            }
        };
        let destination = if listen == "prerequest" {
            &mut scripts.pre_request
        } else if listen == "test" {
            &mut scripts.post_response
        } else {
            continue;
        };
        if !destination.is_empty() {
            destination.push('\n');
        }
        destination.push_str(&source);
    }
    scripts
}

fn inspect_items(
    items: &[Value],
    path: &str,
    preview: &mut PostmanCollectionPreview,
) -> Result<(), String> {
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{path}[{index}]");
        let object = item
            .as_object()
            .ok_or_else(|| format!("{item_path} must be an object"))?;
        if let Some(nested) = object.get("item") {
            let nested = nested
                .as_array()
                .ok_or_else(|| format!("{item_path}.item must be an array"))?;
            preview.folder_count += 1;
            inspect_items(nested, &format!("{item_path}.item"), preview)?;
            inspect_auth(object.get("auth"), &format!("{item_path}.auth"), preview);
            inspect_events(object.get("event"), &format!("{item_path}.event"), preview);
            continue;
        }

        let Some(request) = object.get("request") else {
            preview.unsupported.push(PostmanImportIssue {
                path: item_path,
                message: "item has neither a request nor nested items".into(),
            });
            continue;
        };
        preview.request_count += 1;
        let request_path = format!("{item_path}.request");
        if request.is_string() {
            preview.unsupported.push(PostmanImportIssue {
                path: request_path,
                message: "URL-only request form is not supported by the v2.1 importer yet".into(),
            });
            continue;
        }
        if !request.is_object() {
            return Err(format!("{request_path} must be an object or URL string"));
        }
        if let Some(protocol) = request.get("url").and_then(|url| url.get("protocol")) {
            let protocol = protocol.as_str().unwrap_or_default();
            if !protocol.is_empty() && !matches!(protocol, "http" | "https") {
                preview.unsupported.push(PostmanImportIssue {
                    path: format!("{request_path}.url.protocol"),
                    message: format!("protocol `{protocol}` is outside the HTTP importer scope"),
                });
            }
        }
        let raw_url = request
            .get("url")
            .and_then(|url| {
                url.as_str()
                    .or_else(|| url.get("raw").and_then(Value::as_str))
            })
            .unwrap_or_default();
        if !raw_url.is_empty()
            && !raw_url.contains("{{")
            && !raw_url.starts_with("http://")
            && !raw_url.starts_with("https://")
        {
            preview.unsupported.push(PostmanImportIssue {
                path: format!("{request_path}.url"),
                message: "non-HTTP request is outside the HTTP importer scope".into(),
            });
        }
        inspect_auth(
            request.get("auth"),
            &format!("{request_path}.auth"),
            preview,
        );
        inspect_events(object.get("event"), &format!("{item_path}.event"), preview);
        inspect_body(
            request.get("body"),
            &format!("{request_path}.body"),
            preview,
        );
        inspect_sensitive_fields(request, &request_path, preview);
        let mut conversion_issues = Vec::new();
        if let Some(saved) = convert_request(item, request, &item_path, &mut conversion_issues)? {
            for finding in crate::scan_saved_request_secret_leaks(&saved, &[]) {
                preview.unsupported.push(PostmanImportIssue {
                    path: format!(
                        "{request_path} [saved JSON pointer {}]",
                        finding.path.trim_start_matches('$')
                    ),
                    message: format!(
                        "possible secret pattern {} at bytes {}–{}; inspect before importing",
                        finding.rule_id, finding.start, finding.end
                    ),
                });
            }
        }
    }
    Ok(())
}

fn inspect_auth(auth: Option<&Value>, path: &str, preview: &mut PostmanCollectionPreview) {
    let Some(auth) = auth else { return };
    let Some(kind) = auth.get("type").and_then(Value::as_str) else {
        preview.unsupported.push(PostmanImportIssue {
            path: path.into(),
            message: "authorization type is missing or invalid".into(),
        });
        return;
    };
    if !matches!(kind, "noauth" | "basic" | "bearer" | "apikey") {
        preview.unsupported.push(PostmanImportIssue {
            path: format!("{path}.type"),
            message: format!("authorization scheme `{kind}` requires manual review"),
        });
    } else if kind != "noauth" {
        preview.unsupported.push(PostmanImportIssue {
            path: path.into(),
            message: "authorization values are not copied; configure credentials with local secret references after import".into(),
        });
    }
}

fn inspect_events(events: Option<&Value>, path: &str, preview: &mut PostmanCollectionPreview) {
    let Some(events) = events else { return };
    let Some(events) = events.as_array() else {
        preview.unsupported.push(PostmanImportIssue {
            path: path.into(),
            message: "script events must be an array".into(),
        });
        return;
    };
    for (index, event) in events.iter().enumerate() {
        let event_path = format!("{path}[{index}]");
        let listen = event
            .get("listen")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !matches!(listen, "prerequest" | "test") {
            preview.unsupported.push(PostmanImportIssue {
                path: format!("{event_path}.listen"),
                message: format!("script event `{listen}` is not imported"),
            });
        }
        if let Some(language) = event
            .get("script")
            .and_then(|script| script.get("type"))
            .and_then(Value::as_str)
            && language != "text/javascript"
        {
            preview.unsupported.push(PostmanImportIssue {
                path: format!("{event_path}.script.type"),
                message: format!("script language `{language}` is not supported"),
            });
        }
        if matches!(listen, "prerequest" | "test")
            && event
                .get("script")
                .and_then(|script| script.get("type"))
                .and_then(Value::as_str)
                .is_none_or(|language| language == "text/javascript")
            && let Some(source) = event
                .get("script")
                .and_then(|script| script.get("exec"))
                .and_then(script_source_text)
        {
            for diagnostic in inspect_postman_api_compatibility(&source) {
                let path = format!("{event_path}.script.exec[line {}]", diagnostic.line);
                let message = match diagnostic.kind {
                    PostmanApiDiagnosticKind::UnsupportedCall => format!(
                        "Postman API call `{}` is not implemented by compatibility profile v{POSTMAN_SCRIPT_COMPATIBILITY_PROFILE_VERSION}",
                        diagnostic.display
                    ),
                    PostmanApiDiagnosticKind::ComputedAccess => format!(
                        "Postman API access `{}` uses a computed property and requires manual compatibility review in profile v{POSTMAN_SCRIPT_COMPATIBILITY_PROFILE_VERSION}",
                        diagnostic.display
                    ),
                };
                preview
                    .unsupported
                    .push(PostmanImportIssue { path, message });
            }
        }
    }
}

fn script_source_text(value: &Value) -> Option<String> {
    match value {
        Value::Array(lines) => Some(
            lines
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Value::String(source) => Some(source.clone()),
        _ => None,
    }
}

struct StaticPostmanApiChain {
    display: String,
    root: String,
    parent: Option<String>,
    method: Option<String>,
    is_call: bool,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum PostmanApiDiagnosticKind {
    ComputedAccess,
    UnsupportedCall,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct PostmanApiDiagnostic {
    line: usize,
    display: String,
    kind: PostmanApiDiagnosticKind,
}

fn inspect_postman_api_compatibility(source: &str) -> Vec<PostmanApiDiagnostic> {
    let bytes = source.as_bytes();
    let mut results = Vec::new();
    let mut line = 1usize;
    let mut index = 0usize;
    let mut quote = None;
    let mut line_comment = false;
    let mut block_comment = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            line += 1;
            line_comment = false;
            index += 1;
            continue;
        }
        if line_comment {
            index += 1;
            continue;
        }
        if block_comment {
            if byte == b'*' && bytes.get(index + 1) == Some(&b'/') {
                block_comment = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if let Some(active_quote) = quote {
            if byte == b'\\' {
                index = (index + 2).min(bytes.len());
            } else {
                if byte == active_quote {
                    quote = None;
                }
                index += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            line_comment = true;
            index += 2;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            block_comment = true;
            index += 2;
            continue;
        }
        if matches!(byte, b'\'' | b'"' | b'`') {
            quote = Some(byte);
            index += 1;
            continue;
        }
        let previous_code_byte = bytes[..index]
            .iter()
            .rev()
            .find(|previous| !previous.is_ascii_whitespace())
            .copied();
        if bytes.get(index..index + 2) == Some(&b"pm"[..])
            && (index == 0 || !is_js_identifier_byte(bytes[index - 1]))
            && !matches!(previous_code_byte, Some(b'.' | b'?'))
            && bytes
                .get(index + 2)
                .is_none_or(|next| !is_js_identifier_byte(*next))
            && let Some(diagnostic) = inspect_postman_api_access(bytes, index + 2, line)
        {
            results.push(diagnostic);
        }
        index += 1;
    }
    results.sort();
    results.dedup();
    results
}

fn inspect_postman_api_access(
    bytes: &[u8],
    mut cursor: usize,
    line: usize,
) -> Option<PostmanApiDiagnostic> {
    while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b'[') || bytes.get(cursor..cursor + 3) == Some(&b"?.["[..]) {
        return Some(PostmanApiDiagnostic {
            line,
            display: "pm[...]".into(),
            kind: PostmanApiDiagnosticKind::ComputedAccess,
        });
    }
    let chain = parse_static_postman_api_chain(bytes, cursor)?;
    let supported_root = supported_postman_api_root(&chain.root);
    let supported_call = match (chain.parent.as_deref(), chain.method.as_deref()) {
        (None, Some(method)) => supported_postman_api_method(&chain.root, method),
        (Some(parent), Some(method)) => {
            supported_postman_nested_method(&chain.root, parent, method)
        }
        _ => true,
    };
    (!supported_root || (chain.is_call && !supported_call)).then_some(PostmanApiDiagnostic {
        line,
        display: chain.display,
        kind: PostmanApiDiagnosticKind::UnsupportedCall,
    })
}

fn parse_static_postman_api_chain(
    bytes: &[u8],
    mut cursor: usize,
) -> Option<StaticPostmanApiChain> {
    let mut segments = Vec::new();
    loop {
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'.') {
            cursor += 1;
        } else if bytes.get(cursor..cursor + 2) == Some(&b"?."[..]) {
            cursor += 2;
        } else {
            break;
        }
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'$')
        {
            cursor += 1;
        }
        if cursor == start {
            return None;
        }
        segments.push(String::from_utf8_lossy(&bytes[start..cursor]).into_owned());
    }
    let root = segments.first()?.clone();
    let is_call = bytes.get(cursor) == Some(&b'(');
    let api_call = format!(
        "pm.{}{}",
        segments.join("."),
        if is_call { "()" } else { "" }
    );
    let parent = (segments.len() == 3).then(|| segments[1].clone());
    let method = (segments.len() >= 2)
        .then(|| segments.last().cloned())
        .flatten();
    Some(StaticPostmanApiChain {
        display: api_call,
        root,
        parent,
        method,
        is_call,
    })
}

fn supported_postman_api_root(root: &str) -> bool {
    matches!(
        root,
        "cookies"
            | "variables"
            | "environment"
            | "collectionVariables"
            | "globals"
            | "iterationData"
            | "test"
            | "sendRequest"
            | "expect"
            | "request"
            | "response"
    )
}

fn supported_postman_api_method(root: &str, method: &str) -> bool {
    match root {
        "cookies" => matches!(method, "has" | "get" | "toObject" | "jar"),
        "variables" => matches!(method, "get" | "has" | "set" | "replaceIn" | "toObject"),
        "environment" | "collectionVariables" | "globals" => matches!(
            method,
            "get" | "has" | "set" | "unset" | "clear" | "replaceIn" | "toObject"
        ),
        "iterationData" => matches!(
            method,
            "get" | "has" | "unset" | "replaceIn" | "toJSON" | "toObject"
        ),
        "request" => false,
        _ => true,
    }
}

fn supported_postman_nested_method(root: &str, parent: &str, method: &str) -> bool {
    match (root, parent) {
        ("request", "headers") => {
            matches!(
                method,
                "all" | "get" | "has" | "toJSON" | "add" | "remove" | "upsert"
            )
        }
        ("response", "headers") => matches!(method, "all" | "get" | "has" | "toJSON"),
        _ => false,
    }
}

fn is_js_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn inspect_body(body: Option<&Value>, path: &str, preview: &mut PostmanCollectionPreview) {
    let Some(body) = body else { return };
    let Some(mode) = body.get("mode").and_then(Value::as_str) else {
        preview.unsupported.push(PostmanImportIssue {
            path: format!("{path}.mode"),
            message: "request body mode is missing or invalid".into(),
        });
        return;
    };
    if !matches!(mode, "raw" | "urlencoded" | "formdata" | "file" | "graphql") {
        preview.unsupported.push(PostmanImportIssue {
            path: format!("{path}.mode"),
            message: format!("request body mode `{mode}` is not imported"),
        });
    }
    if mode == "file" {
        preview.unsupported.push(PostmanImportIssue {
            path: format!("{path}.file"),
            message: "file body is not imported; choose the local file again or explicitly copy it into the collection".into(),
        });
    }
    if mode == "formdata" {
        for (index, field) in body
            .get("formdata")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if field.get("type").and_then(Value::as_str) == Some("file") {
                preview.unsupported.push(PostmanImportIssue {
                    path: format!("{path}.formdata[{index}]"),
                    message: "file field will be skipped; choose the local file again or explicitly copy it into the collection".into(),
                });
            }
        }
    }
    if matches!(mode, "raw" | "urlencoded" | "formdata" | "graphql") {
        preview.unsupported.push(PostmanImportIssue {
            path: path.into(),
            message: "request body is imported unchanged; review it for credentials or other private data before accepting the import".into(),
        });
    }
}

fn inspect_sensitive_fields(request: &Value, path: &str, preview: &mut PostmanCollectionPreview) {
    if let Some(headers) = request.get("header").and_then(Value::as_array) {
        for (index, header) in headers.iter().enumerate() {
            let name = header
                .get("key")
                .or_else(|| header.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if is_sensitive_name(name) {
                preview.unsupported.push(PostmanImportIssue {
                    path: format!("{path}.header[{index}]"),
                    message: format!("sensitive header `{name}` is excluded from import"),
                });
            }
        }
    }
    let url = request.get("url");
    let explicit_query = url
        .and_then(|url| url.get("query"))
        .and_then(Value::as_array);
    let parsed_query = url
        .and_then(|url| {
            url.as_str()
                .or_else(|| url.get("raw").and_then(Value::as_str))
        })
        .and_then(|raw| split_url_query(raw).ok())
        .map(|(_, query)| query);
    let query = explicit_query
        .map(|query| {
            query
                .iter()
                .filter_map(parse_name_value)
                .map(|field| field.name)
                .collect::<Vec<_>>()
        })
        .or_else(|| parsed_query.map(|query| query.into_iter().map(|field| field.name).collect()))
        .unwrap_or_default();
    for (index, name) in query.iter().enumerate() {
        if is_sensitive_name(name) {
            preview.unsupported.push(PostmanImportIssue {
                path: format!("{path}.url.query[{index}]"),
                message: format!("sensitive query parameter `{name}` is excluded from import"),
            });
        }
    }
}

fn is_sensitive_name(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase().replace(['_', '-'], "");
    [
        "authorization",
        "cookie",
        "token",
        "apikey",
        "secret",
        "password",
        "credential",
    ]
    .iter()
    .any(|marker| normalized.contains(marker))
}

fn description_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Object(object)) => object
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        import_postman_collection, import_postman_environment, preview_postman_collection,
        preview_postman_environment,
    };
    use crate::{
        SavedRequestBody, create_collection, list_collection_environments,
        load_collection_environment, load_collection_request, load_inherited_script_plan,
        open_or_create_workspace,
    };
    use std::{fs, time::SystemTime};

    #[test]
    fn previews_nested_collection_and_reports_unsupported_local_features() {
        let source = r#"{
            "info": {
                "name": "Example API",
                "description": {"content": "Local test collection"},
                "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
            },
            "item": [{
                "name": "Users",
                "item": [{
                    "name": "List users",
                    "request": {"method": "GET", "url": {"raw": "https://api.example.test/users"}, "auth": {"type": "oauth2"}},
                    "event": [{"listen": "prerequest", "script": {"exec": ["pm.variables.set('x', 'y');"]}}]
                }, {
                    "name": "Subscribe",
                    "request": {"method": "GET", "url": {"raw": "wss://api.example.test/events", "protocol": "websocket"}}
                }]
            }]
        }"#;

        let preview = preview_postman_collection(source).unwrap();
        assert_eq!(preview.name, "Example API");
        assert_eq!(preview.description, "Local test collection");
        assert_eq!(preview.folder_count, 1);
        assert_eq!(preview.request_count, 2);
        assert!(
            preview
                .unsupported
                .iter()
                .any(|issue| issue.message.contains("oauth2"))
        );
        assert!(
            preview
                .unsupported
                .iter()
                .any(|issue| issue.message.contains("websocket"))
        );
    }

    #[test]
    fn imports_graphql_body_as_a_structured_operation() {
        let body = serde_json::json!({
            "mode": "graphql",
            "graphql": {
                "query": "query User($id: ID!) { user(id: $id) { name } }",
                "variables": "{\"id\":\"42\"}"
            }
        });
        let mut issues = Vec::new();
        let converted = super::convert_body(Some(&body), "request", &mut issues);

        let SavedRequestBody::Graphql {
            document,
            variables,
            operation_name,
        } = converted
        else {
            panic!("GraphQL body should remain a structured operation");
        };
        assert_eq!(document, "query User($id: ID!) { user(id: $id) { name } }");
        assert_eq!(variables, r#"{"id":"42"}"#);
        assert_eq!(operation_name, None);
        assert!(issues.is_empty());
    }

    #[test]
    fn reports_invalid_graphql_variables_without_dropping_the_query() {
        for variables in [serde_json::json!("{invalid"), serde_json::json!([1, 2])] {
            let body = serde_json::json!({
                "mode": "graphql",
                "graphql": {"query": "query { users { id } }", "variables": variables}
            });
            let mut issues = Vec::new();
            let converted = super::convert_body(Some(&body), "request", &mut issues);
            let SavedRequestBody::Graphql {
                document,
                variables,
                ..
            } = converted
            else {
                panic!("GraphQL body should remain structured and importable");
            };
            assert_eq!(document, "query { users { id } }");
            assert!(variables.is_empty());
            assert_eq!(issues.len(), 1);
            assert!(issues[0].path.ends_with(".body.graphql.variables"));
        }
    }

    #[test]
    fn reports_unsupported_postman_api_roots_with_source_line_and_profile_version() {
        let source = r#"{
            "info": {
                "name": "Example API",
                "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
            },
            "item": [{
                "name": "Request",
                "request": {"method": "GET", "url": "https://api.example.test"},
                "event": [{"listen": "test", "script": {"exec": [
                    "// pm.execution.runRequest('id') and pm[commented] and pm?.execution",
                    "pm.execution.setNextRequest('another-request');",
                    "pm.variables.getAll();",
                    "pm.test('supported', () => pm.expect(1).to.equal(1));",
                    "const text = 'pm.mock.respond() and pm[hidden] and pm?.execution';",
                    "const nested = client.pm.notPostman();",
                    "pm.request.headers.add({ key: 'X-Test', value: 'yes' });",
                    "pm.response.headers.clear();",
                    "pm[apiRoot].setNextRequest('another-request');",
                    "pm?.execution?.setNextRequest('another-request');"
                ]}}]
            }]
        }"#;

        let preview = preview_postman_collection(source).unwrap();
        assert_eq!(preview.script_compatibility_profile_version, 1);
        let unsupported = preview
            .unsupported
            .iter()
            .find(|issue| {
                issue.message.contains("pm.execution")
                    && issue.path.ends_with(".script.exec[line 2]")
            })
            .unwrap();
        assert!(
            unsupported
                .message
                .contains("pm.execution.setNextRequest()")
        );
        let optional_call = preview
            .unsupported
            .iter()
            .find(|issue| issue.path.ends_with(".script.exec[line 10]"))
            .unwrap();
        assert!(
            optional_call
                .message
                .contains("pm.execution.setNextRequest()")
        );
        let unsupported_method = preview
            .unsupported
            .iter()
            .find(|issue| issue.message.contains("pm.variables.getAll()"))
            .unwrap();
        assert!(unsupported_method.path.ends_with(".script.exec[line 3]"));
        assert!(
            preview
                .unsupported
                .iter()
                .all(|issue| !issue.message.contains("pm.mock"))
        );
        assert!(
            preview
                .unsupported
                .iter()
                .all(|issue| !issue.message.contains("pm.test"))
        );
        assert!(
            preview
                .unsupported
                .iter()
                .all(|issue| !issue.message.contains("pm.notPostman"))
        );
        assert!(preview.unsupported.iter().any(|issue| {
            issue.message.contains("pm.response.headers.clear()")
                && issue.path.ends_with(".script.exec[line 8]")
        }));
        assert!(
            preview
                .unsupported
                .iter()
                .all(|issue| { !issue.message.contains("pm.request.headers.add()") })
        );
        let computed_access = preview
            .unsupported
            .iter()
            .find(|issue| issue.message.contains("pm[...]"))
            .unwrap();
        assert!(
            computed_access
                .message
                .contains("manual compatibility review")
        );
        assert!(computed_access.path.ends_with(".script.exec[line 9]"));
    }

    #[test]
    fn rejects_malformed_and_unsupported_collection_formats() {
        assert!(preview_postman_collection("{").is_err());
        let source = r#"{"info":{"name":"Example","schema":"https://schema.getpostman.com/json/collection/v3.0.0/collection.yaml"},"item":[]}"#;
        assert!(
            preview_postman_collection(source)
                .unwrap_err()
                .contains("expected Collection Format v2.1.0")
        );
    }

    #[test]
    fn imports_postman_environment_into_collection_without_sensitive_values() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-postman-environment-import-{}-{suffix}",
            std::process::id()
        ));
        open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&root, "Existing collection").unwrap();
        let source = r#"{
            "id": "environment-id",
            "name": "Staging",
            "values": [
                {"key": "baseUrl", "value": "https://staging.example.test", "enabled": true},
                {"key": "attempts", "value": 3, "type": "number"},
                {"key": "disabled", "value": "ignored", "enabled": false},
                {"key": "access_token", "value": "do-not-save", "type": "secret"},
                {"key": "client_secret", "value": "also-do-not-save"},
                {"key": "database", "value": "mongodb://admin:long-password@db.example.test/app"},
                {"key": "duplicate", "value": "first"},
                {"key": "duplicate", "value": "second"}
            ],
            "_postman_variable_scope": "environment",
            "_postman_exported_at": "2026-11-25T00:00:00.000Z"
        }"#;

        let preview = preview_postman_environment(source).unwrap();
        assert_eq!(preview.name, "Staging");
        assert_eq!(preview.imported_variable_count, 4);
        assert!(
            preview.unsupported.iter().any(|issue| {
                issue.path == "values[3]" && issue.message.contains("access_token")
            })
        );
        assert!(
            preview
                .unsupported
                .iter()
                .any(|issue| { issue.path == "values[7]" && issue.message.contains("duplicate") })
        );
        let database_issue = preview
            .unsupported
            .iter()
            .find(|issue| issue.path == "values[5]")
            .unwrap();
        assert!(
            database_issue
                .message
                .contains("database-connection-password")
        );
        assert!(database_issue.message.contains("excluded"));
        assert!(!database_issue.message.contains("long-password"));

        let result = import_postman_environment(&collection.path, source).unwrap();
        assert_eq!(result.imported_variable_count, 4);
        let saved = load_collection_environment(&collection.path, &result.environment.id).unwrap();
        assert_eq!(saved.profile.variables.len(), 4);
        assert_eq!(saved.profile.variables[1].value, "3");
        assert!(!saved.profile.variables[2].enabled);
        let environment_file = fs::read_to_string(
            collection
                .path
                .join(format!("environments/{}.json", result.environment.id)),
        )
        .unwrap();
        assert!(!environment_file.contains("do-not-save"));
        assert!(!environment_file.contains("also-do-not-save"));
        assert!(!environment_file.contains("long-password"));
        assert!(import_postman_environment(&collection.path, source).is_err());
        assert_eq!(
            list_collection_environments(&collection.path)
                .unwrap()
                .len(),
            1
        );

        let globals = source.replace("\"environment\"", "\"globals\"");
        assert!(preview_postman_environment(&globals).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imports_nested_http_requests_without_persisting_auth_secrets() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-postman-import-{}-{suffix}",
            std::process::id()
        ));
        open_or_create_workspace(&root).unwrap();
        let source = r#"{
            "info": {
                "name": "Imported API",
                "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
            },
            "variable": [
                {"key": "baseUrl", "value": "https://api.example.test"},
                {"key": "access_token", "value": "never-persist-this", "type": "secret"},
                {"key": "api_key", "value": "also-secret"},
                {"key": "database", "value": "mongodb://admin:long-password@db.example.test/app"}
            ],
            "item": [{
                "name": "Users",
                "item": [{
                    "name": "Create user",
                    "request": {
                        "method": "POST",
                        "url": {"raw": "https://{{host}}/users?active=true&tag=one&tag=two&access_token=query-secret"},
                        "header": [{"key": "X-API-Key", "value": "header-secret"}, {"key": "X-Test", "value": "yes"}],
                        "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "plain-secret"}]},
                        "body": {"mode": "raw", "raw": "{\"name\":\"Ada\"}", "options": {"raw": {"language": "json"}}}
                    },
                    "event": [
                        {"listen": "test", "script": {"exec": ["pm.test('ok', () => {});"]}},
                        {"listen": "prerequest", "script": {"type": "text/python", "exec": ["print('must not run')"]}},
                        {"listen": "response", "script": {"type": "text/javascript", "exec": ["throw new Error('must not run');"]}}
                    ]
                }]
            }]
        }"#;

        let preview = super::preview_postman_collection(source).unwrap();
        assert_eq!(preview.imported_collection_variable_count, 1);
        assert!(preview.unsupported.iter().any(|issue| {
            issue.path == "variable[1]" && issue.message.contains("access_token")
        }));
        let database_issue = preview
            .unsupported
            .iter()
            .find(|issue| issue.path == "variable[3]")
            .unwrap();
        assert!(
            database_issue
                .message
                .contains("database-connection-password")
        );
        assert!(!database_issue.message.contains("long-password"));
        let result = import_postman_collection(&root, source, false).unwrap();
        assert_eq!(result.imported_folders, 1);
        assert_eq!(result.imported_requests, 1);
        assert_eq!(result.imported_collection_variables, 1);
        assert!(
            result
                .issues
                .iter()
                .any(|issue| issue.path.ends_with(".auth"))
        );
        let request_id = &result.collection.requests[0].id;
        let request_file = fs::read_to_string(
            result
                .collection
                .path
                .join(format!("requests/{request_id}.json")),
        )
        .unwrap();
        assert!(!request_file.contains("plain-secret"));
        assert!(!request_file.contains("header-secret"));
        assert!(!request_file.contains("query-secret"));
        let request = load_collection_request(&result.collection.path, request_id).unwrap();
        assert_eq!(request.url, "https://{{host}}/users");
        assert_eq!(request.query_params.len(), 3);
        assert_eq!(request.headers[0].value, "yes");
        assert_eq!(request.headers.len(), 1);
        assert_eq!(request.post_response_script, "pm.test('ok', () => {});");
        assert!(request.pre_request_script.is_empty());
        assert!(result.issues.iter().any(|issue| {
            issue.path.ends_with(".script.type") && issue.message.contains("text/python")
        }));
        assert!(result.issues.iter().any(|issue| {
            issue.path.ends_with(".listen") && issue.message.contains("response")
        }));
        assert!(matches!(request.body, SavedRequestBody::Raw { .. }));
        let variables = crate::load_collection_variable_values(&result.collection.path).unwrap();
        assert_eq!(variables.variables.len(), 1);
        assert_eq!(variables.variables[0].name, "baseUrl");
        assert_eq!(variables.variables[0].value, "https://api.example.test");
        assert!(
            crate::list_collection_environments(&result.collection.path)
                .unwrap()
                .is_empty()
        );
        assert!(
            result
                .issues
                .iter()
                .any(|issue| issue.message.contains("access_token"))
        );
        assert!(
            result
                .issues
                .iter()
                .any(|issue| issue.message.contains("api_key"))
        );
        assert!(result.issues.iter().any(|issue| {
            issue.path == "variable[3]"
                && issue.message.contains("database-connection-password")
                && !issue.message.contains("long-password")
        }));
        let manifest = fs::read_to_string(result.collection.path.join("collection.json")).unwrap();
        assert!(manifest.contains("Users"));
        assert!(!manifest.contains("plain-secret"));
        assert!(!manifest.contains("long-password"));
        let manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
        assert_eq!(
            manifest["postman_import"]["script_compatibility_profile_version"],
            1
        );
        let repeated = import_postman_collection(&root, source, false).unwrap();
        assert_eq!(
            repeated.collection.requests[0].id,
            result.collection.requests[0].id
        );
        let folder_id = |collection: &crate::CollectionSummary| match collection.items.first() {
            Some(crate::CollectionItemSummary::Folder(folder)) => folder.id.clone(),
            _ => panic!("imported folder is missing"),
        };
        assert_eq!(
            folder_id(&repeated.collection),
            folder_id(&result.collection)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn postman_collection_import_requires_secret_review_before_workspace_changes() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-postman-secret-review-{}-{suffix}",
            std::process::id()
        ));
        let source = r#"{
            "info": {"name":"Secret request","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
            "item": [{"name":"Create","request":{"method":"POST","url":"https://example.test","body":{"mode":"raw","raw":"mongodb://admin:long-password@db.example.test/app"}}}]
        }"#;
        let preview = preview_postman_collection(source).unwrap();
        let issue = preview
            .unsupported
            .iter()
            .find(|issue| issue.message.contains("database-connection-password"))
            .unwrap();
        assert!(
            issue
                .path
                .ends_with("saved JSON pointer /request/body/text]")
        );
        assert!(!issue.message.contains("long-password"));

        let error = import_postman_collection(&root, source, false).unwrap_err();
        assert!(error.contains("explicitly confirm"));
        assert!(!error.contains("long-password"));
        assert!(!root.exists());

        let imported = import_postman_collection(&root, source, true).unwrap();
        let request = crate::load_collection_request(
            &imported.collection.path,
            &imported.collection.requests[0].id,
        )
        .unwrap();
        assert!(
            matches!(request.body, SavedRequestBody::Raw { ref text, .. } if text.contains("long-password"))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imports_collection_and_nested_folder_scripts_in_inherited_order() {
        let suffix = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pocketfox-postman-scripts-{}-{suffix}",
            std::process::id()
        ));
        open_or_create_workspace(&root).unwrap();
        let source = r#"{
          "info": {
            "name": "Scripts",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"
          },
          "event": [
            {"listen":"prerequest","script":{"type":"text/javascript","exec":["collectionPre();"]}},
            {"listen":"test","script":{"type":"text/javascript","exec":["collectionPost();"]}}
          ],
          "item": [{
            "name":"Outer",
            "event": [
              {"listen":"prerequest","script":{"type":"text/javascript","exec":["folderPre();"]}},
              {"listen":"test","script":{"type":"text/javascript","exec":["folderPost();"]}}
            ],
            "item": [{
              "name":"Request",
              "request":{"method":"GET","url":{"raw":"https://example.test"}},
              "event": [
                {"listen":"prerequest","script":{"type":"text/javascript","exec":["requestPre();"]}},
                {"listen":"test","script":{"type":"text/javascript","exec":["requestPost();"]}}
              ]
            }]
          }]
        }"#;
        let preview = preview_postman_collection(source).unwrap();
        assert!(
            !preview
                .unsupported
                .iter()
                .any(|issue| issue.message.contains("scripts are not imported"))
        );
        let result = import_postman_collection(&root, source, false).unwrap();
        let request = &result.collection.requests[0];
        let scripts = load_inherited_script_plan(&result.collection.path, &request.id).unwrap();
        assert_eq!(
            scripts
                .pre_request
                .iter()
                .map(|script| script.source.as_str())
                .collect::<Vec<_>>(),
            ["collectionPre();", "folderPre();"]
        );
        assert_eq!(
            scripts
                .post_response
                .iter()
                .map(|script| script.source.as_str())
                .collect::<Vec<_>>(),
            ["collectionPost();", "folderPost();"]
        );
        let saved_request = load_collection_request(&result.collection.path, &request.id).unwrap();
        assert_eq!(saved_request.pre_request_script, "requestPre();");
        assert_eq!(saved_request.post_response_script, "requestPost();");
        fs::remove_dir_all(root).unwrap();
    }
}

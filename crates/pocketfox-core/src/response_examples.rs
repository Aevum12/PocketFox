use crate::{HttpHeader, HttpRequest, HttpResponse, workspace};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const INLINE_TEXT_BODY_LIMIT: usize = 1024 * 1024;
const EXAMPLES_DIRECTORY: &str = "examples";
const INDEX_FILE: &str = "index.json";
const EXAMPLE_FILE: &str = "example.json";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseExampleVariant {
    Success,
    Error,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExampleBody {
    InlineText {
        text: String,
    },
    Asset {
        file: String,
        sha256: String,
        size_bytes: u64,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ExampleHeader {
    pub name: String,
    pub value: String,
    pub redacted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ExampleRequest {
    pub method: String,
    pub url: String,
    pub query: Vec<ExampleHeader>,
    pub headers: Vec<ExampleHeader>,
    pub body_size_bytes: u64,
    pub body_redacted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ExampleResponse {
    pub status: u16,
    pub reason: Option<String>,
    pub version: String,
    pub headers: Vec<ExampleHeader>,
    pub media_type: Option<String>,
    pub body: ExampleBody,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResponseExample {
    pub id: String,
    pub request_id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub variant: ResponseExampleVariant,
    pub environment_id: Option<String>,
    pub is_default: bool,
    pub created_at_unix_ms: u128,
    pub request: ExampleRequest,
    pub response: ExampleResponse,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResponseExampleDraft {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub variant: ResponseExampleVariant,
    pub environment_id: Option<String>,
    pub make_default: bool,
    pub acknowledge_response_body_secrets: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResponseExampleMetadataDraft {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub variant: ResponseExampleVariant,
    pub environment_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManualExampleResponseDraft {
    pub status: u16,
    pub reason: Option<String>,
    pub version: String,
    pub headers: Vec<HttpHeader>,
    pub body: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct ExampleIndex {
    kind: String,
    schema_version: u64,
    request_id: String,
    example_ids: Vec<String>,
    default_example_id: Option<String>,
}

impl ExampleIndex {
    fn empty(request_id: &str) -> Self {
        Self {
            kind: "response_example_index".into(),
            schema_version: 1,
            request_id: request_id.into(),
            example_ids: Vec::new(),
            default_example_id: None,
        }
    }
}

pub fn save_response_example(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    draft: &ResponseExampleDraft,
    request: &HttpRequest,
    response: &HttpResponse,
) -> Result<ResponseExample, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let name = draft.name.trim();
    if name.is_empty() {
        return Err("response example name cannot be empty".into());
    }
    if !draft.acknowledge_response_body_secrets {
        return Err("inspect the response body for secrets before saving the example".into());
    }

    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, true)?;
    let mut index = read_example_index(&request_root, request_id)?;
    for existing_id in &index.example_ids {
        let existing = read_example(&request_root, request_id, existing_id)?;
        if existing.name.eq_ignore_ascii_case(name) {
            return Err(format!(
                "an example named `{name}` already exists for this request"
            ));
        }
    }
    if draft.make_default && index.default_example_id.is_some() {
        return Err("another response example is already the default".into());
    }

    let id = uuid::Uuid::new_v4().to_string();
    let example_root = request_root.join(&id);
    fs::create_dir(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    let result = (|| {
        let body = response_body(response, &example_root)?;
        let example = ResponseExample {
            id: id.clone(),
            request_id: request_id.into(),
            name: name.into(),
            description: draft.description.trim().into(),
            tags: crate::workspace::normalize_tags(&draft.tags),
            variant: draft.variant.clone(),
            environment_id: draft.environment_id.clone(),
            is_default: draft.make_default,
            created_at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_millis(),
            request: safe_request_snapshot(request, &response.request_headers)?,
            response: ExampleResponse {
                status: response.status,
                reason: response.reason.clone(),
                version: response.version.clone(),
                headers: safe_headers(&response.headers, &request.sensitive_headers),
                media_type: response_media_type(&response.headers),
                body,
                elapsed_ms: response.elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
            },
        };
        let value = serde_json::to_value(&example).map_err(|error| error.to_string())?;
        workspace::atomic_write_json(&example_root.join(EXAMPLE_FILE), &value)?;
        index.example_ids.push(id.clone());
        if draft.make_default {
            index.default_example_id = Some(id.clone());
        }
        write_example_index(&request_root, &index)?;
        Ok(example)
    })();
    match result {
        Ok(example) => Ok(example),
        Err(error) => {
            let _ = fs::remove_dir_all(&example_root);
            Err(error)
        }
    }
}

pub fn scan_response_example_secret_leaks(
    draft: &ResponseExampleDraft,
    request: &HttpRequest,
    response: &HttpResponse,
    known_secrets: &[String],
) -> Result<Vec<crate::SecretLeakFinding>, String> {
    let request_snapshot = safe_request_snapshot(request, &response.request_headers)?;
    let document = serde_json::json!({
        "name": draft.name.trim(),
        "description": draft.description.trim(),
        "tags": crate::workspace::normalize_tags(&draft.tags),
        "request": request_snapshot,
        "response": {
            "status": response.status,
            "reason": response.reason,
            "version": response.version,
            "headers": safe_headers(&response.headers, &request.sensitive_headers),
            "media_type": response_media_type(&response.headers),
            "body": null,
        },
    });
    response
        .body
        .with_bytes(|body| scan_example_value_and_body(document, body, known_secrets))
        .map_err(|error| error.to_string())
}

pub fn scan_response_example_metadata_update_secret_leaks(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
    draft: &ResponseExampleMetadataDraft,
    known_secrets: &[String],
) -> Result<Vec<crate::SecretLeakFinding>, String> {
    let mut candidate = load_response_example(collection_path.as_ref(), request_id, example_id)?;
    candidate.name = draft.name.trim().to_owned();
    candidate.description = draft.description.trim().to_owned();
    candidate.tags = crate::workspace::normalize_tags(&draft.tags);
    candidate.variant = draft.variant.clone();
    candidate.environment_id = draft.environment_id.clone();
    let body = candidate.response.body.clone();
    let value = serde_json::to_value(candidate).map_err(|error| error.to_string())?;
    scan_example_body_storage(
        value,
        collection_path.as_ref(),
        request_id,
        example_id,
        &body,
        known_secrets,
    )
}

fn scan_example_body_storage(
    document: Value,
    collection_path: &Path,
    request_id: &str,
    example_id: &str,
    body: &ExampleBody,
    known_secrets: &[String],
) -> Result<Vec<crate::SecretLeakFinding>, String> {
    match body {
        ExampleBody::InlineText { text } => Ok(scan_example_value_and_body(
            document,
            text.as_bytes(),
            known_secrets,
        )),
        ExampleBody::Asset {
            file,
            sha256,
            size_bytes,
        } => {
            let collection_root =
                fs::canonicalize(collection_path).map_err(|error| error.to_string())?;
            let path = safe_asset_path(&collection_root, request_id, example_id, file)?;
            let mut snapshot = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
            let mut source =
                fs::File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            std::io::copy(&mut source, &mut snapshot).map_err(|error| error.to_string())?;
            snapshot
                .as_file()
                .sync_all()
                .map_err(|error| error.to_string())?;
            let (actual_sha256, actual_size) = sha256_file(snapshot.path())?;
            if actual_size != *size_bytes || actual_sha256 != *sha256 {
                return Err(format!(
                    "response example body asset failed integrity check: {}",
                    path.display()
                ));
            }
            crate::response_body::with_private_file_contents(snapshot.path(), |bytes| {
                scan_example_value_and_body(document, bytes, known_secrets)
            })
            .map_err(|error| format!("{}: {error}", path.display()))
        }
    }
}

fn scan_example_value_and_body(
    mut document: Value,
    body: &[u8],
    known_secrets: &[String],
) -> Vec<crate::SecretLeakFinding> {
    if let Some(response) = document.get_mut("response").and_then(Value::as_object_mut) {
        response.insert("body".into(), Value::Null);
    }
    let mut findings = crate::scan_secret_leaks(&document, known_secrets);
    if let Ok(body_text) = std::str::from_utf8(body) {
        findings.extend(crate::secret_scan::scan_secret_text(
            body_text,
            "$/response/body",
            known_secrets,
        ));
    } else {
        for secret in known_secrets.iter().filter(|secret| !secret.is_empty()) {
            let secret = secret.as_bytes();
            if secret.len() > body.len() {
                continue;
            }
            for start in body
                .windows(secret.len())
                .enumerate()
                .filter_map(|(start, window)| (window == secret).then_some(start))
            {
                findings.push(crate::SecretLeakFinding {
                    rule_id: "known-secret".into(),
                    path: "$/response/body".into(),
                    start,
                    end: start + secret.len(),
                });
            }
        }
    }
    findings.sort_by(|left, right| {
        (&left.path, left.start, &left.rule_id).cmp(&(&right.path, right.start, &right.rule_id))
    });
    findings
}

/// Creates an example from a prepared request and manually supplied response data.
pub fn create_manual_response_example(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    draft: &ResponseExampleDraft,
    request: &HttpRequest,
    response: &ManualExampleResponseDraft,
) -> Result<ResponseExample, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    if !(100..=599).contains(&response.status) {
        return Err("response example status must be between 100 and 599".into());
    }
    if response.version.trim().is_empty() {
        return Err("response example HTTP version cannot be empty".into());
    }
    let response = manual_example_http_response(request, response);
    save_response_example(collection_path, request_id, draft, request, &response)
}

pub fn scan_manual_response_example_secret_leaks(
    draft: &ResponseExampleDraft,
    request: &HttpRequest,
    response: &ManualExampleResponseDraft,
    known_secrets: &[String],
) -> Result<Vec<crate::SecretLeakFinding>, String> {
    let response = manual_example_http_response(request, response);
    scan_response_example_secret_leaks(draft, request, &response, known_secrets)
}

fn manual_example_http_response(
    request: &HttpRequest,
    response: &ManualExampleResponseDraft,
) -> HttpResponse {
    HttpResponse {
        status: response.status,
        reason: response.reason.clone(),
        version: response.version.trim().to_owned(),
        headers: response.headers.clone(),
        request_headers: request.headers.clone(),
        body: response.body.clone().into(),
        elapsed: std::time::Duration::ZERO,
        timing: Default::default(),
        final_url: request.url.clone(),
        redirect_chain: vec![request.url.clone()],
        warnings: Vec::new(),
    }
}

pub fn update_response_example(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
    draft: &ResponseExampleDraft,
    request: &HttpRequest,
    response: &HttpResponse,
) -> Result<ResponseExample, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let name = draft.name.trim();
    if name.is_empty() {
        return Err("response example name cannot be empty".into());
    }
    if !draft.acknowledge_response_body_secrets {
        return Err("inspect the response body for secrets before updating the example".into());
    }
    validate_example_id(example_id)?;

    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    let mut index = read_example_index(&request_root, request_id)?;
    if !index.example_ids.iter().any(|id| id == example_id) {
        return Err(format!("response example `{example_id}` was not found"));
    }
    let original_index = serde_json::to_string(&index).map_err(|error| error.to_string())?;
    let existing = read_example(&request_root, request_id, example_id)?;
    for existing_id in &index.example_ids {
        if existing_id == example_id {
            continue;
        }
        let other = read_example(&request_root, request_id, existing_id)?;
        if other.name.eq_ignore_ascii_case(name) {
            return Err(format!(
                "an example named `{name}` already exists for this request"
            ));
        }
    }
    if draft.make_default
        && index
            .default_example_id
            .as_deref()
            .is_some_and(|default_id| default_id != example_id)
    {
        return Err("another response example is already the default".into());
    }

    let was_default = index.default_example_id.as_deref() == Some(example_id);
    let is_default = was_default || draft.make_default;
    if draft.make_default {
        index.default_example_id = Some(example_id.into());
    }
    let example_root = request_root.join(example_id);
    let metadata = fs::symlink_metadata(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    let resolved_example_root = fs::canonicalize(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || !resolved_example_root.starts_with(&request_root)
    {
        return Err("response example path must be a real directory inside its request".into());
    }

    let staging_root = request_root.join(format!(".{example_id}.update-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&staging_root)
        .map_err(|error| format!("{}: {error}", staging_root.display()))?;
    let result = (|| {
        let body = response_body(response, &staging_root)?;
        let example = ResponseExample {
            id: example_id.into(),
            request_id: request_id.into(),
            name: name.into(),
            description: draft.description.trim().into(),
            tags: crate::workspace::normalize_tags(&draft.tags),
            variant: draft.variant.clone(),
            environment_id: draft.environment_id.clone(),
            is_default,
            created_at_unix_ms: existing.created_at_unix_ms,
            request: safe_request_snapshot(request, &response.request_headers)?,
            response: ExampleResponse {
                status: response.status,
                reason: response.reason.clone(),
                version: response.version.clone(),
                headers: safe_headers(&response.headers, &request.sensitive_headers),
                media_type: response_media_type(&response.headers),
                body,
                elapsed_ms: response.elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
            },
        };
        let value = serde_json::to_value(&example).map_err(|error| error.to_string())?;
        workspace::atomic_write_json(&staging_root.join(EXAMPLE_FILE), &value)?;

        let current_index = read_example_index(&request_root, request_id)?;
        let current_index_json =
            serde_json::to_string(&current_index).map_err(|error| error.to_string())?;
        let current_example = read_example(&request_root, request_id, example_id)?;
        if current_index_json != original_index || current_example != existing {
            return Err("response example changed while updating; retry".into());
        }

        let backup_root =
            request_root.join(format!(".{example_id}.backup-{}", uuid::Uuid::new_v4()));
        fs::rename(&example_root, &backup_root)
            .map_err(|error| format!("{}: {error}", example_root.display()))?;
        if let Err(error) = fs::rename(&staging_root, &example_root) {
            let _ = fs::rename(&backup_root, &example_root);
            return Err(format!("{}: {error}", example_root.display()));
        }
        if index.default_example_id.as_deref() != current_index.default_example_id.as_deref()
            && let Err(error) = write_example_index(&request_root, &index)
        {
            let _ = fs::remove_dir_all(&example_root);
            let _ = fs::rename(&backup_root, &example_root);
            return Err(error);
        }
        let _ = fs::remove_dir_all(&backup_root);
        Ok(example)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging_root);
    }
    result
}

/// Updates example metadata without changing its request or response snapshot.
pub fn update_response_example_metadata(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
    draft: &ResponseExampleMetadataDraft,
) -> Result<ResponseExample, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let name = draft.name.trim();
    if name.is_empty() {
        return Err("response example name cannot be empty".into());
    }
    validate_example_id(example_id)?;

    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    let index = read_example_index(&request_root, request_id)?;
    if !index.example_ids.iter().any(|id| id == example_id) {
        return Err(format!("response example `{example_id}` was not found"));
    }
    let original_index = serde_json::to_string(&index).map_err(|error| error.to_string())?;
    let existing = read_example(&request_root, request_id, example_id)?;
    for existing_id in &index.example_ids {
        if existing_id == example_id {
            continue;
        }
        let other = read_example(&request_root, request_id, existing_id)?;
        if other.name.eq_ignore_ascii_case(name) {
            return Err(format!(
                "an example named `{name}` already exists for this request"
            ));
        }
    }

    let example_root = request_root.join(example_id);
    let metadata = fs::symlink_metadata(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    let resolved_example_root = fs::canonicalize(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || !resolved_example_root.starts_with(&request_root)
    {
        return Err("response example path must be a real directory inside its request".into());
    }

    let mut updated = existing.clone();
    updated.name = name.to_owned();
    updated.description = draft.description.trim().to_owned();
    updated.tags = crate::workspace::normalize_tags(&draft.tags);
    updated.variant = draft.variant.clone();
    updated.environment_id = draft.environment_id.clone();
    updated.is_default = index.default_example_id.as_deref() == Some(example_id);

    let current_index = read_example_index(&request_root, request_id)?;
    let current_index_json =
        serde_json::to_string(&current_index).map_err(|error| error.to_string())?;
    let current_example = read_example(&request_root, request_id, example_id)?;
    if current_index_json != original_index || current_example != existing {
        return Err("response example changed while editing; retry".into());
    }

    let value = serde_json::to_value(&updated).map_err(|error| error.to_string())?;
    let example_path = example_root.join(EXAMPLE_FILE);
    let staging_path =
        example_root.join(format!(".{EXAMPLE_FILE}.update-{}", uuid::Uuid::new_v4()));
    let backup_path = example_root.join(format!(".{EXAMPLE_FILE}.backup-{}", uuid::Uuid::new_v4()));
    workspace::atomic_write_json(&staging_path, &value)?;
    if let Err(error) = fs::rename(&example_path, &backup_path) {
        let _ = fs::remove_file(&staging_path);
        return Err(format!("{}: {error}", example_path.display()));
    }
    if let Err(error) = fs::rename(&staging_path, &example_path) {
        let _ = fs::rename(&backup_path, &example_path);
        let _ = fs::remove_file(&staging_path);
        return Err(format!("{}: {error}", example_path.display()));
    }
    if let Err(error) = fs::remove_file(&backup_path) {
        let rollback =
            fs::remove_file(&example_path).and_then(|()| fs::rename(&backup_path, &example_path));
        return Err(match rollback {
            Ok(()) => format!("{}: {error}", backup_path.display()),
            Err(rollback_error) => format!(
                "{}: {error}; restoring previous metadata also failed: {rollback_error}",
                backup_path.display()
            ),
        });
    }
    Ok(updated)
}

/// Copies an example within its request, assigning a new ID and name.
pub fn copy_response_example(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
    new_name: &str,
) -> Result<ResponseExample, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let name = new_name.trim();
    if name.is_empty() {
        return Err("response example name cannot be empty".into());
    }
    validate_example_id(example_id)?;

    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    let mut index = read_example_index(&request_root, request_id)?;
    if !index.example_ids.iter().any(|id| id == example_id) {
        return Err(format!("response example `{example_id}` was not found"));
    }
    let original_index = serde_json::to_string(&index).map_err(|error| error.to_string())?;
    let source = read_example(&request_root, request_id, example_id)?;
    for existing_id in &index.example_ids {
        let existing = read_example(&request_root, request_id, existing_id)?;
        if existing.name.eq_ignore_ascii_case(name) {
            return Err(format!(
                "an example named `{name}` already exists for this request"
            ));
        }
    }

    let id = uuid::Uuid::new_v4().to_string();
    let destination_root = request_root.join(&id);
    fs::create_dir(&destination_root)
        .map_err(|error| format!("{}: {error}", destination_root.display()))?;
    let result = (|| {
        let body = copy_example_body(
            &collection_path,
            request_id,
            example_id,
            &id,
            &source.response.body,
            &destination_root,
        )?;
        let example = ResponseExample {
            id: id.clone(),
            request_id: request_id.into(),
            name: name.into(),
            description: source.description.clone(),
            tags: source.tags.clone(),
            variant: source.variant.clone(),
            environment_id: source.environment_id.clone(),
            is_default: false,
            created_at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_millis(),
            request: source.request.clone(),
            response: ExampleResponse {
                body,
                ..source.response.clone()
            },
        };
        let current_index = read_example_index(&request_root, request_id)?;
        let current_index_json =
            serde_json::to_string(&current_index).map_err(|error| error.to_string())?;
        let current_source = read_example(&request_root, request_id, example_id)?;
        if current_index_json != original_index || current_source != source {
            return Err("source response example changed while copying; retry".into());
        }
        let value = serde_json::to_value(&example).map_err(|error| error.to_string())?;
        workspace::atomic_write_json(&destination_root.join(EXAMPLE_FILE), &value)?;
        index.example_ids.push(id.clone());
        write_example_index(&request_root, &index)?;
        Ok(example)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&destination_root);
    }
    result
}

pub(crate) fn update_response_example_tags(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
    expected_tags: &[String],
    tags: &[String],
) -> Result<ResponseExample, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    validate_example_id(example_id)?;
    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    let index = read_example_index(&request_root, request_id)?;
    if !index.example_ids.iter().any(|id| id == example_id) {
        return Err(format!("response example `{example_id}` was not found"));
    }
    let example_root = request_root.join(example_id);
    let metadata = fs::symlink_metadata(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    let resolved_example_root = fs::canonicalize(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || !resolved_example_root.starts_with(&request_root)
    {
        return Err("response example path must be a real directory inside its request".into());
    }
    let existing = read_example(&request_root, request_id, example_id)?;
    if crate::workspace::normalize_tags(&existing.tags)
        != crate::workspace::normalize_tags(expected_tags)
    {
        return Err(
            "response example tags changed after the edit preview; refresh and retry".into(),
        );
    }
    let mut updated = existing.clone();
    updated.tags = crate::workspace::normalize_tags(tags);
    if read_example(&request_root, request_id, example_id)? != existing {
        return Err("response example changed while editing; retry".into());
    }
    let value = serde_json::to_value(&updated).map_err(|error| error.to_string())?;
    workspace::atomic_write_json(&example_root.join(EXAMPLE_FILE), &value)?;
    Ok(updated)
}

pub(crate) fn clone_response_examples_for_request(
    collection_path: &Path,
    source_request_id: &str,
    destination_request_id: &str,
) -> Result<(), String> {
    let source_root = collection_path
        .join(EXAMPLES_DIRECTORY)
        .join(source_request_id);
    if !source_root.exists() {
        return Ok(());
    }
    let metadata = fs::symlink_metadata(&source_root)
        .map_err(|error| format!("{}: {error}", source_root.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("response examples path must be a real directory".into());
    }
    let destination_root = collection_path
        .join(EXAMPLES_DIRECTORY)
        .join(destination_request_id);
    fs::create_dir(&destination_root)
        .map_err(|error| format!("{}: {error}", destination_root.display()))?;
    let result = (|| {
        let index_path = source_root.join(INDEX_FILE);
        let mut index: Value = serde_json::from_slice(
            &fs::read(&index_path).map_err(|error| format!("{}: {error}", index_path.display()))?,
        )
        .map_err(|error| error.to_string())?;
        let example_ids = index
            .get("example_ids")
            .and_then(Value::as_array)
            .ok_or("response example index is missing example_ids")?
            .iter()
            .map(|id| {
                id.as_str()
                    .map(str::to_owned)
                    .ok_or("invalid response example ID")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut copied_ids = std::collections::HashMap::new();
        for old_id in &example_ids {
            validate_example_id(old_id)?;
            let new_id = uuid::Uuid::new_v4().to_string();
            let source_example = source_root.join(old_id);
            let destination_example = destination_root.join(&new_id);
            copy_example_directory(&source_example, &destination_example)?;
            let example_path = destination_example.join(EXAMPLE_FILE);
            let mut example: Value = serde_json::from_slice(
                &fs::read(&example_path)
                    .map_err(|error| format!("{}: {error}", example_path.display()))?,
            )
            .map_err(|error| error.to_string())?;
            example["id"] = Value::String(new_id.clone());
            example["request_id"] = Value::String(destination_request_id.to_owned());
            workspace::atomic_write_json(&example_path, &example)?;
            copied_ids.insert(old_id.clone(), new_id);
        }
        index["request_id"] = Value::String(destination_request_id.to_owned());
        index["example_ids"] = Value::Array(
            example_ids
                .iter()
                .map(|id| Value::String(copied_ids[id].clone()))
                .collect(),
        );
        if let Some(default_id) = index.get("default_example_id").and_then(Value::as_str) {
            index["default_example_id"] = copied_ids
                .get(default_id)
                .map_or(Value::Null, |id| Value::String(id.clone()));
        }
        workspace::atomic_write_json(&destination_root.join(INDEX_FILE), &index)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&destination_root);
    }
    result
}

fn copy_example_directory(source: &Path, destination: &Path) -> Result<(), String> {
    let metadata =
        fs::symlink_metadata(source).map_err(|error| format!("{}: {error}", source.display()))?;
    if metadata.file_type().is_symlink() {
        return Err("response example assets cannot contain symlinks".into());
    }
    if metadata.is_dir() {
        fs::create_dir(destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
        for entry in
            fs::read_dir(source).map_err(|error| format!("{}: {error}", source.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            copy_example_directory(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else if metadata.is_file() {
        fs::copy(source, destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?;
    } else {
        return Err("response example assets contain an unsupported filesystem entry".into());
    }
    Ok(())
}

pub fn list_response_examples(
    collection_path: impl AsRef<Path>,
    request_id: &str,
) -> Result<Vec<ResponseExample>, String> {
    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    if !request_root.exists() {
        return Ok(Vec::new());
    }
    let index = read_example_index(&request_root, request_id)?;
    let mut examples = Vec::with_capacity(index.example_ids.len());
    for id in &index.example_ids {
        let mut example = read_example(&request_root, request_id, id)?;
        example.is_default = index.default_example_id.as_deref() == Some(id);
        examples.push(example);
    }
    Ok(examples)
}

pub fn load_response_example(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
) -> Result<ResponseExample, String> {
    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    let index = read_example_index(&request_root, request_id)?;
    if !index.example_ids.iter().any(|id| id == example_id) {
        return Err(format!("response example `{example_id}` was not found"));
    }
    let mut example = read_example(&request_root, request_id, example_id)?;
    example.is_default = index.default_example_id.as_deref() == Some(example_id);
    Ok(example)
}

pub fn read_response_example_body(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
) -> Result<Vec<u8>, String> {
    let example = load_response_example(&collection_path, request_id, example_id)?;
    match example.response.body {
        ExampleBody::InlineText { text } => Ok(text.into_bytes()),
        ExampleBody::Asset {
            file,
            sha256,
            size_bytes,
        } => {
            let collection_path =
                fs::canonicalize(collection_path.as_ref()).map_err(|error| error.to_string())?;
            let asset_path = safe_asset_path(&collection_path, request_id, example_id, &file)?;
            let bytes = fs::read(&asset_path)
                .map_err(|error| format!("{}: {error}", asset_path.display()))?;
            if bytes.len() as u64 != size_bytes || sha256_digest(&bytes) != sha256 {
                return Err(format!(
                    "response example body asset failed integrity check: {}",
                    asset_path.display()
                ));
            }
            Ok(bytes)
        }
    }
}

/// Moves a response-example body file within the owning example directory and updates its metadata.
pub fn move_response_example_body_asset(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
    destination_file: &str,
) -> Result<ResponseExample, String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    validate_example_id(example_id)?;
    let destination_relative = safe_asset_relative_path(destination_file)?;
    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    let index = read_example_index(&request_root, request_id)?;
    if !index.example_ids.iter().any(|id| id == example_id) {
        return Err(format!("response example `{example_id}` was not found"));
    }
    let original = read_example(&request_root, request_id, example_id)?;
    let ExampleBody::Asset {
        file: source_file,
        sha256,
        size_bytes,
    } = &original.response.body
    else {
        return Err("response example does not contain a file body".into());
    };
    if Path::new(source_file) == destination_relative {
        return Err("source and destination asset paths are the same".into());
    }
    let example_root = request_root.join(example_id);
    let source = safe_asset_path(&collection_path, request_id, example_id, source_file)?;
    let source_metadata =
        fs::symlink_metadata(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    if source_metadata.file_type().is_symlink() || !source_metadata.is_file() {
        return Err("response example body must be a regular file, not a symlink".into());
    }
    let (actual_hash, actual_size) = sha256_file(&source)?;
    if actual_hash != *sha256 || actual_size != *size_bytes {
        return Err("response example body failed its checksum check".into());
    }
    let mut destination_parent = example_root.clone();
    for component in destination_relative
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        let Component::Normal(name) = component else {
            return Err("unsafe response example destination path".into());
        };
        destination_parent.push(name);
        match fs::symlink_metadata(&destination_parent) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err("response example destination contains an unsafe directory".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&destination_parent)
                    .map_err(|error| format!("{}: {error}", destination_parent.display()))?;
            }
            Err(error) => return Err(format!("{}: {error}", destination_parent.display())),
        }
    }
    let destination = example_root.join(destination_relative);
    crate::storage_lock::check_target_case(&destination)?;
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

    let mut updated = original.clone();
    let ExampleBody::Asset { file, .. } = &mut updated.response.body else {
        unreachable!();
    };
    *file = destination_file.to_owned();
    let example_path = example_root.join(EXAMPLE_FILE);
    let current = read_example(&request_root, request_id, example_id)?;
    if current != original {
        return Err("response example changed while moving its body; retry".into());
    }
    let value = serde_json::to_value(&updated).map_err(|error| error.to_string())?;
    workspace::atomic_write_json(&example_path, &value)?;
    if let Err(error) = fs::rename(&source, &destination) {
        let rollback = serde_json::to_value(&original).map_err(|error| error.to_string())?;
        let _ = workspace::atomic_write_json(&example_path, &rollback);
        return Err(format!("{}: {error}", destination.display()));
    }
    Ok(updated)
}

pub fn set_response_example_default(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: Option<&str>,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    let mut index = read_example_index(&request_root, request_id)?;
    if let Some(example_id) = example_id
        && !index.example_ids.iter().any(|id| id == example_id)
    {
        return Err(format!("response example `{example_id}` was not found"));
    }
    index.default_example_id = example_id.map(str::to_owned);
    write_example_index(&request_root, &index)
}

pub fn delete_response_example(
    collection_path: impl AsRef<Path>,
    request_id: &str,
    example_id: &str,
) -> Result<(), String> {
    let _write_lock = crate::storage_lock::collection_write_lock(collection_path.as_ref())?;
    validate_example_id(example_id)?;
    let collection_path = validated_collection_path(collection_path.as_ref(), request_id)?;
    let request_root = examples_request_root(&collection_path, request_id, false)?;
    let mut index = read_example_index(&request_root, request_id)?;
    let Some(position) = index.example_ids.iter().position(|id| id == example_id) else {
        return Err(format!("response example `{example_id}` was not found"));
    };
    let example_root = request_root.join(example_id);
    let metadata = fs::symlink_metadata(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("response example path must be a real directory".into());
    }
    let resolved = fs::canonicalize(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    if !resolved.starts_with(&request_root) {
        return Err("response example path escapes its request directory".into());
    }
    index.example_ids.remove(position);
    if index.default_example_id.as_deref() == Some(example_id) {
        index.default_example_id = None;
    }
    write_example_index(&request_root, &index)?;
    fs::remove_dir_all(&resolved).map_err(|error| format!("{}: {error}", resolved.display()))
}

fn response_body(response: &HttpResponse, example_root: &Path) -> Result<ExampleBody, String> {
    if response.body.len() <= INLINE_TEXT_BODY_LIMIT as u64
        && is_textual_media_type(response_media_type(&response.headers).as_deref())
    {
        let bytes = response
            .body
            .read_all()
            .map_err(|error| error.to_string())?;
        if let Ok(text) = std::str::from_utf8(&bytes) {
            return Ok(ExampleBody::InlineText { text: text.into() });
        }
    }
    let path = example_root.join("body.bin");
    let (sha256, size_bytes) = write_atomic_response_body(&path, &response.body)?;
    Ok(ExampleBody::Asset {
        file: "body.bin".into(),
        sha256,
        size_bytes,
    })
}

fn copy_example_body(
    collection_path: &Path,
    request_id: &str,
    source_id: &str,
    destination_id: &str,
    body: &ExampleBody,
    destination_root: &Path,
) -> Result<ExampleBody, String> {
    let ExampleBody::Asset {
        file,
        sha256,
        size_bytes,
    } = body
    else {
        return Ok(body.clone());
    };

    let source_path = safe_asset_path(collection_path, request_id, source_id, file)?;
    let destination_root = fs::canonicalize(destination_root)
        .map_err(|error| format!("{}: {error}", destination_root.display()))?;
    let relative = safe_asset_relative_path(file)?;
    let destination_path = destination_root.join(relative);
    crate::storage_lock::check_target_case(&destination_path)?;
    fs::copy(&source_path, &destination_path)
        .map_err(|error| format!("{}: {error}", destination_path.display()))?;
    let copied_file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&destination_path)
        .map_err(|error| format!("{}: {error}", destination_path.display()))?;
    copied_file
        .sync_all()
        .map_err(|error| format!("{}: {error}", destination_path.display()))?;
    let (actual_hash, actual_size) = sha256_file(&destination_path)?;
    if actual_size != *size_bytes || actual_hash != *sha256 {
        return Err(format!(
            "copied response example body asset failed integrity check: {}",
            destination_path.display()
        ));
    }
    validate_example_id(destination_id)?;
    Ok(ExampleBody::Asset {
        file: file.clone(),
        sha256: sha256.clone(),
        size_bytes: *size_bytes,
    })
}

fn safe_request_snapshot(
    request: &HttpRequest,
    effective_headers: &[HttpHeader],
) -> Result<ExampleRequest, String> {
    let parsed_url = reqwest::Url::parse(&request.url)
        .map_err(|error| format!("cannot save example request URL: {error}"))?;
    let mut url = parsed_url;
    url.set_username("")
        .map_err(|()| "cannot redact URL username".to_owned())?;
    url.set_password(None)
        .map_err(|()| "cannot redact URL password".to_owned())?;
    let query = url
        .query_pairs()
        .map(|(name, _)| ExampleHeader {
            name: name.into_owned(),
            value: "[redacted]".into(),
            redacted: true,
        })
        .collect::<Vec<_>>();
    url.set_query(None);
    url.set_fragment(None);
    let mut query = query;
    query.extend(request.query.iter().map(|field| ExampleHeader {
        name: field.name.clone(),
        value: "[redacted]".into(),
        redacted: true,
    }));
    let body_size_bytes = request
        .body
        .as_ref()
        .map(|body| body.0.len() as u64)
        .or_else(|| request.file_body.as_ref().map(|body| body.size_bytes))
        .unwrap_or_default();
    Ok(ExampleRequest {
        method: request.method.as_str().into(),
        url: url.to_string(),
        query,
        headers: safe_headers(effective_headers, &request.sensitive_headers),
        body_size_bytes,
        body_redacted: body_size_bytes > 0,
    })
}

fn safe_headers(headers: &[HttpHeader], sensitive_names: &[String]) -> Vec<ExampleHeader> {
    headers
        .iter()
        .map(|header| {
            let redacted = sensitive_names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&header.name))
                || is_sensitive_header_name(&header.name);
            ExampleHeader {
                name: header.name.clone(),
                value: if redacted {
                    "[redacted]".into()
                } else {
                    String::from_utf8_lossy(&header.value).into_owned()
                },
                redacted,
            }
        })
        .collect()
}

fn is_sensitive_header_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "authorization",
        "cookie",
        "token",
        "secret",
        "password",
        "api-key",
    ]
    .iter()
    .any(|marker| name.contains(marker))
}

fn response_media_type(headers: &[HttpHeader]) -> Option<String> {
    headers
        .iter()
        .rev()
        .find(|header| header.name.eq_ignore_ascii_case("content-type"))
        .map(|header| String::from_utf8_lossy(&header.value).into_owned())
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|value| !value.is_empty())
}

fn is_textual_media_type(media_type: Option<&str>) -> bool {
    media_type.is_some_and(|value| {
        value.starts_with("text/")
            || value == "application/json"
            || value == "application/xml"
            || value == "application/javascript"
            || value.ends_with("+json")
            || value.ends_with("+xml")
    })
}

fn validated_collection_path(collection_path: &Path, request_id: &str) -> Result<PathBuf, String> {
    let collection_path = fs::canonicalize(collection_path)
        .map_err(|error| format!("{}: {error}", collection_path.display()))?;
    workspace::load_collection_request(&collection_path, request_id)?;
    Ok(collection_path)
}

fn examples_request_root(
    collection_path: &Path,
    request_id: &str,
    create: bool,
) -> Result<PathBuf, String> {
    let examples_root = collection_path.join(EXAMPLES_DIRECTORY);
    if create {
        match fs::symlink_metadata(&examples_root) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("examples directory must not be a symlink".into());
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err("examples path is not a directory".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&examples_root)
                    .map_err(|error| format!("{}: {error}", examples_root.display()))?;
            }
            Err(error) => return Err(format!("{}: {error}", examples_root.display())),
        }
    } else {
        match fs::symlink_metadata(&examples_root) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("examples directory must not be a symlink".into());
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err("examples path is not a directory".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(examples_root.join(request_id));
            }
            Err(error) => return Err(format!("{}: {error}", examples_root.display())),
        }
    }
    let resolved_examples_root = fs::canonicalize(&examples_root)
        .map_err(|error| format!("{}: {error}", examples_root.display()))?;
    if !resolved_examples_root.starts_with(collection_path) {
        return Err("examples directory escapes the collection".into());
    }
    let request_root = resolved_examples_root.join(request_id);
    if create {
        match fs::symlink_metadata(&request_root) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("request examples directory must not be a symlink".into());
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err("request examples path is not a directory".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&request_root)
                    .map_err(|error| format!("{}: {error}", request_root.display()))?;
            }
            Err(error) => return Err(format!("{}: {error}", request_root.display())),
        }
    } else {
        match fs::symlink_metadata(&request_root) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("request examples directory must not be a symlink".into());
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err("request examples path is not a directory".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", request_root.display())),
        }
    }
    Ok(request_root)
}

fn read_example_index(request_root: &Path, request_id: &str) -> Result<ExampleIndex, String> {
    let index_path = request_root.join(INDEX_FILE);
    if let Ok(metadata) = fs::symlink_metadata(&index_path)
        && (metadata.file_type().is_symlink() || !metadata.is_file())
    {
        return Err("response example index must be a regular file".into());
    }
    let index = match fs::read(&index_path) {
        Ok(bytes) => {
            let value: serde_json::Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{}: {error}", index_path.display()))?;
            if value
                .get("schema_version")
                .and_then(serde_json::Value::as_u64)
                != Some(1)
            {
                let version = value
                    .get("schema_version")
                    .map_or("missing".to_owned(), ToString::to_string);
                return Err(format!(
                    "{} has unsupported schema_version `{version}`; expected 1",
                    index_path.display()
                ));
            }
            serde_json::from_value::<ExampleIndex>(value)
                .map_err(|error| format!("{}: {error}", index_path.display()))?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ExampleIndex::empty(request_id));
        }
        Err(error) => return Err(format!("{}: {error}", index_path.display())),
    };
    if index.kind != "response_example_index" || index.request_id != request_id {
        return Err(format!(
            "{} has an invalid example index",
            index_path.display()
        ));
    }
    let mut unique_ids = std::collections::HashSet::new();
    for id in &index.example_ids {
        validate_example_id(id)?;
        if !unique_ids.insert(id) {
            return Err(format!(
                "{} contains a duplicate example ID",
                index_path.display()
            ));
        }
    }
    if index
        .default_example_id
        .as_ref()
        .is_some_and(|id| !unique_ids.contains(id))
    {
        return Err(format!(
            "{} has an invalid default example ID",
            index_path.display()
        ));
    }
    Ok(index)
}

fn write_example_index(request_root: &Path, index: &ExampleIndex) -> Result<(), String> {
    let value = serde_json::to_value(index).map_err(|error| error.to_string())?;
    workspace::atomic_write_json(&request_root.join(INDEX_FILE), &value)
}

fn read_example(
    request_root: &Path,
    request_id: &str,
    example_id: &str,
) -> Result<ResponseExample, String> {
    validate_example_id(example_id)?;
    let example_root = request_root.join(example_id);
    let root_metadata = fs::symlink_metadata(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err("response example path must be a real directory".into());
    }
    let example_path = example_root.join(EXAMPLE_FILE);
    let file_metadata = fs::symlink_metadata(&example_path)
        .map_err(|error| format!("{}: {error}", example_path.display()))?;
    if file_metadata.file_type().is_symlink() || !file_metadata.is_file() {
        return Err("response example metadata must be a regular file".into());
    }
    let bytes =
        fs::read(&example_path).map_err(|error| format!("{}: {error}", example_path.display()))?;
    let example = serde_json::from_slice::<ResponseExample>(&bytes)
        .map_err(|error| format!("{}: {error}", example_path.display()))?;
    if example.id != example_id || example.request_id != request_id {
        return Err(format!(
            "{} has a mismatched example ID or request ID",
            example_path.display()
        ));
    }
    Ok(example)
}

fn validate_example_id(example_id: &str) -> Result<(), String> {
    let parsed = uuid::Uuid::parse_str(example_id)
        .map_err(|_| format!("invalid response example ID `{example_id}`"))?;
    if parsed.to_string() != example_id {
        return Err(format!("invalid response example ID `{example_id}`"));
    }
    Ok(())
}

fn safe_asset_path(
    collection_path: &Path,
    request_id: &str,
    example_id: &str,
    file: &str,
) -> Result<PathBuf, String> {
    validate_example_id(example_id)?;
    let relative = safe_asset_relative_path(file)?;
    let example_root = collection_path
        .join(EXAMPLES_DIRECTORY)
        .join(request_id)
        .join(example_id);
    let root_metadata = fs::symlink_metadata(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err("response example path must be a real directory".into());
    }
    let mut path = example_root.clone();
    for component in relative.components() {
        path.push(component);
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() {
            return Err("response example assets cannot contain symlinks".into());
        }
    }
    if !fs::metadata(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .is_file()
    {
        return Err("response example body asset must be a regular file".into());
    }
    let resolved_root = fs::canonicalize(&example_root)
        .map_err(|error| format!("{}: {error}", example_root.display()))?;
    let asset_path = resolved_root.join(relative);
    let resolved_asset = fs::canonicalize(&asset_path)
        .map_err(|error| format!("{}: {error}", asset_path.display()))?;
    if !resolved_asset.starts_with(&resolved_root) {
        return Err("response example asset escapes its example directory".into());
    }
    Ok(resolved_asset)
}

fn safe_asset_relative_path(file: &str) -> Result<&Path, String> {
    let relative = Path::new(file);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!("unsafe response example asset path `{file}`"));
    }
    Ok(relative)
}

fn write_atomic_response_body(
    path: &Path,
    body: &crate::ResponseBody,
) -> Result<(String, u64), String> {
    let temp_path = path.with_extension(format!("bin.{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .map_err(|error| format!("{}: {error}", temp_path.display()))?;
        let size_bytes = body
            .write_to(&mut file)
            .map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        let (sha256, verified_size) = sha256_file(&temp_path)?;
        if verified_size != size_bytes {
            return Err("response body changed while it was being saved".into());
        }
        fs::rename(&temp_path, path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok((sha256, size_bytes))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

fn sha256_digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    let mut file = fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size = size.saturating_add(read as u64);
    }
    Ok((format!("{:x}", hasher.finalize()), size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        HttpMethod, NameValue, SavedRequest, SavedRequestBody, create_collection,
        load_collection_request, open_or_create_workspace, save_collection_request,
    };

    fn draft(
        name: &str,
        variant: ResponseExampleVariant,
        make_default: bool,
        acknowledge_response_body_secrets: bool,
    ) -> ResponseExampleDraft {
        ResponseExampleDraft {
            name: name.into(),
            description: String::new(),
            tags: Vec::new(),
            variant,
            environment_id: None,
            make_default,
            acknowledge_response_body_secrets,
        }
    }

    fn fixture() -> (PathBuf, PathBuf, HttpRequest, HttpResponse) {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-response-example-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = fs::remove_dir_all(&root);
        let workspace = open_or_create_workspace(&root).unwrap();
        let collection = create_collection(&workspace.root, "Examples").unwrap();
        let mut request = SavedRequest {
            id: "request-one".into(),
            name: "Get account".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://example.test/users".into(),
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
        request
            .query_params
            .push(NameValue::new("api_key", "private"));
        request.headers.push(NameValue::new("X-Trace", "trace-id"));
        save_collection_request(&collection.path, &request, None).unwrap();
        let mut effective_request = HttpRequest::new(
            HttpMethod::Get,
            "https://user:pass@example.test/users?token=private",
        );
        effective_request
            .query
            .push(NameValue::new("api_key", "private"));
        effective_request.sensitive_headers.push("x-secret".into());
        let response = HttpResponse {
            status: 200,
            reason: Some("OK".into()),
            version: "HTTP/1.1".into(),
            headers: vec![
                HttpHeader::new("Content-Type", b"application/json; charset=utf-8".to_vec()),
                HttpHeader::new("Set-Cookie", b"session=private".to_vec()),
            ],
            request_headers: vec![
                HttpHeader::new("X-Trace", b"trace-id".to_vec()),
                HttpHeader::new("X-Secret", b"private".to_vec()),
            ],
            body: br#"{"name":"Ada"}"#.to_vec().into(),
            elapsed: std::time::Duration::from_millis(17),
            timing: Default::default(),
            final_url: "https://example.test/users".into(),
            redirect_chain: vec![],
            warnings: Vec::new(),
        };
        (root, collection.path, effective_request, response)
    }

    #[test]
    fn response_example_scan_checks_tracked_text_and_binary_body_without_returning_values() {
        let (root, _, request, mut response) = fixture();
        let secret_url = "mongodb://pocketfox:long-password@db.example.test/app";
        response.body = format!(r#"{{"connection":"{secret_url}"}}"#)
            .into_bytes()
            .into();
        let mut metadata = draft("Example", ResponseExampleVariant::Success, false, true);
        metadata.description = secret_url.into();

        let findings =
            scan_response_example_secret_leaks(&metadata, &request, &response, &[]).unwrap();

        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].path, "$/description");
        assert_eq!(findings[1].path, "$/response/body");
        assert!(
            !format!("{findings:?}").contains("long-password"),
            "findings must not include matched response data"
        );

        response.body = b"\0\x01binary-secret\xff".to_vec().into();
        let findings = scan_response_example_secret_leaks(
            &metadata,
            &request,
            &response,
            &["binary-secret".into()],
        )
        .unwrap();
        assert!(findings.iter().any(|finding| {
            finding.rule_id == "known-secret"
                && finding.path == "$/response/body"
                && (finding.start, finding.end) == (2, 15)
        }));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn response_example_scan_inspects_file_backed_body_without_full_read() {
        use std::io::Write;

        let (root, _, request, mut response) = fixture();
        let mut writer = crate::response_body::ResponseBodyWriter::new(0);
        writer.write_all(b"prefix-secret-suffix").unwrap();
        response.body = writer.finish().unwrap();
        assert!(response.body.is_file_backed());

        let findings = scan_response_example_secret_leaks(
            &draft("Example", ResponseExampleVariant::Success, false, true),
            &request,
            &response,
            &["secret".into()],
        )
        .unwrap();

        assert!(findings.iter().any(|finding| {
            finding.path == "$/response/body"
                && finding.rule_id == "known-secret"
                && (finding.start, finding.end) == (7, 13)
        }));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn metadata_update_scan_checks_existing_example_body_and_new_metadata() {
        let (root, collection, request, mut response) = fixture();
        response.body = b"\0binary-secret\xff".to_vec().into();
        let original = save_response_example(
            &collection,
            "request-one",
            &draft("Example", ResponseExampleVariant::Success, false, true),
            &request,
            &response,
        )
        .unwrap();
        let updated = ResponseExampleMetadataDraft {
            name: "Example".into(),
            description: "mongodb://pocketfox:long-password@db.example.test/app".into(),
            tags: Vec::new(),
            variant: ResponseExampleVariant::Success,
            environment_id: None,
        };

        let findings = scan_response_example_metadata_update_secret_leaks(
            &collection,
            "request-one",
            &original.id,
            &updated,
            &["binary-secret".into()],
        )
        .unwrap();

        assert_eq!(findings.len(), 2);
        assert!(
            findings
                .iter()
                .any(|finding| finding.path == "$/description")
        );
        assert!(findings.iter().any(|finding| {
            finding.path == "$/response/body" && finding.rule_id == "known-secret"
        }));
        assert!(!format!("{findings:?}").contains("long-password"));
        assert!(!format!("{findings:?}").contains("binary-secret"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_an_unsupported_index_version_before_reading_its_payload() {
        let (root, collection, _, _) = fixture();
        let index_path = collection
            .join(EXAMPLES_DIRECTORY)
            .join("request-one")
            .join(INDEX_FILE);
        fs::create_dir_all(index_path.parent().unwrap()).unwrap();
        fs::write(
            &index_path,
            r#"{"kind":"response_example_index","schema_version":2,"request_id":"request-one","example_ids":{}}"#,
        )
        .unwrap();

        let error = list_response_examples(&collection, "request-one").unwrap_err();

        assert!(error.contains("unsupported schema_version `2`; expected 1"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saves_lists_and_loads_example_with_redacted_request_and_response_headers() {
        let (root, collection, request, response) = fixture();
        let mut example_draft = draft("Success", ResponseExampleVariant::Success, true, true);
        example_draft.description = "Typical response".into();
        example_draft.environment_id = Some("staging".into());
        let example = save_response_example(
            &collection,
            "request-one",
            &example_draft,
            &request,
            &response,
        )
        .unwrap();

        assert_eq!(
            example.response.body,
            ExampleBody::InlineText {
                text: r#"{"name":"Ada"}"#.into()
            }
        );
        assert!(!example.request.url.contains("user:pass@"));
        assert!(!example.request.url.contains("private"));
        assert!(example.request.query.iter().all(|field| field.redacted));
        assert!(
            example
                .request
                .headers
                .iter()
                .any(|field| field.name == "X-Secret" && field.redacted)
        );
        assert!(
            example
                .response
                .headers
                .iter()
                .any(|field| field.name == "Set-Cookie" && field.redacted)
        );
        let serialized_example = serde_json::to_string(&example).unwrap();
        assert!(!serialized_example.contains("private"));
        assert!(!serialized_example.contains("user:pass"));
        assert_eq!(
            read_response_example_body(&collection, "request-one", &example.id).unwrap(),
            response.body.read_all().unwrap()
        );
        let listed = list_response_examples(&collection, "request-one").unwrap();
        assert_eq!(listed, std::slice::from_ref(&example));
        assert!(
            load_response_example(&collection, "request-one", &example.id)
                .unwrap()
                .is_default
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saved_example_survives_clearing_execution_history() {
        let (root, collection, request, response) = fixture();
        let collection_id = collection
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap();
        let example = save_response_example(
            &collection,
            "request-one",
            &draft(
                "Persistent example",
                ResponseExampleVariant::Success,
                false,
                true,
            ),
            &request,
            &response,
        )
        .unwrap();
        crate::record_execution_history(
            &root,
            collection_id,
            "request-one",
            crate::ExecutionHistorySummary {
                execution_id: "run-one".into(),
                executed_at: "2026-11-24T00:00:00.000Z".into(),
                environment_id: None,
                duration_ms: Some(17),
                result: crate::ExecutionHistoryResult::Response,
                status_code: Some(response.status),
                size_bytes: response.body.len(),
            },
        )
        .unwrap();

        crate::clear_execution_history(&root, Some(collection_id), Some("request-one")).unwrap();

        assert!(
            crate::list_execution_history(&root, Some(collection_id), Some("request-one"))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            load_response_example(&collection, "request-one", &example.id).unwrap(),
            example
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn binary_body_is_an_asset_and_checksum_is_verified() {
        let (root, collection, request, mut response) = fixture();
        response.headers[0] = HttpHeader::new("Content-Type", b"application/octet-stream".to_vec());
        response.body = vec![0, 255, 1, 2].into();
        let example = save_response_example(
            &collection,
            "request-one",
            &draft("Binary", ResponseExampleVariant::Error, false, true),
            &request,
            &response,
        )
        .unwrap();
        assert!(matches!(example.response.body, ExampleBody::Asset { .. }));
        let body = read_response_example_body(&collection, "request-one", &example.id).unwrap();
        assert_eq!(body, response.body.read_all().unwrap());
        let asset = collection
            .join("examples/request-one")
            .join(&example.id)
            .join("body.bin");
        fs::write(&asset, b"tampered").unwrap();
        assert!(
            read_response_example_body(&collection, "request-one", &example.id)
                .unwrap_err()
                .contains("integrity check")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_binary_example_removes_its_body_asset_and_clears_default_index() {
        let (root, collection, request, mut response) = fixture();
        response.headers[0] = HttpHeader::new("Content-Type", b"application/octet-stream".to_vec());
        response.body = vec![0, 255, 1, 2].into();
        let example = save_response_example(
            &collection,
            "request-one",
            &draft("Binary", ResponseExampleVariant::Error, true, true),
            &request,
            &response,
        )
        .unwrap();
        let example_root = collection.join("examples/request-one").join(&example.id);
        let body_asset = example_root.join("body.bin");
        let index_path = collection.join("examples/request-one/index.json");
        assert!(body_asset.is_file());

        delete_response_example(&collection, "request-one", &example.id).unwrap();

        assert!(!example_root.exists());
        assert!(!body_asset.exists());
        let index: serde_json::Value =
            serde_json::from_slice(&fs::read(index_path).unwrap()).unwrap();
        assert_eq!(index["example_ids"], serde_json::json!([]));
        assert!(index["default_example_id"].is_null());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn save_requires_secret_review_and_default_changes_are_explicit() {
        let (root, collection, request, response) = fixture();
        assert!(
            save_response_example(
                &collection,
                "request-one",
                &draft("First", ResponseExampleVariant::Success, true, false),
                &request,
                &response,
            )
            .unwrap_err()
            .contains("inspect the response body")
        );

        let first = save_response_example(
            &collection,
            "request-one",
            &draft("First", ResponseExampleVariant::Success, true, true),
            &request,
            &response,
        )
        .unwrap();
        assert!(
            save_response_example(
                &collection,
                "request-one",
                &draft("Second", ResponseExampleVariant::Error, true, true),
                &request,
                &response,
            )
            .is_err()
        );
        let second = save_response_example(
            &collection,
            "request-one",
            &draft("Second", ResponseExampleVariant::Error, false, true),
            &request,
            &response,
        )
        .unwrap();
        set_response_example_default(&collection, "request-one", Some(&second.id)).unwrap();
        assert!(
            load_response_example(&collection, "request-one", &second.id)
                .unwrap()
                .is_default
        );
        delete_response_example(&collection, "request-one", &second.id).unwrap();
        assert!(
            !load_response_example(&collection, "request-one", &first.id)
                .unwrap()
                .is_default
        );
        assert_eq!(
            list_response_examples(&collection, "request-one")
                .unwrap()
                .len(),
            1
        );
        let _ = load_collection_request(&collection, "request-one").unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn updating_example_preserves_identity_default_and_replaces_body_atomically() {
        let (root, collection, request, mut response) = fixture();
        let original = save_response_example(
            &collection,
            "request-one",
            &draft("Original", ResponseExampleVariant::Success, true, true),
            &request,
            &response,
        )
        .unwrap();
        response.status = 201;
        response.body = br#"{"name":"Grace"}"#.to_vec().into();
        let updated = update_response_example(
            &collection,
            "request-one",
            &original.id,
            &draft("Renamed", ResponseExampleVariant::Error, false, true),
            &request,
            &response,
        )
        .unwrap();

        assert_eq!(updated.id, original.id);
        assert_eq!(updated.created_at_unix_ms, original.created_at_unix_ms);
        assert_eq!(updated.name, "Renamed");
        assert!(updated.is_default);
        assert_eq!(updated.response.status, 201);
        assert_eq!(
            read_response_example_body(&collection, "request-one", &updated.id).unwrap(),
            response.body.read_all().unwrap()
        );
        let entries = fs::read_dir(collection.join("examples/request-one"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(
            entries
                .iter()
                .all(|name| !name.contains(".backup-") && !name.contains(".update-"))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn updating_binary_example_replaces_and_rechecks_its_asset() {
        let (root, collection, request, mut response) = fixture();
        response.headers[0] = HttpHeader::new("Content-Type", b"application/octet-stream".to_vec());
        response.body = vec![0, 1, 2].into();
        let original = save_response_example(
            &collection,
            "request-one",
            &draft("Binary", ResponseExampleVariant::Success, false, true),
            &request,
            &response,
        )
        .unwrap();
        response.body = vec![3, 4, 5, 6].into();
        let updated = update_response_example(
            &collection,
            "request-one",
            &original.id,
            &draft("Binary", ResponseExampleVariant::Success, false, true),
            &request,
            &response,
        )
        .unwrap();

        assert_ne!(original.response.body, updated.response.body);
        assert_eq!(
            read_response_example_body(&collection, "request-one", &updated.id).unwrap(),
            response.body.read_all().unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn metadata_updates_preserve_request_response_body_and_default() {
        let (root, collection, request, mut response) = fixture();
        response.headers[0] = HttpHeader::new("Content-Type", b"application/octet-stream".to_vec());
        response.body = vec![0, 1, 2, 255].into();
        let original = save_response_example(
            &collection,
            "request-one",
            &draft("Original", ResponseExampleVariant::Success, true, true),
            &request,
            &response,
        )
        .unwrap();
        save_response_example(
            &collection,
            "request-one",
            &draft("Sibling", ResponseExampleVariant::Error, false, true),
            &request,
            &response,
        )
        .unwrap();
        let metadata = ResponseExampleMetadataDraft {
            name: "  Updated  ".into(),
            description: "  Updated description  ".into(),
            tags: vec![" smoke ".into(), "Smoke".into(), "docs".into()],
            variant: ResponseExampleVariant::Error,
            environment_id: Some("production".into()),
        };

        let updated =
            update_response_example_metadata(&collection, "request-one", &original.id, &metadata)
                .unwrap();

        assert_eq!(updated.id, original.id);
        assert_eq!(updated.created_at_unix_ms, original.created_at_unix_ms);
        assert_eq!(updated.name, "Updated");
        assert_eq!(updated.description, "Updated description");
        assert_eq!(updated.tags, ["smoke", "docs"]);
        assert_eq!(updated.variant, ResponseExampleVariant::Error);
        assert_eq!(updated.environment_id.as_deref(), Some("production"));
        assert!(updated.is_default);
        assert_eq!(updated.request, original.request);
        assert_eq!(updated.response, original.response);
        assert_eq!(
            read_response_example_body(&collection, "request-one", &updated.id).unwrap(),
            response.body.read_all().unwrap()
        );
        assert!(
            update_response_example_metadata(
                &collection,
                "request-one",
                &updated.id,
                &ResponseExampleMetadataDraft {
                    name: " sibling ".into(),
                    description: String::new(),
                    tags: Vec::new(),
                    variant: ResponseExampleVariant::Success,
                    environment_id: None,
                },
            )
            .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tag_only_update_checks_preview_state_and_preserves_response_snapshot() {
        let (root, collection, request, response) = fixture();
        let mut example_draft = draft("Tagged", ResponseExampleVariant::Success, false, true);
        example_draft.tags = vec!["old".into()];
        let example = save_response_example(
            &collection,
            "request-one",
            &example_draft,
            &request,
            &response,
        )
        .unwrap();

        let updated = super::update_response_example_tags(
            &collection,
            "request-one",
            &example.id,
            &["old".into()],
            &[" smoke ".into(), "Smoke".into()],
        )
        .unwrap();
        assert_eq!(updated.tags, ["smoke"]);
        assert_eq!(updated.request, example.request);
        assert_eq!(updated.response, example.response);
        assert!(
            super::update_response_example_tags(
                &collection,
                "request-one",
                &example.id,
                &["old".into()],
                &["stale".into()],
            )
            .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copying_example_assigns_a_new_identity_without_copying_default_status() {
        let (root, collection, request, response) = fixture();
        let original = save_response_example(
            &collection,
            "request-one",
            &draft("Original", ResponseExampleVariant::Success, true, true),
            &request,
            &response,
        )
        .unwrap();

        let copied =
            copy_response_example(&collection, "request-one", &original.id, "Copied").unwrap();

        assert_ne!(copied.id, original.id);
        assert_eq!(copied.name, "Copied");
        assert_eq!(copied.description, original.description);
        assert_eq!(copied.variant, original.variant);
        assert_eq!(copied.environment_id, original.environment_id);
        assert!(!copied.is_default);
        assert_eq!(copied.request, original.request);
        assert_eq!(copied.response, original.response);
        assert_eq!(
            read_response_example_body(&collection, "request-one", &copied.id).unwrap(),
            response.body.read_all().unwrap()
        );
        assert!(
            copy_response_example(&collection, "request-one", &original.id, " oRiGiNaL ")
                .unwrap_err()
                .contains("already exists")
        );
        let examples = list_response_examples(&collection, "request-one").unwrap();
        assert_eq!(
            examples
                .iter()
                .map(|example| example.id.as_str())
                .collect::<Vec<_>>(),
            vec![original.id.as_str(), copied.id.as_str()]
        );
        assert!(examples[0].is_default);
        assert!(!examples[1].is_default);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copying_binary_example_creates_an_independent_verified_asset() {
        let (root, collection, request, mut response) = fixture();
        response.headers[0] = HttpHeader::new("Content-Type", b"application/octet-stream".to_vec());
        response.body = vec![0, 1, 2, 255].into();
        let original = save_response_example(
            &collection,
            "request-one",
            &draft("Binary", ResponseExampleVariant::Error, false, true),
            &request,
            &response,
        )
        .unwrap();

        let copied =
            copy_response_example(&collection, "request-one", &original.id, "Binary copy").unwrap();

        let ExampleBody::Asset {
            file: original_file,
            sha256: original_hash,
            ..
        } = &original.response.body
        else {
            panic!("binary response should use a body asset");
        };
        let ExampleBody::Asset {
            file: copied_file,
            sha256: copied_hash,
            ..
        } = &copied.response.body
        else {
            panic!("copied binary response should use a body asset");
        };
        assert_eq!(original_file, copied_file);
        assert_eq!(original_hash, copied_hash);
        let original_asset = collection
            .join("examples/request-one")
            .join(&original.id)
            .join(original_file);
        let copied_asset = collection
            .join("examples/request-one")
            .join(&copied.id)
            .join(copied_file);
        assert_ne!(original_asset, copied_asset);
        assert!(original_asset.is_file() && copied_asset.is_file());
        assert_eq!(
            read_response_example_body(&collection, "request-one", &copied.id).unwrap(),
            response.body.read_all().unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn reading_binary_example_rejects_symlink_body_assets() {
        use std::os::unix::fs::symlink;

        let (root, collection, request, mut response) = fixture();
        response.headers[0] = HttpHeader::new("Content-Type", b"application/octet-stream".to_vec());
        response.body = vec![1, 2, 3, 4].into();
        let example = save_response_example(
            &collection,
            "request-one",
            &draft("Binary", ResponseExampleVariant::Error, false, true),
            &request,
            &response,
        )
        .unwrap();
        let example_root = collection.join("examples/request-one").join(&example.id);
        fs::remove_file(example_root.join("body.bin")).unwrap();
        let external = root.join("outside.bin");
        let mut external_file = fs::File::create(&external).unwrap();
        response.body.write_to(&mut external_file).unwrap();
        symlink(&external, example_root.join("body.bin")).unwrap();

        let error =
            read_response_example_body(&collection, "request-one", &example.id).unwrap_err();
        assert!(error.contains("symlink"));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn reading_example_rejects_symlink_example_directories() {
        use std::os::unix::fs::symlink;

        let (root, collection, request, response) = fixture();
        let example = save_response_example(
            &collection,
            "request-one",
            &draft("Example", ResponseExampleVariant::Success, false, true),
            &request,
            &response,
        )
        .unwrap();
        let example_root = collection.join("examples/request-one").join(&example.id);
        let external = root.join("outside-example");
        fs::rename(&example_root, &external).unwrap();
        symlink(&external, &example_root).unwrap();

        let error = list_response_examples(&collection, "request-one").unwrap_err();
        assert!(error.contains("real directory"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manually_created_example_stores_user_supplied_response_without_execution() {
        let (root, collection, request, _) = fixture();
        let response = ManualExampleResponseDraft {
            status: 422,
            reason: Some("Unprocessable Entity".into()),
            version: " HTTP/2 ".into(),
            headers: vec![HttpHeader::new(
                "Content-Type",
                b"application/json; charset=utf-8".to_vec(),
            )],
            body: br#"{"error":"invalid input"}"#.to_vec(),
        };
        let mut example_draft = draft("Manual error", ResponseExampleVariant::Error, false, true);
        example_draft.description = "Edited by hand".into();

        let example = create_manual_response_example(
            &collection,
            "request-one",
            &example_draft,
            &request,
            &response,
        )
        .unwrap();

        assert_eq!(example.name, "Manual error");
        assert_eq!(example.response.status, 422);
        assert_eq!(
            example.response.reason.as_deref(),
            Some("Unprocessable Entity")
        );
        assert_eq!(example.response.version, "HTTP/2");
        assert_eq!(example.response.elapsed_ms, 0);
        assert_eq!(
            read_response_example_body(&collection, "request-one", &example.id).unwrap(),
            response.body
        );
        assert!(
            create_manual_response_example(
                &collection,
                "request-one",
                &draft("Unreviewed", ResponseExampleVariant::Error, false, false),
                &request,
                &response,
            )
            .unwrap_err()
            .contains("inspect the response body")
        );
        fs::remove_dir_all(root).unwrap();
    }
}

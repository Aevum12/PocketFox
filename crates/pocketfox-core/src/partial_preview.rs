use crate::{HttpRequestDraft, RequestBodyDraft};
use serde::Serialize;

const MASKED: &str = "••••••";

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PartialRequestPlan {
    pub method: String,
    pub url: String,
    pub query: Vec<PartialPlanField>,
    pub headers: Vec<PartialPlanField>,
    pub authorization: Option<String>,
    pub body: PartialPlanBody,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PartialPlanField {
    pub name: String,
    pub value: String,
    pub redacted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PartialPlanBody {
    pub mode: &'static str,
    pub source_size_bytes: Option<u64>,
    pub file_parts: usize,
    pub file_references: Vec<String>,
    pub file_metadata: Vec<PartialPlanFileMetadata>,
    pub preview_text: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PartialPlanFileMetadata {
    pub reference: String,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    pub warning: Option<String>,
}

impl PartialRequestPlan {
    /// Builds a best-effort plan from editor input when normal request preparation fails.
    /// Query values and configured sensitive header values stay hidden unless explicitly revealed.
    pub fn from_draft(
        draft: &HttpRequestDraft,
        additional_sensitive_headers: &[String],
        reveal_values: bool,
    ) -> Self {
        let (url, embedded_query) = split_url_query(&draft.url);
        let query_fields: Vec<(String, String)> = if let Some(query) = embedded_query {
            query
        } else {
            draft
                .query_params
                .iter()
                .filter(|field| field.enabled && !field.name.is_empty())
                .map(|field| (field.name.clone(), field.value.clone()))
                .collect()
        };
        let query = query_fields
            .into_iter()
            .map(|(name, value)| PartialPlanField {
                name,
                value: if reveal_values { value } else { MASKED.into() },
                redacted: !reveal_values,
            })
            .collect();
        let headers = draft
            .headers
            .iter()
            .filter(|field| field.enabled && !field.name.is_empty())
            .map(|field| {
                let redacted = !reveal_values
                    && (is_builtin_sensitive_header(&field.name)
                        || additional_sensitive_headers
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(&field.name))
                        || looks_sensitive(&field.name));
                PartialPlanField {
                    name: field.name.clone(),
                    value: if redacted {
                        MASKED.into()
                    } else {
                        field.value.clone()
                    },
                    redacted,
                }
            })
            .collect();
        let body = partial_body(&draft.body, reveal_values);
        let authorization = authorization_name(&draft.authorization);

        Self {
            method: draft.method.trim().to_ascii_uppercase(),
            url,
            query,
            headers,
            authorization,
            body,
        }
    }

    /// Explicitly resolves and hashes referenced files without loading their contents into memory.
    pub fn with_file_checksums(
        mut self,
        workspace_root: impl AsRef<std::path::Path>,
        collection_path: impl AsRef<std::path::Path>,
    ) -> Self {
        let mut results = std::collections::HashMap::new();
        for file in &self.body.file_metadata {
            let Some(reference) = parse_file_reference(&file.reference) else {
                continue;
            };
            results.entry(file.reference.clone()).or_insert_with(|| {
                crate::resolve_request_file(&workspace_root, &collection_path, &reference).and_then(
                    |resolved| {
                        crate::assets::sha256_file(&resolved.path)
                            .map_err(|error| format!("could not calculate SHA-256: {error}"))
                    },
                )
            });
        }
        for file in &mut self.body.file_metadata {
            match results.get(&file.reference) {
                Some(Ok((size, hash))) => {
                    file.size_bytes = Some(*size);
                    file.sha256 = Some(hash.clone());
                }
                Some(Err(error)) => file.warning = Some(error.clone()),
                None => {}
            }
        }
        self
    }
}

impl std::fmt::Display for PartialRequestPlan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(formatter, "{} {}", self.method, self.url)?;
        for field in &self.query {
            writeln!(formatter, "query {}: {}", field.name, field.value)?;
        }
        for field in &self.headers {
            writeln!(formatter, "header {}: {}", field.name, field.value)?;
        }
        if let Some(authorization) = &self.authorization {
            writeln!(formatter, "authorization: {authorization} (not prepared)")?;
        }
        write!(
            formatter,
            "body: {}{}{}",
            self.body.mode,
            self.body
                .source_size_bytes
                .map(|size| format!(" · {size} source bytes"))
                .unwrap_or_default(),
            if self.body.file_parts == 0 {
                String::new()
            } else {
                format!(" · {} file part(s)", self.body.file_parts)
            }
        )?;
        for reference in &self.body.file_references {
            let metadata = self
                .body
                .file_metadata
                .iter()
                .find(|metadata| metadata.reference == *reference);
            write!(formatter, "\nfile: {reference}")?;
            if let Some(size) = metadata.and_then(|metadata| metadata.size_bytes) {
                write!(formatter, " · {size} bytes")?;
            }
            if let Some(hash) = metadata.and_then(|metadata| metadata.sha256.as_deref()) {
                write!(formatter, " · SHA-256 {hash}")?;
            }
            if let Some(warning) = metadata.and_then(|metadata| metadata.warning.as_deref()) {
                write!(formatter, " · metadata unavailable: {warning}")?;
            }
        }
        if let Some(text) = &self.body.preview_text {
            write!(formatter, "\n{text}")?;
        }
        Ok(())
    }
}

fn split_url_query(input: &str) -> (String, Option<Vec<(String, String)>>) {
    let without_fragment = input.split_once('#').map_or(input, |(url, _)| url);
    let Some((base, query)) = without_fragment.split_once('?') else {
        return (mask_url_userinfo(without_fragment), None);
    };
    let fields = query
        .split('&')
        .filter(|field| !field.is_empty())
        .map(|field| {
            let (name, value) = field.split_once('=').unwrap_or((field, ""));
            (name.to_owned(), value.to_owned())
        })
        .collect();
    (mask_url_userinfo(base), Some(fields))
}

fn mask_url_userinfo(input: &str) -> String {
    let Some(scheme_end) = input.find("://") else {
        return input.to_owned();
    };
    let authority_start = scheme_end + 3;
    let authority_end = input[authority_start..]
        .find('/')
        .map_or(input.len(), |offset| authority_start + offset);
    let authority = &input[authority_start..authority_end];
    let Some(at) = authority.rfind('@') else {
        return input.to_owned();
    };
    format!(
        "{}{}{}{}",
        &input[..authority_start],
        MASKED,
        &input[authority_start + at..authority_end],
        &input[authority_end..]
    )
}

fn partial_body(body: &RequestBodyDraft, reveal_values: bool) -> PartialPlanBody {
    let (mode, source_size_bytes, file_references) = match body {
        RequestBodyDraft::None => ("empty", Some(0), Vec::new()),
        RequestBodyDraft::Raw { bytes, .. } => ("raw", Some(bytes.len() as u64), Vec::new()),
        RequestBodyDraft::RawText { text, .. } => ("raw", Some(text.len() as u64), Vec::new()),
        RequestBodyDraft::Json(text) => ("json", Some(text.len() as u64), Vec::new()),
        RequestBodyDraft::Xml(text) => ("xml", Some(text.len() as u64), Vec::new()),
        RequestBodyDraft::Html(text) => ("html", Some(text.len() as u64), Vec::new()),
        RequestBodyDraft::Text(text) => ("text", Some(text.len() as u64), Vec::new()),
        RequestBodyDraft::Graphql {
            document,
            variables,
            ..
        } => (
            "graphql",
            Some((document.len() + variables.len()) as u64),
            Vec::new(),
        ),
        RequestBodyDraft::FormUrlEncoded(fields) => (
            "form_urlencoded",
            Some(
                fields
                    .iter()
                    .filter(|field| field.enabled)
                    .map(|field| field.name.len() + field.value.len() + 1)
                    .sum::<usize>() as u64,
            ),
            Vec::new(),
        ),
        RequestBodyDraft::Multipart(fields) => (
            "multipart",
            None,
            fields
                .iter()
                .filter(|field| {
                    field.enabled && matches!(&field.value, crate::MultipartFieldValue::File { .. })
                })
                .filter_map(|field| match &field.value {
                    crate::MultipartFieldValue::File { reference, .. } => {
                        Some(file_reference_text(reference))
                    }
                    crate::MultipartFieldValue::Text(_) => None,
                })
                .collect(),
        ),
        RequestBodyDraft::BinaryFile { reference, .. } => (
            "binary_file",
            None,
            reference
                .as_ref()
                .map(file_reference_text)
                .into_iter()
                .collect(),
        ),
    };
    PartialPlanBody {
        mode,
        source_size_bytes,
        file_parts: file_references.len(),
        file_metadata: file_references
            .iter()
            .cloned()
            .map(|reference| PartialPlanFileMetadata {
                reference,
                size_bytes: None,
                sha256: None,
                warning: None,
            })
            .collect(),
        file_references,
        preview_text: reveal_values.then(|| visible_body_text(body)).flatten(),
    }
}

fn file_reference_text(reference: &crate::RequestFileReference) -> String {
    match reference {
        crate::RequestFileReference::Runtime { id } => format!("runtime reference {id}"),
        crate::RequestFileReference::CollectionAsset { path } => path.clone(),
    }
}

fn parse_file_reference(reference: &str) -> Option<crate::RequestFileReference> {
    if let Some(id) = reference.strip_prefix("runtime reference ") {
        Some(crate::RequestFileReference::Runtime { id: id.into() })
    } else {
        Some(crate::RequestFileReference::CollectionAsset {
            path: reference.into(),
        })
    }
}

fn visible_body_text(body: &RequestBodyDraft) -> Option<String> {
    match body {
        RequestBodyDraft::None | RequestBodyDraft::BinaryFile { .. } => None,
        RequestBodyDraft::Raw { bytes, .. } => String::from_utf8(bytes.clone()).ok(),
        RequestBodyDraft::RawText { text, .. }
        | RequestBodyDraft::Json(text)
        | RequestBodyDraft::Xml(text)
        | RequestBodyDraft::Html(text)
        | RequestBodyDraft::Text(text) => Some(text.clone()),
        RequestBodyDraft::Graphql {
            document,
            variables,
            ..
        } => Some(format!("{document}\n{variables}")),
        RequestBodyDraft::FormUrlEncoded(fields) => {
            let body = crate::prepare_request_body(body.clone());
            body.body
                .and_then(|body| String::from_utf8(body.0).ok())
                .or_else(|| {
                    Some(
                        fields
                            .iter()
                            .filter(|field| field.enabled)
                            .map(|field| format!("{}={}", field.name, field.value))
                            .collect::<Vec<_>>()
                            .join("&"),
                    )
                })
        }
        RequestBodyDraft::Multipart(fields) => Some(
            fields
                .iter()
                .filter(|field| field.enabled)
                .map(|field| match &field.value {
                    crate::MultipartFieldValue::Text(value) => {
                        format!("{}={value}", field.name)
                    }
                    crate::MultipartFieldValue::File { .. } => {
                        format!("{}=<file part>", field.name)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    }
}

fn authorization_name(authorization: &crate::AuthorizationDraft) -> Option<String> {
    match authorization {
        crate::AuthorizationDraft::None => None,
        crate::AuthorizationDraft::Bearer { .. } => Some("Bearer".into()),
        crate::AuthorizationDraft::Basic { .. } => Some("Basic".into()),
        crate::AuthorizationDraft::ApiKey { .. } => Some("API key".into()),
        crate::AuthorizationDraft::Custom { .. } => Some("Custom".into()),
        crate::AuthorizationDraft::Unsupported { kind, .. } => Some(kind.clone()),
    }
}

fn is_builtin_sensitive_header(name: &str) -> bool {
    [
        "authorization",
        "cookie",
        "cookie2",
        "proxy-authorization",
        "www-authenticate",
    ]
    .iter()
    .any(|sensitive| name.eq_ignore_ascii_case(sensitive))
}

fn looks_sensitive(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['_', '-'], "");
    [
        "authorization",
        "cookie",
        "token",
        "secret",
        "password",
        "apikey",
        "credential",
    ]
    .iter()
    .any(|marker| name.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::PartialRequestPlan;
    use crate::{AuthPlacement, AuthorizationDraft, HttpRequestDraft, NameValue, RequestBodyDraft};

    #[test]
    fn partial_plan_preserves_request_shape_and_redacts_values_by_default() {
        let draft = HttpRequestDraft {
            method: "post".into(),
            url: "https://api.example.test/items?tag=one&token=private#top".into(),
            path_params: Vec::new(),
            query_params: vec![NameValue::new("ignored", "no")],
            headers: vec![
                NameValue::new("Accept", "application/json"),
                NameValue::new("X-Api-Key", "header-secret"),
            ],
            authorization: AuthorizationDraft::ApiKey {
                name: "key".into(),
                value: "auth-secret".into(),
                placement: AuthPlacement::Header,
            },
            body: RequestBodyDraft::Json("body-secret".into()),
        };

        let plan = PartialRequestPlan::from_draft(&draft, &["X-Private".into()], false);

        assert_eq!(plan.method, "POST");
        assert_eq!(plan.url, "https://api.example.test/items");
        assert_eq!(plan.query.len(), 2);
        assert!(plan.query.iter().all(|field| field.redacted));
        assert_eq!(plan.headers[0].value, "application/json");
        assert!(plan.headers[1].redacted);
        assert_eq!(plan.authorization.as_deref(), Some("API key"));
        assert_eq!(plan.body.mode, "json");
        assert!(!format!("{plan:?}").contains("private"));
        assert!(!format!("{plan:?}").contains("header-secret"));
        assert!(!format!("{plan:?}").contains("auth-secret"));
        assert!(!format!("{plan:?}").contains("body-secret"));
    }

    #[test]
    fn partial_plan_masks_url_userinfo() {
        let draft = HttpRequestDraft {
            method: "GET".into(),
            url: "https://user:password@example.test/path?token=value".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        };

        let plan = PartialRequestPlan::from_draft(&draft, &[], false);

        assert_eq!(plan.url, "https://••••••@example.test/path");
        assert!(!format!("{plan:?}").contains("password"));
    }

    #[test]
    fn partial_plan_reveals_values_only_when_requested() {
        let draft = HttpRequestDraft {
            method: "GET".into(),
            url: "https://api.example.test/?q=value".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: vec![NameValue::new("Authorization", "secret")],
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Text("private body".into()),
        };

        let plan = PartialRequestPlan::from_draft(&draft, &[], true);

        assert_eq!(plan.query[0].value, "value");
        assert!(!plan.query[0].redacted);
        assert_eq!(plan.headers[0].value, "secret");
        assert!(!plan.headers[0].redacted);
        assert_eq!(plan.body.preview_text.as_deref(), Some("private body"));
    }

    #[test]
    fn partial_plan_retains_collection_file_references_without_reading_files() {
        let draft = HttpRequestDraft {
            method: "POST".into(),
            url: "https://api.example.test/upload".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::BinaryFile {
                reference: Some(crate::RequestFileReference::CollectionAsset {
                    path: "request-files/request-a/payload.bin".into(),
                }),
                content_type: "application/octet-stream".into(),
            },
        };

        let plan = PartialRequestPlan::from_draft(&draft, &[], false);

        assert_eq!(plan.body.mode, "binary_file");
        assert_eq!(plan.body.source_size_bytes, None);
        assert_eq!(
            plan.body.file_references,
            ["request-files/request-a/payload.bin"]
        );
    }

    #[test]
    fn partial_plan_file_enrichment_reports_size_and_sha256() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-partial-file-preview-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = root.join("collections/demo.pfox");
        let file = collection.join("request-files/request-a/payload.bin");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"abc").unwrap();
        let draft = HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::BinaryFile {
                reference: Some(crate::RequestFileReference::CollectionAsset {
                    path: "request-files/request-a/payload.bin".into(),
                }),
                content_type: "application/octet-stream".into(),
            },
        };

        let plan = PartialRequestPlan::from_draft(&draft, &[], false)
            .with_file_checksums(&root, &collection);

        assert_eq!(plan.body.file_metadata[0].size_bytes, Some(3));
        assert_eq!(
            plan.body.file_metadata[0].sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert!(format!("{plan}").contains("3 bytes · SHA-256 ba7816"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn partial_plan_file_enrichment_keeps_missing_reference_and_adds_warning() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-partial-missing-file-preview-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = root.join("collections/demo.pfox");
        std::fs::create_dir_all(&collection).unwrap();
        let draft = HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::BinaryFile {
                reference: Some(crate::RequestFileReference::CollectionAsset {
                    path: "request-files/missing/payload.bin".into(),
                }),
                content_type: "application/octet-stream".into(),
            },
        };

        let plan = PartialRequestPlan::from_draft(&draft, &[], false)
            .with_file_checksums(&root, &collection);

        assert_eq!(
            plan.body.file_metadata[0].reference,
            "request-files/missing/payload.bin"
        );
        assert!(plan.body.file_metadata[0].size_bytes.is_none());
        assert!(plan.body.file_metadata[0].sha256.is_none());
        assert!(plan.body.file_metadata[0].warning.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }
}

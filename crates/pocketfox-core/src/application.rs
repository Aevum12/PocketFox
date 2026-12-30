use crate::{
    auth::{AuthorizationDraft, prepare_authorization},
    body::{RequestBodyDraft, prepare_request_body_with_charset, resolve_multipart_request},
    charset::charset_from_content_type,
    error::{ApplicationError, RequestValidationError},
    http::HttpExecutor,
    model::{HttpHeader, HttpMethod, HttpRequest, HttpResponse, NameValue, RequestFileBody},
    query::parse_url_query,
    request_files::{MultipartFieldValue, RequestFileReference},
    variables::{VariableResolutionError, VariableScopes},
    workspace::{SavedRequest, SavedRequestBody},
};
use std::{collections::BTreeSet, path::Path};

#[derive(Debug)]
/// Client-neutral input for preparing one outgoing HTTP request.
pub struct HttpRequestDraft {
    /// HTTP method name; standard names are normalized to uppercase.
    pub method: String,
    /// Request URL, including any query string already entered in the URL field.
    pub url: String,
    /// Values for `:name` path segments in the URL; the placeholder stays in the saved URL.
    pub path_params: Vec<NameValue>,
    /// Ordered query fields used when the URL has no query string.
    pub query_params: Vec<NameValue>,
    /// Ordered request headers; disabled and unnamed fields are omitted.
    pub headers: Vec<NameValue>,
    /// Authentication settings to convert into request headers or query fields.
    pub authorization: AuthorizationDraft,
    /// Selected request body mode and its input.
    pub body: RequestBodyDraft,
}

#[derive(Debug)]
/// Prepared transport request plus warnings that clients may present before sending.
pub struct PreparedHttpRequest {
    /// Request ready for transport and later validation.
    pub request: HttpRequest,
    /// Source of each request header, aligned with `request.headers`.
    pub header_origins: Vec<crate::HeaderOrigin>,
    /// URL before path variables are substituted, for safe previews.
    pub url_template: String,
    /// Warning for invalid structured body text such as malformed JSON.
    pub body_validation_warning: Option<String>,
    /// Warning when an explicit Content-Type differs from the body recommendation.
    pub content_type_warning: Option<String>,
    /// Non-blocking warnings for file-backed request bodies above the workspace policy limit.
    pub large_file_warnings: Vec<crate::RequestFileWarning>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestVariableDiagnostic {
    pub entity_path: Option<String>,
    pub field_path: String,
    pub error: VariableResolutionError,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RequestPreparationError {
    VariableResolution(Vec<RequestVariableDiagnostic>),
    Other(String),
}

impl std::fmt::Display for RequestPreparationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::VariableResolution(errors) => {
                write!(formatter, "variable resolution failed:")?;
                for error in errors {
                    write!(formatter, "\n- {}: {}", error.field_path, error.error)?;
                }
                Ok(())
            }
            Self::Other(error) => formatter.write_str(error),
        }
    }
}

impl std::error::Error for RequestPreparationError {}

impl From<String> for RequestPreparationError {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl PreparedHttpRequest {
    /// Validates the effective request after callers apply transport overrides.
    pub fn validate(&self) -> Result<(), RequestValidationError> {
        validate_request(&self.request)
    }
}

impl SavedRequest {
    /// Converts the persisted request fields into the shared preparation input without resolving
    /// variables or touching files.
    pub fn to_http_request_draft(&self) -> HttpRequestDraft {
        let body = match &self.body {
            SavedRequestBody::Empty => RequestBodyDraft::None,
            SavedRequestBody::Raw { text, content_type } => RequestBodyDraft::RawText {
                text: text.clone(),
                content_type: Some(content_type.clone()),
            },
            SavedRequestBody::Graphql {
                document,
                variables,
                operation_name,
            } => RequestBodyDraft::Graphql {
                document: document.clone(),
                variables: variables.clone(),
                operation_name: operation_name.clone(),
            },
            SavedRequestBody::FormUrlEncoded(fields) => {
                RequestBodyDraft::FormUrlEncoded(fields.clone())
            }
            SavedRequestBody::Multipart(fields) => RequestBodyDraft::Multipart(fields.clone()),
            SavedRequestBody::BinaryFile {
                reference,
                content_type,
            } => RequestBodyDraft::BinaryFile {
                reference: Some(reference.clone()),
                content_type: content_type.clone(),
            },
        };
        HttpRequestDraft {
            method: self.method.clone(),
            url: self.url.clone(),
            path_params: self.path_params.clone(),
            query_params: self.query_params.clone(),
            headers: self.headers.clone(),
            authorization: self.authorization.clone(),
            body,
        }
    }

    /// Prepares a persisted request and applies its optional request-level transport settings.
    ///
    /// Returns an error for file-backed bodies because they require workspace and collection
    /// context; use [`SavedRequest::prepare_http_request_with_file_context`] for those bodies.
    pub fn prepare_http_request_with_variables(
        self,
        scopes: &VariableScopes,
    ) -> Result<PreparedHttpRequest, String> {
        let request_id = self.id.clone();
        let SavedRequest {
            method,
            url,
            path_params,
            query_params,
            headers,
            authorization,
            body,
            timeout_ms,
            follow_redirects,
            max_redirects,
            verify_tls_certificates,
            strip_sensitive_headers_on_cross_origin,
            additional_sensitive_headers,
            ..
        } = self;
        let body = match body {
            SavedRequestBody::Empty => RequestBodyDraft::None,
            SavedRequestBody::Raw { text, content_type } => RequestBodyDraft::RawText {
                text,
                content_type: Some(content_type),
            },
            SavedRequestBody::Graphql {
                document,
                variables,
                operation_name,
            } => RequestBodyDraft::Graphql {
                document,
                variables,
                operation_name,
            },
            SavedRequestBody::FormUrlEncoded(fields) => RequestBodyDraft::FormUrlEncoded(fields),
            SavedRequestBody::Multipart(_) => {
                return Err(
                    "multipart request requires workspace and collection file context".into(),
                );
            }
            SavedRequestBody::BinaryFile { .. } => {
                return Err(
                    "binary file request requires workspace and collection file context".into(),
                );
            }
        };
        let mut prepared = prepare_http_request_with_variables(
            HttpRequestDraft {
                method,
                url,
                path_params,
                query_params,
                headers,
                authorization,
                body,
            },
            scopes,
        )
        .map_err(|error| qualify_saved_request_error(&request_id, error))?;
        if let Some(timeout_ms) = timeout_ms {
            prepared.request.timeout = std::time::Duration::from_millis(timeout_ms);
        }
        if let Some(follow_redirects) = follow_redirects {
            prepared.request.follow_redirects = follow_redirects;
        }
        if let Some(max_redirects) = max_redirects {
            prepared.request.max_redirects = max_redirects;
        }
        if let Some(verify_tls_certificates) = verify_tls_certificates {
            prepared.request.verify_tls_certificates = verify_tls_certificates;
        }
        if let Some(strip_sensitive) = strip_sensitive_headers_on_cross_origin {
            prepared.request.strip_sensitive_headers_on_cross_origin = strip_sensitive;
        }
        prepared
            .request
            .sensitive_headers
            .extend(additional_sensitive_headers);
        prepared.validate().map_err(|error| error.to_string())?;
        Ok(prepared)
    }

    /// Prepares a persisted request, resolving its file references within the supplied context.
    ///
    /// Variable references are resolved before URL and body preparation. File contents remain
    /// file-backed for the transport instead of being copied into the request body buffer.
    pub fn prepare_http_request_with_file_context(
        &self,
        scopes: &VariableScopes,
        workspace_root: impl AsRef<Path>,
        collection_path: impl AsRef<Path>,
    ) -> Result<PreparedHttpRequest, String> {
        let body = match &self.body {
            SavedRequestBody::Multipart(fields) => RequestBodyDraft::Multipart(fields.clone()),
            SavedRequestBody::BinaryFile {
                reference,
                content_type,
            } => RequestBodyDraft::BinaryFile {
                reference: Some(reference.clone()),
                content_type: content_type.clone(),
            },
            _ => return self.clone().prepare_http_request_with_variables(scopes),
        };
        let mut prepared = prepare_http_request_with_file_context(
            HttpRequestDraft {
                method: self.method.clone(),
                url: self.url.clone(),
                path_params: self.path_params.clone(),
                query_params: self.query_params.clone(),
                headers: self.headers.clone(),
                authorization: self.authorization.clone(),
                body,
            },
            scopes,
            workspace_root,
            collection_path,
        )
        .map_err(|error| qualify_saved_request_error(&self.id, error))?;
        for warning in &mut prepared.large_file_warnings {
            warning.request_id = Some(self.id.clone());
            warning.request_name = Some(self.name.clone());
        }
        if let Some(timeout_ms) = self.timeout_ms {
            prepared.request.timeout = std::time::Duration::from_millis(timeout_ms);
        }
        if let Some(follow_redirects) = self.follow_redirects {
            prepared.request.follow_redirects = follow_redirects;
        }
        if let Some(max_redirects) = self.max_redirects {
            prepared.request.max_redirects = max_redirects;
        }
        if let Some(verify_tls_certificates) = self.verify_tls_certificates {
            prepared.request.verify_tls_certificates = verify_tls_certificates;
        }
        if let Some(strip_sensitive) = self.strip_sensitive_headers_on_cross_origin {
            prepared.request.strip_sensitive_headers_on_cross_origin = strip_sensitive;
        }
        prepared
            .request
            .sensitive_headers
            .extend(self.additional_sensitive_headers.clone());
        prepared.validate().map_err(|error| error.to_string())?;
        Ok(prepared)
    }
}

fn qualify_saved_request_error(request_id: &str, error: String) -> String {
    if error.starts_with("variable resolution failed:") {
        format!("requests/{request_id}.json: {error}")
    } else {
        error
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct HttpResponseStreamSummary {
    pub status: u16,
    pub reason: Option<String>,
    pub version: String,
    pub headers: Vec<crate::model::HttpHeader>,
    pub request_headers: Vec<crate::model::HttpHeader>,
    pub body_bytes_written: u64,
    pub elapsed: std::time::Duration,
    pub timing: crate::model::HttpResponseTiming,
    pub final_url: String,
    pub redirect_chain: Vec<String>,
    pub warnings: Vec<String>,
}

/// Converts a client-neutral request draft into a transport request without sending it.
///
/// URL/query parsing, disabled fields, authorization conflicts, body encoding, and
/// Content-Type recommendations are handled by the shared core implementation.
pub fn prepare_http_request(draft: HttpRequestDraft) -> Result<PreparedHttpRequest, String> {
    let body_uses_charset = !matches!(
        &draft.body,
        RequestBodyDraft::None | RequestBodyDraft::Raw { .. } | RequestBodyDraft::Graphql { .. }
    );
    let content_type_for_charset = if body_uses_charset {
        draft
            .headers
            .iter()
            .find(|header| header.enabled && header.name.eq_ignore_ascii_case("content-type"))
            .map(|header| header.value.clone())
            .or_else(|| match &draft.body {
                RequestBodyDraft::RawText { content_type, .. } => content_type.clone(),
                _ => None,
            })
    } else {
        None
    };
    let charset = content_type_for_charset
        .as_deref()
        .map(charset_from_content_type)
        .transpose()?
        .flatten();
    let method_name = draft.method.trim();
    let normalized_method = method_name.to_ascii_uppercase();
    let method = match normalized_method.as_str() {
        "GET" => HttpMethod::Get,
        "HEAD" => HttpMethod::Head,
        "POST" => HttpMethod::Post,
        "PUT" => HttpMethod::Put,
        "PATCH" => HttpMethod::Patch,
        "DELETE" => HttpMethod::Delete,
        "OPTIONS" => HttpMethod::Options,
        "TRACE" => HttpMethod::Trace,
        _ => HttpMethod::Custom(method_name.to_owned()),
    };
    let (url_template, parsed_query) = parse_url_query(draft.url.trim())?;
    let url = crate::path_parameters::apply_url_path_parameters(&url_template, &draft.path_params)?;
    let query_params = if draft.url.contains('?') {
        parsed_query
    } else {
        draft.query_params
    };
    let mut request = HttpRequest::new(method, url);
    request.query = query_params
        .into_iter()
        .filter(|field| !field.name.is_empty())
        .collect();
    request.headers = draft
        .headers
        .into_iter()
        .filter(|field| field.enabled && !field.name.is_empty())
        .map(|field| HttpHeader::new(field.name, field.value.into_bytes()))
        .collect();
    let user_header_count = request.headers.len();

    if let AuthorizationDraft::Unsupported { kind, .. } = &draft.authorization {
        return Err(format!(
            "authorization scheme `{kind}` is unsupported; choose a supported scheme before sending"
        ));
    }
    let authorization = prepare_authorization(&draft.authorization);
    if authorization.headers.iter().any(|generated| {
        request
            .headers
            .iter()
            .any(|entered| entered.name.eq_ignore_ascii_case(&generated.name))
    }) {
        return Err("Authorization scheme conflicts with a manually entered header".into());
    }
    let generated_header_count = authorization.headers.len();
    request.headers.extend(authorization.headers);
    let mut header_origins = vec![crate::HeaderOrigin::User; user_header_count];
    header_origins.extend(vec![
        crate::HeaderOrigin::CoreGenerated;
        generated_header_count
    ]);
    request.query.extend(authorization.query);

    let body = prepare_request_body_with_charset(draft.body, charset)?;
    request.body = body.body;
    let content_type_warning = body.recommended_content_type.as_deref().and_then(|expected| {
        request
            .headers
            .iter()
            .filter(|header| header.name.eq_ignore_ascii_case("content-type"))
            .map(|header| String::from_utf8_lossy(&header.value))
            .find_map(|actual| {
                let actual_media_type = actual.split(';').next().unwrap_or_default().trim();
                let expected_media_type = expected.split(';').next().unwrap_or_default().trim();
                (!actual_media_type.eq_ignore_ascii_case(expected_media_type)).then(|| {
                    format!(
                        "explicit Content-Type `{actual}` differs from body mode recommendation `{expected}`"
                    )
                })
            })
    });
    if let Some(content_type) = body.recommended_content_type {
        let explicit_header_exists = request
            .headers
            .iter()
            .any(|header| header.name.eq_ignore_ascii_case("content-type"));
        if !explicit_header_exists {
            request
                .headers
                .push(HttpHeader::new("Content-Type", content_type.into_bytes()));
            header_origins.push(crate::HeaderOrigin::CoreGenerated);
        }
    }

    validate_request(&request).map_err(|error| format!("{}: {}", error.field, error.message))?;

    Ok(PreparedHttpRequest {
        request,
        header_origins,
        url_template,
        body_validation_warning: body.validation_warning,
        content_type_warning,
        large_file_warnings: Vec::new(),
    })
}

/// Resolves variable references in request fields before URL/body preparation.
///
/// Unknown or cyclic references return an error. Binary raw body bytes that are not UTF-8
/// remain unchanged.
pub fn prepare_http_request_with_variables(
    draft: HttpRequestDraft,
    scopes: &VariableScopes,
) -> Result<PreparedHttpRequest, String> {
    prepare_http_request_with_variable_diagnostics(draft, scopes).map_err(|error| error.to_string())
}

pub fn prepare_http_request_with_variable_diagnostics(
    mut draft: HttpRequestDraft,
    scopes: &VariableScopes,
) -> Result<PreparedHttpRequest, RequestPreparationError> {
    if let AuthorizationDraft::Unsupported { kind, .. } = &draft.authorization {
        return Err(RequestPreparationError::Other(format!(
            "authorization scheme `{kind}` is unsupported; choose a supported scheme before sending"
        )));
    }
    let mut errors = Vec::new();
    draft.url = resolve_request_text(scopes, &draft.url, "url", &mut errors);
    for (index, field) in draft.path_params.iter_mut().enumerate() {
        if field.enabled {
            field.value = resolve_request_text(
                scopes,
                &field.value,
                &format!("path_params[{index}].value"),
                &mut errors,
            );
        }
    }
    if !draft.url.contains('?') {
        for (index, field) in draft.query_params.iter_mut().enumerate() {
            if field.enabled {
                field.name = resolve_request_text(
                    scopes,
                    &field.name,
                    &format!("query_params[{index}].name"),
                    &mut errors,
                );
                field.value = resolve_request_text(
                    scopes,
                    &field.value,
                    &format!("query_params[{index}].value"),
                    &mut errors,
                );
            }
        }
    }
    for (index, field) in draft.headers.iter_mut().enumerate() {
        if field.enabled {
            field.name = resolve_request_text(
                scopes,
                &field.name,
                &format!("headers[{index}].name"),
                &mut errors,
            );
            field.value = resolve_request_text(
                scopes,
                &field.value,
                &format!("headers[{index}].value"),
                &mut errors,
            );
        }
    }
    match &mut draft.authorization {
        AuthorizationDraft::None => {}
        AuthorizationDraft::Bearer { token } => {
            *token = resolve_request_text(scopes, token, "authorization.token", &mut errors)
        }
        AuthorizationDraft::Basic { username, password } => {
            *username =
                resolve_request_text(scopes, username, "authorization.username", &mut errors);
            *password =
                resolve_request_text(scopes, password, "authorization.password", &mut errors);
        }
        AuthorizationDraft::ApiKey { name, value, .. }
        | AuthorizationDraft::Custom { name, value, .. } => {
            *name = resolve_request_text(scopes, name, "authorization.name", &mut errors);
            *value = resolve_request_text(scopes, value, "authorization.value", &mut errors);
        }
        AuthorizationDraft::Unsupported { .. } => unreachable!("checked before resolving"),
    }
    match &mut draft.body {
        RequestBodyDraft::None => {}
        RequestBodyDraft::Raw {
            bytes,
            content_type,
        } => {
            if let Some(content_type) = content_type {
                *content_type =
                    resolve_request_text(scopes, content_type, "body.content_type", &mut errors);
            }
            if let Ok(text) = std::str::from_utf8(bytes) {
                *bytes = resolve_request_text(scopes, text, "body.raw", &mut errors).into_bytes();
            }
        }
        RequestBodyDraft::RawText { text, content_type } => {
            *text = resolve_request_text(scopes, text, "body.raw_text", &mut errors);
            if let Some(content_type) = content_type {
                *content_type =
                    resolve_request_text(scopes, content_type, "body.content_type", &mut errors);
            }
        }
        RequestBodyDraft::Json(text) => {
            *text = resolve_request_text(scopes, text, "body.json", &mut errors)
        }
        RequestBodyDraft::Xml(text) => {
            *text = resolve_request_text(scopes, text, "body.xml", &mut errors)
        }
        RequestBodyDraft::Html(text) => {
            *text = resolve_request_text(scopes, text, "body.html", &mut errors)
        }
        RequestBodyDraft::Text(text) => {
            *text = resolve_request_text(scopes, text, "body.text", &mut errors)
        }
        RequestBodyDraft::Graphql {
            document,
            variables,
            operation_name,
        } => {
            *document =
                resolve_request_text(scopes, document, "body.graphql.document", &mut errors);
            *variables =
                resolve_request_text(scopes, variables, "body.graphql.variables", &mut errors);
            if let Some(operation_name) = operation_name {
                *operation_name = resolve_request_text(
                    scopes,
                    operation_name,
                    "body.graphql.operation_name",
                    &mut errors,
                );
            }
        }
        RequestBodyDraft::FormUrlEncoded(fields) => {
            for (index, field) in fields.iter_mut().enumerate() {
                if field.enabled {
                    field.name = resolve_request_text(
                        scopes,
                        &field.name,
                        &format!("body.form_urlencoded[{index}].name"),
                        &mut errors,
                    );
                    field.value = resolve_request_text(
                        scopes,
                        &field.value,
                        &format!("body.form_urlencoded[{index}].value"),
                        &mut errors,
                    );
                }
            }
        }
        RequestBodyDraft::Multipart(fields) => {
            for (index, field) in fields.iter_mut().enumerate() {
                if field.enabled {
                    field.name = resolve_request_text(
                        scopes,
                        &field.name,
                        &format!("body.multipart[{index}].name"),
                        &mut errors,
                    );
                    if let MultipartFieldValue::Text(value) = &mut field.value {
                        *value = resolve_request_text(
                            scopes,
                            value,
                            &format!("body.multipart[{index}].value"),
                            &mut errors,
                        );
                    }
                    for (header_index, header) in field.headers.iter_mut().enumerate() {
                        if header.enabled {
                            header.name = resolve_request_text(
                                scopes,
                                &header.name,
                                &format!("body.multipart[{index}].headers[{header_index}].name"),
                                &mut errors,
                            );
                            header.value = resolve_request_text(
                                scopes,
                                &header.value,
                                &format!("body.multipart[{index}].headers[{header_index}].value"),
                                &mut errors,
                            );
                        }
                    }
                }
            }
        }
        RequestBodyDraft::BinaryFile { content_type, .. } => {
            *content_type = resolve_request_text(
                scopes,
                content_type,
                "body.binary.content_type",
                &mut errors,
            )
        }
    }
    if !errors.is_empty() {
        return Err(RequestPreparationError::VariableResolution(errors));
    }
    prepare_http_request(draft).map_err(RequestPreparationError::Other)
}

fn resolve_request_text(
    scopes: &VariableScopes,
    value: &str,
    field_path: &str,
    errors: &mut Vec<RequestVariableDiagnostic>,
) -> String {
    match scopes.resolve_text_with_diagnostics(value) {
        Ok(resolved) => resolved.text,
        Err(error) => {
            errors.push(RequestVariableDiagnostic {
                entity_path: None,
                field_path: field_path.to_owned(),
                error,
            });
            value.to_owned()
        }
    }
}

/// Prepares multipart or binary-file bodies using workspace and collection file references.
///
/// Variable references in request fields and file media types are resolved before transport;
/// file bytes remain streamed from their resolved path.
pub fn prepare_http_request_with_file_context(
    draft: HttpRequestDraft,
    scopes: &VariableScopes,
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
) -> Result<PreparedHttpRequest, String> {
    prepare_http_request_with_file_context_diagnostics(
        draft,
        scopes,
        workspace_root,
        collection_path,
    )
    .map_err(|error| error.to_string())
}

pub fn prepare_http_request_with_file_context_diagnostics(
    mut draft: HttpRequestDraft,
    scopes: &VariableScopes,
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
) -> Result<PreparedHttpRequest, RequestPreparationError> {
    let workspace_root = workspace_root.as_ref();
    let collection_path = collection_path.as_ref();
    let body = std::mem::replace(&mut draft.body, RequestBodyDraft::None);
    let mut variable_errors: Vec<RequestVariableDiagnostic> = Vec::new();
    let mut multipart_fields = None;
    let mut binary_file = None;
    let recommended_content_type = match body {
        RequestBodyDraft::Multipart(mut fields) => {
            for (index, field) in fields.iter_mut().enumerate() {
                if !field.enabled {
                    continue;
                }
                field.name = resolve_request_text(
                    scopes,
                    &field.name,
                    &format!("body.multipart[{index}].name"),
                    &mut variable_errors,
                );
                if let MultipartFieldValue::Text(value) = &mut field.value {
                    *value = resolve_request_text(
                        scopes,
                        value,
                        &format!("body.multipart[{index}].value"),
                        &mut variable_errors,
                    );
                }
                if let MultipartFieldValue::File {
                    content_type: Some(content_type),
                    ..
                } = &mut field.value
                {
                    *content_type = resolve_request_text(
                        scopes,
                        content_type,
                        &format!("body.multipart[{index}].content_type"),
                        &mut variable_errors,
                    );
                }
                if let MultipartFieldValue::File {
                    reference: RequestFileReference::CollectionAsset { path },
                    ..
                } = &mut field.value
                {
                    *path = resolve_request_text(
                        scopes,
                        path,
                        &format!("body.multipart[{index}].file"),
                        &mut variable_errors,
                    );
                }
                for (header_index, header) in field.headers.iter_mut().enumerate() {
                    if header.enabled {
                        header.name = resolve_request_text(
                            scopes,
                            &header.name,
                            &format!("body.multipart[{index}].headers[{header_index}].name"),
                            &mut variable_errors,
                        );
                        header.value = resolve_request_text(
                            scopes,
                            &header.value,
                            &format!("body.multipart[{index}].headers[{header_index}].value"),
                            &mut variable_errors,
                        );
                    }
                }
            }
            multipart_fields = Some(fields);
            "multipart/form-data".to_owned()
        }
        RequestBodyDraft::BinaryFile {
            reference: Some(mut reference),
            mut content_type,
        } => {
            content_type = resolve_request_text(
                scopes,
                &content_type,
                "body.binary.content_type",
                &mut variable_errors,
            );
            if let RequestFileReference::CollectionAsset { path } = &mut reference {
                *path =
                    resolve_request_text(scopes, path, "body.binary.file", &mut variable_errors);
            }
            let recommendation = if content_type.trim().is_empty() {
                "application/octet-stream".to_owned()
            } else {
                content_type.clone()
            };
            binary_file = Some((reference, content_type));
            recommendation
        }
        RequestBodyDraft::BinaryFile {
            reference: None, ..
        } => {
            return Err(RequestPreparationError::Other(
                "select a file for the binary request body".into(),
            ));
        }
        _ => {
            return Err(RequestPreparationError::Other(
                "request body does not contain a file".into(),
            ));
        }
    };
    let mut prepared = match prepare_http_request_with_variable_diagnostics(draft, scopes) {
        Ok(prepared) => prepared,
        Err(RequestPreparationError::VariableResolution(errors)) => {
            variable_errors.extend(errors);
            return Err(RequestPreparationError::VariableResolution(variable_errors));
        }
        Err(error) if variable_errors.is_empty() => return Err(error),
        Err(_) => return Err(RequestPreparationError::VariableResolution(variable_errors)),
    };
    if !variable_errors.is_empty() {
        return Err(RequestPreparationError::VariableResolution(variable_errors));
    }
    if let Some(fields) = multipart_fields {
        prepared.request.multipart = Some(resolve_multipart_request(
            &fields,
            workspace_root,
            collection_path,
        )?);
    }
    if let Some((reference, content_type)) = binary_file {
        let file = crate::request_files::resolve_request_file(
            workspace_root,
            collection_path,
            &reference,
        )?;
        prepared.request.file_body = Some(RequestFileBody {
            path: file.path,
            size_bytes: file.size_bytes,
            content_type,
        });
    }
    let explicit_content_type = prepared
        .request
        .headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case("content-type"))
        .map(|header| String::from_utf8_lossy(&header.value).into_owned());
    let prepared_content_type_warning = explicit_content_type.as_deref().and_then(|actual| {
        let media_type = actual.split(';').next().unwrap_or_default().trim();
        (!media_type.eq_ignore_ascii_case(&recommended_content_type)).then(|| {
            format!("explicit Content-Type `{actual}` differs from the file body recommendation `{recommended_content_type}`")
        })
    });
    prepared.large_file_warnings =
        crate::request_file_warnings(workspace_root, &prepared.request, None, None)?;
    if !prepared
        .request
        .headers
        .iter()
        .any(|header| header.name.eq_ignore_ascii_case("content-type"))
    {
        prepared.request.headers.push(HttpHeader::new(
            "Content-Type",
            recommended_content_type.into_bytes(),
        ));
        prepared
            .header_origins
            .push(crate::HeaderOrigin::CoreGenerated);
    }
    prepared.content_type_warning = prepared_content_type_warning;
    Ok(prepared)
}

/// Compatibility wrapper for file-context request preparation, including multipart bodies.
pub fn prepare_multipart_http_request_with_variables(
    draft: HttpRequestDraft,
    scopes: &VariableScopes,
    workspace_root: impl AsRef<Path>,
    collection_path: impl AsRef<Path>,
) -> Result<PreparedHttpRequest, String> {
    prepare_http_request_with_file_context(draft, scopes, workspace_root, collection_path)
}

#[derive(Clone)]
pub struct Application {
    http_executor: HttpExecutor,
    session_cookie_jar: std::sync::Arc<tokio::sync::Mutex<crate::CookieJar>>,
    cookie_domain_allowlist: std::sync::Arc<tokio::sync::Mutex<BTreeSet<String>>>,
}

impl Application {
    pub fn new() -> Result<Self, ApplicationError> {
        Ok(Self {
            http_executor: HttpExecutor::new().map_err(ApplicationError::Transport)?,
            session_cookie_jar: std::sync::Arc::new(tokio::sync::Mutex::new(
                crate::CookieJar::default(),
            )),
            cookie_domain_allowlist: std::sync::Arc::new(tokio::sync::Mutex::new(BTreeSet::new())),
        })
    }

    /// Sets the maximum response body size retained in memory before spilling to a temporary file.
    /// A limit of zero sends every non-empty response body to a temporary file.
    pub fn set_response_body_memory_limit_bytes(&self, limit: u64) {
        self.http_executor
            .set_response_body_memory_limit_bytes(limit);
    }

    pub(crate) fn isolated_cookie_session(&self) -> Self {
        Self {
            http_executor: self.http_executor.clone(),
            session_cookie_jar: std::sync::Arc::new(tokio::sync::Mutex::new(
                crate::CookieJar::default(),
            )),
            cookie_domain_allowlist: std::sync::Arc::clone(&self.cookie_domain_allowlist),
        }
    }

    pub async fn session_cookies(&self) -> Vec<crate::HttpCookie> {
        self.session_cookie_jar.lock().await.list()
    }

    pub(crate) async fn session_cookies_for_url(
        &self,
        url: &str,
    ) -> Result<Vec<crate::HttpCookie>, String> {
        self.session_cookie_jar.lock().await.cookies_for_url(url)
    }

    pub async fn set_session_cookie(&self, cookie: crate::HttpCookie) -> Result<(), String> {
        self.session_cookie_jar.lock().await.set_manual(cookie)
    }

    pub async fn replace_session_cookie(
        &self,
        name: &str,
        domain: &str,
        path: &str,
        replacement: crate::HttpCookie,
    ) -> Result<(), String> {
        let mut jar = self.session_cookie_jar.lock().await;
        let mut updated = jar.clone();
        updated.remove(name, domain, path);
        updated.set_manual(replacement)?;
        *jar = updated;
        Ok(())
    }

    pub async fn remove_session_cookie(&self, name: &str, domain: &str, path: &str) -> bool {
        self.session_cookie_jar
            .lock()
            .await
            .remove(name, domain, path)
    }

    pub async fn clear_session_cookie_domain(&self, domain: &str) -> usize {
        self.session_cookie_jar.lock().await.clear_domain(domain)
    }

    pub async fn clear_session_cookies(&self) {
        self.session_cookie_jar.lock().await.clear();
    }

    pub async fn cookie_script_domain_allowlist(&self) -> Vec<String> {
        self.cookie_domain_allowlist
            .lock()
            .await
            .iter()
            .cloned()
            .collect()
    }

    pub async fn allow_cookie_script_domain(&self, domain: &str) -> Result<bool, String> {
        let domain = normalize_cookie_script_domain(domain)?;
        Ok(self.cookie_domain_allowlist.lock().await.insert(domain))
    }

    pub async fn disallow_cookie_script_domain(&self, domain: &str) -> Result<bool, String> {
        let domain = normalize_cookie_script_domain(domain)?;
        Ok(self.cookie_domain_allowlist.lock().await.remove(&domain))
    }

    pub(crate) async fn script_cookie_jar_get_all(
        &self,
        url: &str,
    ) -> Result<Vec<crate::HttpCookie>, String> {
        self.validate_script_cookie_domain(url).await?;
        self.session_cookies_for_url(url).await
    }

    pub(crate) async fn script_cookie_jar_set(
        &self,
        url: &str,
        cookie: crate::HttpCookie,
    ) -> Result<(), String> {
        self.validate_script_cookie_domain(url).await?;
        self.validate_script_cookie_domain(&format!("https://{}/", cookie.domain))
            .await?;
        let url = reqwest::Url::parse(url).map_err(|error| error.to_string())?;
        let host = url.host_str().ok_or("cookie URL has no host")?;
        if !cookie_domain_matches(host, &cookie.domain)
            || (cookie.host_only && !host.eq_ignore_ascii_case(&cookie.domain))
        {
            return Err("cookie domain does not match the requested URL".into());
        }
        self.set_session_cookie(cookie).await
    }

    pub(crate) async fn script_cookie_jar_unset(
        &self,
        url: &str,
        name: &str,
    ) -> Result<usize, String> {
        let cookies = self.script_cookie_jar_get_all(url).await?;
        let mut jar = self.session_cookie_jar.lock().await;
        Ok(cookies
            .iter()
            .filter(|cookie| cookie.name == name)
            .filter(|cookie| jar.remove(&cookie.name, &cookie.domain, &cookie.path))
            .count())
    }

    pub(crate) async fn script_cookie_jar_clear(&self, url: &str) -> Result<usize, String> {
        let cookies = self.script_cookie_jar_get_all(url).await?;
        let mut jar = self.session_cookie_jar.lock().await;
        Ok(cookies
            .iter()
            .filter(|cookie| jar.remove(&cookie.name, &cookie.domain, &cookie.path))
            .count())
    }

    async fn validate_script_cookie_domain(&self, url: &str) -> Result<(), String> {
        let url =
            reqwest::Url::parse(url).map_err(|error| format!("invalid cookie URL: {error}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("cookie access requires an HTTP or HTTPS URL".into());
        }
        let host = url.host_str().ok_or("cookie URL has no host")?;
        let allowed = self.cookie_domain_allowlist.lock().await;
        if allowed
            .iter()
            .any(|domain| cookie_domain_matches(host, domain))
        {
            Ok(())
        } else {
            Err(format!(
                "cookie script access to `{host}` is not allowlisted"
            ))
        }
    }

    pub async fn execute_http(
        &self,
        request: HttpRequest,
    ) -> Result<HttpResponse, ApplicationError> {
        validate_request(&request).map_err(ApplicationError::InvalidRequest)?;
        self.http_executor.execute(request).await
    }

    /// Executes one request while applying response cookies to an in-memory jar.
    pub async fn execute_http_with_cookie_jar(
        &self,
        request: HttpRequest,
        cookie_jar: &mut crate::CookieJar,
    ) -> Result<HttpResponse, ApplicationError> {
        validate_request(&request).map_err(ApplicationError::InvalidRequest)?;
        self.http_executor
            .execute_with_cookie_jar(request, cookie_jar)
            .await
    }

    pub(crate) async fn execute_http_with_body_progress<F>(
        &self,
        request: HttpRequest,
        on_large_media_body: F,
    ) -> Result<HttpResponse, ApplicationError>
    where
        F: FnMut(u64, bool),
    {
        validate_request(&request).map_err(ApplicationError::InvalidRequest)?;
        self.http_executor
            .execute_with_body_progress(request, on_large_media_body)
            .await
    }

    pub(crate) async fn execute_http_with_body_progress_in_session<F>(
        &self,
        request: HttpRequest,
        on_large_media_body: F,
    ) -> Result<HttpResponse, ApplicationError>
    where
        F: FnMut(u64, bool),
    {
        validate_request(&request).map_err(ApplicationError::InvalidRequest)?;
        let mut cookie_jar = self.session_cookie_jar.lock().await;
        self.http_executor
            .execute_with_body_progress_and_cookie_jar(
                request,
                on_large_media_body,
                Some(&mut cookie_jar),
            )
            .await
    }

    /// Streams response bytes to the supplied writer without retaining the full body in memory.
    pub async fn execute_http_to_writer<W: std::io::Write>(
        &self,
        request: HttpRequest,
        writer: &mut W,
    ) -> Result<HttpResponseStreamSummary, ApplicationError> {
        validate_request(&request).map_err(ApplicationError::InvalidRequest)?;
        self.http_executor.execute_to_writer(request, writer).await
    }

    pub(crate) async fn execute_http_to_writer_in_session<W: std::io::Write>(
        &self,
        request: HttpRequest,
        writer: &mut W,
    ) -> Result<HttpResponseStreamSummary, ApplicationError> {
        validate_request(&request).map_err(ApplicationError::InvalidRequest)?;
        let mut cookie_jar = self.session_cookie_jar.lock().await;
        self.http_executor
            .execute_to_writer_with_cookie_jar(request, writer, &mut cookie_jar)
            .await
    }
}

fn normalize_cookie_script_domain(domain: &str) -> Result<String, String> {
    let domain = domain.trim().trim_start_matches('.');
    if domain.is_empty() || domain.contains(['/', '?', '#', '@']) {
        return Err("cookie allowlist entry must be a domain or host without a URL or path".into());
    }
    let url = reqwest::Url::parse(&format!("https://{domain}/"))
        .map_err(|_| "cookie allowlist entry is not a valid domain or host".to_owned())?;
    if url.port().is_some() || url.host_str().is_none() {
        return Err("cookie allowlist entry must not include a port".into());
    }
    Ok(url
        .host_str()
        .expect("host was checked")
        .trim_matches(['[', ']'])
        .to_ascii_lowercase())
}

fn cookie_domain_matches(host: &str, domain: &str) -> bool {
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    let domain = domain
        .trim()
        .trim_start_matches('.')
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    host == domain
        || host
            .strip_suffix(&domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn validate_request(request: &HttpRequest) -> Result<(), RequestValidationError> {
    let url = reqwest::Url::parse(&request.url).map_err(|error| RequestValidationError {
        field: "url",
        message: error.to_string(),
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(RequestValidationError {
            field: "url",
            message: "only http and https URLs are supported".to_owned(),
        });
    }
    if request.timeout.is_zero() {
        return Err(RequestValidationError {
            field: "timeout",
            message: "must be greater than zero".to_owned(),
        });
    }
    reqwest::Method::from_bytes(request.method.as_str().as_bytes()).map_err(|error| {
        RequestValidationError {
            field: "method",
            message: error.to_string(),
        }
    })?;
    for header in request.headers.iter().filter(|header| header.enabled) {
        reqwest::header::HeaderName::from_bytes(header.name.as_bytes()).map_err(|error| {
            RequestValidationError {
                field: "headers",
                message: error.to_string(),
            }
        })?;
        reqwest::header::HeaderValue::from_bytes(&header.value).map_err(|error| {
            RequestValidationError {
                field: "headers",
                message: error.to_string(),
            }
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        HttpRequestDraft, RequestPreparationError, prepare_http_request,
        prepare_http_request_with_file_context, prepare_http_request_with_variable_diagnostics,
        prepare_http_request_with_variables, prepare_multipart_http_request_with_variables,
        validate_request,
    };
    use crate::{
        Application, AuthPlacement, AuthorizationDraft, HttpMethod, HttpRequest, MultipartField,
        MultipartFieldValue, NameValue, RequestBodyDraft, RequestFileReference, SavedRequestBody,
        VariableDefinition, VariableScopes, register_local_request_file,
    };

    #[tokio::test]
    async fn script_cookie_allowlist_normalizes_domains_and_matches_subdomain_boundaries() {
        let application = Application::new().unwrap();
        let cloned = application.clone();
        assert!(
            application
                .allow_cookie_script_domain(".Example.com")
                .await
                .unwrap()
        );
        assert!(
            !cloned
                .allow_cookie_script_domain("example.com")
                .await
                .unwrap()
        );
        assert!(
            application
                .script_cookie_jar_get_all("https://api.example.com/v1")
                .await
                .is_ok()
        );
        assert!(
            application
                .script_cookie_jar_get_all("https://notexample.com/")
                .await
                .unwrap_err()
                .contains("not allowlisted")
        );
        assert!(
            application
                .disallow_cookie_script_domain("EXAMPLE.COM")
                .await
                .unwrap()
        );
        assert!(cloned.cookie_script_domain_allowlist().await.is_empty());
        assert!(
            application
                .allow_cookie_script_domain("https://example.com/path")
                .await
                .is_err()
        );
    }

    #[test]
    fn unsupported_imported_authorization_blocks_request_preparation() {
        let error = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::Unsupported {
                kind: "oauth2".into(),
                raw: serde_json::json!({ "kind": "oauth2" }),
            },
            body: RequestBodyDraft::None,
        })
        .unwrap_err();

        assert!(error.contains("oauth2"));
        assert!(error.contains("before sending"));
    }

    #[test]
    fn path_variables_are_encoded_as_segments_and_redacted_in_default_preview() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test/users/:id?token=secret".into(),
            query_params: Vec::new(),
            path_params: vec![NameValue::new("id", "fox/42")],
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        assert_eq!(prepared.request.url, "https://example.test/users/fox%2F42");
        let safe = crate::RequestPreview::from_prepared(&prepared);
        assert_eq!(safe.url, "https://example.test/users/:id");
        assert!(safe.url_redacted);
        assert!(!safe.to_string().contains("fox/42"));
        assert!(!safe.to_string().contains("secret"));

        let revealed = crate::RequestPreview::from_prepared_with_reveal(&prepared, true);
        assert_eq!(revealed.url, "https://example.test/users/fox%2F42");
        assert!(!revealed.url_redacted);
    }
    use std::time::Duration;

    #[test]
    fn multipart_preparation_keeps_file_as_a_streamable_path_reference() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-application-multipart-{}",
            uuid::Uuid::new_v4()
        ));
        let collection = root.join("collection");
        std::fs::create_dir_all(&collection).unwrap();
        let file = root.join("asset.bin");
        std::fs::write(&file, b"multipart-payload").unwrap();
        let reference = register_local_request_file(&root, &file).unwrap();
        let prepared = prepare_multipart_http_request_with_variables(
            HttpRequestDraft {
                method: "POST".into(),
                url: "https://example.test/upload".into(),
                query_params: vec![],
                path_params: Vec::new(),
                headers: vec![],
                authorization: AuthorizationDraft::None,
                body: RequestBodyDraft::Multipart(vec![MultipartField {
                    name: "file".into(),
                    enabled: true,
                    value: MultipartFieldValue::File {
                        reference,
                        content_type: None,
                    },
                    headers: vec![],
                }]),
            },
            &VariableScopes::default(),
            &root,
            &collection,
        )
        .unwrap();
        assert!(prepared.request.body.is_none());
        let multipart = prepared.request.multipart.unwrap();
        let canonical_file = std::fs::canonicalize(&file).unwrap();
        assert!(
            matches!(&multipart.parts[0].value, crate::MultipartRequestPartValue::File { path, file_name, .. } if path == &canonical_file && file_name == "asset.bin")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn binary_file_context_resolves_content_type_variables() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-application-binary-file-{}",
            uuid::Uuid::new_v4()
        ));
        let collection = root.join("collection");
        let file = collection.join("request-files/upload.bin");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"binary-payload").unwrap();

        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "media_type".into(),
            VariableDefinition::new("application/custom-binary"),
        );
        let prepared = prepare_http_request_with_file_context(
            HttpRequestDraft {
                method: "POST".into(),
                url: "https://example.test/upload".into(),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: Vec::new(),
                authorization: AuthorizationDraft::None,
                body: RequestBodyDraft::BinaryFile {
                    reference: Some(RequestFileReference::CollectionAsset {
                        path: "request-files/upload.bin".into(),
                    }),
                    content_type: "{{media_type}}".into(),
                },
            },
            &scopes,
            &root,
            &collection,
        )
        .unwrap();

        assert_eq!(
            prepared.request.file_body.as_ref().unwrap().content_type,
            "application/custom-binary"
        );
        assert!(prepared.request.headers.iter().any(|header| {
            header.name.eq_ignore_ascii_case("content-type")
                && header.value == b"application/custom-binary"
        }));

        let error = prepare_http_request_with_file_context(
            HttpRequestDraft {
                method: "POST".into(),
                url: "https://example.test/upload".into(),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: Vec::new(),
                authorization: AuthorizationDraft::None,
                body: RequestBodyDraft::BinaryFile {
                    reference: Some(RequestFileReference::CollectionAsset {
                        path: "request-files/upload.bin".into(),
                    }),
                    content_type: "{{missing_media_type}}".into(),
                },
            },
            &scopes,
            &root,
            &collection,
        )
        .unwrap_err();
        assert!(error.contains("unresolved variable `missing_media_type`"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_non_http_schemes() {
        let request = HttpRequest::new(HttpMethod::Get, "file:///tmp/request");
        let error = validate_request(&request).expect_err("scheme must be rejected");
        assert_eq!(error.field, "url");

        let prepared = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "file:///tmp/request".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        });
        assert!(
            prepared
                .unwrap_err()
                .contains("only http and https URLs are supported")
        );
    }

    #[test]
    fn rejects_zero_timeout() {
        let mut request = HttpRequest::new(HttpMethod::Get, "http://localhost");
        request.timeout = Duration::ZERO;
        let error = validate_request(&request).expect_err("zero timeout must be rejected");
        assert_eq!(error.field, "timeout");

        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "http://localhost".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        prepared.request.timeout = Duration::ZERO;
        assert_eq!(prepared.validate().unwrap_err().field, "timeout");

        let saved = crate::SavedRequest {
            id: "timeout-check".into(),
            name: "Timeout check".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "http://localhost".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: Some(0),
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: true,
            snapshot: String::new(),
        };
        let error = saved
            .prepare_http_request_with_file_context(
                &VariableScopes::default(),
                "/unused/workspace",
                "/unused/collection",
            )
            .unwrap_err();
        assert!(error.contains("timeout: must be greater than zero"));
    }

    #[test]
    fn rejects_invalid_enabled_header_before_network_io() {
        use crate::model::HttpHeader;

        let mut request = HttpRequest::new(HttpMethod::Get, "http://localhost");
        request
            .headers
            .push(HttpHeader::new("invalid header name", b"value".to_vec()));
        let error = validate_request(&request).expect_err("invalid header must be rejected");
        assert_eq!(error.field, "headers");
    }

    #[test]
    fn prepares_method_query_headers_authorization_and_body_in_one_request() {
        let mut disabled_query = NameValue::new("skip", "x");
        disabled_query.enabled = false;
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "post".into(),
            url: "https://example.test/items?tag=one".into(),
            query_params: vec![NameValue::new("tag", "two"), disabled_query],
            path_params: Vec::new(),
            headers: vec![NameValue::new("X-Client", "PocketFox")],
            authorization: AuthorizationDraft::ApiKey {
                name: "api_key".into(),
                value: "secret".into(),
                placement: AuthPlacement::Query,
            },
            body: RequestBodyDraft::Json("{\"ok\":true}".into()),
        })
        .unwrap();

        assert_eq!(prepared.request.method, HttpMethod::Post);
        assert_eq!(prepared.request.url, "https://example.test/items");
        assert_eq!(
            prepared
                .request
                .query
                .iter()
                .map(|item| (item.name.as_str(), item.value.as_str()))
                .collect::<Vec<_>>(),
            [("tag", "one"), ("api_key", "secret")]
        );
        assert_eq!(prepared.request.body.unwrap().0, br#"{"ok":true}"#);
        assert!(prepared.request.headers.iter().any(|header| {
            header.name == "Content-Type" && header.value == b"application/json"
        }));
        assert_eq!(prepared.body_validation_warning, None);
    }

    #[test]
    fn custom_method_preserves_case_while_standard_methods_are_normalized() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "FoO-Method".into(),
            url: "https://example.test".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();

        assert_eq!(
            prepared.request.method,
            HttpMethod::Custom("FoO-Method".into())
        );
    }

    #[test]
    fn preparation_does_not_store_automatic_content_length_as_a_user_header() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/items".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Json("{\"ok\":true}".into()),
        })
        .unwrap();

        assert!(prepared.request.headers.iter().any(|header| {
            header.name.eq_ignore_ascii_case("content-type") && header.value == b"application/json"
        }));
        assert!(
            prepared
                .request
                .headers
                .iter()
                .all(|header| !header.name.eq_ignore_ascii_case("content-length"))
        );
    }

    #[test]
    fn explicit_content_type_charset_encodes_text_before_transport() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/items".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![NameValue::new(
                "Content-Type",
                "text/plain; charset=windows-1252",
            )],
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Text("café".into()),
        })
        .unwrap();

        assert_eq!(prepared.request.body.unwrap().0, b"caf\xe9");
        assert_eq!(prepared.content_type_warning, None);
        assert_eq!(
            prepared.request.headers[0].value,
            b"text/plain; charset=windows-1252"
        );
    }

    #[test]
    fn text_preparation_rejects_unmappable_characters_and_unknown_charsets() {
        for content_type in [
            "text/plain; charset=windows-1252",
            "text/plain; charset=unknown-charset",
        ] {
            let error = prepare_http_request(HttpRequestDraft {
                method: "POST".into(),
                url: "https://example.test/items".into(),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: vec![NameValue::new("Content-Type", content_type)],
                authorization: AuthorizationDraft::None,
                body: RequestBodyDraft::Text("☃".into()),
            })
            .expect_err("unmappable text or unknown charset must fail before sending");
            assert!(error.contains("charset"));
        }
    }

    #[test]
    fn binary_raw_body_ignores_content_type_charset() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/items".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![NameValue::new(
                "Content-Type",
                "application/octet-stream; charset=utf-16le",
            )],
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Raw {
                bytes: vec![0, 255, 1],
                content_type: None,
            },
        })
        .unwrap();

        assert_eq!(prepared.request.body.unwrap().0, [0, 255, 1]);
    }

    #[test]
    fn resolves_variables_before_parsing_the_request_url() {
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("host".into(), VariableDefinition::new("api.example.test"));
        scopes
            .environment
            .insert("token".into(), VariableDefinition::new("secret"));
        let prepared = prepare_http_request_with_variables(
            HttpRequestDraft {
                method: "GET".into(),
                url: "https://{{host}}/items".into(),
                query_params: vec![NameValue::new("key", "{{token}}")],
                path_params: Vec::new(),
                headers: vec![NameValue::new("X-Token", "{{token}}")],
                authorization: AuthorizationDraft::None,
                body: RequestBodyDraft::None,
            },
            &scopes,
        )
        .unwrap();

        assert_eq!(prepared.request.url, "https://api.example.test/items");
        assert_eq!(prepared.request.query[0].value, "secret");
        assert_eq!(prepared.request.headers[0].value, b"secret");
    }

    #[test]
    fn url_query_is_authoritative_over_unresolved_editor_query_rows() {
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("value".into(), VariableDefinition::new("resolved"));
        let prepared = prepare_http_request_with_variables(
            HttpRequestDraft {
                method: "GET".into(),
                url: "https://example.test/items?key={{value}}".into(),
                query_params: vec![NameValue::new("ignored", "{{missing}}")],
                path_params: Vec::new(),
                headers: Vec::new(),
                authorization: AuthorizationDraft::None,
                body: RequestBodyDraft::None,
            },
            &scopes,
        )
        .unwrap();

        assert_eq!(prepared.request.query.len(), 1);
        assert_eq!(prepared.request.query[0].name, "key");
        assert_eq!(prepared.request.query[0].value, "resolved");
    }

    #[test]
    fn resolves_variables_in_authorization_and_raw_body_metadata() {
        let mut scopes = VariableScopes::default();
        scopes
            .environment
            .insert("token".into(), VariableDefinition::new("secret"));
        scopes.environment.insert(
            "media".into(),
            VariableDefinition::new("application/custom"),
        );
        let prepared = prepare_http_request_with_variables(
            HttpRequestDraft {
                method: "POST".into(),
                url: "https://example.test".into(),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: Vec::new(),
                authorization: AuthorizationDraft::Bearer {
                    token: "{{token}}".into(),
                },
                body: RequestBodyDraft::Raw {
                    bytes: b"payload-{{token}}".to_vec(),
                    content_type: Some("{{media}}".into()),
                },
            },
            &scopes,
        )
        .unwrap();

        assert_eq!(prepared.request.headers[0].value, b"Bearer secret");
        assert_eq!(prepared.request.headers[1].value, b"application/custom");
        assert_eq!(prepared.request.body.unwrap().0, b"payload-secret");
    }

    #[test]
    fn variable_aware_preparation_rejects_unresolved_references() {
        let error = prepare_http_request_with_variables(
            HttpRequestDraft {
                method: "GET".into(),
                url: "https://{{missing}}/items".into(),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: Vec::new(),
                authorization: AuthorizationDraft::None,
                body: RequestBodyDraft::None,
            },
            &VariableScopes::default(),
        )
        .unwrap_err();

        assert!(error.contains("unresolved variable `missing`"));
    }

    #[test]
    fn request_preparation_reports_variable_errors_with_all_field_paths() {
        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "host".into(),
            VariableDefinition::from_source("{{missing_host}}", "environment Staging"),
        );
        let draft = HttpRequestDraft {
            method: "POST".into(),
            url: "https://{{host}}/{{missing_path}}".into(),
            query_params: vec![NameValue::new(
                "{{missing_query_name}}",
                "{{missing_query_value}}",
            )],
            path_params: vec![NameValue::new("id", "{{missing_path_value}}")],
            headers: vec![NameValue::new(
                "{{missing_header_name}}",
                "{{missing_header_value}}",
            )],
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Json(r#"{"id":"{{missing_body}}"}"#.into()),
        };

        let error = prepare_http_request_with_variables(draft, &scopes).unwrap_err();

        for diagnostic in [
            "url: unresolved variable `missing_host`",
            "in expression `{{missing_host}}`; definitions: host (Environment, environment Staging)",
            "unresolved variable `missing_path`",
            "path_params[0].value: unresolved variable `missing_path_value`",
            "query_params[0].name: unresolved variable `missing_query_name`",
            "query_params[0].value: unresolved variable `missing_query_value`",
            "headers[0].name: unresolved variable `missing_header_name`",
            "headers[0].value: unresolved variable `missing_header_value`",
            "body.json: unresolved variable `missing_body`",
        ] {
            assert!(
                error.contains(diagnostic),
                "missing {diagnostic:?}: {error}"
            );
        }
    }

    #[test]
    fn typed_request_preparation_keeps_field_paths_and_source_chains() {
        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "host".into(),
            VariableDefinition::from_source("{{missing_host}}", "environment Staging"),
        );
        let draft = HttpRequestDraft {
            method: "GET".into(),
            url: "https://{{host}}/{{missing_path}}".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: vec![NameValue::new("X-Token", "{{missing_header}}")],
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Json(r#"{"id":"{{missing_body}}"}"#.into()),
        };

        let RequestPreparationError::VariableResolution(diagnostics) =
            prepare_http_request_with_variable_diagnostics(draft, &scopes).unwrap_err()
        else {
            panic!("expected typed variable diagnostics");
        };

        assert_eq!(
            diagnostics
                .iter()
                .map(|diagnostic| diagnostic.field_path.as_str())
                .collect::<Vec<_>>(),
            ["url", "headers[0].value", "body.json"]
        );
        assert!(
            diagnostics[0]
                .error
                .to_string()
                .contains("environment Staging")
        );
        assert!(
            diagnostics[0]
                .error
                .to_string()
                .contains("{{missing_path}}")
        );
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.entity_path.is_none())
        );
    }

    #[test]
    fn saved_request_variable_errors_include_the_entity_path() {
        let mut scopes = VariableScopes::default();
        scopes.environment.insert(
            "host".into(),
            VariableDefinition::from_source("{{missing_host}}", "environment Staging"),
        );
        let saved = crate::SavedRequest {
            id: "health-check".into(),
            name: "Health check".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://{{host}}/health".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: AuthorizationDraft::None,
            body: SavedRequestBody::Empty,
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
        };

        let error = saved
            .prepare_http_request_with_variables(&scopes)
            .unwrap_err();

        assert!(error.starts_with("requests/health-check.json:"));
        assert!(error.contains("url: unresolved variable `missing_host`"));
        assert!(error.contains("host (Environment, environment Staging)"));
    }

    #[test]
    fn file_context_preparation_collects_multipart_and_request_variable_errors() {
        let draft = HttpRequestDraft {
            method: "POST".into(),
            url: "https://{{missing_host}}/upload".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![NameValue::new("X-Token", "{{missing_header}}")],
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Multipart(vec![MultipartField {
                name: "{{missing_part_name}}".into(),
                enabled: true,
                value: MultipartFieldValue::Text("{{missing_part_value}}".into()),
                headers: vec![NameValue::new("X-Part", "{{missing_part_header}}")],
            }]),
        };

        let error = prepare_http_request_with_file_context(
            draft,
            &VariableScopes::default(),
            "/unused/workspace",
            "/unused/collection",
        )
        .unwrap_err();

        for diagnostic in [
            "url: unresolved variable `missing_host`",
            "headers[0].value: unresolved variable `missing_header`",
            "body.multipart[0].name: unresolved variable `missing_part_name`",
            "body.multipart[0].value: unresolved variable `missing_part_value`",
            "body.multipart[0].headers[0].value: unresolved variable `missing_part_header`",
        ] {
            assert!(
                error.contains(diagnostic),
                "missing {diagnostic:?}: {error}"
            );
        }
    }

    #[test]
    fn prepared_request_reports_manual_auth_conflict() {
        let error = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![NameValue::new("authorization", "Manual")],
            authorization: AuthorizationDraft::Bearer {
                token: "token".into(),
            },
            body: RequestBodyDraft::None,
        })
        .unwrap_err();
        assert!(error.contains("conflicts"));
    }

    #[test]
    fn prepared_request_reports_content_type_conflict_without_rewriting_header() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![NameValue::new("content-type", "text/plain")],
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Json("{}".into()),
        })
        .unwrap();

        assert_eq!(
            prepared.content_type_warning.as_deref(),
            Some(
                "explicit Content-Type `text/plain` differs from body mode recommendation `application/json`"
            )
        );
        assert!(
            prepared
                .request
                .headers
                .iter()
                .any(|header| { header.name == "content-type" && header.value == b"text/plain" })
        );
    }

    #[test]
    fn content_type_charset_parameter_does_not_create_a_conflict() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![NameValue::new(
                "Content-Type",
                "Application/JSON; charset=utf-8",
            )],
            authorization: AuthorizationDraft::None,
            body: RequestBodyDraft::Json("{}".into()),
        })
        .unwrap();

        assert_eq!(prepared.content_type_warning, None);
    }
}

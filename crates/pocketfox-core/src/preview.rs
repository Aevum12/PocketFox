use crate::{HttpMethod, PreparedHttpRequest};

/// Safe, transport-ready request preview shared by command and desktop clients.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestPreview {
    pub method: String,
    pub url: String,
    pub url_redacted: bool,
    pub query: Vec<PreviewField>,
    pub headers: Vec<PreviewHeader>,
    pub body: PreviewBody,
    pub content_length: PreviewContentLength,
    pub warnings: Vec<String>,
    pub timeout: std::time::Duration,
    pub follow_redirects: bool,
    pub max_redirects: usize,
    pub strip_sensitive_headers_on_cross_origin: bool,
    pub sensitive_headers: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreviewContentLength {
    NotSent,
    Known(u64),
    MultipartTransportManaged,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewField {
    pub name: String,
    pub value: String,
    pub redacted: bool,
    pub transport_generated: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderOrigin {
    User,
    Inherited,
    CoreGenerated,
    Transport,
}

impl HeaderOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Inherited => "inherited",
            Self::CoreGenerated => "core_generated",
            Self::Transport => "transport",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewHeader {
    pub name: String,
    pub value: String,
    pub redacted: bool,
    pub origin: HeaderOrigin,
    pub transport_generated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreviewBody {
    Empty,
    Redacted {
        size_bytes: usize,
    },
    Visible {
        text: String,
        exact: bool,
    },
    File {
        path: String,
        size_bytes: u64,
        content_type: String,
        sha256: Option<String>,
    },
    Multipart {
        parts: Vec<PreviewMultipartPart>,
    },
}

impl std::fmt::Display for PreviewBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "empty"),
            Self::Redacted { size_bytes } => write!(f, "redacted ({size_bytes} bytes)"),
            Self::Visible { text, .. } => write!(f, "{text}"),
            Self::File {
                path,
                size_bytes,
                content_type,
                sha256,
            } => write!(
                f,
                "file {path} ({size_bytes} bytes, {content_type}{})",
                sha256
                    .as_ref()
                    .map(|hash| format!(", SHA-256 {hash}"))
                    .unwrap_or_default()
            ),
            Self::Multipart { parts } => write!(f, "multipart ({} parts)", parts.len()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewMultipartPart {
    pub name: String,
    pub description: String,
    pub value: Option<String>,
    pub file_path: Option<String>,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
    pub file_size_bytes: Option<u64>,
    pub sha256: Option<String>,
    pub has_custom_headers: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurlCommandPreview {
    pub command: String,
    pub warnings: Vec<String>,
}

impl RequestPreview {
    /// Builds a preview without exposing query values or body bytes.
    pub fn from_prepared(prepared: &PreparedHttpRequest) -> Self {
        Self::from_prepared_with_reveal(prepared, false)
    }

    /// Builds a preview with protected values only after an explicit user action.
    pub fn from_prepared_with_reveal(prepared: &PreparedHttpRequest, reveal: bool) -> Self {
        let request = &prepared.request;
        let sensitive = |name: &str| {
            request
                .sensitive_headers
                .iter()
                .any(|item| item.eq_ignore_ascii_case(name))
        };
        let mut warnings = Vec::new();
        if let Some(warning) = &prepared.body_validation_warning {
            warnings.push(warning.clone());
        }
        if let Some(warning) = &prepared.content_type_warning {
            warnings.push(warning.clone());
        }
        let body = if let Some(file) = &request.file_body {
            PreviewBody::File {
                path: file.path.display().to_string(),
                size_bytes: file.size_bytes,
                content_type: file.content_type.clone(),
                sha256: None,
            }
        } else if let Some(multipart) = &request.multipart {
            PreviewBody::Multipart {
                parts: multipart
                    .parts
                    .iter()
                    .map(|part| PreviewMultipartPart {
                        name: part.name.clone(),
                        description: match &part.value {
                            crate::MultipartRequestPartValue::Text(value) => {
                                format!("text field · {} bytes · redacted", value.len())
                            }
                            crate::MultipartRequestPartValue::File { file_name, .. } => {
                                format!("file · {file_name}")
                            }
                        },
                        value: match &part.value {
                            crate::MultipartRequestPartValue::Text(value) if reveal => {
                                Some(value.clone())
                            }
                            _ => None,
                        },
                        file_path: match &part.value {
                            crate::MultipartRequestPartValue::File { path, .. } => {
                                Some(path.display().to_string())
                            }
                            _ => None,
                        },
                        file_name: match &part.value {
                            crate::MultipartRequestPartValue::File { file_name, .. } => {
                                Some(file_name.clone())
                            }
                            _ => None,
                        },
                        content_type: match &part.value {
                            crate::MultipartRequestPartValue::File { content_type, .. } => {
                                content_type.clone()
                            }
                            _ => None,
                        },
                        file_size_bytes: None,
                        sha256: None,
                        has_custom_headers: !part.headers.is_empty(),
                    })
                    .collect(),
            }
        } else if let Some(body) = &request.body {
            if reveal {
                PreviewBody::Visible {
                    text: String::from_utf8_lossy(&body.0).into_owned(),
                    exact: std::str::from_utf8(&body.0).is_ok(),
                }
            } else {
                PreviewBody::Redacted {
                    size_bytes: body.0.len(),
                }
            }
        } else {
            PreviewBody::Empty
        };
        let content_length = if request.multipart.is_some() {
            PreviewContentLength::MultipartTransportManaged
        } else if let Some(file) = &request.file_body {
            PreviewContentLength::Known(file.size_bytes)
        } else if let Some(body) = &request.body {
            PreviewContentLength::Known(body.0.len() as u64)
        } else {
            PreviewContentLength::NotSent
        };
        Self {
            method: method_name(&request.method).to_owned(),
            url: if reveal {
                request.url.clone()
            } else {
                prepared.url_template.clone()
            },
            url_redacted: !reveal && request.url != prepared.url_template,
            query: request
                .query
                .iter()
                .map(|field| PreviewField {
                    name: field.name.clone(),
                    value: if reveal {
                        field.value.clone()
                    } else {
                        "••••••".into()
                    },
                    redacted: !reveal,
                    transport_generated: false,
                })
                .collect(),
            headers: {
                let mut headers = request
                    .headers
                    .iter()
                    .enumerate()
                    .map(|(index, header)| {
                        let redacted = sensitive(&header.name) && !reveal;
                        let origin = prepared
                            .header_origins
                            .get(index)
                            .copied()
                            .unwrap_or(HeaderOrigin::CoreGenerated);
                        PreviewHeader {
                            name: header.name.clone(),
                            value: if redacted {
                                "••••••".into()
                            } else {
                                String::from_utf8_lossy(&header.value).into_owned()
                            },
                            redacted,
                            origin,
                            transport_generated: origin == HeaderOrigin::Transport,
                        }
                    })
                    .collect::<Vec<_>>();
                if !headers
                    .iter()
                    .any(|header| header.name.eq_ignore_ascii_case("accept"))
                {
                    headers.push(PreviewHeader {
                        name: "Accept".into(),
                        value: "*/*".into(),
                        redacted: false,
                        origin: HeaderOrigin::Transport,
                        transport_generated: true,
                    });
                }
                if request.multipart.is_some() {
                    if let Some(content_type) = headers
                        .iter_mut()
                        .find(|header| header.name.eq_ignore_ascii_case("content-type"))
                    {
                        if content_type
                            .value
                            .split(';')
                            .next()
                            .is_some_and(|media_type| {
                                media_type
                                    .trim()
                                    .eq_ignore_ascii_case("multipart/form-data")
                            })
                        {
                            content_type.value =
                                "multipart/form-data; boundary=<generated by transport>".into();
                            content_type.origin = HeaderOrigin::Transport;
                            content_type.transport_generated = true;
                        }
                    } else {
                        headers.push(PreviewHeader {
                            name: "Content-Type".into(),
                            value: "multipart/form-data; boundary=<generated by transport>".into(),
                            redacted: false,
                            origin: HeaderOrigin::Transport,
                            transport_generated: true,
                        });
                    }
                }
                headers
            },
            body,
            content_length,
            warnings,
            timeout: request.timeout,
            follow_redirects: request.follow_redirects,
            max_redirects: request.max_redirects,
            strip_sensitive_headers_on_cross_origin: request
                .strip_sensitive_headers_on_cross_origin,
            sensitive_headers: request.sensitive_headers.clone(),
        }
    }

    /// Reads referenced request files explicitly to add their size and SHA-256 metadata.
    /// The ordinary preview constructor stays filesystem-free.
    pub fn with_file_checksums(mut self) -> Self {
        let mut results = std::collections::HashMap::new();
        let paths = match &self.body {
            PreviewBody::File { path, .. } => vec![path.clone()],
            PreviewBody::Multipart { parts } => parts
                .iter()
                .filter_map(|part| part.file_path.clone())
                .collect(),
            _ => Vec::new(),
        };
        for path in paths {
            results
                .entry(path.clone())
                .or_insert_with(|| crate::assets::sha256_file(std::path::Path::new(&path)));
        }
        let mut warnings = Vec::new();
        match &mut self.body {
            PreviewBody::File { path, size_bytes, sha256, .. } => match results.get(path) {
                Some(Ok((actual_size, hash))) if actual_size == size_bytes => *sha256 = Some(hash.clone()),
                Some(Ok((actual_size, _))) => warnings.push(format!("request file `{path}` changed size (expected {size_bytes}, found {actual_size}); SHA-256 omitted")),
                Some(Err(error)) => warnings.push(format!("could not calculate SHA-256 for request file `{path}`: {error}")),
                None => {}
            },
            PreviewBody::Multipart { parts } => for part in parts {
                if let Some(path) = &part.file_path {
                    match results.get(path) {
                        Some(Ok((size, hash))) => { part.file_size_bytes = Some(*size); part.sha256 = Some(hash.clone()); }
                        Some(Err(error)) => warnings.push(format!("could not calculate SHA-256 for multipart file `{path}`: {error}")),
                        None => {}
                    }
                }
            },
            _ => {}
        }
        self.warnings.extend(warnings);
        self
    }

    /// Builds a shell-quoted cURL command. Values remain masked when this preview is redacted.
    pub fn curl_command(&self) -> CurlCommandPreview {
        let mut args = vec![
            "curl".to_owned(),
            "--request".to_owned(),
            shell_quote(&self.method),
        ];
        let mut url = match reqwest::Url::parse(&self.url) {
            Ok(url) => url,
            Err(_) => {
                let mut preview = CurlCommandPreview {
                    command: String::new(),
                    warnings: vec!["URL could not be represented in cURL".into()],
                };
                preview.command = format!(
                    "curl --request {} --url {}",
                    shell_quote(&self.method),
                    shell_quote(&self.url)
                );
                return preview;
            }
        };
        url.set_fragment(None);
        if !self.query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for field in &self.query {
                pairs.append_pair(&field.name, &field.value);
            }
        }
        args.extend(["--url".into(), shell_quote(url.as_str())]);
        for header in &self.headers {
            if header.transport_generated
                && header.name.eq_ignore_ascii_case("content-type")
                && header.value.contains("<generated by transport>")
            {
                continue;
            }
            args.extend([
                "--header".into(),
                shell_quote(&format!("{}: {}", header.name, header.value)),
            ]);
        }

        let mut warnings = self.warnings.clone();
        if self.url_redacted
            || self.query.iter().any(|field| field.redacted)
            || self.headers.iter().any(|field| field.redacted)
        {
            warnings.push(
                "URL, query or header values are redacted; replace placeholders before running the command".into(),
            );
        }
        match &self.body {
            PreviewBody::Empty => {}
            PreviewBody::Redacted { size_bytes } => {
                args.extend([
                    "--data-raw".into(),
                    shell_quote(&format!("<redacted body: {size_bytes} bytes>")),
                ]);
                warnings
                    .push("body is a placeholder; replace it before running the command".into());
            }
            PreviewBody::Visible { text, exact: true } => {
                args.extend(["--data-raw".into(), shell_quote(text)]);
            }
            PreviewBody::Visible { text, exact: false } => {
                args.extend(["--data-raw".into(), shell_quote("<binary body omitted>")]);
                warnings.push(format!(
                    "body contains non-UTF-8 bytes and is not reproduced ({} bytes decoded for display)",
                    text.len()
                ));
            }
            PreviewBody::File { path, .. } => {
                args.extend(["--data-binary".into(), shell_quote(&format!("@{path}"))]);
            }
            PreviewBody::Multipart { parts } => {
                for part in parts {
                    if part.has_custom_headers {
                        warnings.push(format!(
                            "multipart field `{}` has custom headers that this cURL preview does not preserve",
                            part.name
                        ));
                    }
                    if let Some(path) = &part.file_path {
                        args.extend([
                            "--form".into(),
                            shell_quote(&format!("{}=@{}", escape_curl_form(&part.name), path)),
                        ]);
                        let path_file_name = std::path::Path::new(path)
                            .file_name()
                            .and_then(|value| value.to_str());
                        if part.file_name.as_deref() != path_file_name
                            || part.content_type.is_some()
                        {
                            warnings.push(format!(
                                "multipart file field `{}` has a custom filename or content type that cURL does not preserve here",
                                part.name
                            ));
                        }
                    } else if let Some(value) = &part.value {
                        args.extend([
                            "--form-string".into(),
                            shell_quote(&format!(
                                "{}={}",
                                escape_curl_form(&part.name),
                                escape_curl_form(value)
                            )),
                        ]);
                    } else {
                        args.extend([
                            "--form-string".into(),
                            shell_quote(&format!("{}=<redacted>", escape_curl_form(&part.name))),
                        ]);
                        warnings.push(format!(
                            "multipart field `{}` is redacted; replace its placeholder before running the command",
                            part.name
                        ));
                    }
                }
            }
        }
        if !self.timeout.is_zero() {
            args.extend([
                "--max-time".into(),
                shell_quote(&format!("{:.3}", self.timeout.as_secs_f64())),
            ]);
        }
        if self.follow_redirects {
            args.extend([
                "--location".into(),
                "--max-redirs".into(),
                self.max_redirects.to_string(),
            ]);
            if self.strip_sensitive_headers_on_cross_origin && !self.sensitive_headers.is_empty() {
                warnings.push(
                    "cURL redirect handling may forward custom sensitive headers differently from PocketFox".into(),
                );
            }
        }
        CurlCommandPreview {
            command: args.join(" "),
            warnings,
        }
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn escape_curl_form(value: &str) -> String {
    value.replace('\\', "\\\\").replace(';', "\\;")
}

fn method_name(method: &HttpMethod) -> &str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Head => "HEAD",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
        HttpMethod::Options => "OPTIONS",
        HttpMethod::Trace => "TRACE",
        HttpMethod::Custom(value) => value,
    }
}

impl std::fmt::Display for RequestPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "{} {}", self.method, self.url)?;
        for field in &self.query {
            writeln!(f, "? {}={}", field.name, field.value)?;
        }
        for field in &self.headers {
            let source = match field.origin {
                HeaderOrigin::User => "",
                HeaderOrigin::Inherited => " (inherited)",
                HeaderOrigin::CoreGenerated => " (Core-generated)",
                HeaderOrigin::Transport => " (transport-generated)",
            };
            writeln!(f, "{}: {}{}", field.name, field.value, source)?;
        }
        match &self.body {
            PreviewBody::Empty => writeln!(f, "Body: empty")?,
            PreviewBody::Redacted { size_bytes } => {
                writeln!(f, "Body: [redacted · {size_bytes} bytes]")?
            }
            PreviewBody::Visible { text, .. } => writeln!(f, "Body: {text}")?,
            PreviewBody::File {
                path,
                size_bytes,
                content_type,
                sha256,
            } => {
                write!(f, "Body: file {path} · {size_bytes} bytes · {content_type}")?;
                if let Some(hash) = sha256 {
                    write!(f, " · SHA-256 {hash}")?;
                }
                writeln!(f)?;
            }
            PreviewBody::Multipart { parts } => {
                writeln!(f, "Body: multipart")?;
                for part in parts {
                    if let Some(value) = &part.value {
                        writeln!(f, "  {} · {} · {}", part.name, part.description, value)?;
                    } else {
                        write!(f, "  {} · {}", part.name, part.description)?;
                        if let (Some(size), Some(hash)) = (part.file_size_bytes, &part.sha256) {
                            write!(f, " · {size} bytes · SHA-256 {hash}")?;
                        }
                        writeln!(f)?;
                    }
                }
            }
        }
        match self.content_length {
            PreviewContentLength::NotSent => writeln!(f, "Content-Length: not sent")?,
            PreviewContentLength::Known(bytes) => writeln!(f, "Content-Length: {bytes}")?,
            PreviewContentLength::MultipartTransportManaged => {
                writeln!(f, "Content-Length: determined by multipart transport")?
            }
        }
        for warning in &self.warnings {
            writeln!(f, "Warning: {warning}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HttpHeader, HttpRequestDraft, NameValue, RequestBodyDraft, prepare_http_request};

    #[test]
    fn preview_redacts_every_query_value_body_and_sensitive_header() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/items".into(),
            query_params: vec![NameValue::new("token", "secret-query")],
            path_params: Vec::new(),
            headers: vec![
                NameValue::new("Authorization", "Bearer secret-header"),
                NameValue::new("Accept", "application/json"),
            ],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::RawText {
                text: "secret-body".into(),
                content_type: Some("text/plain".into()),
            },
        })
        .unwrap();
        prepared
            .request
            .sensitive_headers
            .push("authorization".into());
        let preview = RequestPreview::from_prepared(&prepared).to_string();
        assert!(preview.contains("••••••"));
        assert!(preview.contains("application/json"));
        assert!(!preview.contains("secret-query"));
        assert!(!preview.contains("secret-header"));
        assert!(!preview.contains("secret-body"));
    }

    #[test]
    fn explicit_reveal_exposes_protected_request_values() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/items".into(),
            query_params: vec![NameValue::new("token", "secret-query")],
            path_params: Vec::new(),
            headers: vec![NameValue::new("Authorization", "Bearer secret-header")],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::RawText {
                text: "secret-body".into(),
                content_type: Some("text/plain".into()),
            },
        })
        .unwrap();
        prepared
            .request
            .sensitive_headers
            .push("authorization".into());

        let preview = RequestPreview::from_prepared_with_reveal(&prepared, true).to_string();
        assert!(preview.contains("secret-query"));
        assert!(preview.contains("secret-header"));
        assert!(preview.contains("secret-body"));
    }

    #[test]
    fn preview_header_does_not_redact_ordinary_values() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![NameValue::new("Accept", "application/json")],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        prepared
            .request
            .headers
            .push(HttpHeader::new("X-Trace", "abc"));
        let preview = RequestPreview::from_prepared(&prepared);
        assert!(
            preview
                .headers
                .iter()
                .any(|header| header.value == "application/json" && !header.redacted)
        );
    }

    #[test]
    fn preview_shows_reqwest_default_accept_header_and_respects_explicit_accept() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        let preview = RequestPreview::from_prepared(&prepared);
        let accept = preview
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case("accept"))
            .unwrap();
        assert_eq!(accept.value, "*/*");
        assert!(accept.transport_generated);
        assert!(
            preview
                .to_string()
                .contains("Accept: */* (transport-generated)")
        );

        let explicit = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![crate::NameValue::new("Accept", "application/json")],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        let preview = RequestPreview::from_prepared(&explicit);
        assert_eq!(
            preview
                .headers
                .iter()
                .filter(|header| header.name.eq_ignore_ascii_case("accept"))
                .count(),
            1
        );
        assert!(!preview.headers[0].transport_generated);
        assert_eq!(preview.headers[0].value, "application/json");
    }

    #[test]
    fn preview_keeps_header_origins_and_repeated_user_headers() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: vec![
                crate::NameValue::new("X-Trace", "first"),
                crate::NameValue::new("X-Trace", "second"),
            ],
            authorization: crate::AuthorizationDraft::Bearer {
                token: "{{token}}".into(),
            },
            body: RequestBodyDraft::Json("{\"ok\":true}".into()),
        })
        .unwrap();

        assert_eq!(
            prepared.header_origins,
            [
                HeaderOrigin::User,
                HeaderOrigin::User,
                HeaderOrigin::CoreGenerated,
                HeaderOrigin::CoreGenerated,
            ]
        );

        let preview = RequestPreview::from_prepared(&prepared);
        assert_eq!(
            preview
                .headers
                .iter()
                .map(|header| header.origin)
                .collect::<Vec<_>>(),
            [
                HeaderOrigin::User,
                HeaderOrigin::User,
                HeaderOrigin::CoreGenerated,
                HeaderOrigin::CoreGenerated,
                HeaderOrigin::Transport,
            ]
        );
        assert_eq!(
            preview
                .headers
                .iter()
                .filter(|header| header.name.eq_ignore_ascii_case("x-trace"))
                .count(),
            2
        );
        assert!(
            preview
                .to_string()
                .contains("X-Trace: first\nX-Trace: second")
        );
        assert!(
            preview
                .to_string()
                .contains("Authorization: •••••• (Core-generated)")
        );
        assert!(
            preview
                .to_string()
                .contains("Content-Type: application/json (Core-generated)")
        );
    }

    #[test]
    fn preview_reports_known_empty_and_transport_managed_content_lengths() {
        let raw = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::RawText {
                text: "ёж".into(),
                content_type: Some("text/plain; charset=utf-8".into()),
            },
        })
        .unwrap();
        let preview = RequestPreview::from_prepared(&raw);
        assert_eq!(preview.content_length, PreviewContentLength::Known(4));
        assert!(preview.to_string().contains("Content-Length: 4"));

        let empty = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        assert_eq!(
            RequestPreview::from_prepared(&empty).content_length,
            PreviewContentLength::NotSent
        );

        let mut multipart = empty;
        multipart.request.multipart = Some(crate::MultipartRequest {
            parts: vec![crate::MultipartRequestPart {
                name: "field".into(),
                value: crate::MultipartRequestPartValue::Text("value".into()),
                headers: vec![],
            }],
        });
        let preview = RequestPreview::from_prepared(&multipart);
        assert_eq!(
            preview.content_length,
            PreviewContentLength::MultipartTransportManaged
        );
        assert!(
            preview
                .to_string()
                .contains("determined by multipart transport")
        );
        let content_type = preview
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case("content-type"))
            .unwrap();
        assert_eq!(content_type.origin, HeaderOrigin::Transport);
    }

    #[test]
    fn explicit_checksum_preview_hashes_files_and_reports_changed_or_missing_files() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("body.bin");
        std::fs::write(&file, b"abc").unwrap();
        let mut preview = RequestPreview::from_prepared(
            &prepare_http_request(HttpRequestDraft {
                method: "POST".into(),
                url: "https://example.test".into(),
                query_params: Vec::new(),
                path_params: Vec::new(),
                headers: Vec::new(),
                authorization: crate::AuthorizationDraft::None,
                body: RequestBodyDraft::None,
            })
            .unwrap(),
        );
        preview.body = PreviewBody::File {
            path: file.display().to_string(),
            size_bytes: 3,
            content_type: "application/octet-stream".into(),
            sha256: None,
        };
        let hashed = preview.clone().with_file_checksums();
        let PreviewBody::File { sha256, .. } = hashed.body else {
            panic!("expected file")
        };
        assert_eq!(
            sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );

        let PreviewBody::File { sha256, .. } = preview.clone().with_file_checksums().body else {
            panic!("expected file")
        };
        assert_eq!(
            sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );

        let mut multipart = preview.clone();
        multipart.body = PreviewBody::Multipart {
            parts: ["first", "second"]
                .into_iter()
                .map(|name| PreviewMultipartPart {
                    name: name.into(),
                    description: "file".into(),
                    value: None,
                    file_path: Some(file.display().to_string()),
                    file_name: Some("body.bin".into()),
                    content_type: None,
                    file_size_bytes: None,
                    sha256: None,
                    has_custom_headers: false,
                })
                .collect(),
        };
        let PreviewBody::Multipart { parts } = multipart.with_file_checksums().body else {
            panic!("expected multipart")
        };
        assert_eq!(parts[0].file_size_bytes, Some(3));
        assert_eq!(parts[0].sha256, parts[1].sha256);

        if let PreviewBody::File { size_bytes, .. } = &mut preview.body {
            *size_bytes = 4;
        }
        let changed = preview.with_file_checksums();
        assert!(
            changed
                .warnings
                .iter()
                .any(|warning| warning.contains("changed size"))
        );
        let missing = RequestPreview {
            body: PreviewBody::File {
                path: directory.path().join("missing").display().to_string(),
                size_bytes: 0,
                content_type: "application/octet-stream".into(),
                sha256: None,
            },
            ..hashed
        }
        .with_file_checksums();
        assert!(
            missing
                .warnings
                .iter()
                .any(|warning| warning.contains("could not calculate SHA-256"))
        );
    }

    #[test]
    fn multipart_preview_marks_generated_boundary_without_emitting_it_to_curl() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![NameValue::new("Content-Type", "multipart/form-data")],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        prepared.request.multipart = Some(crate::MultipartRequest {
            parts: vec![crate::MultipartRequestPart {
                name: "field".into(),
                value: crate::MultipartRequestPartValue::Text("value".into()),
                headers: vec![],
            }],
        });

        let preview = RequestPreview::from_prepared(&prepared);
        let content_type = preview
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case("content-type"))
            .unwrap();
        assert!(content_type.transport_generated);
        assert!(content_type.value.contains("<generated by transport>"));
        assert!(preview.to_string().contains("(transport-generated)"));
        let curl = preview.curl_command();
        assert!(!curl.command.contains("<generated by transport>"));
        assert!(curl.command.contains("--form-string 'field=<redacted>'"));
    }

    #[test]
    fn curl_preview_quotes_literals_and_keeps_secrets_redacted() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/path".into(),
            query_params: vec![NameValue::new("token", "secret-query")],
            path_params: Vec::new(),
            headers: vec![
                NameValue::new("Authorization", "Bearer secret-header"),
                NameValue::new("Accept", "application/json"),
            ],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::RawText {
                text: "O'Reilly @literal".into(),
                content_type: Some("text/plain".into()),
            },
        })
        .unwrap();
        prepared
            .request
            .sensitive_headers
            .push("authorization".into());

        let preview = RequestPreview::from_prepared(&prepared).curl_command();
        assert!(
            preview
                .command
                .starts_with("curl --request 'POST' --url 'https://example.test/path?token=")
        );
        assert!(preview.command.contains("--header 'Authorization: ••••••'"));
        assert!(preview.command.contains("<redacted body: 17 bytes>"));
        assert!(!preview.command.contains("secret-query"));
        assert!(!preview.command.contains("secret-header"));
        assert!(!preview.command.contains("--data-binary '@literal'"));

        let revealed = RequestPreview::from_prepared_with_reveal(&prepared, true).curl_command();
        assert!(revealed.command.contains("'O'\\''Reilly @literal'"));
    }

    #[test]
    fn curl_preview_reveals_values_only_from_revealed_preview() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "GET".into(),
            url: "https://example.test".into(),
            query_params: vec![NameValue::new("token", "secret-query")],
            path_params: Vec::new(),
            headers: vec![],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        let preview = RequestPreview::from_prepared_with_reveal(&prepared, true).curl_command();
        assert!(preview.command.contains("token=secret-query"));
    }

    #[test]
    fn curl_preview_renders_multipart_fields_and_warns_about_omitted_metadata() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        prepared.request.multipart = Some(crate::MultipartRequest {
            parts: vec![
                crate::MultipartRequestPart {
                    name: "note".into(),
                    value: crate::MultipartRequestPartValue::Text("private note".into()),
                    headers: vec![],
                },
                crate::MultipartRequestPart {
                    name: "upload".into(),
                    value: crate::MultipartRequestPartValue::File {
                        path: std::path::PathBuf::from("/tmp/payload.bin"),
                        file_name: "custom-name.bin".into(),
                        content_type: Some("application/custom".into()),
                    },
                    headers: vec![NameValue::new("X-Part", "value")],
                },
            ],
        });

        let preview = RequestPreview::from_prepared(&prepared).curl_command();

        assert!(preview.command.contains("--form-string 'note=<redacted>'"));
        assert!(
            preview
                .command
                .contains("--form 'upload=@/tmp/payload.bin'")
        );
        assert!(!preview.command.contains("private note"));
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("custom headers"))
        );
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("custom filename or content type"))
        );
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("redacted"))
        );
    }

    #[test]
    fn curl_preview_reports_redactions_and_redirect_policy_differences() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/path".into(),
            query_params: vec![NameValue::new("token", "hidden")],
            path_params: Vec::new(),
            headers: vec![NameValue::new("Authorization", "Bearer hidden")],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::RawText {
                text: "payload".into(),
                content_type: Some("text/plain".into()),
            },
        })
        .unwrap();
        prepared
            .request
            .sensitive_headers
            .push("authorization".into());
        prepared.request.follow_redirects = true;
        prepared.request.strip_sensitive_headers_on_cross_origin = true;

        let curl = RequestPreview::from_prepared(&prepared).curl_command();
        assert!(curl.command.contains("--location --max-redirs"));
        assert!(!curl.command.contains("hidden"));
        assert!(
            curl.warnings
                .iter()
                .any(|warning| warning.contains("redacted"))
        );
        assert!(
            curl.warnings
                .iter()
                .any(|warning| warning.contains("redirect"))
        );
    }

    #[test]
    fn curl_preview_marks_binary_body_as_not_reproduced() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/path".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::RawText {
                text: "".into(),
                content_type: None,
            },
        })
        .unwrap();
        prepared.request.body = Some(crate::RequestBody(vec![0xff, 0x00]));
        let curl = RequestPreview::from_prepared_with_reveal(&prepared, true).curl_command();
        assert!(curl.command.contains("<binary body omitted>"));
        assert!(
            curl.warnings
                .iter()
                .any(|warning| warning.contains("non-UTF-8"))
        );
    }

    #[test]
    fn curl_preview_references_file_bodies_without_reading_them() {
        let mut prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test/upload".into(),
            query_params: vec![],
            path_params: Vec::new(),
            headers: vec![],
            authorization: crate::AuthorizationDraft::None,
            body: RequestBodyDraft::None,
        })
        .unwrap();
        prepared.request.file_body = Some(crate::RequestFileBody {
            path: std::path::PathBuf::from("/tmp/request payload.bin"),
            content_type: "application/octet-stream".into(),
            size_bytes: 17,
        });

        let curl = RequestPreview::from_prepared(&prepared).curl_command();

        assert!(
            curl.command
                .contains("--data-binary '@/tmp/request payload.bin'")
        );
        assert!(!curl.command.contains("<redacted body"));
    }
}
